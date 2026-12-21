//! Client library used by the CLI and the MCP server.

use crate::util::{flock_exclusive, now_ms, open_lock_file, sweep_dead_sessions};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use sumi_core::BackendKind;
use sumi_core::runtime::{RuntimeLayout, SessionManifest, SessionState, validate_session_name};
use sumi_protocol::framing::{read_frame, write_frame};
use sumi_protocol::messages::{Labels, SILENCE_LIMIT, labels};
use sumi_protocol::{ErrorCode, Frame, Request, Response, SumiError, SumiResult};
use sumi_spec::{CommandSpec, Registry, validator};

#[derive(Debug, Clone)]
pub struct ConnectOptions {
    pub runtime: RuntimeLayout,
    pub session: String,
    /// Start a daemon when none answers (default true).
    pub spawn: bool,
    /// Executable to spawn as `<exe> daemon --session NAME --runtime-dir DIR`; default the
    /// current executable.
    pub daemon_exe: Option<PathBuf>,
    /// How long to wait for a spawned daemon's socket (default 10 s).
    pub spawn_timeout: Duration,
}

impl ConnectOptions {
    pub fn new(runtime: RuntimeLayout, session: &str) -> Self {
        Self {
            runtime,
            session: session.to_string(),
            spawn: true,
            daemon_exe: None,
            spawn_timeout: Duration::from_secs(10),
        }
    }
}

pub struct Client {
    stream: UnixStream,
    pub session: String,
    /// Sent with `call` as the request's client.
    pub name: Option<String>,
}

impl Client {
    /// Connect to the session's daemon. With `spawn`, starts one when the socket is missing or
    /// refuses (holding `daemon.lock` while spawning so concurrent clients start only one) and
    /// waits for it; a parked session is woken this way.
    pub fn connect(opts: &ConnectOptions) -> SumiResult<Client> {
        validate_session_name(&opts.session)?;
        let path = sumi_core::runtime::socket_address(&opts.runtime.socket_path(&opts.session))?;
        match UnixStream::connect(&path) {
            Ok(stream) => Ok(Client {
                stream,
                session: opts.session.clone(),
                name: None,
            }),
            Err(e) if !opts.spawn => Err(SumiError::not_found(format!(
                "session '{}' is not running ({e})",
                opts.session
            ))
            .with_hint("Nothing to do if you were closing it; otherwise run `sumi session.list` (or drop --no-spawn).")),
            Err(_) => spawn_and_connect(opts),
        }
    }

    /// Send a request and wait for its response, passing progress frames to `on_progress`.
    /// A daemon silent for SILENCE_LIMIT (no keepalive) -> INTERNAL_ERROR "daemon stopped answering".
    pub fn request(
        &mut self,
        req: &Request,
        on_progress: &mut dyn FnMut(Value),
    ) -> SumiResult<Response> {
        write_frame(&mut self.stream, req)
            .map_err(|e| SumiError::io(format!("sending to daemon: {e}")))?;
        self.stream.set_read_timeout(Some(SILENCE_LIMIT)).ok();
        loop {
            let frame = match read_frame(&mut self.stream) {
                Ok(Some(v)) => v,
                Ok(None) => {
                    return Err(SumiError::new(
                        ErrorCode::SessionStopping,
                        "daemon closed the connection",
                    )
                    .retryable(true));
                }
                Err(e) => {
                    return Err(SumiError::internal(format!(
                        "daemon stopped answering: {e}"
                    )));
                }
            };
            match Frame::classify(frame).map_err(SumiError::internal)? {
                Frame::Keepalive => {}
                Frame::Progress(p) => on_progress(p),
                Frame::Response(r) => return Ok(r),
            }
        }
    }

    /// `request` returning the result, or the response's error as Err.
    pub fn call(&mut self, cmd: &str, params: Value) -> SumiResult<Value> {
        let mut req = Request::new(cmd, params);
        req.client = self.name.clone();
        let r = self.request(&req, &mut |_| {})?;
        if r.ok {
            Ok(r.result.unwrap_or(Value::Null))
        } else {
            Err(r
                .error
                .unwrap_or_else(|| SumiError::internal("response without error")))
        }
    }
}

/// Commands that may bring a session into being. Anything else on an unknown name is a mistake,
/// and answering it with a fresh empty daemon would hide the mistake.
fn may_create(spec: &CommandSpec) -> bool {
    matches!(
        spec.name,
        "session.new" | "session.open" | "session.ping" | "image.stats" | "image.compare"
    ) || sumi_spec::CATALOG.contains(&spec.name)
}

fn known_sessions(rt: &RuntimeLayout) -> Vec<String> {
    visible_sessions(rt, false)
        .0
        .into_iter()
        .map(|s| s.name)
        .collect()
}

fn no_such_session(rt: &RuntimeLayout, name: &str) -> SumiError {
    let known = known_sessions(rt);
    SumiError::not_found(format!("no session '{name}' is open"))
        .with_hint(if known.is_empty() {
            "Start one with session.new or session.open.".to_string()
        } else {
            format!(
                "Open sessions: {}. Start a new one with session.new or session.open.",
                known.join(", ")
            )
        })
        .with_detail("sessions", json!(known))
}

/// Run one command on a session the way the CLI and the MCP server do: start or wake the daemon
/// when that makes sense, and try again when the daemon was on its way out and had not begun.
pub fn run(
    rt: &RuntimeLayout,
    session: &str,
    no_spawn: bool,
    cmd: &str,
    params: Value,
    origin: Option<Labels>,
    on_progress: &mut dyn FnMut(Value),
) -> SumiResult<Value> {
    validate_session_name(session)?;
    let spec = Registry::global()
        .get(cmd)
        .ok_or_else(|| SumiError::unknown_command(cmd))?;
    if spec.name == "session.close" {
        return close(rt, session, params);
    }
    let mut opts = ConnectOptions::new(rt.clone(), session);
    opts.spawn = false;
    let give_up = Instant::now() + opts.spawn_timeout;
    loop {
        let mut client = match Client::connect(&opts) {
            Ok(c) => c,
            Err(e) => {
                // Nothing is started for a call that cannot work.
                validator::check(spec, &params)?;
                if no_spawn {
                    return Err(e);
                }
                if !may_create(spec) && !recoverable(rt, session) {
                    return Err(no_such_session(rt, session));
                }
                Client::connect(&ConnectOptions {
                    spawn: true,
                    ..opts.clone()
                })?
            }
        };
        let mut req = with_id(Request::new(cmd, params.clone()));
        req.origin = origin.clone();
        let r = client
            .request(&req, on_progress)
            .map_err(|e| daemon_died(rt, session, &req).unwrap_or(e))?;
        if r.ok {
            return Ok(r.result.unwrap_or(Value::Null));
        }
        let e = r
            .error
            .unwrap_or_else(|| SumiError::internal("response without error"));
        let not_begun = e.code == ErrorCode::SessionStopping && e.details["executed"] == false;
        if !not_begun || no_spawn || Instant::now() > give_up {
            return Err(e);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A daemon that leaves by itself records that first.
fn daemon_died(rt: &RuntimeLayout, session: &str, req: &Request) -> Option<SumiError> {
    let path = rt.manifest_path(session);
    // Its connections close a moment before its lock does.
    let gone = (0..40).any(|i| {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(50));
        }
        let left = SessionManifest::read(&path).is_ok_and(|m| m.state != SessionState::Running);
        left || open_lock_file(&rt.lock_path(session))
            .and_then(|l| flock_exclusive(&l, false))
            .unwrap_or(false)
    });
    let m = SessionManifest::read(&path).ok()?;
    if !gone || m.state != SessionState::Running {
        return None;
    }
    let cmd = &req.cmd;
    let carried_out = req.id.is_some()
        && m.done
            .as_deref()
            .and_then(|d| d.rsplit_once('@'))
            .map(|d| d.0)
            == req.id.as_deref();
    let (outcome, what) = if carried_out {
        (
            "was killed right after it had carried out",
            "its result is lost, what it did is not",
        )
    } else {
        ("was killed while running", "it did not take effect")
    };
    let lost = m.untold_loss();
    let next = if !m.document {
        "The session has no document: go on with session.new or session.open.".to_string()
    } else if lost > 0 {
        format!(
            "Of the work before that, {lost} round(s) were not on disk yet and are lost: the next command will not run but say what the document holds now."
        )
    } else {
        "Every round before that is safe: the next command brings the document back, without its undo history.".to_string()
    };
    Some(
        SumiError::host_crashed(format!(
            "sumi's daemon for session '{session}' {outcome} {cmd}; {what}"
        ))
        .with_detail("reason", json!("daemon"))
        .with_detail("executed", json!(carried_out))
        .with_detail("recovered", json!(false))
        .with_detail("lost_rounds", json!(lost))
        .with_hint(next),
    )
}

/// Whether there is something to bring back, or something to say about it.
fn recoverable(rt: &RuntimeLayout, session: &str) -> bool {
    let path = rt.manifest_path(session);
    match SessionManifest::read(&path) {
        Ok(m) => m.concerns(),
        Err(_) => path.exists(),
    }
}

/// Names of the environment variables that say on whose behalf the command line is used.
const ORIGIN_ENV: &str = "SUMI_ORIGIN_ENV";

pub fn origin_from_env() -> Option<Labels> {
    let names = std::env::var(ORIGIN_ENV).ok()?;
    let names = names.split(',').map(str::trim).filter(|n| !n.is_empty());
    labels(names.filter_map(|n| Some((n.to_string(), std::env::var(n).ok()?))))
}

static CLIENT: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The name this process gives its requests unless `SUMI_CLIENT` names one.
pub fn set_client_name(name: String) {
    let _ = CLIENT.set(name);
}

fn with_id(mut req: Request) -> Request {
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    req.id
        .get_or_insert_with(|| format!("{}-{}-{n}", std::process::id(), now_ms()));
    req.client = std::env::var("SUMI_CLIENT")
        .ok()
        .filter(|c| !c.is_empty())
        .or_else(|| CLIENT.get().cloned());
    req
}

/// session.close without starting anything: a parked session is discarded on disk, unless it has
/// to be woken to be saved.
pub fn close(rt: &RuntimeLayout, session: &str, params: Value) -> SumiResult<Value> {
    let mut opts = ConnectOptions::new(rt.clone(), session);
    opts.spawn = false;
    let closed = json!({"closed": true, "saved": null});
    let mut client = match Client::connect(&opts) {
        Ok(c) => c,
        Err(_) if !recoverable(rt, session) => return Err(no_such_session(rt, session)),
        // Waking it is also how a loss nobody has heard of gets told, before anything is deleted.
        Err(_)
            if params["save"] == true
                || has_news(rt, session)
                || died_with_document(rt, session) =>
        {
            opts.spawn = true;
            Client::connect(&opts)?
        }
        Err(_) => {
            let lock = open_lock_file(&rt.lock_path(session))?;
            if flock_exclusive(&lock, false)? {
                let mut m = SessionManifest::read(&rt.manifest_path(session))?;
                let mut closed = closed;
                let checkpoint = m.checkpoint.take().filter(|c| c.is_file());
                let named = std::mem::take(&mut m.named);
                let unrestored = std::mem::take(&mut m.unrestored);
                if let Some(c) = checkpoint.as_ref().filter(|_| unrestored) {
                    closed["unrestored"] = json!(rt.set_aside(session, c)?);
                }
                (m.state, m.document, m.next) = (SessionState::Stopped, false, None);
                (m.saved, m.created_as) = (None, None);
                m.write_atomic(&rt.manifest_path(session))?;
                // Only once nothing refers to them any more.
                for f in checkpoint
                    .into_iter()
                    .flat_map(|c| [PathBuf::from(format!("{}.meta.json", c.display())), c])
                    .chain(named.into_iter().filter_map(|n| n.file))
                {
                    let _ = std::fs::remove_file(f);
                }
                drop(lock);
                sweep_dead_sessions(rt);
                return Ok(closed);
            }
            return Err(SumiError::new(
                ErrorCode::SessionStopping,
                format!("session '{session}' is starting or stopping"),
            )
            .retryable(true));
        }
    };
    match client.call("session.close", params) {
        Err(e) if e.code == ErrorCode::SessionStopping && !recoverable(rt, session) => Ok(closed),
        r => r,
    }
}

/// A daemon that was killed left a checkpoint nobody has looked at: whether it loads, and what
/// it lacks, is only known by loading it.
fn died_with_document(rt: &RuntimeLayout, session: &str) -> bool {
    SessionManifest::read(&rt.manifest_path(session))
        .is_ok_and(|m| m.state == SessionState::Running && m.document)
}

fn has_news(rt: &RuntimeLayout, session: &str) -> bool {
    match SessionManifest::read(&rt.manifest_path(session)) {
        Ok(m) => m.notice.is_some() || m.untold_loss() > 0,
        Err(_) => true,
    }
}

fn connect_socket(path: &Path, session: &str) -> Option<Client> {
    let addr = sumi_core::runtime::socket_address(path).ok()?;
    UnixStream::connect(addr).ok().map(|stream| Client {
        stream,
        session: session.to_string(),
        name: None,
    })
}

/// Start a daemon (one at a time per session: `spawn.lock` serializes concurrent clients) and
/// connect to it.
fn spawn_and_connect(opts: &ConnectOptions) -> SumiResult<Client> {
    let rt = &opts.runtime;
    let sock = rt.socket_path(&opts.session);
    let dir = rt.session_dir(&opts.session);
    std::fs::create_dir_all(&dir)?;

    let lock = open_lock_file(&dir.join("spawn.lock"))?;
    let give_up = Instant::now() + opts.spawn_timeout + Duration::from_secs(5);
    while !flock_exclusive(&lock, false)? {
        if let Some(c) = connect_socket(&sock, &opts.session) {
            return Ok(c);
        }
        if Instant::now() > give_up {
            return Err(SumiError::host_unavailable(format!(
                "timed out waiting for another client to start session '{}'",
                opts.session
            )));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if let Some(c) = connect_socket(&sock, &opts.session) {
        return Ok(c);
    }
    // A daemon that is shutting down (session.close, stop_all, parking) holds daemon.lock until
    // it exits; spawning now would start a daemon that refuses to run.
    let daemon_lock = open_lock_file(&rt.lock_path(&opts.session))?;
    while !flock_exclusive(&daemon_lock, false)? {
        if let Some(c) = connect_socket(&sock, &opts.session) {
            return Ok(c);
        }
        if Instant::now() > give_up {
            return Err(SumiError::host_unavailable(format!(
                "session '{}' has a daemon that neither answers nor exits",
                opts.session
            ))
            .with_hint(format!("Read {}", rt.log_path(&opts.session).display())));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(daemon_lock);

    let exe = match &opts.daemon_exe {
        Some(p) => p.clone(),
        None => std::env::current_exe()
            .map_err(|e| SumiError::internal(format!("cannot find the sumi executable: {e}")))?,
    };
    let log_path = rt.log_path(&opts.session);
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)?;
    let log_err = log.try_clone()?;
    let mut cmd = Command::new(&exe);
    cmd.arg("daemon")
        .arg("--session")
        .arg(&opts.session)
        .arg("--runtime-dir")
        .arg(&rt.root)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err));
    // SAFETY: setsid is async-signal-safe and runs between fork and exec; it detaches the
    // daemon from the client's session and terminal.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd.spawn().map_err(|e| {
        SumiError::host_unavailable(format!("cannot start {}: {e}", exe.display()))
            .with_hint("Check that the sumi executable exists and is runnable.")
    })?;

    let deadline = Instant::now() + opts.spawn_timeout;
    let mut exited_at: Option<Instant> = None;
    loop {
        if let Some(c) = connect_socket(&sock, &opts.session) {
            // Reap the daemon when it eventually exits so it never lingers as a zombie of a
            // long-lived client (the MCP server).
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return Ok(c);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                // A concurrent daemon may have won the lock; give its socket a moment.
                let since = *exited_at.get_or_insert_with(Instant::now);
                if since.elapsed() > Duration::from_secs(2) {
                    let cause = last_error_line(&log_path);
                    let mut e = SumiError::host_unavailable(format!(
                        "the daemon for '{}' exited at startup ({status}){}",
                        opts.session,
                        cause
                            .as_deref()
                            .map(|c| format!(": {c}"))
                            .unwrap_or_default()
                    ))
                    .with_hint(format!("Read {}", log_path.display()));
                    if let Some(c) = cause {
                        e = e.with_detail("daemon_error", json!(c));
                    }
                    return Err(e);
                }
            }
            Ok(None) => {}
            Err(e) => {
                return Err(SumiError::internal(format!("waiting for the daemon: {e}")));
            }
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(SumiError::host_unavailable(format!(
                "the daemon for '{}' did not open its socket within {:?}",
                opts.session, opts.spawn_timeout
            ))
            .with_hint(format!("Read {}", log_path.display())));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The last `error: ...` line a daemon wrote to its log (its startup failure, if any).
fn last_error_line(log: &Path) -> Option<String> {
    let text = std::fs::read_to_string(log).ok()?;
    text.lines()
        .rev()
        .take(50)
        .find_map(|l| l.strip_prefix("error: "))
        .map(str::to_string)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionListing {
    pub name: String,
    pub state: SessionState,
    /// Whether it has a document, open or to wake with.
    #[serde(default)]
    pub document: bool,
    pub backend: Option<BackendKind>,
    pub doc_path: Option<PathBuf>,
    pub dirty: bool,
    pub pid: Option<u32>,
    /// A checkpoint or saved file is on disk: the next command wakes the session with its document.
    #[serde(default)]
    pub recoverable: bool,
}

/// Whether a daemon answers on `path` (a keepalive counts: it means the ping is queued behind
/// a long request).
fn answers_ping(path: &Path) -> bool {
    let Ok(addr) = sumi_core::runtime::socket_address(path) else {
        return false;
    };
    let Ok(mut stream) = UnixStream::connect(addr) else {
        return false;
    };
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(2))).ok();
    if write_frame(&mut stream, &Request::new("session.ping", json!({}))).is_err() {
        return false;
    }
    matches!(read_frame(&mut stream), Ok(Some(_)))
}

/// Every session in the runtime root; `Running` only if its socket answers session.ping.
/// Never spawns.
pub fn list_sessions(runtime: &RuntimeLayout) -> Vec<SessionListing> {
    runtime
        .list_sessions()
        .into_iter()
        .filter_map(|name| {
            let m = SessionManifest::read(&runtime.manifest_path(&name)).ok()?;
            let running = answers_ping(&runtime.socket_path(&name));
            let state = if running {
                SessionState::Running
            } else if m.state == SessionState::Running {
                // The manifest says running but nobody answers: the daemon died.
                SessionState::Stopped
            } else {
                m.state
            };
            let recoverable = m.recoverable();
            Some(SessionListing {
                name,
                document: recoverable || (running && m.backend.is_some()),
                state,
                backend: m.backend,
                doc_path: m.doc_path,
                dirty: m.dirty,
                pid: if running { m.pid } else { None },
                recoverable,
            })
        })
        .collect()
}

/// `session.list`: running, parked and recoverable sessions; with `all`, also the stopped ones
/// that have nothing left to resume (closed sessions). Returns the listing and the hidden count.
pub fn visible_sessions(runtime: &RuntimeLayout, all: bool) -> (Vec<SessionListing>, usize) {
    let every = list_sessions(runtime);
    let total = every.len();
    let shown: Vec<SessionListing> = every
        .into_iter()
        .filter(|s| all || s.state != SessionState::Stopped || s.recoverable)
        .collect();
    let hidden = total - shown.len();
    (shown, hidden)
}

/// session.close every running session; returns their names.
pub fn stop_all(runtime: &RuntimeLayout) -> SumiResult<Vec<String>> {
    let mut stopped = Vec::new();
    for s in list_sessions(runtime) {
        if s.state != SessionState::Running {
            continue;
        }
        let mut opts = ConnectOptions::new(runtime.clone(), &s.name);
        opts.spawn = false;
        let Ok(mut client) = Client::connect(&opts) else {
            continue;
        };
        let mut r = client.call("session.close", json!({}));
        if matches!(&r, Err(e) if e.details["executed"] == false && e.code == ErrorCode::HostCrashed)
        {
            // It had news; everything is to go all the same.
            r = client.call("session.close", json!({}));
        }
        match r {
            Ok(_) => stopped.push(s.name),
            // The daemon was already on its way out.
            Err(e) if e.code == ErrorCode::SessionStopping => stopped.push(s.name),
            Err(e) => return Err(e),
        }
    }
    sweep_dead_sessions(runtime);
    Ok(stopped)
}

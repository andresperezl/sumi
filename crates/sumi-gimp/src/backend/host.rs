//! One running gimp-console process and its bridge connection.

use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use sumi_core::memory::{KillWatch, MemoryPolicy};
use sumi_core::{ErrorCode, SumiError, SumiResult};
use sumi_protocol::bridge::{BRIDGE_PROTOCOL_VERSION, BRIDGE_SOCK_ENV};

const POLL_SLICE: Duration = Duration::from_millis(50);
const MAX_LINE: usize = 256 * 1024 * 1024;

/// babl (GIMP's pixel conversion library) builds a 256 MB lookup table per conversion, once per
/// worker thread at the same time: 3 GB for a 512 px image on 12 cores. Paths of one step are up to
/// 4 times slower (curves) and longer ones than two gain nothing, for the same memory.
const BABL_ENV: [(&str, &str); 2] = [("BABL_LUT", "0"), ("BABL_PATH_LENGTH", "2")];
/// Read by the bridge (`util.py`).
const DOC_LIMIT_ENV: &str = "SUMI_DOC_LIMIT_BYTES";

pub struct LaunchSpec<'a> {
    pub reproducible: bool,
    pub binary: &'a Path,
    pub bridge_dir: &'a Path,
    pub profile: &'a Path,
    pub sock: &'a Path,
    pub log: &'a Path,
    pub startup_timeout: Duration,
    pub memory: &'a MemoryPolicy,
    /// GIMP's swap file and temporary files.
    pub host_tmp: &'a Path,
    /// What GIMP takes for the user's data directory (`RuntimeLayout::host_data_home`).
    pub data_home: &'a Path,
}

enum ReadFail {
    Timeout,
    Closed,
    Exited(ExitStatus),
    Io(String),
}

pub struct Host {
    child: Child,
    pgid: i32,
    stream: UnixStream,
    buf: Vec<u8>,
    next_id: u64,
    /// Set once the process group has been killed and the child reaped.
    pub dead: bool,
    pub ops: HashSet<String>,
    pub gimp_version: String,
    pub load_errors: Option<Value>,
    watch: KillWatch,
    log: std::path::PathBuf,
    /// How much of the log was looked at.
    log_seen: u64,
}

pub fn describe_status(status: ExitStatus) -> String {
    if let Some(sig) = status.signal() {
        format!("signal {sig}")
    } else if let Some(code) = status.code() {
        format!("exit code {code}")
    } else {
        "unknown status".to_string()
    }
}

fn log_tail(path: &Path) -> String {
    let Ok(bytes) = std::fs::read(path) else {
        return String::new();
    };
    let start = bytes.len().saturating_sub(2000);
    String::from_utf8_lossy(&bytes[start..]).into_owned()
}

/// Maps an error object from the bridge to a SumiError; unknown codes become HOST_ERROR.
pub fn map_bridge_error(err: &Value) -> SumiError {
    let code_str = err.get("code").and_then(Value::as_str).unwrap_or("");
    let message = err
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("the GIMP bridge reported an error without a message")
        .to_string();
    let details = err.get("details").cloned().unwrap_or(Value::Null);
    match ErrorCode::parse(code_str) {
        Some(code) => {
            let mut e = SumiError::new(code, message);
            // The bridge knows the remedy better than the code's general hint does.
            if let Some(fix) = details.get("fix").and_then(Value::as_str) {
                e = e.with_hint(fix);
            }
            if details.is_null() {
                e
            } else {
                e.with_details(details)
            }
        }
        None => {
            let mut e = SumiError::host(message).with_detail("bridge_code", json!(code_str));
            if let Value::Object(map) = details {
                for (k, v) in map {
                    e = e.with_detail(&k, v);
                }
            }
            e
        }
    }
}

impl Host {
    /// Spawn gimp-console running the bridge, wait for it to connect and read its hello.
    pub fn launch(spec: &LaunchSpec) -> SumiResult<Host> {
        let deadline = Instant::now() + spec.startup_timeout;
        let _ = std::fs::remove_file(spec.sock);
        // GIMP connects to the same (possibly aliased, short) address.
        let addr = sumi_core::runtime::socket_address(spec.sock)?;
        let listener = UnixListener::bind(&addr).map_err(|e| {
            SumiError::io(format!(
                "cannot listen on bridge socket {}: {e}",
                addr.display()
            ))
        })?;
        listener.set_nonblocking(true)?;
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(spec.log)
            .map_err(|e| SumiError::io(format!("{}: {e}", spec.log.display())))?;
        let _ = writeln!(&log, "--- sumi: starting {}", spec.binary.display());
        let log_err = log.try_clone()?;
        let log_seen = log.metadata().map_or(0, |m| m.len());

        // Swap left by a killed host is useless to the next one.
        let _ = std::fs::remove_dir_all(spec.host_tmp);
        let (cache, temp) = (spec.host_tmp.join("cache"), spec.host_tmp.join("tmp"));
        std::fs::create_dir_all(&cache)?;
        std::fs::create_dir_all(&temp)?;

        let mut launch = spec.memory.launch(spec.binary, "gimp", &[]);
        let cmd = &mut launch.cmd;
        cmd.args(crate::gimp_console_args(spec.bridge_dir))
            .env("GIMP3_DIRECTORY", spec.profile)
            .env("GIMP3_CACHEDIR", &cache)
            .env("GIMP3_TEMPDIR", &temp)
            .env("XDG_DATA_HOME", spec.data_home)
            .env(BRIDGE_SOCK_ENV, &addr)
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(log_err);
        for (k, v) in BABL_ENV {
            if std::env::var_os(k).is_none() {
                cmd.env(k, v);
            }
        }
        if spec.reproducible {
            cmd.env("BABL_TOLERANCE", "-1");
        }
        if let Some(limit) = spec.memory.document_limit(spec.host_tmp) {
            cmd.env(DOC_LIMIT_ENV, limit.to_string());
        }
        let daemon_pid = std::process::id() as libc::pid_t;
        // SAFETY: only async-signal-safe libc calls between fork and exec.
        unsafe {
            cmd.pre_exec(move || {
                if libc::setpgid(0, 0) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong);
                // The daemon died between fork and prctl: never run as an orphan.
                if libc::getppid() != daemon_pid {
                    libc::_exit(1);
                }
                Ok(())
            });
        }
        let child = cmd.spawn().map_err(|e| {
            let _ = std::fs::remove_file(spec.sock);
            SumiError::host_unavailable(format!("cannot start {}: {e}", spec.binary.display()))
                .with_detail("binary", json!(spec.binary))
        })?;
        let pgid = child.id() as i32;

        let mut host = Host {
            child,
            pgid,
            // placeholder replaced once the bridge connects
            stream: UnixStream::pair()?.0,
            buf: Vec::new(),
            next_id: 1,
            dead: false,
            ops: HashSet::new(),
            gimp_version: String::new(),
            load_errors: None,
            watch: launch.watch,
            log: spec.log.to_path_buf(),
            log_seen,
        };
        let fail = |host: &mut Host, reason: &str, msg: String| {
            host.kill_group();
            let _ = std::fs::remove_file(spec.sock);
            SumiError::host_unavailable(msg)
                .with_detail("reason", json!(reason))
                .with_detail("gimp_log_tail", json!(log_tail(spec.log)))
        };

        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false)?;
                    host.stream = stream;
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => {
                    return Err(fail(
                        &mut host,
                        "accept",
                        format!("bridge accept failed: {e}"),
                    ));
                }
            }
            if let Ok(Some(status)) = host.child.try_wait() {
                return Err(fail(
                    &mut host,
                    "exited",
                    format!(
                        "GIMP exited ({}) before the bridge connected",
                        describe_status(status)
                    ),
                ));
            }
            if Instant::now() >= deadline {
                return Err(fail(
                    &mut host,
                    "startup_timeout",
                    format!(
                        "GIMP did not start the bridge within {} s",
                        spec.startup_timeout.as_secs()
                    ),
                ));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(listener);
        let _ = std::fs::remove_file(spec.sock);

        let line = match host.read_line(deadline) {
            Ok(l) => l,
            Err(_) => {
                return Err(fail(
                    &mut host,
                    "no_hello",
                    "the GIMP bridge connected but sent no hello".to_string(),
                ));
            }
        };
        let hello: Value = match serde_json::from_slice(&line) {
            Ok(v) => v,
            Err(e) => {
                return Err(fail(
                    &mut host,
                    "bad_hello",
                    format!("bad bridge hello: {e}"),
                ));
            }
        };
        let protocol = hello.get("protocol").and_then(Value::as_u64).unwrap_or(0);
        if protocol != BRIDGE_PROTOCOL_VERSION as u64 {
            return Err(fail(
                &mut host,
                "protocol",
                format!("bridge speaks protocol {protocol}, expected {BRIDGE_PROTOCOL_VERSION}"),
            ));
        }
        host.gimp_version = hello
            .get("gimp_version")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        host.ops = hello
            .get("ops")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        host.load_errors = hello.get("load_errors").filter(|v| !v.is_null()).cloned();
        Ok(host)
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// SIGKILL the whole process group (plug-in processes included) and reap the leader. Once.
    pub fn kill_group(&mut self) {
        if self.dead {
            return;
        }
        self.dead = true;
        // SAFETY: plain syscall on the group this process created.
        unsafe { libc::killpg(self.pgid, libc::SIGKILL) };
        let _ = self.child.wait();
    }

    /// Whether the leader still runs. A dead one is left for the next request to report.
    pub fn poll_alive(&mut self) -> bool {
        !self.dead && matches!(self.child.try_wait(), Ok(None))
    }

    fn read_line(&mut self, deadline: Instant) -> Result<Vec<u8>, ReadFail> {
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            if let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
                let mut line: Vec<u8> = self.buf.drain(..=pos).collect();
                line.pop();
                return Ok(line);
            }
            if self.buf.len() > MAX_LINE {
                return Err(ReadFail::Io("bridge response too large".into()));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(ReadFail::Timeout);
            }
            let slice = (deadline - now).min(POLL_SLICE);
            self.stream
                .set_read_timeout(Some(slice))
                .map_err(|e| ReadFail::Io(e.to_string()))?;
            match self.stream.read(&mut chunk) {
                Ok(0) => {
                    return Err(match self.child.try_wait() {
                        Ok(Some(status)) => ReadFail::Exited(status),
                        _ => ReadFail::Closed,
                    });
                }
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    if let Ok(Some(status)) = self.child.try_wait() {
                        return Err(ReadFail::Exited(status));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(ReadFail::Io(e.to_string())),
            }
        }
    }

    /// `exit` is the leader's status when it is already known, `how` what the pipe reported.
    fn crashed(&mut self, op: &str, mut exit: Option<ExitStatus>, how: &str) -> SumiError {
        // Give a dying leader a moment to report its real status before we SIGKILL the group.
        let until = Instant::now() + Duration::from_millis(300);
        while exit.is_none() && Instant::now() < until {
            match self.child.try_wait() {
                Ok(Some(s)) => exit = Some(s),
                _ => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        let status = exit.map_or_else(|| how.to_string(), describe_status);
        self.kill_group();
        let signal = exit.and_then(|s| s.signal());
        // A failed allocation aborts GIMP, which its own handler may turn into an exit code.
        let memory = self.watch.memory_kill(signal, &log_tail(&self.log));
        let e = match memory {
            Some(k) => SumiError::host_crashed(format!(
                "GIMP was killed while running {op}: {}",
                k.message
            ))
            .with_detail("reason", json!("memory"))
            .with_detail("memory", k.details),
            None if signal == Some(libc::SIGKILL) => SumiError::host_crashed(format!(
                "GIMP died while running {op} (signal 9: killed from outside, usually because the system ran out of memory)"
            ))
            .with_detail("reason", json!("killed")),
            None => SumiError::host_crashed(format!("GIMP died while running {op} ({status})"))
                .with_detail("reason", json!("exited")),
        };
        e.with_detail("status", json!(status))
            .with_detail("op", json!(op))
    }

    /// Send one request and wait for its response. A dead or stuck host is killed and reported
    /// as HOST_CRASHED (`details.reason` "exited" or "timeout"); bridge errors map to SumiError.
    pub fn request(&mut self, op: &str, params: Value, timeout: Duration) -> SumiResult<Value> {
        if self.dead {
            return Err(SumiError::host_crashed("GIMP is not running"));
        }
        let id = self.next_id;
        self.next_id += 1;
        let mut line = json!({"id": id, "op": op, "params": params}).to_string();
        line.push('\n');
        let deadline = Instant::now() + timeout;
        let _ = self.stream.set_write_timeout(Some(Duration::from_secs(10)));
        if let Err(e) = self.stream.write_all(line.as_bytes()) {
            return Err(self.crashed(op, None, &format!("write failed: {e}")));
        }
        let raw = match self.read_line(deadline) {
            Ok(r) => r,
            Err(ReadFail::Timeout) => {
                self.kill_group();
                return Err(SumiError::host_crashed(format!(
                    "GIMP did not answer {op} within {} ms and was killed",
                    timeout.as_millis()
                ))
                .with_detail("reason", json!("timeout"))
                .with_detail("op", json!(op))
                .with_detail("timeout_ms", json!(timeout.as_millis() as u64)));
            }
            Err(ReadFail::Closed) => return Err(self.crashed(op, None, "connection closed")),
            Err(ReadFail::Exited(s)) => return Err(self.crashed(op, Some(s), "")),
            Err(ReadFail::Io(e)) => return Err(self.crashed(op, None, &e)),
        };
        if self.lost_pixels() {
            self.kill_group();
            return Err(SumiError::host_crashed(format!(
                "GIMP could not write its swap file while running {op}, so parts of the picture are lost: the disk is full"
            ))
            .with_detail("reason", json!("disk"))
            .with_detail("op", json!(op))
            .with_hint(format!(
                "Free some space, point {} at a larger disk, or work on a smaller canvas or fewer layers.",
                sumi_core::memory::SCRATCH_ENV
            )));
        }
        let resp: Value = serde_json::from_slice(&raw)
            .map_err(|e| SumiError::host(format!("unparseable bridge response to {op}: {e}")))?;
        let rid = resp.get("id").cloned().unwrap_or(Value::Null);
        let ok = resp.get("ok").and_then(Value::as_bool).unwrap_or(false);
        if !ok {
            return Err(match resp.get("error") {
                Some(err) => map_bridge_error(err),
                None => SumiError::host(format!("bridge answered {op} with ok:false and no error")),
            });
        }
        if rid != json!(id) {
            return Err(SumiError::internal(format!(
                "bridge response id {rid} does not match request {id} ({op})"
            )));
        }
        Ok(resp.get("result").cloned().unwrap_or_else(|| json!({})))
    }

    /// GIMP goes on when its swap file cannot take any more, without the pixels; all it does is
    /// print a warning.
    fn lost_pixels(&mut self) -> bool {
        let Ok(len) = std::fs::metadata(&self.log).map(|m| m.len()) else {
            return false;
        };
        if len <= self.log_seen {
            return false;
        }
        let mut new = Vec::new();
        let read = std::fs::File::open(&self.log).and_then(|mut f| {
            std::io::Seek::seek(&mut f, std::io::SeekFrom::Start(self.log_seen))?;
            f.take(len - self.log_seen).read_to_end(&mut new)
        });
        self.log_seen = len;
        let text = String::from_utf8_lossy(&new);
        read.is_ok()
            && [
                "unable to write tile data",
                "no swap storage allocated for tile",
                "failed to resize swap file",
                "could not open swap file",
            ]
            .iter()
            .any(|w| text.contains(w))
    }

    pub fn shutdown_or_kill(&mut self, graceful: bool) {
        if graceful {
            self.shutdown(Duration::from_secs(5));
        } else {
            self.kill_group();
        }
    }

    /// Ask the bridge to quit, wait up to `grace` for GIMP to exit, then kill the group.
    pub fn shutdown(&mut self, grace: Duration) {
        if !self.dead {
            let _ = self.request("_shutdown", json!({}), Duration::from_secs(3));
            let until = Instant::now() + grace;
            while !self.dead && Instant::now() < until {
                match self.child.try_wait() {
                    Ok(None) => std::thread::sleep(Duration::from_millis(25)),
                    _ => break,
                }
            }
        }
        // also reaps plug-in processes of the group
        self.kill_group();
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.kill_group();
    }
}

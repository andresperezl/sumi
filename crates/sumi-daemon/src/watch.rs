//! `session.watch` and `session.history` (docs/watch.md): follow sessions from outside, across
//! parking and restarts, without waking, creating or keeping alive any.

use crate::history::{FILE, Story, change_line, frame_line, look_back, session_line};
use crate::util::{flock_exclusive, now_ms, open_lock_file};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::time::{Duration, Instant, SystemTime};
use sumi_core::runtime::{RuntimeLayout, SessionManifest, SessionState, validate_session_name};
use sumi_core::{ErrorCode, SumiError, SumiResult};
use sumi_protocol::framing::{read_frame, write_frame};
use sumi_protocol::messages::SILENCE_LIMIT;
use sumi_protocol::{Frame, Request};

const POLL: Duration = Duration::from_millis(500);
const ALIVE: Duration = Duration::from_secs(15);
/// When to ask again for a place among the observers.
const FULL_RETRY: Duration = Duration::from_secs(5);

/// The answer of `session.history`.
pub fn history(rt: &RuntimeLayout, session: &str, params: &Value) -> SumiResult<Value> {
    validate_session_name(session)?;
    let dir = rt.history_dir(session);
    if !rt.manifest_path(session).is_file() && !dir.is_dir() {
        return Err(SumiError::not_found(format!("no session '{session}'"))
            .with_hint("`sumi session.list --all` lists them."));
    }
    let n = |k: &str| params[k].as_u64();
    let limit = n("limit").unwrap_or(50) as usize;
    Ok(look_back(&dir, limit, n("before"), n("after")))
}

fn daemon_lives(rt: &RuntimeLayout, name: &str) -> bool {
    !open_lock_file(&rt.lock_path(name))
        .and_then(|l| flock_exclusive(&l, false))
        .unwrap_or(false)
}

/// A session's state as `session.watch` names it, and its document's file name, from its files
/// alone: nothing is asked of its daemon.
pub fn state(rt: &RuntimeLayout, session: &str) -> (&'static str, Option<String>) {
    let Ok(m) = SessionManifest::read(&rt.manifest_path(session)) else {
        return ("closed", None);
    };
    let file = m.doc_path.as_ref().and_then(|p| p.file_name());
    let file = file.map(|f| f.to_string_lossy().into_owned());
    let state = match m.state {
        SessionState::Running if daemon_lives(rt, session) => "running",
        SessionState::Running => "died",
        SessionState::Parked => "parked",
        SessionState::Stopped if m.recoverable() => "died",
        SessionState::Stopped => "closed",
    };
    (state, file)
}

enum News {
    Line(Value),
    /// The daemon let go of us, or refused.
    End(Option<SumiError>),
}

/// (state, backend, name) of the last `session` line.
type Shown = (Value, Value, Value);

#[derive(Default)]
struct Seen {
    seq: u64,
    /// Changes near `seq` whose picture has been announced.
    frames: BTreeSet<u64>,
    shown: Option<Shown>,
    attached: bool,
    /// Size and time of the history when it was last read.
    read: Option<(u64, SystemTime)>,
    full: Option<Instant>,
}

struct Watcher<'a> {
    rt: &'a RuntimeLayout,
    seen: BTreeMap<String, Seen>,
    /// Returns false once nobody reads.
    out: &'a mut dyn FnMut(&Value) -> bool,
    gone: bool,
    last_line: Instant,
    tx: SyncSender<(String, News)>,
}

/// Write a line for everything that happens in `only`, or in every session, until `out` returns
/// false.
pub fn watch(
    rt: &RuntimeLayout,
    only: Option<&str>,
    out: &mut dyn FnMut(&Value) -> bool,
) -> SumiResult<()> {
    if let Some(name) = only {
        validate_session_name(name)?;
    }
    let names = || match only {
        Some(n) => vec![n.to_string()],
        None => rt.list_sessions(),
    };
    // Bounded, so that a reader that does not read holds up nothing but its own daemon thread.
    let (tx, rx) = sync_channel(64);
    let mut w = Watcher {
        rt,
        seen: BTreeMap::new(),
        out,
        gone: false,
        last_line: Instant::now(),
        tx,
    };
    // What is there already is for session.history to tell.
    for name in names() {
        let story = Story::read(&rt.history_dir(&name));
        let seen = Seen {
            seq: story.seq,
            frames: story.frames.keys().rev().take(1).copied().collect(),
            ..Seen::default()
        };
        w.seen.insert(name, seen);
    }
    let mut next = Instant::now();
    while !w.gone {
        if Instant::now() >= next {
            next = Instant::now() + POLL;
            for name in names() {
                w.look(&name);
            }
            w.forget_deleted();
        }
        if w.last_line.elapsed() >= ALIVE {
            w.put(&json!({"watch": 1, "type": "alive", "at_ms": now_ms()}));
        }
        let wait = next
            .saturating_duration_since(Instant::now())
            .min(ALIVE.saturating_sub(w.last_line.elapsed()));
        match rx.recv_timeout(wait) {
            Ok((name, News::Line(v))) => w.pass_on(&name, v),
            Ok((name, News::End(e))) => {
                w.ended(&name, e);
                next = next.min(Instant::now() + Duration::from_millis(30));
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    Ok(())
}

impl Watcher<'_> {
    fn put(&mut self, v: &Value) {
        self.gone |= !(self.out)(v);
        self.last_line = Instant::now();
    }

    /// A line of a daemon, or one read from disk in its place, unless it has been written before.
    fn pass_on(&mut self, name: &str, v: Value) {
        let Some(s) = self.seen.get_mut(name) else {
            return;
        };
        let seq = v["seq"].as_u64().unwrap_or(0);
        let new = match v["type"].as_str() {
            Some("change") => {
                let new = seq > s.seq;
                s.seq = s.seq.max(seq);
                new
            }
            Some("frame") => {
                let new = s.frames.insert(seq);
                while s.frames.len() > 64 {
                    s.frames.pop_first();
                }
                new
            }
            Some("session") => {
                let now = (v["state"].clone(), v["backend"].clone(), v["name"].clone());
                let new = s.shown.as_ref() != Some(&now);
                s.shown = Some(now);
                new
            }
            _ => true,
        };
        if new {
            self.put(&v);
        }
    }

    fn ended(&mut self, name: &str, e: Option<SumiError>) {
        let Some(s) = self.seen.get_mut(name) else {
            return;
        };
        s.attached = false;
        if let Some(e) = e.filter(|e| e.code != ErrorCode::SessionStopping) {
            if s.full.replace(Instant::now()).is_none() {
                self.put(&json!({"watch": 1, "session": name, "type": "error", "error": e}));
            }
            return;
        }
        s.full = None;
        self.look(name);
    }

    /// Attach to a session that runs, or say what became of it.
    fn look(&mut self, name: &str) {
        let s = self.seen.entry(name.to_string()).or_default();
        if s.attached || s.full.is_some_and(|t| t.elapsed() < FULL_RETRY) {
            return;
        }
        let read = || SessionManifest::read(&self.rt.manifest_path(name)).ok();
        let Some(mut m) = read() else {
            return;
        };
        let died = json!("died");
        if m.state == SessionState::Running {
            // A daemon that has not written its manifest yet is one to look at next time.
            let pid = std::fs::read_to_string(self.rt.pid_path(name));
            let current = pid.is_ok_and(|p| p.trim().parse().ok() == m.pid);
            let old = !can_be_watched(&m.build);
            if current && !old && self.attach(name) {
                return;
            }
            if !old && self.seen[name].shown.as_ref().is_some_and(|s| s.0 == died) {
                return;
            }
            if self.daemon_lives(name) {
                if old {
                    self.state(name, "unsupported", &m);
                }
                return;
            }
            // It may have left in good order since.
            match read() {
                Some(now) => m = now,
                None => return,
            }
        }
        let first = self.seen[name].shown.is_none();
        if !first {
            self.catch_up(name);
        }
        let state = match m.state {
            SessionState::Running => "died",
            SessionState::Parked => "parked",
            SessionState::Stopped if m.recoverable() => "died",
            SessionState::Stopped => "closed",
        };
        if state != "closed" || self.seen[name].seq > 0 || self.seen[name].shown.is_some() {
            self.state(name, state, &m);
        }
        if first {
            self.catch_up(name);
        }
    }

    fn daemon_lives(&self, name: &str) -> bool {
        daemon_lives(self.rt, name)
    }

    fn state(&mut self, name: &str, state: &str, m: &SessionManifest) {
        let file = m.doc_path.as_ref().and_then(|p| p.file_name());
        let file = file.map(|f| f.to_string_lossy().into_owned());
        let shown = (json!(state), json!(m.backend), json!(file));
        // Most looks find nothing new, and need not read the history for it.
        if self.seen[name].shown.as_ref() == Some(&shown) {
            return;
        }
        let dir = self.rt.history_dir(name);
        let story = Story::read(&dir);
        let line = session_line(name, state, m.backend, file.as_deref(), &dir, &story);
        self.pass_on(name, line);
    }

    /// What a daemon wrote down and did not get to tell.
    fn catch_up(&mut self, name: &str) {
        let dir = self.rt.history_dir(name);
        let stamp = std::fs::metadata(dir.join(FILE))
            .ok()
            .and_then(|m| Some((m.len(), m.modified().ok()?)));
        let s = self.seen.entry(name.to_string()).or_default();
        if stamp.is_none() || stamp == s.read {
            return;
        }
        s.read = stamp;
        let story = Story::read(&dir);
        for c in story.after(s.seq) {
            self.pass_on(name, change_line(name, c));
            if let Some(f) = story.frames.get(&c.seq) {
                self.pass_on(name, frame_line(name, &dir, f));
            }
        }
    }

    fn attach(&mut self, name: &str) -> bool {
        let sock = self.rt.socket_path(name);
        let Ok(mut stream) =
            sumi_core::runtime::socket_address(&sock).and_then(|a| Ok(UnixStream::connect(a)?))
        else {
            return false;
        };
        let s = self.seen.entry(name.to_string()).or_default();
        let req = Request::new("session.watch", json!({"after": s.seq}));
        if write_frame(&mut stream, &req).is_err() {
            return false;
        }
        s.attached = true;
        let (tx, name) = (self.tx.clone(), name.to_string());
        std::thread::spawn(move || {
            stream.set_read_timeout(Some(SILENCE_LIMIT)).ok();
            let end = loop {
                let frame = read_frame(&mut stream).ok().flatten();
                match frame.map(Frame::classify) {
                    Some(Ok(Frame::Keepalive)) => {}
                    Some(Ok(Frame::Progress(v))) => {
                        if tx.send((name.clone(), News::Line(v))).is_err() {
                            return;
                        }
                    }
                    Some(Ok(Frame::Response(r))) => break r.error,
                    _ => break None,
                }
            };
            let _ = tx.send((name, News::End(end)));
        });
        true
    }

    /// A session whose directory is gone; one of that name later is another.
    fn forget_deleted(&mut self) {
        let gone: Vec<String> = self
            .seen
            .iter()
            .filter(|(name, s)| !s.attached && !self.rt.session_dir(name).is_dir())
            .map(|(name, _)| name.clone())
            .collect();
        for name in gone {
            let s = self.seen.remove(&name).unwrap_or_default();
            if let Some((state, backend, file)) = s.shown
                && state != "closed"
            {
                self.put(&json!({
                    "watch": 1, "session": name, "type": "session", "state": "closed",
                    "backend": backend, "name": file, "seq": s.seq, "at_ms": now_ms(),
                    "frame": null, "origin": null,
                }));
            }
        }
    }
}

/// A daemon older than 0.2.0 would take the request for a command, and for use of the session.
fn can_be_watched(build: &str) -> bool {
    let mut parts = build
        .trim_start_matches("sumi ")
        .split('.')
        .map(|p| p.parse::<u32>().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0)) >= (0, 2)
}

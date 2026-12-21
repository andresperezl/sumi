//! Small helpers shared by the daemon and the client: clock, log file, file locks, signals.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use sumi_core::runtime::{RuntimeLayout, SessionManifest};

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Append-only text log (`daemon.log`); safe to share between threads and with the spawner,
/// which points the daemon's stdout/stderr at the same file.
#[derive(Clone)]
pub(crate) struct Log {
    path: PathBuf,
}

impl Log {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn line(&self, msg: &str) {
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            let _ = writeln!(f, "[{}] {msg}", now_ms());
        }
    }
}

/// Swap files of sessions whose daemon was killed: nobody reads them again, and they can be large.
/// Their half-written files beside the user's are finished too, as their next daemon would.
pub(crate) fn sweep_dead_sessions(rt: &RuntimeLayout) {
    for name in rt.list_sessions() {
        forget_old_history(rt, &name);
        let tmp = sumi_core::memory::host_tmp_dir(rt, &name);
        let filled = std::fs::read_dir(&tmp).is_ok_and(|mut d| d.next().is_some());
        let dir = rt.session_dir(&name);
        let journal = sumi_core::files::Journal::pending(&dir);
        if (filled || journal)
            && let Ok(lock) = open_lock_file(&rt.lock_path(&name))
            && flock_exclusive(&lock, false).unwrap_or(false)
        {
            let _ = std::fs::remove_dir_all(&tmp);
            if journal {
                let done = SessionManifest::read(&rt.manifest_path(&name))
                    .ok()
                    .and_then(|m| m.done);
                sumi_core::files::Journal::recover(&dir, done.as_deref());
            }
        }
    }
}

fn forget_old_history(rt: &RuntimeLayout, name: &str) {
    const KEPT_MS: u64 = 30 * 24 * 60 * 60 * 1000;
    let old = || {
        SessionManifest::read(&rt.manifest_path(name))
            .is_ok_and(|m| now_ms().saturating_sub(m.last_used_unix_ms) > KEPT_MS)
    };
    let dir = rt.history_dir(name);
    if dir.is_dir()
        && old()
        && let Ok(lock) = open_lock_file(&rt.lock_path(name))
        && flock_exclusive(&lock, false).unwrap_or(false)
        && old()
    {
        let _ = crate::history::expire(&dir);
    }
}

/// Take an exclusive `flock`. Returns false when another open file description holds it
/// (`block == false`).
pub(crate) fn flock_exclusive(file: &File, block: bool) -> std::io::Result<bool> {
    let flags = if block {
        libc::LOCK_EX
    } else {
        libc::LOCK_EX | libc::LOCK_NB
    };
    loop {
        // SAFETY: plain syscall on a file descriptor owned by `file`.
        let rc = unsafe { libc::flock(file.as_raw_fd(), flags) };
        if rc == 0 {
            return Ok(true);
        }
        let err = std::io::Error::last_os_error();
        match err.kind() {
            std::io::ErrorKind::WouldBlock => return Ok(false),
            std::io::ErrorKind::Interrupted => continue,
            _ => return Err(err),
        }
    }
}

pub(crate) fn open_lock_file(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
}

static TERM_FLAG: AtomicBool = AtomicBool::new(false);

extern "C" fn on_term(_sig: libc::c_int) {
    TERM_FLAG.store(true, Ordering::SeqCst);
}

/// Route SIGTERM to a flag the executor polls (treated like idle parking).
pub(crate) fn install_term_handler() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: the handler only stores to an atomic, which is async-signal-safe.
        unsafe {
            libc::signal(libc::SIGTERM, on_term as *const () as libc::sighandler_t);
        }
    });
}

pub(crate) fn term_requested() -> bool {
    TERM_FLAG.load(Ordering::SeqCst)
}

/// Wait until `fd` is readable or `timeout_ms` passes.
pub(crate) fn poll_readable(fd: i32, timeout_ms: i32) -> bool {
    let mut p = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd for the duration of the call.
    let rc = unsafe { libc::poll(&mut p, 1, timeout_ms) };
    rc > 0 && (p.revents & libc::POLLIN) != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use sumi_core::files::Journal;
    use sumi_core::memory::MemoryPolicy;

    #[test]
    fn a_dead_sessions_half_written_file_goes_when_any_daemon_starts() {
        let root = tempfile::tempdir().unwrap();
        let user = tempfile::tempdir().unwrap();
        let rt = RuntimeLayout::new(root.path());
        let dir = rt.session_dir("dead");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("manifest.json"), "{}").unwrap();
        let target = user.path().join("out.png");
        std::fs::write(&target, "old").unwrap();
        let j = Journal::new(&dir, &MemoryPolicy::off());
        j.start("r1");
        j.keep(&target, None).unwrap();
        let o = j.output(&target).unwrap();
        std::fs::write(o.part(), "half").unwrap();
        std::mem::forget(o);
        std::mem::forget(j);
        assert!(std::fs::read_dir(user.path()).unwrap().count() > 1);

        sweep_dead_sessions(&rt);
        let left: Vec<_> = std::fs::read_dir(user.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, ["out.png"]);
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
    }
}

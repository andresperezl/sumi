//! What Linux and macOS share.

use super::{Lock, Spawn};
use crate::runtime::MAX_SOCKET_PATH;
use std::fs::{File, Metadata, Permissions};
use std::io::{ErrorKind, Read};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use sumi_protocol::{SumiError, SumiResult};

pub use std::os::unix::fs::symlink;
pub use std::os::unix::net::{UnixListener, UnixStream};

pub fn uid() -> u32 {
    // SAFETY: plain syscall.
    unsafe { libc::getuid() }
}

// ---- files

/// Returns false when somebody else holds the lock and `wait` is not set.
pub fn lock(file: &File, kind: Lock, wait: bool) -> std::io::Result<bool> {
    let kind = match kind {
        Lock::Exclusive => libc::LOCK_EX,
        Lock::Shared => libc::LOCK_SH,
    };
    let flags = if wait { kind } else { kind | libc::LOCK_NB };
    loop {
        // SAFETY: plain syscall on a file descriptor owned by `file`.
        if unsafe { libc::flock(file.as_raw_fd(), flags) } == 0 {
            return Ok(true);
        }
        let err = std::io::Error::last_os_error();
        match err.kind() {
            ErrorKind::WouldBlock => return Ok(false),
            ErrorKind::Interrupted => continue,
            _ => return Err(err),
        }
    }
}

pub fn unlock(file: &File) {
    // SAFETY: plain syscall on a file descriptor owned by `file`.
    unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
}

pub fn write_at_start(file: &File, data: &[u8]) -> std::io::Result<()> {
    file.write_all_at(data, 0)
}

/// Who may do what with a file, to give it to another one.
pub fn mode(m: &Metadata) -> u32 {
    m.permissions().mode()
}

pub fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    std::fs::set_permissions(path, Permissions::from_mode(mode))
}

pub fn executable(m: &Metadata) -> bool {
    m.is_file() && mode(m) & 0o111 != 0
}

/// Bytes a file occupies.
pub fn disk_use(m: &Metadata) -> u64 {
    m.blocks() * 512
}

/// Inode and modification time in nanoseconds.
pub fn file_id(path: &Path) -> Option<(u64, u64)> {
    let m = path.metadata().ok().filter(Metadata::is_file)?;
    Some((
        m.ino(),
        (m.mtime() as u64)
            .wrapping_mul(1_000_000_000)
            .wrapping_add(m.mtime_nsec() as u64),
    ))
}

/// Rename `from` over `to`.
pub fn replace(from: impl AsRef<Path>, to: impl AsRef<Path>) -> std::io::Result<()> {
    std::fs::rename(from, to)
}

/// Whether we may write to an existing file.
pub fn writable(p: &Path) -> std::io::Result<()> {
    let c = std::ffi::CString::new(p.as_os_str().as_bytes())?;
    // SAFETY: plain syscall on a string we own.
    match unsafe { libc::access(c.as_ptr(), libc::W_OK) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// Opening a FIFO or a device this way cannot hang.
pub fn open_without_waiting(path: &Path) -> std::io::Result<File> {
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
}

/// Total and free bytes of the disk an existing `path` is on.
pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: statvfs writes into a zeroed struct we own.
    unsafe {
        let mut s: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(c.as_ptr(), &mut s) == 0).then(|| {
            let unit = s.f_frsize as u64;
            (s.f_blocks as u64 * unit, s.f_bavail as u64 * unit)
        })
    }
}

/// Create `dir` for us alone, or accept one that already is: /var/tmp is world-writable.
pub fn private_dir(dir: &Path) -> bool {
    let _ = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir);
    std::fs::symlink_metadata(dir)
        .is_ok_and(|m| m.is_dir() && m.uid() == uid() && m.permissions().mode() & 0o022 == 0)
}

/// Where every session of this user can be found, whatever its runtime directory.
pub fn session_base() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|d| d.is_dir())
        .unwrap_or_else(|| PathBuf::from(format!("/tmp/sumi-{}", uid())))
}

/// Where everybody may put large temporary files.
pub fn disk_tmp() -> PathBuf {
    PathBuf::from("/var/tmp")
}

/// Where the user's own files go when nothing else says.
pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

// ---- paths

/// Why a path may not be used, judged on its spelling alone: nothing on Unix.
pub fn path_offence(_p: &Path) -> Option<&'static str> {
    None
}

/// The usual spelling of a resolved path.
pub fn plain(p: PathBuf) -> PathBuf {
    p
}

/// The spelling of a resolved path too long for [`plain`].
pub fn long(p: &Path) -> PathBuf {
    p.to_path_buf()
}

/// The path of a `file:` URL, after its host.
pub fn url_path(p: &str) -> &str {
    p
}

// ---- sockets

/// See [`crate::runtime::socket_address`].
pub fn socket_alias(path: &Path) -> SumiResult<PathBuf> {
    let (Some(dir), Some(file)) = (path.parent(), path.file_name()) else {
        return Err(SumiError::validation(format!(
            "bad socket path {}",
            path.display()
        )));
    };
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let base = alias_base()?;
    let link = base.join(format!("{:016x}", fnv1a(dir.as_os_str().as_bytes())));
    match std::fs::read_link(&link) {
        Ok(target) if target == dir => {}
        _ => {
            prune_dangling(&base);
            // Replace atomically: concurrent processes may race to create the same alias.
            let tmp = base.join(format!(
                ".{:016x}.{}",
                fnv1a(dir.as_os_str().as_bytes()),
                std::process::id()
            ));
            let _ = std::fs::remove_file(&tmp);
            symlink(&dir, &tmp)
                .and_then(|()| std::fs::rename(&tmp, &link))
                .map_err(|e| SumiError::io(format!("socket alias {}: {e}", link.display())))?;
        }
    }
    let short = link.join(file);
    if short.as_os_str().as_bytes().len() > MAX_SOCKET_PATH {
        return Err(SumiError::io(format!(
            "socket path {} is too long for a Unix socket ({} bytes, limit {MAX_SOCKET_PATH}) and the alias {} is too",
            path.display(),
            path.as_os_str().as_bytes().len(),
            short.display()
        ))
        .with_hint("Use a shorter runtime directory: --runtime-dir DIR or SUMI_RUNTIME_DIR."));
    }
    Ok(short)
}

/// Drop aliases whose directory is gone (a daemon killed before it could remove its own).
fn prune_dangling(base: &Path) {
    for e in std::fs::read_dir(base).into_iter().flatten().flatten() {
        let p = e.path();
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) && !p.exists() {
            let _ = std::fs::remove_file(&p);
        }
    }
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}

fn alias_base() -> SumiResult<PathBuf> {
    let uid = uid();
    let base = match std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) {
        Some(x) if x.is_dir() && x.as_os_str().len() < 60 => x.join("sumi-sock"),
        _ => PathBuf::from(format!("/tmp/sumi-sock-{uid}")),
    };
    let _ = std::fs::DirBuilder::new().mode(0o700).create(&base);
    let m = std::fs::symlink_metadata(&base)
        .map_err(|e| SumiError::io(format!("socket alias dir {}: {e}", base.display())))?;
    if !m.is_dir() || m.uid() != uid || m.permissions().mode() & 0o077 != 0 {
        return Err(SumiError::permission(format!(
            "socket alias dir {} is not a private directory owned by uid {uid}",
            base.display()
        ))
        .with_hint(
            "Remove it, or use a shorter runtime directory (--runtime-dir) so no alias is needed.",
        ));
    }
    Ok(base)
}

/// Wait until there is something to read or accept, or `timeout_ms` passes.
pub fn readable(on: &impl AsRawFd, timeout_ms: i32) -> bool {
    let mut p = libc::pollfd {
        fd: on.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd for the duration of the call.
    let rc = unsafe { libc::poll(&mut p, 1, timeout_ms) };
    rc > 0 && (p.revents & libc::POLLIN) != 0
}

// ---- processes

pub const SIGKILL: i32 = libc::SIGKILL;

/// The signal that ended a process.
pub fn signal(status: &ExitStatus) -> Option<i32> {
    status.signal()
}

/// For a process that outlives its starter: close what it inherited beyond its standard three.
/// A caller's descriptors left open across exec (a shell's, `make`'s) would keep whoever reads
/// them waiting until we end. Runs before anything is opened.
pub fn drop_inherited_handles() {
    // SAFETY: plain calls; a descriptor that is not open only makes close fail.
    let max = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) }.clamp(256, 1 << 16) as i32;
    for fd in 3..max {
        // SAFETY: as above.
        unsafe { libc::close(fd) };
    }
}

pub fn spawn(cmd: &mut Command, how: Spawn) -> std::io::Result<Child> {
    if how.group {
        cmd.process_group(0);
    }
    if how.detach {
        detach(cmd);
    }
    if how.die_with_us {
        super::die_with_us(cmd);
    }
    if let Some(l) = how.limits {
        super::limit(cmd, l.cpu, l.memory);
    }
    // macOS makes a pipe and then marks it close-on-exec: a child forked in between would keep
    // its write end, and whoever reads the pipe would never see it end. One spawn at a time.
    static SPAWNING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = SPAWNING.lock().unwrap_or_else(|e| e.into_inner());
    cmd.spawn()
}

fn detach(cmd: &mut Command) {
    // SAFETY: setsid is async-signal-safe and runs between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
}

pub fn kill(pid: u32) {
    // SAFETY: plain syscall.
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
}

/// `leader` must not have been waited for yet: until then its number is not used again.
pub fn kill_group(leader: u32) {
    // SAFETY: plain syscall.
    unsafe { libc::kill(-(leader as libc::pid_t), libc::SIGKILL) };
}

/// Whether a child has exited, without reaping it (so its process group id stays reserved).
pub fn exited(pid: u32) -> std::io::Result<bool> {
    // SAFETY: waitid writes only into the zeroed siginfo we own.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let r = unsafe {
        libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if r != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: si_pid is valid for the CLD_* codes waitid reports; it is 0 if nothing changed.
    Ok(unsafe { info.si_pid() } != 0)
}

static TERM_FLAG: AtomicBool = AtomicBool::new(false);

extern "C" fn on_term(_sig: libc::c_int) {
    TERM_FLAG.store(true, Ordering::SeqCst);
}

/// Route SIGTERM to a flag.
pub fn catch_terminate() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: the handler only stores to an atomic, which is async-signal-safe.
        unsafe {
            libc::signal(libc::SIGTERM, on_term as *const () as libc::sighandler_t);
        }
    });
}

/// Whether somebody asked us to end since [`catch_terminate`].
pub fn terminate_requested() -> bool {
    TERM_FLAG.load(Ordering::SeqCst)
}

/// Output and errors of a child, read as they come and without ever waiting for one of them.
pub struct Pipes {
    out: ChildStdout,
    err: ChildStderr,
}

impl Pipes {
    pub fn new(out: ChildStdout, err: ChildStderr) -> Pipes {
        for fd in [out.as_raw_fd(), err.as_raw_fd()] {
            // SAFETY: plain syscalls on descriptors we own.
            unsafe {
                let flags = libc::fcntl(fd, libc::F_GETFL);
                libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
        }
        Pipes { out, err }
    }

    /// Wait until output or errors have news, or are closed.
    pub fn wait(&self, limit: Duration) -> std::io::Result<(bool, bool)> {
        let on = |fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let mut fds = [on(self.out.as_raw_fd()), on(self.err.as_raw_fd())];
        // SAFETY: two valid pollfds for the duration of the call.
        let rc = unsafe { libc::poll(fds.as_mut_ptr(), 2, limit.as_millis() as i32) };
        if rc < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok((fds[0].revents != 0, fds[1].revents != 0))
    }

    /// Read the output there is; true at its end.
    pub fn read_out(&mut self, buf: &mut Vec<u8>) -> bool {
        read_available(&mut self.out, buf)
    }

    /// Read the errors there are; true at their end.
    pub fn read_err(&mut self, buf: &mut Vec<u8>) -> bool {
        read_available(&mut self.err, buf)
    }
}

fn read_available(r: &mut impl Read, buf: &mut Vec<u8>) -> bool {
    let mut tmp = [0u8; 65536];
    loop {
        match r.read(&mut tmp) {
            Ok(0) => return true,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(e) if e.kind() == ErrorKind::WouldBlock => return false,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return true,
        }
    }
}

// ---- the GIMP bridge

/// What the bridge talks over.
pub type BridgeStream = UnixStream;

/// Where the bridge listens: a Unix socket.
pub struct BridgeListener {
    listener: UnixListener,
    addr: PathBuf,
}

impl BridgeListener {
    /// Listens at `sock`, or at a short alias of it where the path is too long.
    pub fn bind(sock: &Path) -> SumiResult<BridgeListener> {
        let _ = std::fs::remove_file(sock);
        let addr = crate::runtime::socket_address(sock)?;
        let listener = UnixListener::bind(&addr).map_err(|e| {
            SumiError::io(format!(
                "cannot listen on bridge socket {}: {e}",
                addr.display()
            ))
        })?;
        listener.set_nonblocking(true).map_err(SumiError::from)?;
        Ok(BridgeListener { listener, addr })
    }

    /// What the bridge is told to connect to.
    pub fn address(&self) -> std::ffi::OsString {
        self.addr.clone().into_os_string()
    }

    /// The bridge, if it has connected; None while nobody has.
    pub fn accept(&mut self) -> std::io::Result<Option<BridgeStream>> {
        match self.listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false)?;
                Ok(Some(stream))
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e),
        }
    }
}

//! Windows: AF_UNIX through Winsock, job objects, and what Windows cannot do.
//!
//! What is promised less here than on Linux:
//! - No user numbers and no Unix modes: a file is read-only or not, and [`uid`] is never 0.
//! - Locks are mandatory, so a lock is taken on a byte past the end of the file.
//! - No `oom_score_adj`: [`volunteer`] does nothing; memory is guarded by sampling and by the job
//!   object's limit.
//! - Paths: network paths (UNC and mapped network drives), device paths, streams (`a:b`), device
//!   names (`NUL`, `COM1`), names ending in a dot or space and drive-relative spellings (`C:a`,
//!   `\a`) are refused by [`path_offence`], also when a link leads there. Paths come back as
//!   `C:\x`, not `\\?\C:\x`, except past 260 characters. Names that differ only in case are one
//!   file. A backslash in an SVG reference is refused; references use `/`.
//! - The GIMP bridge is a named pipe with a random name, one client, the current user only; no
//!   socket file shows in the session directory. GIMP runs without a D-Bus session bus, since
//!   one shared bus ties every GIMP to the first.
//! - potrace is not shipped: `inkscape.trace` needs `potrace.exe` on PATH or in
//!   `SUMI_POTRACE_BINARY`. The tracer's resource limits are not tested on Windows.
//! - A first GIMP start after installation can take up to a minute.
//! - Fonts: the list and the substitutions come from the fontconfig library Inkscape ships,
//!   through `sumi-fc-list.exe` and `sumi-fc-match.exe` beside sumi; they agree with what Inkscape draws.
//!   Without Inkscape installed there is no font list, and
//!   only fonts Inkscape's fontconfig sees are known.

use super::{Lock, Spawn};
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs::{File, Metadata};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::net::Shutdown;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};
use sumi_protocol::{SumiError, SumiResult};
use windows_sys::Win32::Foundation::{
    CloseHandle, HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0,
};
use windows_sys::Win32::Networking::WinSock as ws;
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, GetDiskFreeSpaceExW, GetFileInformationByHandle,
    LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx, UnlockFileEx,
};
use windows_sys::Win32::System::Console::{
    GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetConsoleCtrlHandler,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::IO::OVERLAPPED;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
    JOB_OBJECT_LIMIT_PROCESS_TIME, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CREATE_SUSPENDED,
    OpenProcess, OpenThread, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, ResumeThread, THREAD_SUSPEND_RESUME, TerminateProcess, WaitForSingleObject,
};

const ERROR_ACCESS_DENIED: i32 = 5;
const ERROR_SHARING_VIOLATION: i32 = 32;
const ERROR_LOCK_VIOLATION: i32 = 33;

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}

/// Closes on drop.
struct Handle(HANDLE);

impl Handle {
    fn open_process(access: u32, pid: u32) -> Option<Handle> {
        // SAFETY: plain call; the handle is checked.
        let h = unsafe { OpenProcess(access, 0, pid) };
        (!h.is_null()).then_some(Handle(h))
    }

    fn snapshot(kind: u32) -> Option<Handle> {
        // SAFETY: plain call; the handle is checked.
        let h = unsafe { CreateToolhelp32Snapshot(kind, 0) };
        (!h.is_null() && h as isize != -1).then_some(Handle(h))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: a handle we own.
        unsafe { CloseHandle(self.0) };
    }
}

/// Windows has no user numbers. Never 0, which would be root.
pub fn uid() -> u32 {
    1
}

// ---- files

/// Windows locks are mandatory: a byte far beyond the end is locked, so that the file itself can
/// still be read by everybody.
fn far_byte() -> OVERLAPPED {
    // SAFETY: OVERLAPPED is plain data.
    let mut o: OVERLAPPED = unsafe { std::mem::zeroed() };
    o.Anonymous.Anonymous.OffsetHigh = 0x8000_0000;
    o
}

/// Returns false when somebody else holds the lock and `wait` is not set.
pub fn lock(file: &File, kind: Lock, wait: bool) -> Result<bool> {
    let mut flags = 0;
    if kind == Lock::Exclusive {
        flags |= LOCKFILE_EXCLUSIVE_LOCK;
    }
    if !wait {
        flags |= LOCKFILE_FAIL_IMMEDIATELY;
    }
    let mut o = far_byte();
    // SAFETY: a handle owned by `file` and an OVERLAPPED that outlives the synchronous call.
    if unsafe { LockFileEx(file.as_raw_handle(), flags, 0, 1, 0, &mut o) } != 0 {
        return Ok(true);
    }
    let e = Error::last_os_error();
    match e.raw_os_error() {
        Some(ERROR_LOCK_VIOLATION) => Ok(false),
        _ => Err(e),
    }
}

pub fn unlock(file: &File) {
    let mut o = far_byte();
    // SAFETY: as in `lock`.
    unsafe { UnlockFileEx(file.as_raw_handle(), 0, 1, 0, &mut o) };
}

pub fn write_at_start(file: &File, data: &[u8]) -> Result<()> {
    let mut at = 0;
    while at < data.len() {
        match file.seek_write(&data[at..], at as u64)? {
            0 => return Err(ErrorKind::WriteZero.into()),
            n => at += n,
        }
    }
    Ok(())
}

/// Read-only is all Windows has of a Unix mode.
pub fn mode(m: &Metadata) -> u32 {
    let base = if m.permissions().readonly() {
        0o444
    } else {
        0o666
    };
    if m.is_dir() { base | 0o111 } else { base }
}

pub fn set_mode(path: &Path, mode: u32) -> Result<()> {
    let mut p = std::fs::metadata(path)?.permissions();
    // Read-only or not is the whole of it here; nobody else gains anything.
    #[allow(clippy::permissions_set_readonly_false)]
    p.set_readonly(mode & 0o222 == 0);
    std::fs::set_permissions(path, p)
}

pub fn executable(m: &Metadata) -> bool {
    m.is_file()
}

pub fn disk_use(m: &Metadata) -> u64 {
    m.len()
}

/// File index and last write time.
pub fn file_id(path: &Path) -> Option<(u64, u64)> {
    let f = std::fs::OpenOptions::new().access_mode(0).open(path).ok()?;
    // SAFETY: plain data, filled by the call.
    let mut i: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a handle owned by `f`.
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut i) } == 0
        || i.dwFileAttributes & 0x10 != 0
    {
        return None;
    }
    let t = i.ftLastWriteTime;
    Some((
        (u64::from(i.nFileIndexHigh) << 32) | u64::from(i.nFileIndexLow),
        (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime),
    ))
}

/// Rename `from` over `to`, waiting a little for a program that holds `to` open.
pub fn replace(from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        match std::fs::rename(from.as_ref(), to.as_ref()) {
            Err(e)
                if matches!(
                    e.raw_os_error(),
                    Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
                ) && Instant::now() < until =>
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            r => return r,
        }
    }
}

/// Whether we may write to an existing file.
pub fn writable(p: &Path) -> Result<()> {
    if std::fs::metadata(p)?.permissions().readonly() {
        return Err(ErrorKind::PermissionDenied.into());
    }
    std::fs::OpenOptions::new().write(true).open(p).map(|_| ())
}

/// Nothing a plain open reaches on Windows can hang. Directories open too, as on Unix, so that
/// callers see their type on the open file and not an access error.
pub fn open_without_waiting(path: &Path) -> Result<File> {
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

pub fn symlink(original: impl AsRef<Path>, link: impl AsRef<Path>) -> Result<()> {
    let (original, link) = (original.as_ref(), link.as_ref());
    let target = link.parent().unwrap_or(Path::new("")).join(original);
    if target.is_dir() {
        std::os::windows::fs::symlink_dir(original, link)
    } else {
        std::os::windows::fs::symlink_file(original, link)
    }
}

/// Total and free bytes of the disk an existing `path` is on.
pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: a NUL-terminated path and two out values we own.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide(path).as_ptr(),
            &mut free,
            &mut total,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some((total, free))
}

/// What is in the user's profile is the user's alone; a link elsewhere is not accepted.
pub fn private_dir(dir: &Path) -> bool {
    let _ = std::fs::create_dir_all(dir);
    std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
}

/// Where every session of this user can be found, whatever its runtime directory.
pub fn session_base() -> PathBuf {
    std::env::temp_dir()
}

/// Where large temporary files go.
pub fn disk_tmp() -> PathBuf {
    std::env::temp_dir()
}

pub fn home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(PathBuf::from)
}

// ---- paths

/// Why a path may not be used, judged on its spelling before anything touches it. A network path
/// would make the machine log in to that server; device paths, streams and device names reach
/// what is not a file; Windows drops a dot or space at the end of a name; a drive without a
/// backslash is relative to that drive's current directory.
pub fn path_offence(p: &Path) -> Option<&'static str> {
    use std::path::{Component, Prefix};
    let raw = p.as_os_str().to_string_lossy();
    if raw.starts_with(['/', '\\'])
        && raw[1..].starts_with(['/', '\\'])
        && !raw.starts_with(r"\\?\")
    {
        return Some("network and device paths are not allowed");
    }
    let mut parts = p.components().peekable();
    match parts.peek() {
        Some(Component::Prefix(pre)) => {
            match pre.kind() {
                Prefix::Disk(d) | Prefix::VerbatimDisk(d) if remote_drive(d) => {
                    return Some("it is on a network drive");
                }
                Prefix::Disk(_) | Prefix::VerbatimDisk(_) => {}
                Prefix::UNC(..) | Prefix::VerbatimUNC(..) => {
                    return Some("network paths are not allowed");
                }
                Prefix::DeviceNS(_) | Prefix::Verbatim(_) => {
                    return Some("device paths are not allowed");
                }
            }
            parts.next();
            if !matches!(parts.peek(), Some(Component::RootDir)) {
                return Some(
                    "a drive letter without a backslash after it is relative to that drive",
                );
            }
        }
        Some(Component::RootDir) => return Some("a path from the top of no particular drive"),
        _ => {}
    }
    for part in parts {
        let Component::Normal(name) = part else {
            continue;
        };
        let name = name.to_string_lossy();
        if name.contains(':') {
            return Some("a colon in a name reaches a stream of the file");
        }
        if name
            .chars()
            .any(|c| (c as u32) < 32 || "<>\"|?*".contains(c))
        {
            return Some("a character Windows does not allow in names");
        }
        if name.ends_with(['.', ' ']) {
            return Some("Windows drops a dot or space at the end of a name");
        }
        if device_name(&name) {
            return Some("a device name, not a file");
        }
    }
    None
}

/// CON, NUL, COM1 and the others, also with an extension: Windows opens the device.
fn device_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem.chars().count() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem[3..]
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '\u{b9}' | '\u{b2}' | '\u{b3}'))
}

fn remote_drive(letter: u8) -> bool {
    const DRIVE_REMOTE: u32 = 4;
    let root: Vec<u16> = format!("{}:\\\0", letter as char).encode_utf16().collect();
    // SAFETY: a NUL-terminated string we own; the call only reads it.
    unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
}

/// `C:\\x` for `\\?\C:\\x`, which is what resolving a path gives, where that spelling means the same.
pub fn plain(p: PathBuf) -> PathBuf {
    let s = p.as_os_str().to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest)
            if rest.as_bytes().get(1) == Some(&b':')
                && rest.len() < 260
                && path_offence(Path::new(rest)).is_none() =>
        {
            PathBuf::from(rest)
        }
        _ => p,
    }
}

/// `\\\\?\\C:\\x` for `C:\\x`: what [`plain`] leaves alone because it is too long.
pub fn long(p: &Path) -> PathBuf {
    let s = p.as_os_str().to_string_lossy();
    match s.as_bytes().get(1) {
        Some(b':') => PathBuf::from(format!(r"\\?\{s}")),
        _ => p.to_path_buf(),
    }
}

/// The path of a `file:` URL, after its host: `/C:/x` names `C:/x`.
pub fn url_path(p: &str) -> &str {
    let b = p.as_bytes();
    match b {
        [b'/', d, b':', ..] if d.is_ascii_alphabetic() => &p[1..],
        _ => p,
    }
}

// ---- sockets: AF_UNIX through Winsock

/// See [`crate::runtime::socket_address`].
pub fn socket_alias(path: &Path) -> SumiResult<PathBuf> {
    Err(SumiError::io(format!(
        "socket path {} is too long for a Unix socket ({} bytes, limit {})",
        path.display(),
        path.as_os_str().len(),
        crate::runtime::MAX_SOCKET_PATH
    ))
    .with_hint("Use a shorter runtime directory: --runtime-dir DIR or SUMI_RUNTIME_DIR."))
}

fn wsa_error() -> Error {
    // SAFETY: plain call.
    Error::from_raw_os_error(unsafe { ws::WSAGetLastError() })
}

#[repr(C)]
struct UnixAddr {
    family: u16,
    path: [u8; 108],
}

fn unix_addr(path: &Path) -> Result<UnixAddr> {
    let s = path
        .to_str()
        .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "socket path is not Unicode"))?;
    let mut a = UnixAddr {
        family: ws::AF_UNIX,
        path: [0; 108],
    };
    if s.len() >= a.path.len() {
        return Err(Error::new(ErrorKind::InvalidInput, "socket path too long"));
    }
    a.path[..s.len()].copy_from_slice(s.as_bytes());
    Ok(a)
}

struct Socket {
    s: ws::SOCKET,
    /// Milliseconds; 0: none.
    read_timeout: AtomicU64,
    write_timeout: AtomicU64,
    /// Set by `shutdown`, which Winsock blocks while another thread waits in `recv`.
    shut: AtomicBool,
    nonblocking: AtomicBool,
}

/// How long one wait for a socket lasts before it looks at `shut` again.
const SLICE_MS: u64 = 50;

impl Socket {
    fn from_raw(s: ws::SOCKET) -> Socket {
        Socket {
            s,
            read_timeout: AtomicU64::new(0),
            write_timeout: AtomicU64::new(0),
            shut: AtomicBool::new(false),
            nonblocking: AtomicBool::new(false),
        }
    }

    fn new() -> Result<Socket> {
        static STARTED: OnceLock<i32> = OnceLock::new();
        let started = *STARTED.get_or_init(|| {
            // SAFETY: plain data, filled by the call.
            let mut data: ws::WSADATA = unsafe { std::mem::zeroed() };
            // SAFETY: as above.
            unsafe { ws::WSAStartup(0x0202, &mut data) }
        });
        if started != 0 {
            return Err(Error::from_raw_os_error(started));
        }
        // SAFETY: plain call; the socket is checked.
        let s = unsafe {
            ws::WSASocketW(
                i32::from(ws::AF_UNIX),
                ws::SOCK_STREAM,
                0,
                std::ptr::null(),
                0,
                ws::WSA_FLAG_NO_HANDLE_INHERIT,
            )
        };
        if s == ws::INVALID_SOCKET {
            return Err(wsa_error());
        }
        Ok(Socket::from_raw(s))
    }

    fn check(&self, rc: i32) -> Result<i32> {
        if rc == ws::SOCKET_ERROR {
            Err(wsa_error())
        } else {
            Ok(rc)
        }
    }

    /// Whether `events` happened within `ms` (negative: no limit).
    fn poll(&self, events: i16, ms: i32) -> Result<bool> {
        let mut p = ws::WSAPOLLFD {
            fd: self.s,
            events,
            revents: 0,
        };
        // SAFETY: one valid entry for the duration of the call.
        let n = self.check(unsafe { ws::WSAPoll(&mut p, 1, ms) })?;
        Ok(n > 0)
    }

    /// Wait for `events`, or a hang-up, as long as `timeout` says; false once we were shut down.
    fn wait(&self, events: i16, timeout: &AtomicU64) -> Result<bool> {
        let limit = match timeout.load(Ordering::Relaxed) {
            0 => None,
            ms => Some(Instant::now() + Duration::from_millis(ms)),
        };
        loop {
            if self.shut.load(Ordering::SeqCst) {
                return Ok(false);
            }
            if self.nonblocking.load(Ordering::Relaxed) {
                return Ok(true);
            }
            let left = limit.map_or(SLICE_MS, |l| {
                l.saturating_duration_since(Instant::now()).as_millis() as u64
            });
            if self.poll(events, left.min(SLICE_MS) as i32)? {
                return Ok(true);
            }
            if limit.is_some_and(|l| Instant::now() >= l) {
                return Err(ErrorKind::TimedOut.into());
            }
        }
    }

    fn set_nonblocking(&self, on: bool) -> Result<()> {
        self.nonblocking.store(on, Ordering::Relaxed);
        let mut v = u32::from(on);
        // SAFETY: plain call with a value we own.
        self.check(unsafe { ws::ioctlsocket(self.s, ws::FIONBIO, &mut v) })
            .map(|_| ())
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        // SAFETY: a socket we own.
        unsafe { ws::closesocket(self.s) };
    }
}

fn millis(t: Option<Duration>) -> u64 {
    t.map_or(0, |d| (d.as_millis() as u64).max(1))
}

pub struct UnixStream(Arc<Socket>);

impl UnixStream {
    pub fn connect(path: impl AsRef<Path>) -> Result<UnixStream> {
        let a = unix_addr(path.as_ref())?;
        let s = Socket::new()?;
        let len = std::mem::size_of::<UnixAddr>() as i32;
        // SAFETY: an address that outlives the call.
        s.check(unsafe { ws::connect(s.s, (&a as *const UnixAddr).cast(), len) })?;
        Ok(UnixStream(Arc::new(s)))
    }

    pub fn pair() -> Result<(UnixStream, UnixStream)> {
        static N: AtomicU64 = AtomicU64::new(0);
        let name = format!(
            "sumi-pair-{}-{}.sock",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        let _ = std::fs::remove_file(&path);
        let l = UnixListener::bind(&path)?;
        let a = UnixStream::connect(&path);
        let b = a.as_ref().ok().map(|_| l.accept());
        let _ = std::fs::remove_file(&path);
        Ok((a?, b.expect("connected")?.0))
    }

    pub fn try_clone(&self) -> Result<UnixStream> {
        Ok(UnixStream(self.0.clone()))
    }

    pub fn set_nonblocking(&self, on: bool) -> Result<()> {
        self.0.set_nonblocking(on)
    }

    pub fn set_read_timeout(&self, t: Option<Duration>) -> Result<()> {
        self.0.read_timeout.store(millis(t), Ordering::Relaxed);
        Ok(())
    }

    pub fn set_write_timeout(&self, t: Option<Duration>) -> Result<()> {
        self.0.write_timeout.store(millis(t), Ordering::Relaxed);
        Ok(())
    }

    pub fn shutdown(&self, how: Shutdown) -> Result<()> {
        self.0.shut.store(true, Ordering::SeqCst);
        let how = match how {
            Shutdown::Read => ws::SD_RECEIVE,
            Shutdown::Write => ws::SD_SEND,
            Shutdown::Both => ws::SD_BOTH,
        };
        // SAFETY: plain call.
        self.0
            .check(unsafe { ws::shutdown(self.0.s, how) })
            .map(|_| ())
    }
}

impl Read for UnixStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        if !self.0.wait(ws::POLLRDNORM, &self.0.read_timeout)? {
            return Ok(0);
        }
        let len = buf.len().min(i32::MAX as usize) as i32;
        // SAFETY: a buffer of at least `len` bytes.
        let n = self
            .0
            .check(unsafe { ws::recv(self.0.s, buf.as_mut_ptr(), len, 0) })?;
        Ok(n as usize)
    }
}

impl Write for UnixStream {
    fn write(&mut self, buf: &[u8]) -> Result<usize> {
        if !self.0.wait(ws::POLLWRNORM, &self.0.write_timeout)? {
            return Err(ErrorKind::BrokenPipe.into());
        }
        let len = buf.len().min(i32::MAX as usize) as i32;
        // SAFETY: a buffer of at least `len` bytes.
        let n = self
            .0
            .check(unsafe { ws::send(self.0.s, buf.as_ptr(), len, 0) })?;
        Ok(n as usize)
    }

    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}

pub struct UnixListener(Socket);

impl UnixListener {
    pub fn bind(path: impl AsRef<Path>) -> Result<UnixListener> {
        let a = unix_addr(path.as_ref())?;
        let s = Socket::new()?;
        let len = std::mem::size_of::<UnixAddr>() as i32;
        // SAFETY: an address that outlives the call.
        s.check(unsafe { ws::bind(s.s, (&a as *const UnixAddr).cast(), len) })?;
        // SAFETY: plain call.
        s.check(unsafe { ws::listen(s.s, 128) })?;
        Ok(UnixListener(s))
    }

    pub fn accept(&self) -> Result<(UnixStream, ())> {
        // SAFETY: no address is asked for.
        let s = unsafe { ws::accept(self.0.s, std::ptr::null_mut(), std::ptr::null_mut()) };
        if s == ws::INVALID_SOCKET {
            return Err(wsa_error());
        }
        Ok((UnixStream(Arc::new(Socket::from_raw(s))), ()))
    }

    pub fn incoming(&self) -> impl Iterator<Item = Result<UnixStream>> + '_ {
        std::iter::repeat_with(|| self.accept().map(|(s, ())| s))
    }

    pub fn set_nonblocking(&self, on: bool) -> Result<()> {
        self.0.set_nonblocking(on)
    }
}

/// Wait until there is a connection to accept, or `timeout_ms` passes.
pub fn readable(on: &UnixListener, timeout_ms: i32) -> bool {
    on.0.poll(ws::POLLRDNORM, timeout_ms).unwrap_or(false)
}

// ---- processes

pub const SIGKILL: i32 = 9;

/// Windows ends processes without signals.
pub fn signal(_status: &ExitStatus) -> Option<i32> {
    None
}

/// Jobs of the children started with [`Spawn::group`] or [`Spawn::die_with_us`], by process id.
fn jobs() -> &'static Mutex<HashMap<u32, OwnedHandle>> {
    static JOBS: OnceLock<Mutex<HashMap<u32, OwnedHandle>>> = OnceLock::new();
    JOBS.get_or_init(Default::default)
}

/// A child is started suspended and joins its job before it runs, so that nothing it starts can
/// escape the job; a job that kills on close ends it when we die.
pub fn spawn(cmd: &mut Command, how: Spawn) -> Result<Child> {
    let jobbed = how.group || how.die_with_us || how.limits.is_some();
    let mut flags = CREATE_NO_WINDOW;
    if how.detach {
        flags |= CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB;
        keep_std_handles();
    }
    if jobbed {
        flags |= CREATE_SUSPENDED;
    }
    cmd.creation_flags(flags);
    let mut child = match cmd.spawn() {
        // Our own job does not let children leave it: then the daemon stays in it.
        Err(e) if how.detach && e.raw_os_error() == Some(ERROR_ACCESS_DENIED) => {
            cmd.creation_flags(flags & !CREATE_BREAKAWAY_FROM_JOB);
            cmd.spawn()?
        }
        r => r?,
    };
    if jobbed && let Err(e) = adopt(&child, how) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }
    Ok(child)
}

/// A child inherits every inheritable handle: one that outlives us would hold our caller's pipes
/// open, and the caller would wait for it to end.
fn keep_std_handles() {
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: plain calls on our own standard handles; a missing one is skipped.
        unsafe {
            let h = GetStdHandle(which);
            if !h.is_null() && h as isize != -1 {
                SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

/// For a process that outlives its starter: close what it inherited beyond its standard handles.
/// Windows passes a child every inheritable handle of its parent, and a shell started over ssh
/// holds a dozen of the connection's pipes; held here, the starter's caller waits until we end.
/// Handles Rust and the C runtime open are not inheritable, so this runs before anything is opened.
pub fn drop_inherited_handles() {
    use windows_sys::Win32::Foundation::GetHandleInformation;
    // SAFETY: plain calls on our own standard handles.
    let std = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
        .map(|w| unsafe { GetStdHandle(w) } as usize);
    // Handle values are multiples of 4; inherited ones keep the low values they had.
    for v in (4..1 << 20).step_by(4) {
        let h = v as HANDLE;
        let mut flags = 0;
        // SAFETY: a value that is not a handle only makes the call fail; ours are skipped.
        unsafe {
            if !std.contains(&v)
                && GetHandleInformation(h, &mut flags) != 0
                && flags & HANDLE_FLAG_INHERIT != 0
            {
                CloseHandle(h);
            }
        }
    }
}

fn adopt(child: &Child, how: Spawn) -> Result<()> {
    // SAFETY: plain call; the handle is checked.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return Err(Error::last_os_error());
    }
    // SAFETY: a fresh handle we own.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    // SAFETY: plain data.
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    let basic = &mut info.BasicLimitInformation;
    basic.LimitFlags = JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
    if how.die_with_us {
        basic.LimitFlags |= JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    }
    if let Some(l) = how.limits {
        basic.LimitFlags |= JOB_OBJECT_LIMIT_PROCESS_TIME | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        basic.PerProcessUserTimeLimit =
            (l.cpu.min(i64::MAX as u64 / 10_000_000) * 10_000_000) as i64;
        info.ProcessMemoryLimit = l.memory.min(usize::MAX as u64) as usize;
    }
    let size = std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
    // SAFETY: handles we own and an info block that outlives the calls.
    unsafe {
        if SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast::<c_void>(),
            size,
        ) == 0
            || AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) == 0
        {
            return Err(Error::last_os_error());
        }
    }
    resume(child.id())?;
    jobs()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(child.id(), job);
    Ok(())
}

/// Start the one thread of a process created suspended.
fn resume(pid: u32) -> Result<()> {
    let snap = Handle::snapshot(TH32CS_SNAPTHREAD).ok_or_else(Error::last_os_error)?;
    // SAFETY: plain data; the size is set as the call requires.
    let mut t: THREADENTRY32 = unsafe { std::mem::zeroed() };
    t.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
    // SAFETY: a snapshot we own and an entry with its size set.
    let mut more = unsafe { Thread32First(snap.0, &mut t) } != 0;
    while more {
        if t.th32OwnerProcessID == pid {
            // SAFETY: plain call; the handle is checked.
            let h = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, t.th32ThreadID) };
            if h.is_null() {
                return Err(Error::last_os_error());
            }
            let h = Handle(h);
            // SAFETY: a thread handle we own.
            if unsafe { ResumeThread(h.0) } == u32::MAX {
                return Err(Error::last_os_error());
            }
            return Ok(());
        }
        // SAFETY: as above.
        more = unsafe { Thread32Next(snap.0, &mut t) } != 0;
    }
    Err(Error::other("the new process has no thread"))
}

pub fn kill(pid: u32) {
    if let Some(h) = Handle::open_process(PROCESS_TERMINATE, pid) {
        // SAFETY: a process handle we own.
        unsafe { TerminateProcess(h.0, 1) };
    }
}

/// Ends `leader` and everything it started, if it was started as a group.
pub fn kill_group(leader: u32) {
    let job = jobs()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&leader);
    match job {
        // SAFETY: a job handle we own.
        Some(job) => unsafe {
            TerminateJobObject(job.as_raw_handle(), 1);
        },
        None => kill(leader),
    }
}

/// Whether a child has exited. Its handle in `Child` keeps the number from being used again.
pub fn exited(pid: u32) -> Result<bool> {
    let h = Handle::open_process(PROCESS_SYNCHRONIZE, pid).ok_or_else(Error::last_os_error)?;
    // SAFETY: a process handle we own.
    Ok(unsafe { WaitForSingleObject(h.0, 0) } == WAIT_OBJECT_0)
}

static TERM_FLAG: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn on_term(_event: u32) -> windows_sys::core::BOOL {
    TERM_FLAG.store(true, Ordering::SeqCst);
    1
}

/// Route a console's close and break events to a flag.
pub fn catch_terminate() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: the handler only stores to an atomic.
    ONCE.call_once(|| unsafe {
        SetConsoleCtrlHandler(Some(on_term), 1);
    });
}

/// Whether somebody asked us to end since [`catch_terminate`].
pub fn terminate_requested() -> bool {
    TERM_FLAG.load(Ordering::SeqCst)
}

/// Output and errors of a child: Windows cannot wait for two pipes at once, so a thread reads each.
pub struct Pipes {
    rx: mpsc::Receiver<(bool, Option<Vec<u8>>)>,
    got: [Vec<u8>; 2],
    ended: [bool; 2],
}

impl Pipes {
    pub fn new(out: ChildStdout, err: ChildStderr) -> Pipes {
        let (tx, rx) = mpsc::channel();
        fn pump(mut r: impl Read, is_err: bool, tx: mpsc::Sender<(bool, Option<Vec<u8>>)>) {
            let mut buf = vec![0u8; 65536];
            loop {
                match r.read(&mut buf) {
                    Ok(0) | Err(_) => {
                        let _ = tx.send((is_err, None));
                        return;
                    }
                    Ok(n) => {
                        if tx.send((is_err, Some(buf[..n].to_vec()))).is_err() {
                            return;
                        }
                    }
                }
            }
        }
        let tx2 = tx.clone();
        std::thread::spawn(move || pump(out, false, tx));
        std::thread::spawn(move || pump(err, true, tx2));
        Pipes {
            rx,
            got: [Vec::new(), Vec::new()],
            ended: [false; 2],
        }
    }

    fn take(&mut self, (is_err, data): (bool, Option<Vec<u8>>)) {
        let i = usize::from(is_err);
        match data {
            Some(d) => self.got[i].extend_from_slice(&d),
            None => self.ended[i] = true,
        }
    }

    fn drain(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            self.take(m);
        }
    }

    fn news(&self) -> (bool, bool) {
        let n = |i: usize| !self.got[i].is_empty() || self.ended[i];
        (n(0), n(1))
    }

    /// Wait until output or errors have news, or are closed.
    pub fn wait(&mut self, limit: Duration) -> Result<(bool, bool)> {
        self.drain();
        if self.news() == (false, false)
            && let Ok(m) = self.rx.recv_timeout(limit)
        {
            self.take(m);
            self.drain();
        }
        Ok(self.news())
    }

    /// Read the output there is; true at its end.
    pub fn read_out(&mut self, buf: &mut Vec<u8>) -> bool {
        self.drain();
        buf.append(&mut self.got[0]);
        self.ended[0]
    }

    /// Read the errors there are; true at their end.
    pub fn read_err(&mut self, buf: &mut Vec<u8>) -> bool {
        self.drain();
        buf.append(&mut self.got[1]);
        self.ended[1]
    }
}

// ---- memory

/// Total and available memory of the machine.
pub fn machine_memory() -> (u64, u64) {
    // SAFETY: plain data; the length is set as the call requires.
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: as above.
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
        return (u64::MAX, u64::MAX);
    }
    (m.ullTotalPhys, m.ullAvailPhys)
}

/// Windows has no file system in memory that sumi would meet.
pub fn memory_backed(_dir: &Path) -> bool {
    false
}

/// Everything `root` started, directly or not.
pub fn descendants(root: u32) -> Vec<u32> {
    let Some(snap) = Handle::snapshot(TH32CS_SNAPPROCESS) else {
        return Vec::new();
    };
    let mut parent: Vec<(u32, u32)> = Vec::new();
    // SAFETY: plain data; the size is set as the call requires.
    let mut p: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    p.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    // SAFETY: a snapshot we own and an entry with its size set.
    let mut more = unsafe { Process32FirstW(snap.0, &mut p) } != 0;
    while more {
        parent.push((p.th32ParentProcessID, p.th32ProcessID));
        // SAFETY: as above.
        more = unsafe { Process32NextW(snap.0, &mut p) } != 0;
    }
    let mut out: Vec<u32> = Vec::new();
    let mut next = vec![root];
    while let Some(pid) = next.pop() {
        for &(_, kid) in parent.iter().filter(|(up, kid)| *up == pid && *kid != pid) {
            if !out.contains(&kid) && kid != root {
                out.push(kid);
                next.push(kid);
            }
        }
    }
    out
}

/// Memory that only ending the process would free.
pub fn process_use(pid: u32) -> u64 {
    let Some(h) = Handle::open_process(PROCESS_QUERY_LIMITED_INFORMATION, pid) else {
        return 0;
    };
    // SAFETY: plain data, filled by the call.
    let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    // SAFETY: a process handle we own and a block of the size given.
    let ok = unsafe {
        GetProcessMemoryInfo(
            h.0,
            (&mut c as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
            size,
        )
    };
    if ok == 0 { 0 } else { c.PrivateUsage as u64 }
}

/// Windows has no score to volunteer with.
pub fn volunteer(_pid: u32) {}

unsafe extern "C" {
    fn _msize(p: *mut c_void) -> usize;
}

/// How large a block of malloc really is.
///
/// # Safety
/// `p` is null or a live block of malloc.
pub unsafe fn usable_size(p: *mut u8) -> usize {
    if p.is_null() {
        return 0;
    }
    // SAFETY: as promised by the caller.
    unsafe { _msize(p.cast()) }
}

//! The GIMP bridge on Windows: GIMP's Python has no AF_UNIX, so sumi serves a named pipe with a random
//! name, for the current user only, and the bridge opens it as a file.

use std::ffi::{OsStr, OsString, c_void};
use std::hash::{BuildHasher, Hasher};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use sumi_protocol::{SumiError, SumiResult};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_OPERATION_ABORTED,
    ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
    LocalFree, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, ReadFile, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, INFINITE, OpenProcessToken, WaitForSingleObject,
};

const PIPE_BUFFER: u32 = 64 * 1024;
const NO_LIMIT: u64 = u64::MAX;

/// A handle that is closed when it goes.
struct Owned(HANDLE);

// SAFETY: a handle is a number the kernel looks up; any thread may use it.
unsafe impl Send for Owned {}
unsafe impl Sync for Owned {}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and closed once.
        unsafe { CloseHandle(self.0) };
    }
}

fn last_error() -> Error {
    Error::last_os_error()
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}

fn event() -> Result<Owned> {
    // SAFETY: a manual-reset event without a name or a security descriptor.
    let h = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
    if h.is_null() {
        return Err(last_error());
    }
    Ok(Owned(h))
}

/// `D:P(A;;GA;;;<sid>)`: the user we run as, and nobody else.
fn user_only_descriptor() -> Result<Vec<u16>> {
    // SAFETY: plain calls with buffers sized by the first answer; every pointer outlives its use.
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(last_error());
        }
        let token = Owned(token);
        let mut need = 0u32;
        GetTokenInformation(token.0, TokenUser, std::ptr::null_mut(), 0, &mut need);
        let mut buf = vec![0u64; (need as usize).div_ceil(8).max(1)];
        if GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), need, &mut need) == 0 {
            return Err(last_error());
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut text: *mut u16 = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
            return Err(last_error());
        }
        let len = (0..).take_while(|i| *text.add(*i) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        Ok(format!("D:P(A;;GA;;;{sid})\0").encode_utf16().collect())
    }
}

/// Where the bridge listens: one instance of a pipe, which one client may connect to.
pub struct BridgeListener {
    pipe: Option<Owned>,
    connect: Owned,
    // Boxed so that its address stays put while the kernel holds it.
    overlapped: Box<OVERLAPPED>,
    name: OsString,
}

fn random_name() -> OsString {
    let word = || {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(std::process::id() as u64);
        h.finish()
    };
    format!(r"\\.\pipe\sumi-bridge-{:016x}{:016x}", word(), word()).into()
}

impl BridgeListener {
    /// `sock` is where a Unix socket would go; it is not used here.
    pub fn bind(_sock: &Path) -> SumiResult<BridgeListener> {
        let fail = |e: Error| SumiError::io(format!("cannot listen on the bridge pipe: {e}"));
        let name = random_name();
        let mut descriptor: *mut c_void = std::ptr::null_mut();
        let sddl = user_only_descriptor().map_err(fail)?;
        // SAFETY: sddl is NUL-terminated; the descriptor it makes is freed below.
        let pipe = unsafe {
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut descriptor,
                std::ptr::null_mut(),
            ) == 0
            {
                return Err(fail(last_error()));
            }
            let attributes = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            };
            let h = CreateNamedPipeW(
                wide(&name).as_ptr(),
                0x0000_0003 | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                PIPE_BUFFER,
                PIPE_BUFFER,
                0,
                &attributes,
            );
            let err = last_error();
            LocalFree(descriptor);
            if h == INVALID_HANDLE_VALUE {
                return Err(fail(err));
            }
            Owned(h)
        };
        let connect = event().map_err(fail)?;
        // SAFETY: an all-zero OVERLAPPED is how one starts.
        let mut overlapped: Box<OVERLAPPED> = Box::new(unsafe { std::mem::zeroed() });
        overlapped.hEvent = connect.0;
        // SAFETY: the pipe and the OVERLAPPED stay alive as long as the listener.
        let started = unsafe { ConnectNamedPipe(pipe.0, &mut *overlapped) };
        if started == 0 {
            match unsafe { GetLastError() } {
                ERROR_IO_PENDING => {}
                ERROR_PIPE_CONNECTED => {
                    // SAFETY: wakes whoever waits on our own event.
                    unsafe { windows_sys::Win32::System::Threading::SetEvent(connect.0) };
                }
                _ => return Err(fail(last_error())),
            }
        }
        Ok(BridgeListener {
            pipe: Some(pipe),
            connect,
            overlapped,
            name,
        })
    }

    /// What the bridge is told to open.
    pub fn address(&self) -> OsString {
        self.name.clone()
    }

    /// The bridge, if it has connected; None while nobody has.
    pub fn accept(&mut self) -> Result<Option<BridgeStream>> {
        // SAFETY: waits on our own event.
        if unsafe { WaitForSingleObject(self.connect.0, 0) } != WAIT_OBJECT_0 {
            return Ok(None);
        }
        let pipe = self
            .pipe
            .take()
            .ok_or_else(|| Error::other("the bridge has connected already"))?;
        let _ = &self.overlapped;
        Ok(Some(BridgeStream {
            pipe,
            read_done: event()?,
            write_done: event()?,
            read_timeout: AtomicU64::new(NO_LIMIT),
            write_timeout: AtomicU64::new(NO_LIMIT),
        }))
    }
}

pub struct BridgeStream {
    pipe: Owned,
    read_done: Owned,
    write_done: Owned,
    read_timeout: AtomicU64,
    write_timeout: AtomicU64,
}

fn millis(t: Option<Duration>) -> u64 {
    t.map_or(NO_LIMIT, |d| (d.as_millis() as u64).max(1))
}

impl BridgeStream {
    pub fn set_read_timeout(&self, t: Option<Duration>) -> Result<()> {
        self.read_timeout.store(millis(t), Ordering::Relaxed);
        Ok(())
    }

    pub fn set_write_timeout(&self, t: Option<Duration>) -> Result<()> {
        self.write_timeout.store(millis(t), Ordering::Relaxed);
        Ok(())
    }

    /// One overlapped read or write; Ok(None) means the other end has gone.
    fn transfer(
        &self,
        done: &Owned,
        limit: &AtomicU64,
        start: impl FnOnce(&mut OVERLAPPED) -> i32,
    ) -> Result<Option<usize>> {
        // SAFETY: an all-zero OVERLAPPED is how one starts; it lives until the operation is over.
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = done.0;
        // SAFETY: plain calls on handles and an OVERLAPPED that outlive them.
        unsafe {
            windows_sys::Win32::System::Threading::ResetEvent(done.0);
            if start(&mut ov) == 0 {
                match GetLastError() {
                    ERROR_IO_PENDING => {}
                    ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_NO_DATA => {
                        return Ok(None);
                    }
                    _ => return Err(last_error()),
                }
                let ms = limit.load(Ordering::Relaxed);
                let wait = if ms == NO_LIMIT { INFINITE } else { ms as u32 };
                if WaitForSingleObject(done.0, wait) != WAIT_OBJECT_0 {
                    CancelIoEx(self.pipe.0, &ov);
                    let mut n = 0u32;
                    // Whatever got done before the cancel counts.
                    if GetOverlappedResult(self.pipe.0, &ov, &mut n, 1) != 0 && n > 0 {
                        return Ok(Some(n as usize));
                    }
                    return Err(Error::new(ErrorKind::TimedOut, "the bridge pipe timed out"));
                }
            }
            let mut n = 0u32;
            if GetOverlappedResult(self.pipe.0, &ov, &mut n, 0) == 0 {
                return match GetLastError() {
                    ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_NO_DATA => Ok(None),
                    ERROR_OPERATION_ABORTED => {
                        Err(Error::new(ErrorKind::TimedOut, "the bridge pipe timed out"))
                    }
                    _ => Err(last_error()),
                };
            }
            Ok(Some(n as usize))
        }
    }
}

impl Read for BridgeStream {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        let len = buf.len().min(1 << 20) as u32;
        let h = self.pipe.0;
        let got = self.transfer(&self.read_done, &self.read_timeout, |ov| {
            // SAFETY: buf is valid for len bytes until the read is over.
            unsafe { ReadFile(h, buf.as_mut_ptr(), len, std::ptr::null_mut(), ov) }
        })?;
        Ok(got.unwrap_or(0))
    }
}

impl Write for BridgeStream {
    fn write(&mut self, buf: &[u8]) -> Result<usize> {
        let len = buf.len().min(1 << 20) as u32;
        let h = self.pipe.0;
        let put = self.transfer(&self.write_done, &self.write_timeout, |ov| {
            // SAFETY: buf is valid for len bytes until the write is over.
            unsafe { WriteFile(h, buf.as_ptr(), len, std::ptr::null_mut(), ov) }
        })?;
        put.ok_or_else(|| Error::new(ErrorKind::BrokenPipe, "the bridge has gone"))
    }

    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}

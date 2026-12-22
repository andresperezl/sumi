//! A warm `inkscape --shell` process: one line of `;`-separated actions in, stdout up to the
//! `> ` prompt plus whatever arrived on stderr out.

use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Stdio};
use std::time::{Duration, Instant};
use sumi_core::memory::{KillWatch, MemoryKill, MemoryPolicy};

pub(crate) enum ShellFail {
    Timeout,
    Died(String, Option<MemoryKill>),
}

#[derive(Debug, Default)]
pub(crate) struct ShellOutput {
    /// stdout lines without the echo of the command and the prompt.
    pub out: Vec<String>,
    /// stderr lines minus known noise.
    pub err: Vec<String>,
}

pub(crate) struct Shell {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: ChildStdout,
    stderr: ChildStderr,
    out_buf: Vec<u8>,
    err_buf: Vec<u8>,
    watch: KillWatch,
}

const NOISE: &[&str] = &["GtkRecentManager", "Gtk-WARNING", "Gdk-WARNING", "dbus"];

fn set_nonblocking(fd: i32) {
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
    }
}

impl Shell {
    pub fn spawn(
        binary: &Path,
        profile_dir: &Path,
        data_home: &Path,
        startup: Duration,
        memory: &MemoryPolicy,
    ) -> Result<Shell, String> {
        // Concurrent instances crash while registering on the shared session bus, and a running
        // desktop Inkscape must never receive our actions.
        let no_bus = [("DBUS_SESSION_BUS_ADDRESS", "disabled:".as_ref())];
        let mut launch = memory.launch(binary, "inkscape", &no_bus);
        let cmd = &mut launch.cmd;
        cmd.arg("--shell")
            .env("INKSCAPE_PROFILE_DIR", profile_dir)
            .env("XDG_DATA_HOME", data_home)
            // cairo dates PDFs from this (it ignores 0): a fixed date makes exports reproducible
            // unless the user chose one. Noon, so that no time zone shows another day.
            .env(
                "SOURCE_DATE_EPOCH",
                std::env::var("SOURCE_DATE_EPOCH").unwrap_or_else(|_| "1767268800".into()),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let daemon_pid = std::process::id() as libc::pid_t;
        unsafe {
            cmd.pre_exec(move || {
                libc::setpgid(0, 0);
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                // The daemon died between fork and prctl: never run as an orphan.
                if libc::getppid() != daemon_pid {
                    libc::_exit(1);
                }
                Ok(())
            });
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", binary.display()))?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let stderr = child.stderr.take().ok_or("no stderr")?;
        set_nonblocking(stdout.as_raw_fd());
        set_nonblocking(stderr.as_raw_fd());
        let mut sh = Shell {
            child,
            stdin,
            stdout,
            stderr,
            out_buf: Vec::new(),
            err_buf: Vec::new(),
            watch: launch.watch,
        };
        match sh.read_until_prompt(Instant::now() + startup) {
            Ok(_) => Ok(sh),
            Err(ShellFail::Timeout) => {
                sh.kill();
                Err(format!(
                    "no prompt from inkscape --shell within {startup:?}"
                ))
            }
            Err(ShellFail::Died(m, _)) => {
                sh.kill();
                Err(format!("inkscape --shell exited during startup: {m}"))
            }
        }
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn run(&mut self, line: &str, timeout: Duration) -> Result<ShellOutput, ShellFail> {
        debug_assert!(!line.contains('\n'));
        let deadline = Instant::now() + timeout;
        self.out_buf.clear();
        self.err_buf.clear();
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| ShellFail::Died("stdin closed".into(), None))?;
        let mut data = line.as_bytes().to_vec();
        data.push(b'\n');
        stdin
            .write_all(&data)
            .and_then(|_| stdin.flush())
            .map_err(|e| self.died(&e.to_string()))?;
        self.read_until_prompt(deadline)
    }

    /// The shell is gone: how it ended, what it said last, and whether memory was the reason.
    fn died(&mut self, fallback: &str) -> ShellFail {
        // Give the kernel a moment to report the exit status.
        let until = Instant::now() + Duration::from_millis(300);
        let mut status = None;
        while status.is_none() && Instant::now() < until {
            match self.child.try_wait() {
                Ok(Some(st)) => status = Some(st),
                _ => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        read_nb(&mut self.stderr, &mut self.err_buf);
        let said = String::from_utf8_lossy(&self.err_buf).trim().to_string();
        let memory = self
            .watch
            .memory_kill(status.and_then(|s| s.signal()), &said);
        let note = status.map_or_else(
            || fallback.to_string(),
            |st| format!("inkscape exited ({st})"),
        );
        let said = without_backtrace(&said);
        let skip = said.chars().count().saturating_sub(300);
        let tail: String = said.chars().skip(skip).collect();
        ShellFail::Died(
            if tail.is_empty() {
                note
            } else {
                format!("{note}: {tail}")
            },
            memory,
        )
    }

    fn read_until_prompt(&mut self, deadline: Instant) -> Result<ShellOutput, ShellFail> {
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(ShellFail::Timeout);
            }
            let wait = (deadline - now).min(Duration::from_millis(200));
            let mut fds = [
                libc::pollfd {
                    fd: self.stdout.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: self.stderr.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            let rc = unsafe { libc::poll(fds.as_mut_ptr(), 2, wait.as_millis() as i32) };
            if rc < 0 {
                let e = std::io::Error::last_os_error();
                if e.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(ShellFail::Died(e.to_string(), None));
            }
            let mut eof = false;
            if fds[0].revents != 0 {
                eof |= read_nb(&mut self.stdout, &mut self.out_buf);
            }
            if fds[1].revents != 0 {
                read_nb(&mut self.stderr, &mut self.err_buf);
            }
            if prompt_ready(&self.out_buf) {
                // stderr written before the prompt is already in the pipe.
                read_nb(&mut self.stderr, &mut self.err_buf);
                return Ok(self.take_output());
            }
            if eof {
                return Err(self.died("inkscape closed its output"));
            }
        }
    }

    fn take_output(&mut self) -> ShellOutput {
        let out = String::from_utf8_lossy(&self.out_buf).into_owned();
        let body = out.strip_suffix("> ").unwrap_or(&out);
        let mut lines: Vec<String> = body.lines().map(str::to_string).collect();
        if !lines.is_empty() {
            lines.remove(0); // echo of the command line
        }
        let err = String::from_utf8_lossy(&self.err_buf).into_owned();
        let err: Vec<String> = err
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty() && !NOISE.iter().any(|n| l.contains(n)))
            .collect();
        self.out_buf.clear();
        self.err_buf.clear();
        ShellOutput { out: lines, err }
    }

    /// Ask the shell to quit, then make sure the whole process group is gone.
    pub fn quit(&mut self, grace: Duration) {
        if let Some(mut stdin) = self.stdin.take() {
            let _ = stdin.write_all(b"quit-immediate\n");
            let _ = stdin.flush();
        }
        let end = Instant::now() + grace;
        while Instant::now() < end {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.kill();
    }

    pub fn kill(&mut self) {
        let pid = self.child.id() as i32;
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.kill();
    }
}

fn prompt_ready(buf: &[u8]) -> bool {
    buf == b"> " || buf.ends_with(b"\n> ")
}

/// Read what is available; true on EOF.
fn read_nb<R: std::io::Read>(r: &mut R, buf: &mut Vec<u8>) -> bool {
    let mut tmp = [0u8; 65536];
    loop {
        match r.read(&mut tmp) {
            Ok(0) => return true,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return false,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return true,
        }
    }
}

/// What Inkscape said before dying, without the stack and the farewell it prints after the reason.
fn without_backtrace(said: &str) -> String {
    let noise = |l: &str| {
        let frame = l
            .split_once("# ")
            .is_some_and(|(n, _)| !n.is_empty() && n.trim().bytes().all(|b| b.is_ascii_digit()));
        frame
            || l.trim().is_empty()
            || l.contains("Failed to wrap object of type")
            || l.starts_with("Emergency save")
            || l.starts_with("If you can reproduce this crash")
            || l.starts_with("with a detailed description")
    };
    let kept: Vec<&str> = said.lines().filter(|l| !noise(l)).collect();
    kept.join("\n")
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_reason_survives_the_backtrace() {
        let said = "\n** (inkscape:1): WARNING **: Failed to wrap object of type 'X'.\ninkscape: cairo-utils.cpp:1724: Assertion `c == 0' failed.\n\nEmergency save activated!\nEmergency save completed. Inkscape will close now.\n 1# 0x00 in /usr/lib/a.so\n36# main in /usr/bin/inkscape";
        assert_eq!(
            super::without_backtrace(said),
            "inkscape: cairo-utils.cpp:1724: Assertion `c == 0' failed."
        );
    }
}

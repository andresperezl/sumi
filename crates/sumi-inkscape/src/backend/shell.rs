//! A warm `inkscape --shell` process: one line of `;`-separated actions in, stdout up to the
//! `> ` prompt plus whatever arrived on stderr out.

use std::io::Write;
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};
use std::time::{Duration, Instant};
use sumi_core::memory::{KillWatch, MemoryKill, MemoryPolicy};
use sumi_core::sys::{self, Pipes};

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
    pipes: Pipes,
    out_buf: Vec<u8>,
    err_buf: Vec<u8>,
    watch: KillWatch,
}

const NOISE: &[&str] = &["GtkRecentManager", "Gtk-WARNING", "Gdk-WARNING", "dbus"];

impl Shell {
    pub fn spawn(
        binary: &Path,
        profile_dir: &Path,
        data_home: &Path,
        home: Option<&Path>,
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
        if let Some(home) = home {
            cmd.env("HOME", home);
        }
        let how = sys::Spawn {
            group: true,
            die_with_us: true,
            ..Default::default()
        };
        let mut child =
            sys::spawn(cmd, how).map_err(|e| format!("cannot start {}: {e}", binary.display()))?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let stderr = child.stderr.take().ok_or("no stderr")?;
        let mut sh = Shell {
            child,
            stdin,
            pipes: Pipes::new(stdout, stderr),
            out_buf: Vec::new(),
            err_buf: Vec::new(),
            watch: launch.watch,
        };
        match sh.read_until_prompt(Instant::now() + startup) {
            Ok(_) => Ok(sh),
            Err(ShellFail::Timeout) => {
                let last = |b: &[u8]| {
                    let skip = b.len().saturating_sub(200);
                    String::from_utf8_lossy(&b[skip..]).into_owned()
                };
                let said = format!("{:?}, errors {:?}", last(&sh.out_buf), last(&sh.err_buf));
                sh.kill();
                Err(format!(
                    "no prompt from inkscape --shell within {startup:?}; it had printed {said}"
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
        self.pipes.read_err(&mut self.err_buf);
        let said = String::from_utf8_lossy(&self.err_buf).trim().to_string();
        let memory = self
            .watch
            .memory_kill(status.and_then(|s| sys::signal(&s)), &said);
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
            let (out, err) = match self.pipes.wait(wait) {
                Ok(news) => news,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(ShellFail::Died(e.to_string(), None)),
            };
            let mut eof = false;
            if out {
                eof |= self.pipes.read_out(&mut self.out_buf);
            }
            if err {
                self.pipes.read_err(&mut self.err_buf);
            }
            if prompt_ready(&self.out_buf) {
                // stderr written before the prompt is already in the pipe.
                self.pipes.read_err(&mut self.err_buf);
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
        sys::kill_group(self.child.id());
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

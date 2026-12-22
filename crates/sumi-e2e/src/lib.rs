//! Helpers for end-to-end tests. Tests start real GIMP and Inkscape, so
//! they run only with SUMI_E2E=1 (or SUMI_HOST_TESTS=1) and a built binary, and are listed as ignored otherwise:
//! `cargo build -p sumi-cli && SUMI_E2E=1 cargo test -p sumi-e2e -- --test-threads=1`.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// `SUMI_BIN`, else `<workspace>/target/debug/sumi`.
pub fn sumi_bin() -> PathBuf {
    if let Some(p) = std::env::var_os("SUMI_BIN") {
        return p.into();
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/debug/sumi{}",
        std::env::consts::EXE_SUFFIX
    ))
}

/// Whether e2e tests should run (they start GIMP and Inkscape).
pub fn enabled() -> bool {
    let on = |k: &str| std::env::var(k).as_deref() == Ok("1");
    on("SUMI_E2E") || on("SUMI_HOST_TESTS")
}

/// Fail the test unless host tests are enabled (it is listed as ignored then, and only run on request).
#[macro_export]
macro_rules! require_e2e {
    () => {
        if !$crate::enabled() {
            panic!("set SUMI_E2E=1 (starts GIMP and Inkscape)");
        }
        assert!(
            $crate::sumi_bin().exists(),
            "build first: cargo build -p sumi-cli ({})",
            $crate::sumi_bin().display()
        );
    };
}

pub struct Out {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
    pub json: Value,
    pub ms: u128,
}

impl Out {
    pub fn ok(&self) -> bool {
        self.code == 0
    }
    /// The error object (panics if the call succeeded).
    pub fn err(&self) -> &Value {
        assert!(self.code != 0, "expected failure, got {}", self.stdout);
        &self.json["error"]
    }
    pub fn err_code(&self) -> String {
        self.err()["code"].as_str().unwrap_or("").to_string()
    }
    /// `details.cause.code` of a SCRIPT_ERROR.
    pub fn cause_code(&self) -> String {
        self.err()["details"]["cause"]["code"]
            .as_str()
            .unwrap_or("")
            .to_string()
    }
}

/// `TMPDIR`, else /var/tmp: /tmp is memory on some machines, and what a session writes there is charged
/// to the memory the tests limit.
fn test_tmp() -> PathBuf {
    let var_tmp = Path::new("/var/tmp");
    match std::env::var_os("TMPDIR") {
        Some(d) if !d.is_empty() => d.into(),
        _ if cfg!(unix) && var_tmp.is_dir() => var_tmp.into(),
        _ => std::env::temp_dir(),
    }
}

/// How long one call may take: more than the host startup bound (150 s on macOS), so that a host
/// that does not start is reported by sumi first.
const CALL_WAIT: u64 = if cfg!(target_os = "macos") { 200 } else { 120 };

/// A private runtime dir, a canonical work dir and helpers to run the CLI in them.
pub struct Env {
    pub rt: tempfile::TempDir,
    pub work: PathBuf,
    _work: tempfile::TempDir,
    pub extra_env: Vec<(String, String)>,
    small: Option<SmallMachine>,
    disk: Option<SmallDisk>,
}

/// A process holding a private mount of limited size; whoever joins its namespaces sees it.
struct SmallDisk(Child);

impl Drop for SmallDisk {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A systemd slice with a memory limit, standing in for a machine of that size.
struct SmallMachine(String);

impl Drop for SmallMachine {
    fn drop(&mut self) {
        let _ = Command::new("systemctl")
            .args(["--user", "stop", &self.0])
            .status();
    }
}

impl Env {
    pub fn new() -> Env {
        let base = test_tmp();
        let rt = tempfile::Builder::new()
            .prefix("sumi-e2e-rt-")
            .tempdir_in(&base)
            .unwrap();
        let w = tempfile::Builder::new()
            .prefix("sumi-e2e-w-")
            .tempdir_in(&base)
            .unwrap();
        let work = w.path().canonicalize().unwrap();
        Env {
            rt,
            work,
            _work: w,
            extra_env: vec![],
            small: None,
            disk: None,
        }
    }

    pub fn with_env(mut self, k: &str, v: &str) -> Env {
        self.extra_env.push((k.into(), v.into()));
        self
    }

    /// Run everything in a machine with `mib` of memory and no swap. None without a systemd user
    /// session.
    pub fn small_machine(mut self, mib: u64) -> Option<Env> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("sumie2e{}x{n}.slice", std::process::id());
        let ok = Command::new("systemctl")
            .args(["--user", "set-property", "--runtime", &name])
            .args([&format!("MemoryMax={mib}M"), "MemorySwapMax=0"])
            .status()
            .is_ok_and(|s| s.success());
        self.small = ok.then_some(SmallMachine(name));
        self.small.is_some().then_some(self)
    }

    /// Let hosts swap to a volume of `mib` mounted at `disk` in the work directory. None where
    /// user namespaces are not allowed.
    pub fn small_disk(mut self, mib: u64) -> Option<Env> {
        let at = self.path("disk");
        std::fs::create_dir_all(&at).unwrap();
        let mut child = Command::new("unshare")
            .args(["--map-current-user", "--keep-caps", "--mount", "sh", "-c"])
            .arg(format!(
                "mount -t tmpfs -o size={mib}M,mode=700 tmpfs '{}' && echo ready && exec sleep 3600",
                at.display()
            ))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut line = String::new();
        let out = child.stdout.take().unwrap();
        let _ = std::io::BufRead::read_line(&mut std::io::BufReader::new(out), &mut line);
        self.disk = Some(SmallDisk(child));
        (line.trim() == "ready")
            .then(|| self.with_env("SUMI_SCRATCH_DIR", &at.display().to_string()))
    }

    /// A shell command that sees the small disk; its standard output.
    pub fn on_disk(&self, sh: &str) -> String {
        let mut c = self.inside("sh").expect("a small disk");
        let o = c.args(["-c", sh]).current_dir(&self.work).output().unwrap();
        assert!(o.status.success(), "{sh}: {o:?}");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn inside(&self, program: &str) -> Option<Command> {
        let pid = self.disk.as_ref()?.0.id().to_string();
        let mut c = Command::new("nsenter");
        c.args(["--user", "--mount", "--preserve-credentials", "-t", &pid]);
        // Joining a mount namespace changes to its root.
        c.arg(format!("--wdns={}", self.work.display()))
            .args(["--", program]);
        Some(c)
    }

    pub fn rt_path(&self) -> PathBuf {
        self.rt.path().to_path_buf()
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.work.join(name)
    }

    pub fn path_str(&self, name: &str) -> String {
        self.path(name).to_string_lossy().into_owned()
    }

    pub fn command(&self) -> Command {
        sumi_core::testing::require_private_home();
        let mut c = match &self.small {
            None => self
                .inside(&sumi_bin().to_string_lossy())
                .unwrap_or_else(|| Command::new(sumi_bin())),
            Some(m) => {
                let mut c = Command::new("systemd-run");
                c.args(["--user", "--scope", "-q", "-p", "OOMPolicy=continue"])
                    .args(["--slice", &m.0, "--"])
                    .arg(sumi_bin());
                c
            }
        };
        c.env("SUMI_RUNTIME_DIR", self.rt.path())
            .env_remove("SUMI_SESSION")
            .current_dir(&self.work)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in &self.extra_env {
            c.env(k, v);
        }
        c
    }

    /// Run `sumi --session S ARGS...` with a timeout (default 120 s).
    pub fn run_args(&self, session: &str, args: &[&str], timeout_s: u64) -> Out {
        let mut c = self.command();
        c.arg("--session").arg(session).args(args);
        let start = Instant::now();
        let child = c.spawn().expect("spawn sumi");
        let (code, stdout, stderr) = self.wait(child, Duration::from_secs(timeout_s));
        let json = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
        Out {
            code,
            stdout,
            stderr,
            json,
            ms: start.elapsed().as_millis(),
        }
    }

    /// `cmd` as the client named `client` (`SUMI_CLIENT`).
    pub fn cmd_as(&self, client: &str, session: &str, command: &str, params: Value) -> Out {
        let mut c = self.command();
        c.env("SUMI_CLIENT", client)
            .arg("--session")
            .arg(session)
            .args([command, "--json", &params.to_string()]);
        let start = Instant::now();
        let child = c.spawn().expect("spawn sumi");
        let (code, stdout, stderr) = self.wait(child, Duration::from_secs(CALL_WAIT));
        let json = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
        Out {
            code,
            stdout,
            stderr,
            json,
            ms: start.elapsed().as_millis(),
        }
    }

    /// `sumi --session S COMMAND --json PARAMS`
    pub fn cmd(&self, session: &str, command: &str, params: Value) -> Out {
        let p = params.to_string();
        self.run_args(session, &[command, "--json", &p], CALL_WAIT)
    }

    /// Like `cmd` but panics unless exit 0; returns the result JSON.
    pub fn ok(&self, session: &str, command: &str, params: Value) -> Value {
        let o = self.cmd(session, command, params);
        assert!(
            o.ok(),
            "{command} failed (exit {}): {}\n{}",
            o.code,
            o.stdout,
            o.stderr
        );
        o.json
    }

    /// `script.run` with code, root = work dir, optional post.
    pub fn script(&self, session: &str, code: &str, post: Option<Value>) -> Out {
        let mut p = json!({"code": code, "root": self.work});
        if let Some(post) = post {
            p["post"] = post;
        }
        self.cmd(session, "script.run", p)
    }

    pub fn script_ok(&self, session: &str, code: &str, post: Option<Value>) -> Value {
        let o = self.script(session, code, post);
        assert!(o.ok(), "script failed: {}\n{}", o.stdout, o.stderr);
        o.json
    }

    pub fn session_list(&self) -> Value {
        self.ok("default", "session.list", json!({}))
    }

    /// `wait_output`, but a call that does not return first prints what this runtime dir holds:
    /// its processes and the tail of each daemon log.
    fn wait(&self, child: Child, timeout: Duration) -> (i32, String, String) {
        let (code, so, se) = collect_output(child, timeout);
        if code == -999 {
            let rt = self.rt.path();
            for (pid, cmd) in pids_matching(&rt.to_string_lossy()) {
                let st = Command::new("ps")
                    .args(["-o", "ppid=,stat=", "-p", &pid.to_string()])
                    .output()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .unwrap_or_default();
                eprintln!("running: {pid} [{st}] {cmd}");
                if cfg!(target_os = "macos")
                    && (!cmd.contains("sumi daemon") || st.starts_with("1 "))
                {
                    let out = Command::new("sample")
                        .args([&pid.to_string(), "1", "-file", "/dev/stdout"])
                        .output();
                    if let Ok(o) = out {
                        let text = String::from_utf8_lossy(&o.stdout);
                        let graph = text.lines().skip_while(|l| !l.contains("Call graph:"));
                        for l in graph.take(90) {
                            eprintln!("  | {l}");
                        }
                    }
                }
            }
            for e in std::fs::read_dir(rt.join("sessions"))
                .into_iter()
                .flatten()
                .flatten()
            {
                let log = std::fs::read_to_string(e.path().join("daemon.log")).unwrap_or_default();
                let lines: Vec<_> = log.lines().collect();
                eprintln!("daemon.log of {:?}:", e.file_name());
                for l in &lines[lines.len().saturating_sub(40)..] {
                    eprintln!("  {l}");
                }
            }
        }
        assert!(code != -999, "sumi timed out after {timeout:?}");
        (code, so, se)
    }

    /// Stop everything and kill leftovers that belong to this runtime dir.
    pub fn cleanup(&self) {
        // Runs when a failed test unwinds: a second panic here would hide the first.
        let mut c = self.command();
        c.args(["--session", "default", "session.stop_all"]);
        if let Ok(child) = c.spawn() {
            let _ = collect_output(child, Duration::from_secs(60));
        }
        kill_matching(&self.rt.path().to_string_lossy());
    }

    pub fn leftover_pids(&self) -> Vec<(u32, String)> {
        pids_matching(&self.rt.path().to_string_lossy())
    }
}

impl Default for Env {
    fn default() -> Self {
        Env::new()
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        self.cleanup();
    }
}

/// Wait for a child with a deadline, killing it on timeout. Returns (exit code, stdout, stderr).
pub fn wait_output(child: Child, timeout: Duration) -> (i32, String, String) {
    let (code, so, se) = collect_output(child, timeout);
    assert!(code != -999, "sumi timed out after {timeout:?}");
    (code, so, se)
}

/// Like `wait_output`, but a timeout is the code -999 instead of a panic.
fn collect_output(mut child: Child, timeout: Duration) -> (i32, String, String) {
    let mut so = child.stdout.take().unwrap();
    let mut se = child.stderr.take().unwrap();
    let t1 = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = so.read_to_string(&mut s);
        s
    });
    let t2 = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = se.read_to_string(&mut s);
        s
    });
    let start = Instant::now();
    let code = loop {
        match child.try_wait().unwrap() {
            Some(st) => break st.code().unwrap_or(-1),
            None if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                break -999;
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    // The daemon is spawned detached and might hold the pipes; do not wait forever.
    let join = |t: std::thread::JoinHandle<String>| {
        let d = Instant::now();
        while !t.is_finished() && d.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        if t.is_finished() {
            t.join().unwrap_or_default()
        } else {
            String::new()
        }
    };
    let so = join(t1);
    let se = join(t2);
    (code, so, se)
}

/// Processes whose command line or environment contains `needle` (the runtime dir), excluding
/// ourselves; `ps -E` shows the environment after the command, and zombies are left out.
#[cfg(target_os = "macos")]
pub fn pids_matching(needle: &str) -> Vec<(u32, String)> {
    let me = std::process::id();
    let out = Command::new("ps")
        .args(["-axww", "-E", "-o", "pid=,stat=,command="])
        .output()
        .expect("ps");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let pid: u32 = it.next()?.parse().ok()?;
            let stat = it.next()?;
            let cmd = l.trim_start().splitn(3, char::is_whitespace).nth(2)?.trim();
            (pid != me && !stat.starts_with('Z') && cmd.contains(needle))
                .then(|| (pid, cmd.chars().take(120).collect()))
        })
        .collect()
}

/// Processes whose command line contains `needle` (the runtime dir), excluding ourselves.
#[cfg(not(target_os = "macos"))]
pub fn pids_matching(needle: &str) -> Vec<(u32, String)> {
    let me = std::process::id();
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir("/proc") else {
        return out;
    };
    for e in rd.flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        if pid == me {
            continue;
        }
        let Ok(cl) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
            continue;
        };
        let cl = String::from_utf8_lossy(&cl).replace('\0', " ");
        let env_hit = std::fs::read(format!("/proc/{pid}/environ"))
            .map(|b| {
                String::from_utf8_lossy(&b)
                    .split('\0')
                    .any(|kv| kv == format!("SUMI_RUNTIME_DIR={needle}"))
            })
            .unwrap_or(false);
        if cl.contains(needle) || env_hit {
            // Zombies linger until reaped; ignore them.
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            if stat.rsplit(") ").next().is_some_and(|r| r.starts_with('Z')) {
                continue;
            }
            out.push((pid, cl.trim().chars().take(120).collect()));
        }
    }
    out
}

pub fn kill_matching(needle: &str) {
    for sig in ["-TERM", "-KILL"] {
        let pids = pids_matching(needle);
        if pids.is_empty() {
            return;
        }
        for (pid, _) in pids {
            let _ = Command::new("kill").args([sig, &pid.to_string()]).status();
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

#[cfg(target_os = "macos")]
pub fn pid_alive(pid: u32) -> bool {
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .expect("ps");
    let s = String::from_utf8_lossy(&out.stdout);
    !s.trim().is_empty() && !s.trim().starts_with('Z')
}

#[cfg(not(target_os = "macos"))]
pub fn pid_alive(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(s) => !s.rsplit(") ").next().is_some_and(|r| r.starts_with('Z')),
        Err(_) => false,
    }
}

pub fn wait_until(timeout: Duration, mut f: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    f()
}

/// rmse/changed_pct between two image files.
pub fn compare(a: &Path, b: &Path) -> sumi_imaging::CompareResult {
    let d = tempfile::tempdir().unwrap();
    sumi_imaging::compare(a, b, &d.path().join("d.png"), &d.path().join("s.png"), 8).unwrap()
}

pub fn stats(p: &Path) -> sumi_imaging::ImageStats {
    sumi_imaging::stats(p, None).unwrap()
}

/// Preview path out of a script.run result.
pub fn preview_path(result: &Value) -> PathBuf {
    PathBuf::from(
        result["post"]["preview"]["path"]
            .as_str()
            .unwrap_or_else(|| panic!("no post.preview.path in {result}")),
    )
}

/// Assert a preview exists, is not blank, and return its path.
pub fn assert_preview(result: &Value) -> PathBuf {
    assert!(
        result["post"].get("error").is_none(),
        "post error: {result}"
    );
    let p = preview_path(result);
    assert!(p.exists(), "preview missing {}", p.display());
    let s = stats(&p);
    assert!(!s.blank, "blank preview {}", p.display());
    p
}

/// Make a PNG fixture with ImageMagick (installed on the dev machine).
pub fn magick(args: &[&str], out: &Path) {
    let st = Command::new("magick")
        .args(args)
        .arg(out)
        .status()
        .expect("magick");
    assert!(st.success(), "magick failed");
}

// ---- minimal base64 decoder (no dependency allowed) ----
pub fn b64_decode(s: &str) -> Vec<u8> {
    let mut out = vec![];
    let mut buf = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        buf = (buf << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    out
}

/// Read a PNG's dimensions from its IHDR.
pub fn png_size(bytes: &[u8]) -> (u32, u32) {
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "not a PNG");
    let w = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    let h = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
    (w, h)
}

/// A line-delimited JSON-RPC client for `sumi mcp`.
pub struct Mcp {
    pub child: Child,
    stdin: Option<std::process::ChildStdin>,
    rx: std::sync::mpsc::Receiver<Value>,
    next: u64,
}

impl Mcp {
    pub fn spawn(env: &Env, cwd: &Path) -> Mcp {
        let mut c = env.command();
        c.arg("mcp")
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = c.spawn().expect("spawn sumi mcp");
        let stdin = child.stdin.take();
        let out = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    let _ = tx.send(v);
                }
            }
        });
        Mcp {
            child,
            stdin,
            rx,
            next: 0,
        }
    }

    fn send(&mut self, v: Value) {
        let si = self.stdin.as_mut().expect("stdin closed");
        writeln!(si, "{v}").unwrap();
        si.flush().unwrap();
    }

    pub fn notify(&mut self, method: &str) {
        self.send(json!({"jsonrpc":"2.0","method":method}));
    }

    /// Send a request and wait (up to 120 s) for its response; returns the whole response.
    pub fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}));
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let m = self
                .rx
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("mcp: no response to {method}"));
            if m.get("id") == Some(&json!(id)) {
                return m;
            }
        }
    }

    pub fn initialize(&mut self) -> Value {
        let r = self.rpc(
            "initialize",
            json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"e2e","version":"0"}}),
        );
        self.notify("notifications/initialized");
        r
    }

    /// tools/call without waiting for the answer.
    pub fn call_and_forget(&mut self, name: &str, args: Value) {
        self.next += 1;
        let id = self.next;
        self.send(json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":args}}));
    }

    /// tools/call; returns the `result` object.
    pub fn call(&mut self, name: &str, args: Value) -> Value {
        let r = self.rpc("tools/call", json!({"name":name,"arguments":args}));
        assert!(r.get("error").is_none(), "{name}: rpc error {r}");
        r["result"].clone()
    }

    /// Close stdin and wait for exit (<= 20 s); returns the exit code.
    pub fn close(&mut self) -> i32 {
        self.stdin = None;
        let start = Instant::now();
        loop {
            if let Some(st) = self.child.try_wait().unwrap() {
                return st.code().unwrap_or(-1);
            }
            if start.elapsed() > Duration::from_secs(20) {
                let _ = self.child.kill();
                return -999;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Image content blocks of an MCP tool result, decoded.
pub fn mcp_images(result: &Value) -> Vec<Vec<u8>> {
    result["content"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|c| c["type"] == "image")
                .map(|c| b64_decode(c["data"].as_str().unwrap()))
                .collect()
        })
        .unwrap_or_default()
}

pub fn mcp_texts(result: &Value) -> Vec<String> {
    result["content"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|c| c["type"] == "text")
                .map(|c| c["text"].as_str().unwrap_or("").to_string())
                .collect()
        })
        .unwrap_or_default()
}

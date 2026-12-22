use serde_json::{Value, json};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use sumi_core::runtime::RuntimeLayout;
use sumi_daemon::testing::serve_fake;
use sumi_protocol::{ErrorCode, Request, SumiError};

struct Out {
    code: i32,
    stdout: String,
}

fn sumi(rt: &std::path::Path, args: &[&str], stdin: Option<&str>) -> Out {
    if args.contains(&"doctor") {
        // doctor starts the installed GIMP and Inkscape.
        sumi_core::testing::require_private_home();
    }
    let mut c = Command::new(env!("CARGO_BIN_EXE_sumi"));
    c.env("SUMI_RUNTIME_DIR", rt)
        .env_remove("SUMI_SESSION")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = c.spawn().unwrap();
    if let Some(s) = stdin {
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(s.as_bytes())
            .unwrap();
    }
    drop(child.stdin.take());
    let o = child.wait_with_output().unwrap();
    Out {
        code: o.status.code().unwrap(),
        stdout: String::from_utf8(o.stdout).unwrap(),
    }
}

fn json_of(o: &Out) -> Value {
    serde_json::from_str(&o.stdout)
        .unwrap_or_else(|e| panic!("not one JSON doc: {e}: {}", o.stdout))
}

type Seen = Arc<Mutex<Vec<Request>>>;

fn fake(
    rt: &RuntimeLayout,
    session: &str,
    f: impl Fn(&Request) -> Result<Value, SumiError> + Send + Sync + 'static,
) -> (Seen, std::thread::JoinHandle<()>) {
    let seen: Seen = Default::default();
    let s2 = seen.clone();
    let h = serve_fake(rt, session, move |r| {
        s2.lock().unwrap().push(r.clone());
        if r.cmd == "session.close" {
            return Ok(json!({"closed": true}));
        }
        f(r)
    });
    (seen, h)
}

fn close(rt: &std::path::Path, session: &str, h: std::thread::JoinHandle<()>) {
    sumi(rt, &["--session", session, "session.close"], None);
    h.join().unwrap();
}

#[test]
fn typed_params_and_flags() {
    let dir = tempfile::tempdir().unwrap();
    let rt = RuntimeLayout::new(dir.path());
    let (seen, h) = fake(&rt, "t", |_| Ok(json!({"ok": 1})));
    let o = sumi(
        dir.path(),
        &[
            "--session",
            "t",
            "gimp.layer.set",
            "--layer",
            "123",
            "--visible",
            "--opacity",
            "50.5",
            "--json",
            "{\"x\":10}",
        ],
        None,
    );
    assert_eq!(o.code, 0, "{}", o.stdout);
    assert_eq!(json_of(&o), json!({"ok": 1}));
    let p = seen.lock().unwrap()[0].params.clone();
    assert_eq!(p["layer"], json!("123"));
    assert_eq!(p["opacity"], json!(50.5));
    assert_eq!(p["x"], json!(10));
    assert_eq!(p["visible"], json!(true));
    close(dir.path(), "t", h);
}

#[test]
fn unknown_param_never_reaches_daemon() {
    let dir = tempfile::tempdir().unwrap();
    let rt = RuntimeLayout::new(dir.path());
    let (seen, h) = fake(&rt, "t", |_| Ok(json!({})));
    let o = sumi(
        dir.path(),
        &["--session", "t", "gimp.layer.new", "--bogus", "1"],
        None,
    );
    assert_eq!(o.code, 2);
    let v = json_of(&o);
    assert_eq!(v["error"]["code"], "VALIDATION_ERROR");
    assert!(v["error"]["message"].as_str().unwrap().contains("known:"));
    assert!(seen.lock().unwrap().is_empty());
    close(dir.path(), "t", h);
}

#[test]
fn schema_validation_before_daemon() {
    let dir = tempfile::tempdir().unwrap();
    let o = sumi(dir.path(), &["--no-spawn", "gimp.layer.new"], None);
    assert_eq!(o.code, 2, "missing required name: {}", o.stdout);
    let o = sumi(dir.path(), &["gimp.layer.nwe"], None);
    assert_eq!(o.code, 2);
    assert_eq!(json_of(&o)["error"]["code"], "UNKNOWN_COMMAND");
}

const ABS: &str = if cfg!(windows) { r"C:\abs" } else { "/abs" };

#[test]
fn script_forms_and_absolute_paths() {
    let dir = tempfile::tempdir().unwrap();
    let rt = RuntimeLayout::new(dir.path());
    let (seen, h) = fake(&rt, "t", |_| Ok(json!({"result": 1})));
    let cwd = std::env::current_dir().unwrap();
    let cwd = cwd.to_string_lossy().to_string();
    let o = sumi(
        dir.path(),
        &[
            "--session",
            "t",
            "script",
            "file.js",
            "--root",
            ".",
            "--params",
            "{\"n\":1}",
            "--module_paths",
            json!(["m", ABS]).to_string().as_str(),
        ],
        None,
    );
    assert_eq!(o.code, 0, "{}", o.stdout);
    let o2 = sumi(
        dir.path(),
        &["--session", "t", "script", "-"],
        Some("return 1+1"),
    );
    assert_eq!(o2.code, 0, "{}", o2.stdout);
    let reqs = seen.lock().unwrap().clone();
    assert_eq!(reqs[0].cmd, "script.run");
    assert_eq!(
        reqs[0].params["path"],
        json!(
            std::path::Path::new(&cwd)
                .join("file.js")
                .display()
                .to_string()
        )
    );
    assert_eq!(reqs[0].params["root"], json!(cwd));
    assert_eq!(reqs[0].params["params"], json!({"n": 1}));
    assert_eq!(
        reqs[0].params["module_paths"],
        json!([Path::new(&cwd).join("m").display().to_string(), ABS])
    );
    assert_eq!(reqs[1].params["code"], json!("return 1+1"));
    assert!(reqs[1].params.get("path").is_none());
    close(dir.path(), "t", h);
}

#[test]
fn exit_codes_per_error_class() {
    let dir = tempfile::tempdir().unwrap();
    let rt = RuntimeLayout::new(dir.path());
    let (_seen, h) = fake(&rt, "t", |r| {
        let code = match r.params["code"].as_str().unwrap_or("") {
            "usage" => ErrorCode::ValidationError,
            "nf" => ErrorCode::NotFound,
            "perm" => ErrorCode::PermissionDenied,
            "state" => ErrorCode::InvalidState,
            "host" => ErrorCode::HostCrashed,
            "fail" => ErrorCode::ScriptError,
            _ => return Ok(json!({"fine": true})),
        };
        Err(SumiError::new(code, "boom"))
    });
    for (code, want) in [
        ("usage", 2),
        ("nf", 3),
        ("perm", 4),
        ("state", 5),
        ("host", 6),
        ("fail", 1),
    ] {
        let o = sumi(
            dir.path(),
            &["--session", "t", "script.run", "--code", code],
            None,
        );
        assert_eq!(o.code, want, "{code}");
        let v = json_of(&o);
        assert_eq!(v["ok"], json!(false));
        assert!(v["error"]["code"].is_string());
    }
    let o = sumi(
        dir.path(),
        &["--session", "t", "script.run", "--code", "fine"],
        None,
    );
    assert_eq!(o.code, 0);
    assert!(!o.stdout.trim().contains('\n'));
    let o = sumi(
        dir.path(),
        &["--session", "t", "--pretty", "script.run", "--code", "fine"],
        None,
    );
    assert!(o.stdout.trim().contains('\n'));
    assert_eq!(json_of(&o), json!({"fine": true}));
    close(dir.path(), "t", h);
}

#[test]
fn script_error_exit_status_follows_cause() {
    let dir = tempfile::tempdir().unwrap();
    let rt = RuntimeLayout::new(dir.path());
    let (_seen, h) = fake(&rt, "t", |r| {
        let cause = match r.params["code"].as_str().unwrap_or("") {
            "nf" => ErrorCode::NotFound,
            "perm" => ErrorCode::PermissionDenied,
            "host" => ErrorCode::HostCrashed,
            _ => return Err(SumiError::script("plain")),
        };
        let inner = SumiError::new(cause, "inner");
        Err(SumiError::script("wrapped").with_detail("cause", json!(inner)))
    });
    for (code, want) in [("nf", 3), ("perm", 4), ("host", 6), ("plain", 1)] {
        let o = sumi(
            dir.path(),
            &["--session", "t", "script.run", "--code", code],
            None,
        );
        assert_eq!(o.code, want, "{code}");
        assert_eq!(json_of(&o)["error"]["code"], json!("SCRIPT_ERROR"));
    }
    close(dir.path(), "t", h);
}

#[test]
fn no_daemon_with_no_spawn_is_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let o = sumi(
        dir.path(),
        &["--session", "nope", "--no-spawn", "session.ping"],
        None,
    );
    assert_eq!(o.code, 3);
    let o = sumi(dir.path(), &["--session", "nope", "session.close"], None);
    assert_eq!(o.code, 3, "close must not spawn a daemon");
}

#[test]
fn text_commands() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let g = sumi(p, &["guide"], None);
    assert_eq!(g.code, 0);
    assert!(g.stdout.contains("## "));
    let g = sumi(p, &["guide", "scripts"], None);
    assert_eq!(g.code, 0, "{}", g.stdout);
    assert!(g.stdout.starts_with("## Scripts"));
    assert_eq!(sumi(p, &["guide", "zzz"], None).code, 3);
    let d = sumi(p, &["describe", "gimp.layer.new"], None);
    assert_eq!(d.code, 0);
    assert!(d.stdout.contains("gimp.layer.new"));
    let d = sumi(p, &["describe", "--full", "script.run"], None);
    assert_eq!(json_of(&d)["name"], "script.run");
    let d = sumi(p, &["describe", "--errors"], None);
    for c in ErrorCode::ALL {
        assert!(d.stdout.contains(c.as_str()), "{c}");
    }
    let s = sumi(p, &["search", "blur"], None);
    assert!(s.code == 0 && !s.stdout.is_empty());
    let h = sumi(p, &["--help"], None);
    assert_eq!(h.code, 0);
    for c in ["session", "script", "snapshot", "help"] {
        assert!(h.stdout.contains(c));
    }
    let h = sumi(p, &["script.run", "--help"], None);
    assert!(h.stdout.starts_with("script.run"));
}

#[test]
fn session_list_and_stop_all_do_not_spawn() {
    let dir = tempfile::tempdir().unwrap();
    let l = sumi(dir.path(), &["session.list"], None);
    assert_eq!(l.code, 0, "{}", l.stdout);
    assert!(json_of(&l)["sessions"].is_array());
    assert!(!dir.path().join("sessions/default/daemon.sock").exists());
    let s = sumi(dir.path(), &["session.stop_all"], None);
    assert_eq!(s.code, 0, "{}", s.stdout);
    assert_eq!(json_of(&s)["stopped"], json!([]));
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_HOST_TESTS=1: runs GIMP and Inkscape"
)]
fn doctor_finds_hosts() {
    for var in ["SUMI_GIMP_BINARY", "SUMI_INKSCAPE_BINARY"] {
        let bin = sumi_core::default_binary(var);
        assert!(bin.exists(), "host tests are on but {var} is {bin:?}");
    }
    let dir = tempfile::tempdir().unwrap();
    let o = sumi(dir.path(), &["doctor"], None);
    assert_eq!(o.code, 0, "{}", o.stdout);
    let v = json_of(&o);
    assert_eq!(v["ok"], json!(true));
    let text = v.to_string();
    assert!(text.contains("3.2") && text.contains("1.4"), "{text}");
}

#[test]
fn real_daemon_spawn_and_close() {
    // session.ping starts a daemon but never a host, so this is hermetic.
    let dir = tempfile::tempdir().unwrap();
    let o = sumi(dir.path(), &["--session", "cli-t", "session.ping"], None);
    assert_eq!(o.code, 0, "{}", o.stdout);
    let o = sumi(dir.path(), &["--session", "cli-t", "session.close"], None);
    assert_eq!(o.code, 0, "{}", o.stdout);
    // A closed session is hidden from session.list unless --all.
    let l = json_of(&sumi(dir.path(), &["session.list"], None));
    assert_eq!(l["sessions"], json!([]));
    assert_eq!(l["hidden"], json!(1));
    let l = json_of(&sumi(dir.path(), &["session.list", "--all"], None));
    assert_eq!(l["sessions"][0]["name"], "cli-t");
    assert_eq!(l["sessions"][0]["recoverable"], false);
}

#[test]
fn watching_starts_nothing_and_ends_with_its_reader() {
    use std::io::{BufRead, BufReader};
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_sumi"))
        .env("SUMI_RUNTIME_DIR", dir.path())
        .args(["--session", "w", "session.watch"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    std::thread::sleep(std::time::Duration::from_millis(700));
    assert!(!dir.path().join("sessions/w").exists());
    sumi(dir.path(), &["--session", "w", "session.ping"], None);
    let v: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    assert_eq!(
        (&v["session"], &v["state"]),
        (&json!("w"), &json!("running"))
    );
    drop(lines);
    // The next line finds nobody.
    sumi(dir.path(), &["--session", "w", "session.close"], None);
    assert!(child.wait().unwrap().success());

    let o = sumi(dir.path(), &["--session", "w", "session.history"], None);
    assert_eq!(json_of(&o), json!({"seq": 0, "changes": [], "more": false}));
    let o = sumi(dir.path(), &["--session", "nope", "session.history"], None);
    assert_eq!(o.code, 3);
    let o = sumi(
        dir.path(),
        &["--session", "w", "session.watch", "--all"],
        None,
    );
    assert_eq!(o.code, 2);
}

/// A started daemon outlives the command that started it, so it must not keep that command's
/// caller waiting on a pipe the caller left open to it.
#[test]
fn a_started_daemon_holds_none_of_its_callers_pipes() {
    let dir = tempfile::tempdir().unwrap();
    let (mut r, w) = std::io::pipe().unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_sumi"));
    c.env("SUMI_RUNTIME_DIR", dir.path())
        .args(["--session", "p", "session.ping"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    pass_down(&w, &mut c);
    assert!(c.status().unwrap().success());
    drop(w);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = std::io::Read::read_to_end(&mut r, &mut v);
        let _ = tx.send(());
    });
    let ended = rx.recv_timeout(std::time::Duration::from_secs(10)).is_ok();
    sumi(dir.path(), &["--session", "p", "session.close"], None);
    assert!(ended, "the daemon still holds its caller's pipe");
}

/// Leave the pipe open in the child, as a shell or ssh leaves its own.
#[cfg(unix)]
fn pass_down(w: &std::io::PipeWriter, c: &mut Command) {
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;
    let fd = w.as_raw_fd();
    // SAFETY: fcntl is async-signal-safe and runs between fork and exec.
    unsafe {
        c.pre_exec(move || {
            libc::fcntl(fd, libc::F_SETFD, 0);
            Ok(())
        });
    }
}

#[cfg(windows)]
fn pass_down(w: &std::io::PipeWriter, _: &mut Command) {
    use std::os::windows::io::AsRawHandle;
    unsafe extern "system" {
        fn SetHandleInformation(h: *mut std::ffi::c_void, mask: u32, flags: u32) -> i32;
    }
    // SAFETY: our own open handle.
    unsafe { SetHandleInformation(w.as_raw_handle(), 1, 1) };
}

fn doctor_potrace(rt: &std::path::Path, binary: &std::path::Path) -> (i32, Value) {
    sumi_core::testing::require_private_home();
    let o = Command::new(env!("CARGO_BIN_EXE_sumi"))
        .env("SUMI_RUNTIME_DIR", rt)
        .env("SUMI_POTRACE_BINARY", binary)
        .arg("doctor")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let check = v["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "potrace")
        .unwrap_or_else(|| panic!("no potrace check in {v}"))
        .clone();
    (o.status.code().unwrap(), check)
}

#[test]
fn doctor_reports_potrace_without_failing_when_it_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let (_, missing) = doctor_potrace(dir.path(), std::path::Path::new("/nonexistent/potrace"));
    assert_eq!(missing["ok"], false);
    assert_eq!(missing["optional"], true);
    let d = missing["detail"].as_str().unwrap();
    assert!(
        d.contains("inkscape.trace is unavailable") && d.contains("SUMI_POTRACE_BINARY"),
        "{d}"
    );

    let potrace = sumi_fake::Fake::new("fake-says-potrace");
    let (_, ok) = doctor_potrace(dir.path(), &potrace.bin);
    assert_eq!(ok["ok"], true);
    assert!(
        ok["detail"]
            .as_str()
            .unwrap()
            .contains("inkscape.trace available")
    );

    // Something that is not potrace does not count.
    let hello = sumi_fake::Fake::new("fake-says-hello-9-9");
    let (_, wrong) = doctor_potrace(dir.path(), &hello.bin);
    assert_eq!(wrong["ok"], false);
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_HOST_TESTS=1: runs GIMP and Inkscape"
)]
fn a_missing_potrace_alone_does_not_fail_doctor() {
    let dir = tempfile::tempdir().unwrap();
    let (code, _) = doctor_potrace(dir.path(), std::path::Path::new("/nonexistent/potrace"));
    assert_eq!(code, 0);
}

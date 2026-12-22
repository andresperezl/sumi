//! Daemon tests against the mock backend (and the real `sumi` binary for spawning).

use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use sumi_core::SumiResult;
use sumi_core::mock::MockFactory;
use sumi_core::runtime::{RuntimeLayout, SessionManifest, SessionState};
use sumi_daemon::client::{Client, ConnectOptions, list_sessions, stop_all};
use sumi_daemon::testing::spawn_in_thread;
use sumi_daemon::{DaemonArgs, run_daemon};
use sumi_protocol::framing::{read_frame, write_frame};
use sumi_protocol::{ErrorCode, Frame, Request, Response, SumiError};

const SESSION: &str = "t";

struct Harness {
    dir: tempfile::TempDir,
    rt: RuntimeLayout,
    factory: MockFactory,
    handle: Option<JoinHandle<SumiResult<()>>>,
}

fn args(rt: &RuntimeLayout) -> DaemonArgs {
    let mut a = DaemonArgs::new(rt.clone(), SESSION);
    a.idle_timeout = Duration::ZERO;
    a.undo_depth = 20;
    a
}

fn start_with(configure: impl FnOnce(&mut DaemonArgs)) -> Harness {
    // The daemon reports real paths; on macOS the temporary directory is a link. (On Windows the real
    // path is spelled `\\?\C:\...`, which the daemon does not report.)
    #[cfg(not(windows))]
    let dir = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    #[cfg(windows)]
    let dir = tempfile::tempdir().unwrap();
    let rt = RuntimeLayout::new(dir.path());
    let factory = MockFactory::default();
    let mut a = args(&rt);
    configure(&mut a);
    let handle = spawn_in_thread(a, Arc::new(factory.clone()));
    Harness {
        dir,
        rt,
        factory,
        handle: Some(handle),
    }
}

fn start() -> Harness {
    start_with(|_| {})
}

impl Harness {
    fn client(&self) -> Client {
        let mut o = ConnectOptions::new(self.rt.clone(), SESSION);
        o.spawn = false;
        Client::connect(&o).unwrap()
    }

    fn stop(mut self) {
        if let Ok(mut c) = Client::connect(&{
            let mut o = ConnectOptions::new(self.rt.clone(), SESSION);
            o.spawn = false;
            o
        }) {
            let _ = c.call("session.close", json!({}));
        }
        if let Some(h) = self.handle.take() {
            h.join().unwrap().unwrap();
        }
        drop(self.dir);
    }
}

fn err(r: SumiResult<Value>) -> SumiError {
    r.expect_err("expected an error")
}

fn new_gimp(c: &mut Client) {
    c.call(
        "session.new",
        json!({"backend": "gimp", "width": 8, "height": 8}),
    )
    .unwrap();
}

fn layers(c: &mut Client) -> Vec<String> {
    c.call("doc.inspect", json!({})).unwrap()["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["name"].as_str().unwrap().to_string())
        .collect()
}

fn info(c: &mut Client) -> Value {
    c.call("session.info", json!({})).unwrap()
}

fn raw_request(path: &std::path::Path, req: Value) -> (Vec<Value>, Response) {
    let mut s = sumi_core::sys::UnixStream::connect(path).unwrap();
    write_frame(&mut s, &req).unwrap();
    let mut keepalives = vec![];
    loop {
        let v = read_frame(&mut s).unwrap().unwrap();
        match Frame::classify(v.clone()).unwrap() {
            Frame::Keepalive => keepalives.push(v),
            Frame::Progress(_) => {}
            Frame::Response(r) => return (keepalives, r),
        }
    }
}

/// Whether the daemon on `path` answers a `session.ping`; false when it hangs up instead.
fn pinged(path: &std::path::Path) -> bool {
    let Ok(mut s) = sumi_core::sys::UnixStream::connect(path) else {
        return false;
    };
    let req = json!({"cmd": "session.ping", "protocol": 1});
    if write_frame(&mut s, &req).is_err() {
        return false;
    }
    matches!(read_frame(&mut s), Ok(Some(_)))
}

#[test]
fn dispatch_errors() {
    let h = start();
    let sock = h.rt.socket_path(SESSION);

    let (_, r) = raw_request(
        &sock,
        json!({"cmd": "session.ping", "params": {}, "protocol": 2}),
    );
    assert_eq!(r.error.unwrap().code, ErrorCode::ProtocolMismatch);

    let mut c = h.client();
    let e = err(c.call("gimp.layer.nwe", json!({})));
    assert_eq!(e.code, ErrorCode::UnknownCommand);
    let near = e.details["did_you_mean"].as_array().unwrap();
    assert!(near.iter().any(|n| n == "gimp.layer.new"), "{near:?}");

    let e = err(c.call("session.new", json!({"backend": "gimp"})));
    assert_eq!(e.code, ErrorCode::ValidationError);
    assert!(!e.details["errors"].as_array().unwrap().is_empty());

    let e = err(c.call("describe", json!({"command": "session.new"})));
    assert_eq!(e.code, ErrorCode::Unsupported);

    let e = err(c.call("session.open", json!({"path": "rel/a.png"})));
    assert_eq!(e.code, ErrorCode::ValidationError);

    // No document yet.
    for (cmd, params) in [
        ("gimp.layer.new", json!({"name": "a"})),
        ("doc.inspect", json!({})),
        ("render.preview", json!({})),
        ("snapshot.list", json!({})),
        ("session.save", json!({})),
        ("script.run", json!({"code": "1"})),
        ("snapshot.undo", json!({})),
    ] {
        let e = err(c.call(cmd, params));
        assert_eq!(e.code, ErrorCode::InvalidState, "{cmd}");
    }

    c.call(
        "session.new",
        json!({"backend": "inkscape", "width": 10, "height": 10}),
    )
    .unwrap();
    let e = err(c.call("gimp.layer.new", json!({"name": "a"})));
    assert_eq!(e.code, ErrorCode::Unsupported);
    h.stop();
}

#[test]
fn rounds_roll_back_and_undo() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    assert_eq!(info(&mut c)["round"], 0);
    assert_eq!(info(&mut c)["dirty"], false);

    c.call("gimp.layer.new", json!({"name": "a"})).unwrap();
    let i = info(&mut c);
    assert_eq!(
        (
            i["round"].as_u64(),
            i["dirty"].as_bool(),
            i["undo_depth"].as_u64()
        ),
        (Some(1), Some(true), Some(1))
    );
    let before = layers(&mut c);

    let e = err(c.call("gimp.layer.new", json!({"name": "a"})));
    assert_eq!(e.code, ErrorCode::AlreadyExists);
    assert_eq!(e.details["rolled_back"], true);
    assert_eq!(info(&mut c)["round"], 1);
    assert_eq!(layers(&mut c), before);

    let r = c.call("snapshot.undo", json!({})).unwrap();
    assert_eq!(r["undone"], 1);
    assert_eq!(r["round"], 0);
    assert_eq!(layers(&mut c), vec!["Background".to_string()]);

    let e = err(c.call("snapshot.undo", json!({})));
    assert_eq!(e.code, ErrorCode::InvalidState);
    h.stop();
}

#[test]
fn snapshots_and_undo_ring() {
    let h = start_with(|a| a.undo_depth = 3);
    let mut c = h.client();
    new_gimp(&mut c);
    c.call("gimp.layer.new", json!({"name": "a"})).unwrap();
    c.call("snapshot.save", json!({"name": "s1"})).unwrap();
    c.call("gimp.layer.new", json!({"name": "b"})).unwrap();

    let e = err(c.call("snapshot.save", json!({"name": "s1"})));
    assert_eq!(e.code, ErrorCode::AlreadyExists);
    c.call("snapshot.save", json!({"name": "s2"})).unwrap();
    let list = c.call("snapshot.list", json!({})).unwrap();
    let names: Vec<_> = list["snapshots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(names, ["s1", "s2"]);
    c.call("snapshot.delete", json!({"name": "s2"})).unwrap();
    assert_eq!(
        err(c.call("snapshot.restore", json!({"name": "s2"}))).code,
        ErrorCode::NotFound
    );

    let depth = info(&mut c)["undo_depth"].as_u64().unwrap();
    let r = c.call("snapshot.restore", json!({"name": "s1"})).unwrap();
    assert_eq!(r["round"], 3);
    // The history grows by one; nothing is cleared.
    assert_eq!(info(&mut c)["undo_depth"].as_u64(), Some(depth + 1));
    assert_eq!(
        layers(&mut c),
        vec!["a".to_string(), "Background".to_string()]
    );
    // The restore recorded an undo step: undo returns to the state with b.
    c.call("snapshot.undo", json!({})).unwrap();
    assert_eq!(
        layers(&mut c),
        vec!["b".to_string(), "a".to_string(), "Background".to_string()]
    );

    // Ring depth 3: run the round count past it.
    for n in 0..5 {
        c.call("gimp.layer.new", json!({"name": format!("x{n}")}))
            .unwrap();
    }
    assert_eq!(info(&mut c)["undo_depth"], 3);
    let round = info(&mut c)["round"].as_u64().unwrap();
    let r = c.call("snapshot.undo", json!({"steps": 10})).unwrap();
    assert_eq!(r["undone"], 3);
    assert_eq!(r["round"].as_u64().unwrap(), round - 3);
    assert_eq!(
        err(c.call("snapshot.undo", json!({}))).code,
        ErrorCode::InvalidState
    );
    assert_eq!(layers(&mut c).len(), 5);

    // session.open clears snapshots and history.
    let file = h.dir.path().join("x.xcf");
    std::fs::write(&file, r#"{"width":4,"height":4,"layers":["Background"]}"#).unwrap();
    c.call("session.open", json!({"path": file})).unwrap();
    let i = info(&mut c);
    assert_eq!(
        (
            i["snapshots"].as_u64(),
            i["undo_depth"].as_u64(),
            i["round"].as_u64()
        ),
        (Some(0), Some(0), Some(0))
    );
    assert_eq!(
        err(c.call("snapshot.restore", json!({"name": "s1"}))).code,
        ErrorCode::NotFound
    );
    h.stop();
}

#[test]
fn concurrent_clients_get_keepalives() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    h.factory.control.lock().unwrap().delay_next_call_ms = 2000;
    let sock = h.rt.socket_path(SESSION);

    let first = {
        let sock = sock.clone();
        std::thread::spawn(move || {
            raw_request(
                &sock,
                json!({"cmd": "session.info", "params": {}, "protocol": 1}),
            )
        })
    };
    std::thread::sleep(Duration::from_millis(300));
    let (keepalives, r) = raw_request(
        &sock,
        json!({"cmd": "session.info", "params": {}, "protocol": 1}),
    );
    assert!(r.ok, "{r:?}");
    assert!(
        keepalives.len() >= 4,
        "only {} keepalives",
        keepalives.len()
    );
    let (_, r1) = first.join().unwrap();
    assert!(r1.ok);
    assert_eq!(r.result.unwrap()["round"], 0);
    h.stop();
}

#[test]
fn crash_recovers_from_checkpoint() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    c.call("gimp.layer.new", json!({"name": "a"})).unwrap();
    std::thread::sleep(Duration::from_millis(2600));
    assert!(
        h.rt.checkpoint_path(SESSION, sumi_core::BackendKind::Gimp)
            .is_file()
    );

    h.factory.control.lock().unwrap().crash_next_call = true;
    let e = err(c.call("gimp.layer.new", json!({"name": "b"})));
    assert_eq!(e.code, ErrorCode::HostCrashed);
    assert_eq!(e.details["recovered"], true);
    assert_eq!(e.details["recovered_round"], 1);

    let i = info(&mut c);
    assert_eq!(i["recovery"]["from"], "crashed");
    assert_eq!(i["round"], 1);
    assert_eq!(i["undo_depth"], 0);
    assert_eq!(
        layers(&mut c),
        vec!["a".to_string(), "Background".to_string()]
    );
    h.stop();
}

#[test]
fn crash_without_checkpoint_goes_back_to_the_start() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    h.factory.control.lock().unwrap().crash_next_call = true;
    let e = err(c.call("gimp.layer.new", json!({"name": "b"})));
    assert_eq!(e.code, ErrorCode::HostCrashed);
    assert_eq!(e.details["recovered"], true);
    assert_eq!(e.details["recovered_round"], 0);
    assert!(e.fix_hint.as_deref().unwrap().contains("nothing was lost"));
    assert!(c.call("doc.inspect", json!({})).is_ok());
    new_gimp(&mut c);
    h.stop();
}

fn wait_finished(h: &mut Harness, secs: u64) {
    let start = Instant::now();
    while !h.handle.as_ref().unwrap().is_finished() {
        assert!(
            start.elapsed() < Duration::from_secs(secs),
            "daemon did not exit"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    h.handle.take().unwrap().join().unwrap().unwrap();
}

#[test]
fn idle_parking_and_wake() {
    let mut h = start_with(|a| a.idle_timeout = Duration::from_secs(1));
    let mut c = h.client();
    new_gimp(&mut c);
    c.call("gimp.layer.new", json!({"name": "a"})).unwrap();
    let inspect = c.call("doc.inspect", json!({})).unwrap();
    drop(c);

    wait_finished(&mut h, 6);
    let m = SessionManifest::read(&h.rt.manifest_path(SESSION)).unwrap();
    assert_eq!(m.state, SessionState::Parked);
    assert_eq!(m.round, 1);
    assert!(m.dirty);
    assert!(!h.rt.socket_path(SESSION).exists());
    assert!(!h.rt.pid_path(SESSION).exists());
    let listed = list_sessions(&h.rt);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].state, SessionState::Parked);

    h.handle = Some(spawn_in_thread(args(&h.rt), Arc::new(h.factory.clone())));
    let mut c = h.client();
    assert_eq!(c.call("doc.inspect", json!({})).unwrap(), inspect);
    let i = info(&mut c);
    assert_eq!(i["recovery"]["from"], "parked");
    assert_eq!(i["round"], 1);
    assert_eq!(i["dirty"], true);
    assert_eq!(i["undo_depth"], 0);
    h.stop();
}

#[test]
fn idle_without_document_stops() {
    let mut h = start_with(|a| a.idle_timeout = Duration::from_secs(1));
    wait_finished(&mut h, 6);
    let m = SessionManifest::read(&h.rt.manifest_path(SESSION)).unwrap();
    assert_eq!(m.state, SessionState::Stopped);
}

#[test]
fn second_daemon_is_refused() {
    let h = start();
    let started = Instant::now();
    let e = run_daemon(args(&h.rt), Arc::new(h.factory.clone())).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidState);
    assert!(started.elapsed() < Duration::from_secs(1));
    // The first daemon is untouched.
    let mut c = h.client();
    assert_eq!(c.call("session.ping", json!({})).unwrap()["pong"], true);
    h.stop();
}

#[test]
fn close_removes_files_and_save_on_close() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    let file = h.dir.path().join("out").join("a.xcf");
    c.call("session.save", json!({"path": file})).unwrap();
    assert!(file.is_file());
    assert_eq!(info(&mut c)["dirty"], false);
    c.call("gimp.layer.new", json!({"name": "a"})).unwrap();
    assert_eq!(info(&mut c)["dirty"], true);
    let r = c.call("session.close", json!({"save": true})).unwrap();
    assert_eq!(r["closed"], true);
    assert_eq!(r["saved"], file.to_string_lossy().as_ref());
    assert!(!h.rt.socket_path(SESSION).exists());
    assert!(!h.rt.pid_path(SESSION).exists());
    assert_eq!(
        SessionManifest::read(&h.rt.manifest_path(SESSION))
            .unwrap()
            .state,
        SessionState::Stopped
    );
    let mut h = h;
    h.handle.take().unwrap().join().unwrap().unwrap();
}

#[test]
fn save_rules() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    assert_eq!(
        err(c.call("session.save", json!({}))).code,
        ErrorCode::ValidationError
    );
    let png = h.dir.path().join("a.png");
    assert_eq!(
        err(c.call("session.save", json!({"path": png}))).code,
        ErrorCode::ValidationError
    );
    let xcf = h.dir.path().join("a.xcf");
    std::fs::write(&xcf, "x").unwrap();
    assert_eq!(
        err(c.call("session.save", json!({"path": xcf}))).code,
        ErrorCode::AlreadyExists
    );
    c.call("session.save", json!({"path": xcf, "overwrite": true}))
        .unwrap();
    // Saving over the current path needs no overwrite.
    c.call("session.save", json!({})).unwrap();
    h.stop();
}

#[test]
fn export_rules() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    let png = h.dir.path().join("e.png");
    let r = c.call("doc.export", json!({"path": png})).unwrap();
    assert_eq!(r["format"], "png");
    assert!(png.is_file());
    assert_eq!(
        err(c.call("doc.export", json!({"path": png}))).code,
        ErrorCode::AlreadyExists
    );
    c.call("doc.export", json!({"path": png, "overwrite": true}))
        .unwrap();
    // Options of the other backend, or of another format, are refused.
    let e = err(c.call(
        "doc.export",
        json!({"path": h.dir.path().join("f.png"), "ids": ["a"]}),
    ));
    assert_eq!(e.code, ErrorCode::ValidationError);
    let e = err(c.call(
        "doc.export",
        json!({"path": h.dir.path().join("f.png"), "quality": 50}),
    ));
    assert_eq!(e.code, ErrorCode::ValidationError);
    let e = err(c.call("doc.export", json!({"path": h.dir.path().join("f.pdf")})));
    assert_eq!(e.code, ErrorCode::ValidationError);
    let e = err(c.call("doc.export", json!({"path": h.dir.path().join("f.xyz")})));
    assert_eq!(e.code, ErrorCode::ValidationError);
    // Exporting does not dirty the session or add a round.
    assert_eq!(info(&mut c)["round"], 0);
    h.stop();
}

#[test]
fn script_run_param_validation_and_commit() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    let r = c
        .call("script.run", json!({"code": "gimp.layer.new({name:'a'})"}))
        .unwrap();
    assert_eq!(r["mutated"], true);
    assert_eq!(info(&mut c)["round"], 1);
    assert_eq!(
        err(c.call("script.run", json!({}))).code,
        ErrorCode::ValidationError
    );
    assert_eq!(
        err(c.call("script.run", json!({"code": "1", "path": "/x.js"}))).code,
        ErrorCode::ValidationError
    );
    h.stop();
}

fn engine_present(c: &mut Client) -> bool {
    match c.call("script.run", json!({"code": "return 1"})) {
        Ok(_) => true,
        Err(e) => !e.message.contains("not implemented"),
    }
}

#[test]
fn script_run_rounds() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    assert!(engine_present(&mut c));
    let root = tempfile::tempdir().unwrap();
    let root_s = root.path().to_string_lossy().to_string();

    // Throwing run: both layers rolled back, file writes restored.
    let e = err(c.call(
        "script.run",
        json!({"root": root_s, "code": "fs.write('a.txt','x'); gimp.layer.new({name:'a'}); gimp.layer.new({name:'b'}); throw new Error('boom')"}),
    ));
    assert_eq!(e.code, ErrorCode::ScriptError);
    assert_eq!(e.details["rolled_back"], true);
    assert_eq!(layers(&mut c), vec!["Background".to_string()]);
    assert!(!root.path().join("a.txt").exists());

    // Probe returns its result and leaves nothing.
    let r = c
        .call(
            "script.run",
            json!({"rollback": true, "code": "gimp.layer.new({name:'p'}); return sumi.doc.inspect({}).layers.length"}),
        )
        .unwrap();
    assert_eq!(r["result"], 2);
    assert_eq!(layers(&mut c), vec!["Background".to_string()]);
    assert_eq!(info(&mut c)["round"], 0);

    // Persistent commands are refused in probe runs.
    let e = err(c.call(
        "script.run",
        json!({"rollback": true, "root": root_s, "code": "sumi.session.save({path:'s.xcf'})"}),
    ));
    assert_eq!(e.code, ErrorCode::ScriptError);
    assert_eq!(e.details["cause"]["code"], "UNSUPPORTED");

    // A committed run, with a large result spilled to a file.
    let r = c
        .call(
            "script.run",
            json!({"code": "gimp.layer.new({name:'c'}); return 'x'.repeat(2*1024*1024)"}),
        )
        .unwrap();
    assert!(r["result"].is_null());
    assert_eq!(r["round"], 1);
    assert_eq!(r["mutated"], true);
    let f = r["result_file"].as_str().unwrap();
    assert!(std::fs::metadata(f).unwrap().len() > 2 * 1024 * 1024);

    // Read-only runs record no undo step.
    let r = c.call("script.run", json!({"code": "return 1"})).unwrap();
    assert_eq!(r["mutated"], false);
    assert_eq!(info(&mut c)["undo_depth"], 1);
    h.stop();
}

#[test]
fn preview_numbering_and_reference() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    let r = c.call("render.preview", json!({})).unwrap();
    assert!(std::path::Path::new(r["path"].as_str().unwrap()).ends_with("previews/0001.png"));
    assert!(r["stats"]["width"].is_number());
    let r = c.call("render.preview", json!({})).unwrap();
    assert!(std::path::Path::new(r["path"].as_str().unwrap()).ends_with("previews/0002.png"));
    let reference = r["path"].as_str().unwrap().to_string();
    let r = c
        .call("render.preview", json!({"reference": reference}))
        .unwrap();
    assert!(std::path::Path::new(r["path"].as_str().unwrap()).ends_with("previews/0003.png"));
    let cmp = &r["reference"];
    assert!(cmp["rmse"].is_number() && cmp["psnr"].is_number());
    assert!(std::path::Path::new(cmp["diff_path"].as_str().unwrap()).is_file());
    assert!(std::path::Path::new(cmp["path"].as_str().unwrap()).is_file());
    // Previews never add a round.
    assert_eq!(info(&mut c)["round"], 0);
    h.stop();
}

// ---- spawning the real binary

fn sumi_exe() -> PathBuf {
    static BUILD: std::sync::Once = std::sync::Once::new();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    BUILD.call_once(|| {
        let status = std::process::Command::new(std::env::var("CARGO").unwrap_or("cargo".into()))
            .args(["build", "-p", "sumi-cli"])
            .current_dir(&root)
            .status()
            .expect("cargo build -p sumi-cli");
        assert!(status.success());
    });
    target.join(format!("debug/sumi{}", std::env::consts::EXE_SUFFIX))
}

struct KillOnDrop(RuntimeLayout);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = stop_all(&self.0);
        for name in self.0.list_sessions() {
            if let Ok(s) = std::fs::read_to_string(self.0.pid_path(&name))
                && let Ok(pid) = s.trim().parse::<u32>()
            {
                sumi_core::sys::kill(pid);
            }
        }
    }
}

#[test]
fn spawn_real_daemon_once_for_concurrent_clients() {
    let exe = sumi_exe();
    let dir = tempfile::tempdir().unwrap();
    let rt = RuntimeLayout::new(dir.path());
    let _guard = KillOnDrop(rt.clone());
    let pids = Arc::new(std::sync::Mutex::new(Vec::new()));
    let connected = Arc::new(AtomicUsize::new(0));
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let (rt, exe, pids, connected) =
                (rt.clone(), exe.clone(), pids.clone(), connected.clone());
            std::thread::spawn(move || {
                let mut o = ConnectOptions::new(rt, "spawned");
                o.daemon_exe = Some(exe);
                let mut c = Client::connect(&o).unwrap();
                assert_eq!(c.call("session.ping", json!({})).unwrap()["pong"], true);
                let i = c.call("session.info", json!({})).unwrap();
                pids.lock().unwrap().push(i["daemon_pid"].as_u64().unwrap());
                connected.fetch_add(1, Ordering::SeqCst);
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(connected.load(Ordering::SeqCst), 8);
    let pids = pids.lock().unwrap().clone();
    assert!(pids.iter().all(|p| *p == pids[0]), "{pids:?}");
    let pidfile = std::fs::read_to_string(rt.pid_path("spawned")).unwrap();
    assert_eq!(pidfile.trim().parse::<u64>().unwrap(), pids[0]);
    assert!(sumi_fake::running(pids[0] as u32));

    let listed = list_sessions(&rt);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].state, SessionState::Running);
    assert_eq!(listed[0].pid, Some(pids[0] as u32));

    let mut o = ConnectOptions::new(rt.clone(), "spawned");
    o.spawn = false;
    let mut c = Client::connect(&o).unwrap();
    let r = c.call("session.close", json!({})).unwrap();
    assert_eq!(r["closed"], true);
    assert!(!rt.socket_path("spawned").exists());
    assert!(!rt.pid_path("spawned").exists());
    assert_eq!(
        SessionManifest::read(&rt.manifest_path("spawned"))
            .unwrap()
            .state,
        SessionState::Stopped
    );
    assert_eq!(list_sessions(&rt)[0].state, SessionState::Stopped);
    // The process exits shortly after replying.
    let start = Instant::now();
    while sumi_fake::running(pids[0] as u32) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "daemon still running"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    // A stopped session is spawned again by the next connect; stop_all closes it.
    let mut o = ConnectOptions::new(rt.clone(), "spawned");
    o.daemon_exe = Some(exe);
    let mut c = Client::connect(&o).unwrap();
    c.call("session.ping", json!({})).unwrap();
    assert_eq!(stop_all(&rt).unwrap(), vec!["spawned".to_string()]);
    assert!(!rt.socket_path("spawned").exists());
}

#[test]
fn connect_without_spawn_reports_missing_session() {
    let dir = tempfile::tempdir().unwrap();
    let mut o = ConnectOptions::new(RuntimeLayout::new(dir.path()), "none");
    o.spawn = false;
    assert_eq!(Client::connect(&o).err().unwrap().code, ErrorCode::NotFound);
}

#[allow(dead_code)]
fn _unused(_: Request) {}

#[test]
#[cfg_attr(
    windows,
    ignore = "Windows has no SIGTERM: a daemon is stopped by request only"
)]
fn sigterm_stops_the_daemon_cleanly() {
    let exe = sumi_exe();
    let dir = tempfile::tempdir().unwrap();
    let rt = RuntimeLayout::new(dir.path());
    let _guard = KillOnDrop(rt.clone());
    let mut o = ConnectOptions::new(rt.clone(), "term");
    o.daemon_exe = Some(exe);
    let mut c = Client::connect(&o).unwrap();
    let pid: i32 = c.call("session.info", json!({})).unwrap()["daemon_pid"]
        .as_u64()
        .unwrap() as i32;
    drop(c);
    #[cfg(unix)]
    unsafe {
        libc::kill(pid, libc::SIGTERM)
    };
    #[cfg(not(unix))]
    let _ = pid;
    let start = Instant::now();
    while rt.socket_path("term").exists() || rt.pid_path("term").exists() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "daemon ignored SIGTERM"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        SessionManifest::read(&rt.manifest_path("term"))
            .unwrap()
            .state,
        SessionState::Stopped
    );
}

// ---- defects found while drawing the logo

#[test]
fn catalogue_commands_work_without_a_document() {
    let h = start();
    let mut c = h.client();
    let r = c.call("gimp.filter.list", json!({})).unwrap();
    assert_eq!(r["mock"], true, "{r}");
    c.call("gimp.pdb.describe", json!({"procedure": "x"}))
        .unwrap();
    c.call("inkscape.action.list", json!({})).unwrap();
    let e = err(c.call("gimp.layer.new", json!({"name": "a"})));
    assert_eq!(e.code, ErrorCode::InvalidState);
    assert!(
        e.message
            .contains("gimp.layer.new needs an open gimp document"),
        "{}",
        e.message
    );
    assert!(e.fix_hint.unwrap().contains("session.new --backend gimp"));
    // Still no document: session.info reports none.
    assert!(info(&mut c)["doc"].is_null());
    h.stop();
}

#[test]
fn preview_overwrite() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    let p = h.dir.path().join("p.png");
    let p_s = p.to_string_lossy().to_string();
    c.call("render.preview", json!({"path": p_s})).unwrap();
    assert_eq!(
        err(c.call("render.preview", json!({"path": p_s}))).code,
        ErrorCode::AlreadyExists
    );
    c.call("render.preview", json!({"path": p_s, "overwrite": true}))
        .unwrap();
    h.stop();
}

#[test]
fn ping_does_not_postpone_parking() {
    let mut h = start_with(|a| a.idle_timeout = Duration::from_secs(2));
    let mut c = h.client();
    new_gimp(&mut c);
    drop(c);
    let start = Instant::now();
    let sock = h.rt.socket_path(SESSION);
    while sumi_daemon::testing::wait_for_socket(&sock, Duration::from_millis(10)) {
        // What session.list does to every daemon. One that parks in this moment closes the
        // connection without an answer, as it does for any request not yet taken.
        if !pinged(&sock) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "pings kept the session alive"
        );
        std::thread::sleep(Duration::from_millis(300));
    }
    wait_finished(&mut h, 6);
    let m = SessionManifest::read(&h.rt.manifest_path(SESSION)).unwrap();
    assert_eq!(m.state, SessionState::Parked);
}

#[test]
fn respawn_right_after_close_and_long_runtime_dirs() {
    let exe = sumi_exe();
    let dir = tempfile::tempdir().unwrap();
    // Deep enough that daemon.sock is over the Unix socket path limit. Windows refuses such
    // paths with a hint instead (`long_socket_paths_are_refused_with_a_hint`).
    let deep = match cfg!(windows) {
        true => dir.path().to_path_buf(),
        false => dir.path().join("r".repeat(70)).join("s".repeat(20)),
    };
    std::fs::create_dir_all(&deep).unwrap();
    let rt = RuntimeLayout::new(&deep);
    let _guard = KillOnDrop(rt.clone());
    let name = "a-rather-long-session-name";
    assert!(cfg!(windows) || rt.socket_path(name).as_os_str().len() > 108);
    for _ in 0..5 {
        let mut o = ConnectOptions::new(rt.clone(), name);
        o.daemon_exe = Some(exe.clone());
        let mut c = Client::connect(&o).unwrap();
        assert_eq!(c.call("session.ping", json!({})).unwrap()["pong"], true);
        // Closing and immediately reconnecting used to race the old daemon's lock.
        assert_eq!(stop_all(&rt).unwrap(), vec![name.to_string()]);
    }
    let (shown, hidden) = sumi_daemon::client::visible_sessions(&rt, false);
    assert!(shown.is_empty() && hidden == 1, "{shown:?}");
    assert_eq!(sumi_daemon::client::visible_sessions(&rt, true).0.len(), 1);
}

#[test]
fn a_failed_round_puts_back_what_it_exported_and_saved() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    let root = tempfile::tempdir().unwrap();
    let old = root.path().join("old.png");
    let big = vec![7u8; 3 << 20];
    std::fs::write(&old, &big).unwrap();
    let e = err(c.call(
        "script.run",
        json!({"root": root.path(), "code": "gimp.layer.new({name:'a'}); sumi.doc.export({path:'new/exp.png'}); sumi.doc.export({path:'old.png', overwrite:true}); sumi.session.save({path:'s.xcf'}); throw new Error('boom')"}),
    ));
    assert_eq!(e.code, ErrorCode::ScriptError, "{e:?}");
    assert_eq!(
        e.details["files_restored"].as_array().unwrap().len(),
        3,
        "{e:?}"
    );
    assert!(!root.path().join("new").exists());
    assert!(!root.path().join("s.xcf").exists());
    assert_eq!(std::fs::read(&old).unwrap(), big);
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);

    c.call("gimp.layer.new", json!({"name": "b"})).unwrap();
    err(c.call(
        "script.run",
        json!({"root": root.path(), "code": "sumi.session.save({path:'s.xcf'}); throw 1"}),
    ));
    assert_eq!(info(&mut c)["dirty"], true);

    let r = c
        .call(
            "script.run",
            json!({"root": root.path(), "code": "sumi.doc.export({path:'new/exp.png'})"}),
        )
        .unwrap();
    assert!(r["post"].is_null());
    assert!(root.path().join("new/exp.png").is_file());
    h.stop();
}

#[test]
fn a_crash_the_script_caught_still_puts_files_back() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    let root = tempfile::tempdir().unwrap();
    let e = {
        let f = h.factory.clone();
        let go = root.path().join("go");
        let t = std::thread::spawn(move || {
            while !go.exists() {
                std::thread::sleep(Duration::from_millis(2));
            }
            f.control.lock().unwrap().crash_next_call = true;
        });
        let e = err(c.call(
            "script.run",
            json!({"root": root.path(), "code": "fs.write('go','x'); for (let i=0;i<1e6;i++) { try { gimp.layer.new({name:'a'+i}) } catch (e) { return 'caught' } }"}),
        ));
        t.join().unwrap();
        e
    };
    assert_eq!(e.code, ErrorCode::HostCrashed);
    assert_eq!(
        e.details["files_restored"].as_array().unwrap().len(),
        1,
        "{e:?}"
    );
    assert!(!root.path().join("go").exists());
    h.stop();
}

#[test]
fn a_checkpoint_that_does_not_load_is_kept() {
    let h = start();
    let mut c = h.client();
    let crash = |fails: u32| {
        let mut k = h.factory.control.lock().unwrap();
        k.crash_next_call = true;
        k.fail_recover = fails;
    };
    new_gimp(&mut c);
    c.call("gimp.layer.new", json!({"name": "a"})).unwrap();
    std::thread::sleep(Duration::from_millis(2600));

    // One more death while loading is handled on the spot.
    crash(1);
    let e = err(c.call("gimp.layer.new", json!({"name": "b"})));
    assert_eq!(e.details["recovered"], true, "{e:?}");

    crash(3);
    let e = err(c.call("gimp.layer.new", json!({"name": "b"})));
    assert_eq!(e.details["recovered"], false);
    assert_eq!(e.details["lost_rounds"], 0, "the kept checkpoint has it");
    let ckpt = h.rt.checkpoint_path(SESSION, sumi_core::BackendKind::Gimp);
    assert!(
        e.fix_hint
            .as_deref()
            .unwrap()
            .contains(ckpt.to_str().unwrap()),
        "{e:?}"
    );
    assert_eq!(layers(&mut c).len(), 2, "the next command tries again");
    assert_eq!(info(&mut c)["dirty"], true);

    let mut kept = Vec::new();
    for i in 0..2 {
        c.call("gimp.layer.new", json!({"name": format!("k{i}")}))
            .unwrap();
        std::thread::sleep(Duration::from_millis(2600));
        crash(3);
        err(c.call("gimp.layer.new", json!({"name": "b"})));
        let r = c
            .call(
                "session.new",
                json!({"backend": "gimp", "width": 64, "height": 48}),
            )
            .unwrap();
        let p = PathBuf::from(r["unrestored"].as_str().unwrap());
        kept.push((std::fs::read(&p).unwrap(), p));
    }
    assert_ne!(kept[0].1, kept[1].1);
    assert!(String::from_utf8_lossy(&kept[0].0).contains("\"a\""));

    // Not by a new daemon for the same name either.
    c.call("session.close", json!({})).unwrap();
    let mut h = h;
    wait_finished(&mut h, 6);
    h.handle = Some(spawn_in_thread(args(&h.rt), Arc::new(h.factory.clone())));
    let mut c = h.client();
    new_gimp(&mut c);
    for (bytes, p) in &kept {
        assert_eq!(&std::fs::read(p).unwrap(), bytes);
    }
    h.stop();
}

#[test]
fn export_options_inkscape_would_ignore_are_refused() {
    let h = start();
    let mut c = h.client();
    c.call(
        "session.new",
        json!({"backend": "inkscape", "width": 8, "height": 8}),
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut ex = |name: &str, more: Value| {
        let mut p = json!({"path": dir.path().join(name)});
        p.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        c.call("doc.export", p)
    };
    for (name, more) in [
        ("a.pdf", json!({"area": "drawing"})),
        ("a.svg", json!({"area": "drawing"})),
        ("a.pdf", json!({"ids": ["r"]})),
        ("a.eps", json!({"ids": ["r"], "id_only": true})),
    ] {
        let e = err(ex(name, more));
        assert_eq!(e.code, ErrorCode::ValidationError, "{name}: {e:?}");
    }
    ex("a.pdf", json!({"area": "page"})).unwrap();
    ex("b.pdf", json!({"ids": ["r"], "id_only": true})).unwrap();
    h.stop();
}

#[test]
fn a_crash_before_the_first_checkpoint_reopens_the_saved_file() {
    let h = start();
    let mut c = h.client();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.xcf");
    new_gimp(&mut c);
    c.call("gimp.layer.new", json!({"name": "kept"})).unwrap();
    c.call("session.save", json!({"path": file})).unwrap();
    {
        let mut k = h.factory.control.lock().unwrap();
        k.crash_next_call = true;
        k.fail_recover = 1;
    }
    let e = err(c.call("gimp.layer.new", json!({"name": "b"})));
    assert_eq!(e.details["recovered_round"], 1, "{e:?}");
    assert_eq!(e.details["lost_rounds"], 0);
    let hint = e.fix_hint.unwrap();
    assert!(hint.contains(file.to_str().unwrap()), "{hint}");
    assert!(layers(&mut c).contains(&"kept".to_string()));
    assert_eq!(info(&mut c)["recovery"]["file"], json!(file));

    let e = err(c.call("snapshot.undo", json!({})));
    assert!(e.fix_hint.unwrap().contains("restored after a crash"));
    h.stop();
}

#[test]
fn steady_work_is_checkpointed() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    let t = std::time::Instant::now();
    for i in 0.. {
        if t.elapsed() > Duration::from_secs(5) {
            break;
        }
        c.call("gimp.layer.new", json!({"name": format!("l{i}")}))
            .unwrap();
        std::thread::sleep(Duration::from_millis(250));
    }
    h.factory.control.lock().unwrap().crash_next_call = true;
    let e = err(c.call("gimp.layer.new", json!({"name": "b"})));
    let lost = e.details["lost_rounds"].as_u64().unwrap();
    assert!((0..=10).contains(&lost), "{e:?}");
    assert!(e.details["recovered_round"].as_u64().unwrap() >= 8, "{e:?}");
    h.stop();
}

#[test]
fn stop_all_leaves_parked_sessions_their_document() {
    let mut h = start_with(|a| a.idle_timeout = Duration::from_millis(600));
    let mut c = h.client();
    new_gimp(&mut c);
    c.call("gimp.layer.new", json!({"name": "a"})).unwrap();
    drop(c);
    wait_finished(&mut h, 10);
    assert!(stop_all(&h.rt).unwrap().is_empty());
    let l = list_sessions(&h.rt);
    assert_eq!(l[0].state, SessionState::Parked);
    assert!(l[0].recoverable);
}

#[test]
fn rounds_issued_back_to_back_survive_a_crash() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    for n in ["a", "b", "c"] {
        c.call("gimp.layer.new", json!({"name": n})).unwrap();
    }
    h.factory.control.lock().unwrap().crash_next_call = true;
    let e = err(c.call("script.run", json!({"code": "gimp.layer.new({name: 'd'})"})));
    assert_eq!(e.details["recovered_round"], 3, "{e:?}");
    assert_eq!(e.details["lost_rounds"], 0);
    assert_eq!(layers(&mut c), ["c", "b", "a", "Background"]);
    h.stop();
}

#[test]
fn a_refused_strict_open_keeps_the_other_backends_document() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    let bad = h.dir.path().join("bad.svg");
    std::fs::write(&bad, [0xff, 0xfe, 0x00]).unwrap();
    err(c.call("session.open", json!({"path": bad, "strict": true})));
    assert_eq!(info(&mut c)["backend"], "gimp");
    assert_eq!(layers(&mut c), ["Background"]);
    let good = h.dir.path().join("good.svg");
    std::fs::write(&good, "<svg/>").unwrap();
    c.call("session.open", json!({"path": good, "strict": true}))
        .unwrap();
    assert_eq!(info(&mut c)["backend"], "inkscape");
    h.stop();
}

#[test]
fn a_failed_checkpoint_is_written_again_before_parking() {
    let mut h = start_with(|a| a.idle_timeout = Duration::from_secs(5));
    let mut c = h.client();
    new_gimp(&mut c);
    c.call("gimp.layer.new", json!({"name": "a"})).unwrap();
    std::thread::sleep(Duration::from_millis(2600));
    let fin = h.rt.checkpoint_path(SESSION, sumi_core::BackendKind::Gimp);
    let before = std::fs::read(&fin).unwrap();

    // A directory in its place makes the next checkpoint fail.
    let blocker = fin.with_file_name("checkpoint-new.xcf");
    std::fs::create_dir(&blocker).unwrap();
    c.call("gimp.layer.new", json!({"name": "b"})).unwrap();
    std::thread::sleep(Duration::from_millis(2600));
    assert_eq!(std::fs::read(&fin).unwrap(), before);
    std::fs::remove_dir(&blocker).unwrap();
    drop(c);

    wait_finished(&mut h, 8);
    h.handle = Some(spawn_in_thread(args(&h.rt), Arc::new(h.factory.clone())));
    let mut c = h.client();
    assert_eq!(layers(&mut c), ["b", "a", "Background"]);
    h.stop();
}

#[test]
fn closing_a_sleeping_session_keeps_a_checkpoint_that_did_not_load() {
    let mut h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    c.call("session.close", json!({})).unwrap();
    wait_finished(&mut h, 6);
    let (file, ckpt) = (
        h.rt.manifest_path(SESSION),
        h.rt.checkpoint_path(SESSION, sumi_core::BackendKind::Gimp),
    );
    let mut m = SessionManifest::read(&file).unwrap();
    std::fs::write(&ckpt, "work").unwrap();
    (m.checkpoint, m.unrestored) = (Some(ckpt.clone()), true);
    m.write_atomic(&file).unwrap();
    let r = sumi_daemon::client::close(&h.rt, SESSION, json!({})).unwrap();
    assert!(!ckpt.exists());
    assert_eq!(
        std::fs::read(r["unrestored"].as_str().unwrap()).unwrap(),
        b"work"
    );
}

#[test]
fn a_save_that_is_rolled_back_does_not_claim_the_file() {
    let h = start();
    let mut c = h.client();
    let file = h.dir.path().join("mine.xcf");
    std::fs::write(&file, "IMPORTANT").unwrap();
    new_gimp(&mut c);
    let script = |then: &str| {
        json!({"root": h.dir.path(), "code":
            format!("sumi.session.save({{path: 'mine.xcf', overwrite: true}}); {then}")})
    };
    let e = err(c.call("script.run", script("throw new Error('boom')")));
    assert_eq!(e.details["rolled_back"], true);
    assert_eq!(std::fs::read(&file).unwrap(), b"IMPORTANT");
    assert_eq!(info(&mut c)["doc"]["path"], Value::Null);
    let e = err(c.call("session.save", json!({})));
    assert_eq!(e.code, ErrorCode::ValidationError);
    assert_eq!(std::fs::read(&file).unwrap(), b"IMPORTANT");

    // One that went through stays.
    c.call("script.run", script("return 1")).unwrap();
    let other = h.dir.path().join("other.xcf");
    let e = err(c.call(
        "script.run",
        json!({"root": h.dir.path(), "code": "sumi.session.save({path: 'other.xcf'}); throw new Error('boom')"}),
    ));
    assert_eq!(e.details["rolled_back"], true);
    assert!(!other.exists());
    assert_eq!(
        info(&mut c)["doc"]["path"],
        json!(sumi_core::paths::canonical(&file).unwrap())
    );
    h.stop();
}

// ---- a document older than the one last answered is never continued on silently

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(8), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Once, before anything else is done, and then the command works.
fn told_once(c: &mut Client, lost: u64) -> SumiError {
    let before = info(c);
    assert_eq!(before["notice"]["details"]["lost_rounds"], lost, "{before}");
    let e = err(c.call("gimp.layer.new", json!({"name": "after"})));
    assert_eq!(e.code, ErrorCode::HostCrashed, "{e:?}");
    assert_eq!(e.details["executed"], false, "{e:?}");
    assert_eq!(e.details["lost_rounds"], lost, "{e:?}");
    assert!(!e.retryable);
    c.call("gimp.layer.new", json!({"name": "after"})).unwrap();
    assert!(info(c)["notice"].is_null());
    e
}

#[test]
fn a_host_that_dies_writing_a_checkpoint_is_told_about_by_the_next_command() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    c.call("gimp.layer.new", json!({"name": "a"})).unwrap();
    std::thread::sleep(Duration::from_millis(2600));
    for (i, name) in ["b", "c"].iter().enumerate() {
        c.call("gimp.layer.new", json!({"name": name})).unwrap();
        if i == 1 {
            h.factory.control.lock().unwrap().crash_next_checkpoint = true;
        }
    }
    wait_for("no checkpoint was tried", || {
        !h.factory.control.lock().unwrap().crash_next_checkpoint
    });
    let e = told_once(&mut c, 1);
    assert_eq!(e.details["recovered_round"], 2, "{e:?}");
    assert_eq!(layers(&mut c), ["after", "b", "a", "Background"]);
    h.stop();
}

#[test]
fn an_answer_that_reached_nobody_is_given_again() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    c.call("gimp.layer.new", json!({"name": "a"})).unwrap();
    c.call("snapshot.save", json!({"name": "n"})).unwrap();
    {
        let mut k = h.factory.control.lock().unwrap();
        (k.crash_next_call, k.delay_next_call_ms) = (true, 400);
    }
    {
        let mut s = sumi_core::sys::UnixStream::connect(h.rt.socket_path(SESSION)).unwrap();
        write_frame(
            &mut s,
            &Request::new("gimp.layer.new", json!({"name": "b"})),
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(600));
    let e = told_once(&mut c, 0);
    assert!(e.fix_hint.unwrap().contains("1 named snapshot(s) are gone"));
    h.stop();
}

#[cfg(target_os = "linux")]
fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
    let st = std::process::Command::new("cp")
        .args(["-a", "--no-target-directory"])
        .args([from.as_os_str(), to.as_os_str()])
        .status()
        .unwrap();
    assert!(st.success());
}

/// BSD cp has no `--no-target-directory`; `from/.` into an existing directory is the same.
#[cfg(all(unix, not(target_os = "linux")))]
fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    let mut source = from.as_os_str().to_owned();
    source.push("/.");
    let st = std::process::Command::new("cp")
        .arg("-a")
        .args([source.as_os_str(), to.as_os_str()])
        .status()
        .unwrap();
    assert!(st.success());
}

/// Sockets and the lock the live daemon holds are not copied: a killed daemon leaves neither to read.
#[cfg(not(unix))]
fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.extension().is_some_and(|x| x == "sock" || x == "lock") {
            continue;
        }
        if e.file_type().unwrap().is_dir() {
            copy_tree(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap();
        }
    }
}

/// A daemon killed at this moment leaves exactly what is on disk now.
fn killed_now(h: &Harness) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&h.rt.root, dir.path());
    let rt = RuntimeLayout::new(dir.path());
    let text = std::fs::read_to_string(rt.manifest_path(SESSION)).unwrap();
    let text = text.replace(h.rt.root.to_str().unwrap(), dir.path().to_str().unwrap());
    std::fs::write(rt.manifest_path(SESSION), text).unwrap();
    let _ = std::fs::remove_file(rt.socket_path(SESSION));
    Harness {
        handle: Some(spawn_in_thread(args(&rt), Arc::new(h.factory.clone()))),
        factory: h.factory.clone(),
        dir,
        rt,
    }
}

#[test]
fn a_killed_daemon_is_told_about_with_what_is_gone() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    for n in ["a", "b", "c"] {
        c.call("gimp.layer.new", json!({"name": n})).unwrap();
    }
    c.call("snapshot.undo", json!({})).unwrap();
    // Written before the third round, so that and its undo are not on disk.
    let k = killed_now(&h);
    let mut kc = k.client();
    let e = told_once(&mut kc, 2);
    assert_eq!(layers(&mut kc), ["after", "b", "a", "Background"], "{e:?}");
    k.stop();

    std::thread::sleep(Duration::from_millis(2600));
    // All of it is on disk: nothing to say.
    let k = killed_now(&h);
    assert_eq!(layers(&mut k.client()), ["b", "a", "Background"]);
    k.stop();

    c.call("gimp.layer.new", json!({"name": "d"})).unwrap();
    c.call("snapshot.save", json!({"name": "n"})).unwrap();
    let k = killed_now(&h);
    let mut kc = k.client();
    // Dies again before anybody asked: the sum stays.
    let k2 = killed_now(&k);
    let e = told_once(&mut k2.client(), 1);
    assert_eq!(e.details["lost_snapshots"], 1, "{e:?}");
    k2.stop();
    // Closing without saving would delete what is left, so that has to wait too.
    let e = err(kc.call("session.close", json!({})));
    assert_eq!(e.details["executed"], false);
    k.stop();
    h.stop();
}

#[test]
fn a_daemon_that_dies_restoring_does_not_forget_the_checkpoint() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    c.call("gimp.layer.new", json!({"name": "a"})).unwrap();
    std::thread::sleep(Duration::from_millis(2600));
    h.factory.control.lock().unwrap().delay_recover_ms = 1500;
    let k = killed_now(&h);
    std::thread::sleep(Duration::from_millis(500));
    let k2 = killed_now(&k);
    assert_eq!(layers(&mut k2.client()), ["a", "Background"]);
    h.factory.control.lock().unwrap().delay_recover_ms = 0;
    for x in [k2, k, h] {
        x.stop();
    }
}

#[test]
fn files_of_a_script_whose_daemon_died_are_put_back() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("old"), "original").unwrap();
    h.factory.control.lock().unwrap().delay_next_call_ms = 0;
    let t = {
        let (mut c, root) = (h.client(), root.path().to_path_buf());
        std::thread::spawn(move || {
            c.call(
                "script.run",
                json!({"root": root, "code": "fs.write('old','changed'); fs.write('new','x'); for (let i=0;i<40;i++) { gimp.layer.new({name:'a'+i}); sumi.doc.inspect({}); const t=Date.now(); while (Date.now()-t<50); }"}),
            )
        })
    };
    wait_for("the script did not write", || {
        root.path().join("new").exists()
    });
    // The original daemon is stopped from settling its own journal first.
    let k = killed_now(&h);
    k.client().call("session.ping", json!({})).unwrap();
    layers(&mut k.client());
    assert_eq!(std::fs::read(root.path().join("old")).unwrap(), b"original");
    assert!(!root.path().join("new").exists());
    t.join().unwrap().unwrap();
    k.stop();
    h.stop();
}

#[test]
fn named_snapshots_survive_parking() {
    let mut h = start_with(|a| a.idle_timeout = Duration::from_millis(700));
    let mut c = h.client();
    new_gimp(&mut c);
    c.call("gimp.layer.new", json!({"name": "a"})).unwrap();
    c.call("snapshot.save", json!({"name": "one"})).unwrap();
    c.call("gimp.layer.new", json!({"name": "b"})).unwrap();
    drop(c);
    wait_finished(&mut h, 6);
    h.handle = Some(spawn_in_thread(args(&h.rt), Arc::new(h.factory.clone())));
    c = h.client();
    let l = c.call("snapshot.list", json!({})).unwrap();
    assert_eq!(l["snapshots"][0]["name"], "one", "{l}");
    c.call("snapshot.restore", json!({"name": "one"})).unwrap();
    assert_eq!(layers(&mut c), ["a", "Background"]);
    c.call("snapshot.delete", json!({"name": "one"})).unwrap();
    info(&mut c);
    let left = std::fs::read_dir(h.rt.session_dir(SESSION))
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("named-")
        })
        .count();
    assert_eq!(left, 0);
    h.stop();
}

#[test]
fn a_round_that_grew_the_document_too_far_to_be_written_fails_itself() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    h.factory.control.lock().unwrap().document_bytes = 100 << 20;
    c.call("gimp.layer.new", json!({"name": "a"})).unwrap();
    {
        let mut k = h.factory.control.lock().unwrap();
        (k.document_bytes, k.crash_next_checkpoint) = (400 << 20, true);
    }
    let e = c.call("gimp.layer.new", json!({"name": "b"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::HostCrashed, "{e:?}");
    assert_eq!(e.details["executed"], true, "{e:?}");
    assert_eq!(e.details["lost_rounds"], 1, "{e:?}");
    assert!(
        e.message.starts_with("gimp.layer.new was done, but then"),
        "{}",
        e.message
    );
    assert!(info(&mut c)["notice"].is_null(), "said once");
    assert_eq!(layers(&mut c), ["a", "Background"]);
    h.stop();
}

#[test]
fn a_script_result_splits_memory_like_session_info() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    h.factory.control.lock().unwrap().document_bytes = 5 << 20;
    let r = c
        .call("script.run", json!({"code": "gimp.layer.new({name:'a'})"}))
        .unwrap();
    let m = &r["memory"];
    assert_eq!(m["document_bytes"], 5 << 20, "{m}");
    for k in ["undo_bytes", "snapshot_bytes", "session_bytes"] {
        assert!(m[k].is_u64(), "{k}: {m}");
    }
    h.stop();
}

#[test]
fn a_file_put_back_after_a_crash_is_not_the_documents_path() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    let root = tempfile::tempdir().unwrap();
    let mine = root.path().join("mine.xcf");
    std::fs::write(&mine, b"the user's own").unwrap();
    let f = h.factory.clone();
    let go = root.path().join("go");
    let t = std::thread::spawn(move || {
        while !go.exists() {
            std::thread::sleep(Duration::from_millis(2));
        }
        f.control.lock().unwrap().crash_next_call = true;
    });
    let e = err(c.call(
        "script.run",
        json!({"root": root.path(), "code": "sumi.session.save({path:'mine.xcf', overwrite:true}); fs.write('go','x'); for (let i=0;i<1e6;i++) gimp.layer.new({name:'a'+i})"}),
    ));
    t.join().unwrap();
    assert_eq!(e.code, ErrorCode::HostCrashed, "{e:?}");
    assert_eq!(std::fs::read(&mine).unwrap(), b"the user's own");
    let _ = c.call("session.info", json!({}));
    assert!(info(&mut c)["path"].is_null(), "{}", info(&mut c));
    let _ = c.call("session.save", json!({}));
    assert_eq!(std::fs::read(&mine).unwrap(), b"the user's own");
    h.stop();
}

#[test]
fn a_failed_open_in_the_other_program_keeps_the_document() {
    let h = start();
    let mut c = h.client();
    new_gimp(&mut c);
    c.call("gimp.layer.new", json!({"name": "kept"})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.svg");
    std::fs::write(&bad, [0xff, 0xfe, 0x00]).unwrap();
    err(c.call("session.open", json!({"path": bad})));
    assert!(layers(&mut c).contains(&"kept".to_string()));
    assert_eq!(info(&mut c)["backend"], "gimp");
    h.stop();
}

#[test]
fn a_command_that_discards_tells_of_a_host_that_died_unseen_first() {
    for cmd in ["session.new", "session.close"] {
        let h = start();
        let mut c = h.client();
        new_gimp(&mut c);
        c.call("gimp.layer.new", json!({"name": "a"})).unwrap();
        std::thread::sleep(Duration::from_millis(2600));
        {
            let mut k = h.factory.control.lock().unwrap();
            k.die_unseen = true;
            k.fail_recover = 3;
        }
        let params = if cmd == "session.new" {
            json!({"backend": "gimp", "width": 8, "height": 8})
        } else {
            json!({})
        };
        let e = err(c.call(cmd, params.clone()));
        assert_eq!(e.code, ErrorCode::HostCrashed, "{cmd}: {e:?}");
        let ckpt = PathBuf::from(e.details["checkpoint"].as_str().unwrap());
        assert!(ckpt.is_file(), "{cmd}: {e:?}");
        assert!(e.fix_hint.unwrap().contains(ckpt.to_str().unwrap()));
        let r = c.call(cmd, params).unwrap();
        let kept = PathBuf::from(
            r["unrestored"]
                .as_str()
                .unwrap_or_else(|| panic!("{cmd}: {r}")),
        );
        assert!(kept.is_file(), "{cmd}: {r}");
        h.stop();
    }
}

#[test]
fn each_client_that_lost_a_round_is_told_once() {
    let h = start();
    let mut a = h.client();
    let mut b = h.client();
    let mut quiet = h.client();
    (a.name, b.name) = (Some("A".into()), Some("B".into()));
    new_gimp(&mut a);
    std::thread::sleep(Duration::from_millis(2600));
    a.call("gimp.layer.new", json!({"name": "a1"})).unwrap();
    b.call("gimp.layer.new", json!({"name": "b1"})).unwrap();
    h.factory.control.lock().unwrap().crash_next_checkpoint = true;
    let e = err(a.call("gimp.layer.new", json!({"name": "a2"})));
    assert_eq!(e.code, ErrorCode::HostCrashed);
    assert_eq!(e.details["lost_rounds"], 1, "B's round: {e:?}");

    // B made one of the lost rounds; a client that made none hears nothing.
    quiet.call("doc.inspect", json!({})).unwrap();
    assert!(b.call("session.info", json!({})).unwrap()["notice"].is_object());
    let e = err(b.call("doc.inspect", json!({})));
    assert_eq!(e.code, ErrorCode::HostCrashed, "{e:?}");
    assert!(e.message.contains("did not run"), "{e:?}");
    b.call("doc.inspect", json!({})).unwrap();
    a.call("doc.inspect", json!({})).unwrap();
    h.stop();
}

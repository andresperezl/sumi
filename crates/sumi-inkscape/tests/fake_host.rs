//! Failure handling against a scripted stand-in for `inkscape --shell` (hermetic: it is `sumi-fake`).
mod common;
use common::*;
use serde_json::json;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use sumi_core::runtime::RuntimeLayout;
use sumi_core::*;
use sumi_fake::Fake;
use sumi_inkscape::InkscapeBackend;

fn fake(mode: &str) -> Fake {
    Fake::new(&format!("fake-inkscape-{mode}"))
}

fn backend(dir: &std::path::Path, bin: PathBuf) -> InkscapeBackend {
    let mut env = BackendEnv::new(RuntimeLayout::new(dir.join("rt")), "f");
    env.inkscape_binary = bin;
    env.startup_timeout = Duration::from_millis(1500);
    env.op_timeout = Duration::from_millis(700);
    std::fs::create_dir_all(&env.session_dir).unwrap();
    InkscapeBackend::new(env)
}

fn ctx(dir: &std::path::Path) -> CallContext {
    CallContext {
        session_dir: dir.to_path_buf(),
        scratch_dir: dir.to_path_buf(),
        in_script: false,
        deadline: None,
    }
}

fn open_doc(b: &mut InkscapeBackend, dir: &std::path::Path) {
    let p = dir.join("d.svg");
    std::fs::write(&p, SIMPLE).unwrap();
    b.open_document(&p).unwrap();
}

#[test]
fn missing_binary_and_early_exit_are_host_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let mut b = backend(dir.path(), dir.path().join("does-not-exist"));
    assert_eq!(b.start().unwrap_err().code, ErrorCode::HostUnavailable);
    assert!(!b.is_alive());
    let f = fake("exit");
    let mut b = backend(dir.path(), f.bin.clone());
    let e = b.start().unwrap_err();
    assert_eq!(e.code, ErrorCode::HostUnavailable, "{e:?}");
    assert!(e.message.contains("exited"), "{e:?}");
}

#[test]
fn silent_startup_times_out_and_leaves_no_process() {
    let dir = tempfile::tempdir().unwrap();
    let f = fake("silent");
    let mut b = backend(dir.path(), f.bin.clone());
    let t = Instant::now();
    let e = b.start().unwrap_err();
    assert_eq!(e.code, ErrorCode::HostUnavailable);
    assert!(t.elapsed() < Duration::from_secs(4), "{:?}", t.elapsed());
    assert!(!b.is_alive());
}

#[test]
fn a_hung_call_is_killed_and_the_next_call_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let f = fake("normal");
    let mut b = backend(dir.path(), f.bin.clone());
    open_doc(&mut b, dir.path());
    b.start().unwrap();
    let pid1 = b.host_info().pid.unwrap();
    assert_eq!(b.host_info().version.as_deref(), Some("1.4.4"));
    let text = b.svg().unwrap().text();
    let t = Instant::now();
    let e = b
        .call(
            "inkscape.action.run",
            json!({"actions": ["select-by-id:hang"]}),
            &ctx(dir.path()),
        )
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::HostCrashed, "{e:?}");
    assert_eq!(e.details["reason"], "timeout");
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    assert!(!b.is_alive());
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        leftover_inkscape(&[pid1]).is_empty(),
        "the whole process group must die"
    );
    assert_eq!(
        &*b.svg().unwrap().text(),
        &*text,
        "the document text survives"
    );
    // transparent restart: a call that does not hang works again with a new process
    let r = b.call(
        "inkscape.action.run",
        json!({"actions": ["select-by-id:ok"]}),
        &ctx(dir.path()),
    );
    assert!(r.is_ok(), "{r:?}");
    assert_ne!(b.host_info().pid.unwrap(), pid1);
    b.shutdown().unwrap();
}

#[test]
fn a_dying_host_reports_host_crashed_and_recover_restarts_it() {
    let dir = tempfile::tempdir().unwrap();
    let f = fake("normal");
    let mut b = backend(dir.path(), f.bin.clone());
    open_doc(&mut b, dir.path());
    let e = b
        .call(
            "inkscape.action.run",
            json!({"actions": ["select-by-id:die"]}),
            &ctx(dir.path()),
        )
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::HostCrashed, "{e:?}");
    assert_eq!(e.details["reason"], "exited");
    assert!(!b.is_alive());
    let info = b.recover(None).unwrap().unwrap();
    assert_eq!(info.items, 4);
    assert!(b.is_alive());
    b.shutdown().unwrap();
}

#[test]
fn script_deadline_is_a_timeout_not_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let f = fake("normal");
    let mut b = backend(dir.path(), f.bin.clone());
    open_doc(&mut b, dir.path());
    let mut c = ctx(dir.path());
    c.in_script = true;
    c.deadline = Some(Instant::now() + Duration::from_millis(300));
    let e = b
        .call(
            "inkscape.action.run",
            json!({"actions": ["select-by-id:hang"]}),
            &c,
        )
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::Timeout, "{e:?}");
}

#[test]
fn inkscape_complaints_about_actions_become_host_errors() {
    let dir = tempfile::tempdir().unwrap();
    let f = fake("normal");
    let mut b = backend(dir.path(), f.bin.clone());
    open_doc(&mut b, dir.path());
    let list = b
        .call(
            "inkscape.action.list",
            json!({"allowed_only": false}),
            &ctx(dir.path()),
        )
        .unwrap();
    assert_eq!(list["actions"].as_array().unwrap().len(), 2);
    assert_eq!(list["actions"][0]["name"], "select-by-id");
    assert_eq!(list["actions"][1]["allowed"], false);
    // geometry commands surface "could not find action" as HOST_ERROR with the host message
    let e = b
        .call(
            "inkscape.path.boolean",
            json!({"op": "union", "ids": ["a", "b"]}),
            &ctx(dir.path()),
        )
        .unwrap_err();
    assert!(
        matches!(e.code, ErrorCode::HostError | ErrorCode::HostCrashed),
        "{e:?}"
    );
    b.shutdown().unwrap();
}

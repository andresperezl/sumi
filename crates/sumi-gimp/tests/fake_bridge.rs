//! Hermetic supervision tests against a fake gimp-console (`sumi-fake` speaking the bridge
//! protocol). They cover profile seeding, crash/timeout handling, error mapping and recovery
//! without starting GIMP.

mod common;

use common::*;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use sumi_core::*;
use sumi_gimp::GimpBackend;

struct Fake {
    fake: sumi_fake::Fake,
    root: PathBuf,
    binary: PathBuf,
    log: PathBuf,
}

fn fake(mode: &str) -> Fake {
    let fake = sumi_fake::Fake::new(&format!("fake-gimp-{mode}"));
    Fake {
        root: fake.file("rt"),
        binary: fake.bin.clone(),
        log: fake.file("launches.log"),
        fake,
    }
}

impl Fake {
    fn backend(&self, session: &str) -> (GimpBackend, BackendEnv) {
        let env = env_for(&self.root, session, &self.binary);
        (GimpBackend::new(env.clone()), env)
    }
    fn launches(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }
}

fn code(e: &SumiError) -> ErrorCode {
    e.code
}

#[test]
fn seeds_once_and_copies_profile_per_session() {
    let f = fake("ok");
    let (mut a, env_a) = f.backend("a");
    a.start().unwrap();
    let (mut b, env_b) = f.backend("b");
    b.start().unwrap();
    let launches = f.launches();
    assert_eq!(launches.len(), 3, "seed + two sessions: {launches:?}");
    assert!(launches[0].contains("gimp-profile-seed.tmp") && launches[0].ends_with("False"));
    assert!(launches[1].contains("sessions") && launches[1].ends_with("True"));
    assert!(env_a.runtime.gimp_profile_seed().is_dir());
    assert!(!env_a.runtime.gimp_profile_seed().join("tmp").exists());
    assert_ne!(profile_of(&env_a), profile_of(&env_b));

    let files = a.call("_debug.profile", json!({}), &ctx(&env_a)).unwrap();
    let files = files["files"].as_array().unwrap();
    assert!(files.iter().any(|v| v == "pluginrc"));
    // the seed's tmp dir and lock file are not copied into the session's profile copy... but the
    // fake recreates them at launch, so they show up here; the seed itself must not hold them
    let seed_files: Vec<_> = std::fs::read_dir(env_a.runtime.gimp_profile_seed())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(seed_files.contains(&"pluginrc".to_string()));
    assert!(
        !seed_files.contains(&"stale.lock".to_string()),
        "{seed_files:?}"
    );
    assert!(
        env_a
            .runtime
            .bridge_dir(&profile_hash())
            .join(".complete")
            .is_file()
    );
}

fn profile_hash() -> String {
    // the directory name is internal; find the one that exists via the public constants
    let mut h: u64 = 0xcbf29ce484222325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x100000001b3);
    };
    for (n, b) in sumi_gimp::BRIDGE_FILES {
        feed(n.as_bytes());
        feed(b.as_bytes());
    }
    format!("{h:016x}")
}

#[test]
fn documents_snapshots_and_unsupported() {
    let f = fake("ok");
    let (mut b, env) = f.backend("s");
    let c = ctx(&env);
    assert!(!b.is_alive());
    assert_eq!(
        code(&b.new_document(&new_doc(10.0, 5.0)).unwrap_err()),
        ErrorCode::HostUnavailable
    );
    b.start().unwrap();
    b.start().unwrap();
    assert!(b.is_alive());
    let hi = b.host_info();
    assert!(hi.pid.is_some() && hi.version.as_deref() == Some("3.2.8"));

    assert_eq!(code(&b.doc_info().unwrap_err()), ErrorCode::InvalidState);
    let info = b.new_document(&new_doc(64.0, 32.0)).unwrap();
    assert_eq!(
        (info.width, info.height, info.path.clone()),
        (64.0, 32.0, None)
    );
    b.snapshot_take(SnapshotId(1)).unwrap();
    b.new_document(&new_doc(8.0, 8.0)).unwrap();
    assert_eq!(b.doc_info().unwrap().width, 8.0);
    assert_eq!(b.snapshot_restore(SnapshotId(1)).unwrap().width, 64.0);
    assert_eq!(b.snapshot_restore(SnapshotId(1)).unwrap().width, 64.0);
    b.snapshot_drop(SnapshotId(1)).unwrap();
    assert_eq!(
        code(&b.snapshot_restore(SnapshotId(1)).unwrap_err()),
        ErrorCode::NotFound
    );

    let e = b.call("gimp.no.such", json!({}), &c).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unsupported);
    assert!(e.message.contains("gimp.no.such"), "{}", e.message);
    assert_eq!(
        b.call("gimp.layer.new", json!({"name": "L"}), &c).unwrap(),
        json!({"layer": "L"})
    );
    assert_eq!(
        code(&b.call("inkscape.query", json!({}), &c).unwrap_err()),
        ErrorCode::Unsupported
    );
    // a missing handler is reported without a round trip, and the host stays healthy
    assert!(b.is_alive());
    b.shutdown().unwrap();
    assert!(!b.is_alive());
    assert_eq!(code(&b.doc_info().unwrap_err()), ErrorCode::HostUnavailable);
}

#[test]
fn bridge_error_codes_map() {
    let f = fake("ok");
    let (mut b, env) = f.backend("s");
    let c = ctx(&env);
    b.start().unwrap();
    for code in ErrorCode::ALL {
        let e = b
            .call("_debug.fail", json!({"code": code.as_str()}), &c)
            .unwrap_err();
        assert_eq!(e.code, code, "{}", code.as_str());
        assert_eq!(e.details, json!({"why": "test"}), "{}", code.as_str());
    }
    let e = b
        .call("_debug.fail", json!({"code": "WEIRD"}), &c)
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::HostError);
    assert_eq!(e.details["bridge_code"], "WEIRD");
    assert!(b.is_alive());
}

#[test]
fn kill_9_then_recover_restores_checkpoint_and_doc_path() {
    let f = fake("ok");
    let (mut b, env) = f.backend("s");
    let c = ctx(&env);
    b.start().unwrap();
    let work = f.fake.dir().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let original = work.join("original.xcf");
    b.new_document(&new_doc(40.0, 30.0)).unwrap();
    b.save_document(&original).unwrap();
    let cp = env.runtime.checkpoint_path("s", BackendKind::Gimp);
    std::fs::create_dir_all(cp.parent().unwrap()).unwrap();
    b.checkpoint_write(&cp).unwrap();
    assert!(cp.is_file());
    assert!(cp.with_file_name("checkpoint.xcf.meta.json").is_file());
    // the checkpoint does not change the document path
    assert_eq!(
        b.doc_info().unwrap().path.as_deref(),
        Some(original.as_path())
    );

    let pid = b.host_info().pid.unwrap();
    sumi_core::sys::kill(pid);
    assert!(wait_until(Duration::from_secs(3), || !pid_alive(pid)));
    let e = b
        .call("gimp.layer.new", json!({"name": "x"}), &c)
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::HostCrashed, "{e:?}");
    assert!(!b.is_alive());
    assert_eq!(code(&b.doc_info().unwrap_err()), ErrorCode::HostCrashed);
    // the bridge process of the dead group is gone too
    assert!(wait_until(Duration::from_secs(3), || {
        procs_with_profile(&profile_of(&env)).is_empty()
    }));

    let info = b.recover(Some(&cp)).unwrap().expect("document restored");
    assert_eq!(info.path.as_deref(), Some(original.as_path()));
    assert_eq!((info.width, info.height), (40.0, 30.0));
    assert_eq!(info.format.as_deref(), Some("xcf"));
    assert!(b.is_alive());
    assert_eq!(
        b.doc_info().unwrap().path.as_deref(),
        Some(original.as_path())
    );

    // an unsaved document recovers with no path; no checkpoint recovers an empty host
    b.new_document(&new_doc(5.0, 5.0)).unwrap();
    b.checkpoint_write(&cp).unwrap();
    assert_eq!(b.recover(Some(&cp)).unwrap().unwrap().path, None);
    assert!(b.recover(None).unwrap().is_none());
    assert_eq!(code(&b.doc_info().unwrap_err()), ErrorCode::InvalidState);
}

#[test]
fn bridge_death_during_a_call_is_a_crash() {
    let f = fake("ok");
    let (mut b, env) = f.backend("s");
    b.start().unwrap();
    let e = b.call("_debug.die", json!({}), &ctx(&env)).unwrap_err();
    assert_eq!(e.code, ErrorCode::HostCrashed);
    assert_eq!(e.details["reason"], "exited");
    assert!(!b.is_alive());
}

#[test]
fn timeout_kills_the_whole_process_group() {
    let f = fake("ok");
    let (mut b, env) = f.backend("s");
    b.start().unwrap();
    let spawned = b.call("_debug.spawn", json!({}), &ctx(&env)).unwrap()["pid"]
        .as_u64()
        .unwrap() as u32;
    assert!(pid_alive(spawned));
    let mut c = ctx(&env);
    c.in_script = true;
    c.deadline = Some(Instant::now() + Duration::from_secs(1));
    let t = Instant::now();
    let e = b.call("_debug.sleep", json!({"ms": 5000}), &c).unwrap_err();
    let took = t.elapsed();
    assert_eq!(e.code, ErrorCode::HostCrashed);
    assert_eq!(e.details["reason"], "timeout");
    assert!(
        took >= Duration::from_millis(900) && took < Duration::from_millis(2500),
        "{took:?}"
    );
    assert!(!b.is_alive());
    assert!(wait_until(Duration::from_secs(2), || !pid_alive(spawned)));
    assert!(procs_with_profile(&profile_of(&env)).is_empty());
    // a deadline that is already past never reaches the host
    b.recover(None).unwrap();
    c.deadline = Some(Instant::now() - Duration::from_millis(1));
    assert_eq!(
        code(&b.call("_debug.sleep", json!({"ms": 1}), &c).unwrap_err()),
        ErrorCode::Timeout
    );
    assert!(b.is_alive());
}

#[test]
fn op_timeout_applies_outside_scripts() {
    let f = fake("ok");
    let mut env = env_for(&f.root, "s", &f.binary);
    env.op_timeout = Duration::from_millis(500);
    let mut b = GimpBackend::new(env.clone());
    b.start().unwrap();
    let e = b
        .call("_debug.sleep", json!({"ms": 5000}), &ctx(&env))
        .unwrap_err();
    assert_eq!(e.details["reason"], "timeout");
}

#[test]
fn shutdown_and_drop_leave_nothing_running() {
    let f = fake("ok");
    let (mut b, env) = f.backend("s");
    b.start().unwrap();
    let spawned = b.call("_debug.spawn", json!({}), &ctx(&env)).unwrap()["pid"]
        .as_u64()
        .unwrap() as u32;
    let pid = b.host_info().pid.unwrap();
    assert!(!procs_with_profile(&profile_of(&env)).is_empty());
    b.shutdown().unwrap();
    b.shutdown().unwrap();
    assert!(!pid_alive(pid));
    assert!(wait_until(Duration::from_secs(2), || !pid_alive(spawned)));
    assert!(procs_with_profile(&profile_of(&env)).is_empty());

    let (mut b2, env2) = f.backend("t");
    b2.start().unwrap();
    let pid2 = b2.host_info().pid.unwrap();
    drop(b2);
    assert!(!pid_alive(pid2));
    assert!(procs_with_profile(&profile_of(&env2)).is_empty());
}

#[test]
fn startup_failures_are_host_unavailable() {
    for (mode, reason) in [("exit", "exited"), ("badproto", "protocol")] {
        let f = fake(mode);
        let (mut b, _) = f.backend("s");
        let e = b.start().unwrap_err();
        assert_eq!(e.code, ErrorCode::HostUnavailable, "{mode}: {e:?}");
        assert_eq!(e.details["reason"], reason, "{mode}");
        assert!(!b.is_alive());
    }

    let f = fake("load_errors");
    let (mut b, env) = f.backend("s");
    // the seed run reports the load error first
    let e = b.start().unwrap_err();
    assert_eq!(e.code, ErrorCode::HostUnavailable);
    assert!(e.message.contains("modules"), "{}", e.message);
    assert!(e.details["load_errors"]["ops_text"].is_string());
    assert!(procs_with_profile(&profile_of(&env)).is_empty());

    let f = fake("hang");
    let mut env = env_for(&f.root, "s", &f.binary);
    env.startup_timeout = Duration::from_secs(1);
    let mut b = GimpBackend::new(env);
    let t = Instant::now();
    let e = b.start().unwrap_err();
    assert_eq!(e.code, ErrorCode::HostUnavailable);
    assert_eq!(e.details["reason"], "startup_timeout");
    assert!(t.elapsed() < Duration::from_secs(4));

    let env = env_for(&f.root, "s", Path::new("/nonexistent/gimp-console"));
    let e = GimpBackend::new(env).start().unwrap_err();
    assert_eq!(e.code, ErrorCode::HostUnavailable);
}

#[test]
fn two_sessions_run_concurrently() {
    let f = fake("ok");
    let handles: Vec<_> = ["one", "two"]
        .into_iter()
        .map(|name| {
            let (mut b, env) = f.backend(name);
            std::thread::spawn(move || {
                b.start().unwrap();
                let c = ctx(&env);
                let info = b.new_document(&new_doc(11.0, 7.0)).unwrap();
                let pong = b.call("gimp.layer.new", json!({"name": name}), &c).unwrap();
                (info.width, pong, b.host_info().pid.unwrap())
            })
        })
        .collect();
    let results: Vec<(f64, Value, u32)> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(results[0].0, 11.0);
    assert_eq!(results[0].1, json!({"layer": "one"}));
    assert_eq!(results[1].1, json!({"layer": "two"}));
    assert_ne!(results[0].2, results[1].2);
    // seeded exactly once even though both started at the same time
    let seeds = f
        .launches()
        .iter()
        .filter(|l| l.contains("seed.tmp"))
        .count();
    assert_eq!(seeds, 1);
}

//! Scenario 5: concurrent sessions, idle parking, host crash recovery, SIGTERM, stop_all.

use serde_json::{Value, json};
use std::time::Duration;
use sumi_e2e::*;

fn layer_names(env: &Env, s: &str) -> Vec<String> {
    env.ok(s, "doc.inspect", json!({}))["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["name"].as_str().unwrap().to_string())
        .collect()
}

fn state_of(env: &Env, name: &str) -> String {
    env.session_list()["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == name)
        .map(|s| s["state"].as_str().unwrap().to_string())
        .unwrap_or_default()
}

fn kill9(pid: u64) {
    let st = std::process::Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status()
        .unwrap();
    assert!(st.success());
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn two_backends_at_once_then_stop_all_leaves_nothing() {
    require_e2e!();
    let env = Env::new();
    env.ok(
        "g",
        "session.new",
        json!({"backend":"gimp","width":64,"height":64}),
    );
    env.ok(
        "i",
        "session.new",
        json!({"backend":"inkscape","width":64,"height":64}),
    );
    let list = env.session_list();
    let sessions = list["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 2, "{list}");
    for s in sessions {
        assert_eq!(s["state"], "running", "{list}");
        assert!(s["pid"].is_number());
    }
    assert!(
        sessions.iter().any(|s| s["backend"] == "gimp")
            && sessions.iter().any(|s| s["backend"] == "inkscape")
    );
    // Independent documents.
    env.script_ok("g", "gimp.layer.new({name:'only-gimp'}); return 1", None);
    env.script_ok(
        "i",
        "svg.el('rect',{id:'only-ink',x:0,y:0,width:5,height:5}); return 1",
        None,
    );
    assert!(layer_names(&env, "g").contains(&"only-gimp".to_string()));
    let q = env.ok("i", "inkscape.query", json!({"ids":["only-ink"]}));
    assert_eq!(q["items"].as_array().unwrap().len(), 1);

    let r = env.ok("default", "session.stop_all", json!({}));
    let mut stopped: Vec<String> = r["stopped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    stopped.sort();
    assert_eq!(stopped, ["g", "i"]);
    assert!(
        wait_until(Duration::from_secs(10), || env.leftover_pids().is_empty()),
        "processes left: {:?}",
        env.leftover_pids()
    );
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn idle_session_parks_and_wakes_with_its_document() {
    require_e2e!();
    let env = Env::new().with_env("SUMI_IDLE_TIMEOUT_SECS", "4");
    env.ok(
        "p",
        "session.new",
        json!({"backend":"gimp","width":64,"height":64}),
    );
    env.script_ok(
        "p",
        "gimp.layer.new({name:'kept', fill:'#ff0000'}); return 1",
        None,
    );
    let host = env.ok("p", "session.info", json!({}))["host"]["pid"]
        .as_u64()
        .unwrap() as u32;
    // No calls at all while idle.
    std::thread::sleep(Duration::from_secs(8));
    assert_eq!(
        state_of(&env, "p"),
        "parked",
        "not parked after 2x the idle timeout"
    );
    assert!(
        wait_until(Duration::from_secs(10), || !pid_alive(host)),
        "host still alive while parked"
    );
    // The next call restores the document.
    assert!(layer_names(&env, "p").contains(&"kept".to_string()));
    let info = env.ok("p", "session.info", json!({}));
    assert_eq!(info["recovery"]["from"], "parked", "{info}");
    assert_eq!(info["round"], 1);
    assert_ne!(info["host"]["pid"].as_u64().unwrap() as u32, host);
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn killed_gimp_host_recovers_to_last_committed_round() {
    require_e2e!();
    let env = Env::new();
    env.ok(
        "k",
        "session.new",
        json!({"backend":"gimp","width":64,"height":64}),
    );
    env.script_ok(
        "k",
        "gimp.layer.new({name:'round1', fill:'#00ff00'}); return 1",
        None,
    );
    std::thread::sleep(Duration::from_secs(3));
    let pid = env.ok("k", "session.info", json!({}))["host"]["pid"]
        .as_u64()
        .unwrap();
    kill9(pid);
    assert!(wait_until(Duration::from_secs(5), || !pid_alive(
        pid as u32
    )));
    let o = env.cmd("k", "doc.inspect", json!({}));
    assert_eq!(o.code, 6, "{}", o.stdout);
    assert_eq!(o.err_code(), "HOST_CRASHED");
    assert_eq!(o.err()["details"]["recovered"], true, "{}", o.stdout);
    assert_eq!(o.err()["details"]["recovered_round"], 1);
    assert!(
        layer_names(&env, "k").contains(&"round1".to_string()),
        "committed round lost"
    );
    let new_pid = env.ok("k", "session.info", json!({}))["host"]["pid"]
        .as_u64()
        .unwrap();
    assert_ne!(new_pid, pid);
    // The recovered session accepts further rounds.
    env.script_ok("k", "gimp.layer.new({name:'round2'}); return 1", None);
    assert_eq!(layer_names(&env, "k").len(), 3);
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn killed_inkscape_host_recovers() {
    require_e2e!();
    let env = Env::new();
    env.ok(
        "ik",
        "session.new",
        json!({"backend":"inkscape","width":100,"height":100}),
    );
    env.script_ok(
        "ik",
        "svg.el('rect',{id:'kept',x:1,y:1,width:50,height:50,fill:'#f00'}); return 1",
        None,
    );
    std::thread::sleep(Duration::from_secs(3));
    let info = env.ok("ik", "session.info", json!({}));
    let pid = info["host"]["pid"].as_u64();
    if let Some(pid) = pid {
        kill9(pid);
        assert!(wait_until(Duration::from_secs(5), || !pid_alive(
            pid as u32
        )));
    }
    // Inkscape is spawned per call, so there may be nothing to crash; either way the next calls
    // must work and the document must hold the committed round.
    let q = env.cmd("ik", "inkscape.query", json!({"ids":["kept"]}));
    let q = if q.ok() {
        q
    } else {
        assert_eq!(q.err_code(), "HOST_CRASHED", "{}", q.stdout);
        assert_eq!(q.err()["details"]["recovered"], true);
        env.cmd("ik", "inkscape.query", json!({"ids":["kept"]}))
    };
    assert!(q.ok(), "{}", q.stdout);
    assert_eq!(
        q.json["items"].as_array().unwrap().len(),
        1,
        "committed element lost: {}",
        q.stdout
    );
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn sigterm_to_daemon_parks_and_next_call_restores() {
    require_e2e!();
    let env = Env::new();
    env.ok(
        "t",
        "session.new",
        json!({"backend":"gimp","width":64,"height":64}),
    );
    env.script_ok("t", "gimp.layer.new({name:'term-kept'}); return 1", None);
    let info = env.ok("t", "session.info", json!({}));
    let daemon = info["daemon_pid"].as_u64().unwrap() as u32;
    let host = info["host"]["pid"].as_u64().unwrap() as u32;
    let st = std::process::Command::new("kill")
        .args(["-TERM", &daemon.to_string()])
        .status()
        .unwrap();
    assert!(st.success());
    assert!(
        wait_until(Duration::from_secs(15), || !pid_alive(daemon)),
        "daemon ignored SIGTERM"
    );
    assert!(
        wait_until(Duration::from_secs(15), || !pid_alive(host)),
        "host outlived the daemon"
    );
    assert_eq!(state_of(&env, "t"), "parked");
    assert!(layer_names(&env, "t").contains(&"term-kept".to_string()));
    let info = env.ok("t", "session.info", json!({}));
    assert_eq!(info["recovery"]["from"], "parked", "{info}");
}

/// `session.list` pings every daemon; a ping must not reset the idle timer, or polling the list
/// would keep sessions alive forever.
#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn session_list_polling_must_not_postpone_parking() {
    require_e2e!();
    let env = Env::new().with_env("SUMI_IDLE_TIMEOUT_SECS", "4");
    env.ok(
        "p",
        "session.new",
        json!({"backend":"gimp","width":32,"height":32}),
    );
    let mut parked = false;
    for _ in 0..12 {
        std::thread::sleep(Duration::from_secs(1));
        if state_of(&env, "p") == "parked" {
            parked = true;
            break;
        }
    }
    assert!(parked, "session.list kept the session alive");
}

/// Agents often get deep scratch directories: sockets over the 108-byte Unix limit (the daemon's
/// and GIMP's bridge socket) must still work.
#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn deep_runtime_dirs_work_for_both_backends() {
    require_e2e!();
    let base = Env::new();
    let deep = base
        .rt_path()
        .join("-home-agent-c0898a25-b3f6-448f-9a34-cb73a401cde1")
        .join("scratchpad/runtime");
    std::fs::create_dir_all(&deep).unwrap();
    let env = Env::new().with_env("SUMI_RUNTIME_DIR", deep.to_str().unwrap());
    let name = "a-rather-long-session-name";
    assert!(
        deep.join("sessions")
            .join(name)
            .join("daemon.sock")
            .as_os_str()
            .len()
            > 108
    );
    env.ok(
        name,
        "session.new",
        json!({"backend":"gimp","width":16,"height":16}),
    );
    env.ok(name, "gimp.layer.new", json!({"name":"deep"}));
    env.ok(
        "ink-too",
        "session.new",
        json!({"backend":"inkscape","width":16,"height":16}),
    );
    let l = env.ok("x", "session.list", json!({}));
    assert_eq!(l["sessions"].as_array().unwrap().len(), 2, "{l}");
    env.ok("x", "session.stop_all", json!({}));
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn a_session_without_a_document_says_so_in_the_list() {
    require_e2e!();
    let env = Env::new();
    let o = env.cmd(
        "e",
        "session.open",
        json!({"path": env.path_str("none.svg")}),
    );
    assert!(!o.ok());
    env.ok(
        "d",
        "session.new",
        json!({"backend": "inkscape", "width": 9, "height": 9}),
    );
    let list = env.session_list()["sessions"].clone();
    let document = |name: &str| {
        let all = list.as_array().unwrap();
        let s = all.iter().find(|s| s["name"] == name);
        s.map(|s| s["document"].clone())
    };
    assert_eq!(document("d"), Some(json!(true)), "{list}");
    assert!(
        matches!(document("e"), None | Some(Value::Bool(false))),
        "{list}"
    );
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn the_swap_file_of_a_killed_daemon_goes_when_anybody_comes_by() {
    require_e2e!();
    let env = Env::new();
    let doc = json!({"backend":"gimp","width":64,"height":64});
    env.ok("dead", "session.new", doc.clone());
    let info = env.ok("dead", "session.info", json!({}));
    let tmp = std::path::PathBuf::from(info["memory"]["swap_dir"].as_str().unwrap());
    kill9(info["daemon_pid"].as_u64().unwrap());
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(tmp.join("gimpswap.1"), "x").unwrap();
    let host = info["host"]["pid"].as_u64().unwrap() as u32;
    assert!(wait_until(Duration::from_secs(10), || !pid_alive(host)));
    env.ok("other", "session.new", doc);
    assert!(wait_until(Duration::from_secs(5), || !tmp.exists()));
    assert!(env.cmd("dead", "doc.inspect", json!({})).ok());
}

/// A checkpoint nobody has looked at is not thrown away by the first command that discards.
#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn a_discarding_first_command_after_a_death_keeps_the_checkpoint() {
    require_e2e!();
    let cases = [
        ("gimp", "daemon", "session.close"),
        ("inkscape", "daemon", "session.close"),
        ("gimp", "host", "session.new"),
        ("gimp", "host", "session.close"),
    ];
    for (backend, who, cmd) in cases {
        let env = Env::new();
        let new = json!({"backend": backend, "width": 32, "height": 32});
        env.ok("d", "session.new", new.clone());
        let code = if backend == "gimp" {
            "gimp.layer.new({name:'a'}); return 1"
        } else {
            "svg.el('rect',{id:'a',width:5,height:5}); return 1"
        };
        env.script_ok("d", code, None);
        let dir = env.rt_path().join("sessions").join("d");
        let ckpt = || {
            std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .find(|p| {
                    let n = p.file_name().unwrap().to_string_lossy();
                    n.starts_with("checkpoint") && !n.ends_with(".json")
                })
        };
        assert!(wait_until(Duration::from_secs(10), || ckpt().is_some()));
        let info = env.ok("d", "session.info", json!({}));
        let pid = if who == "daemon" {
            std::fs::read_to_string(dir.join("daemon.pid"))
                .ok()
                .and_then(|p| p.trim().parse().ok())
        } else {
            info["host"]["pid"].as_u64()
        }
        .unwrap_or_else(|| panic!("{who} pid: {info}"));
        kill9(pid);
        assert!(wait_until(Duration::from_secs(5), || !pid_alive(
            pid as u32
        )));
        let ckpt = ckpt().unwrap();
        std::fs::write(&ckpt, b"not a document").unwrap();

        let params = if cmd == "session.new" { new } else { json!({}) };
        let first = env.cmd("d", cmd, params.clone());
        let case = format!("{backend} {who} {cmd}");
        assert_eq!(first.err_code(), "HOST_CRASHED", "{case}: {}", first.stdout);
        let hint = first.err()["fix_hint"].as_str().unwrap_or("").to_string();
        assert!(hint.contains(ckpt.to_str().unwrap()), "{case}: {hint}");
        let again = env.cmd("d", cmd, params);
        assert!(again.ok(), "{case}: {}", again.stdout);
        let kept = again.json["unrestored"]
            .as_str()
            .map(std::path::PathBuf::from);
        assert!(
            kept.as_ref().is_some_and(|k| k.is_file()),
            "{case}: {}",
            again.stdout
        );
        let _ = env.cmd("d", "session.close", json!({}));
    }
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn a_failed_open_in_the_other_program_leaves_the_session_as_it_was() {
    require_e2e!();
    let env = Env::new();
    let empty_svg = env.work.join("empty.svg");
    let bad_png = env.work.join("bad.png");
    std::fs::write(&empty_svg, b"").unwrap();
    std::fs::write(&bad_png, b"not a png").unwrap();
    for (backend, code, file, check) in [
        (
            "gimp",
            "gimp.layer.new({name:'kept'}); return 1",
            &empty_svg,
            "return sumi.doc.inspect({}).layers.map(l => l.name)",
        ),
        (
            "inkscape",
            "svg.el('rect',{id:'kept',width:5,height:5}); return 1",
            &bad_png,
            "return svg.$$('rect').map(e => e.id)",
        ),
    ] {
        env.ok(
            "o",
            "session.new",
            json!({"backend": backend, "width": 32, "height": 32}),
        );
        env.script_ok("o", code, None);
        let r = env.cmd("o", "session.open", json!({"path": file}));
        assert!(!r.ok(), "{backend}: {}", r.stdout);
        let held = env.script_ok("o", check, None);
        assert!(
            held["result"].to_string().contains("kept"),
            "{backend}: {held}"
        );
        assert_eq!(env.ok("o", "session.info", json!({}))["backend"], backend);
    }
}

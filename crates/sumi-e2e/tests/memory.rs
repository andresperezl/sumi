//! A session that runs out of memory stops its own work, says so and goes on (DESIGN.md §10.2). Each
//! test runs in a slice with little memory, standing in for a small machine.

use serde_json::{Value, json};
use sumi_e2e::*;

macro_rules! small_machine {
    ($mib:expr) => {{
        require_e2e!();
        match Env::new().small_machine($mib) {
            Some(env) => env,
            None => panic!("the build found a systemd user session, but a slice could not be made"),
        }
    }};
}

/// babl builds a 256 MiB table per thread for this filter unless sumi turns that off: a step that
/// wants gigabytes whatever the size of the layer.
fn runaway(env: &Env, session: &str) -> Out {
    env.cmd(
        session,
        "gimp.filter.apply",
        json!({"layer": "a", "op": "gegl:noise-rgb", "props": {"red": 0.06, "linear": false}}),
    )
}

/// A GIMP session in which [`runaway`] works as its name says.
fn new_doomed(env: &mut Env, session: &str) {
    env.extra_env.push(("BABL_LUT".into(), "1".into()));
    env.ok(
        session,
        "session.new",
        json!({"backend": "gimp", "width": 600, "height": 400}),
    );
    env.extra_env.pop();
    env.ok(
        session,
        "gimp.layer.new",
        json!({"name": "a", "fill": "#808080"}),
    );
}

fn layers(env: &Env, session: &str) -> Vec<String> {
    env.ok(session, "doc.inspect", json!({}))["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["name"].as_str().unwrap().to_string())
        .collect()
}

fn assert_memory_error(o: &Out, command: &str) -> Value {
    let e = o.err().clone();
    eprintln!("{}", serde_json::to_string_pretty(&e).unwrap());
    assert_eq!(e["code"], "HOST_CRASHED");
    assert_eq!(e["details"]["reason"], "memory");
    assert_eq!(e["details"]["memory"]["cause"], "pressure");
    let message = e["message"].as_str().unwrap();
    for part in [
        "memory was running out",
        "the session used",
        command,
        "600x400",
    ] {
        assert!(message.contains(part), "{part:?} missing in {message}");
    }
    let m = &e["details"]["memory"];
    assert!(m["session_bytes"].as_u64() < m["limit_bytes"].as_u64());
    assert!(m["command_bytes"].as_u64().unwrap() > 300 << 20);
    e
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
#[cfg_attr(
    all(sumi_hosts, not(sumi_small_machine)),
    ignore = "needs a systemd user session: limits memory with a transient slice"
)]
fn a_runaway_step_is_stopped_and_the_document_comes_back() {
    let mut env = small_machine!(1536);
    new_doomed(&mut env, "s");
    std::thread::sleep(std::time::Duration::from_millis(2800));
    let e = assert_memory_error(&runaway(&env, "s"), "gimp.filter.apply");
    assert_eq!(e["details"]["recovered"], true);
    assert_eq!(e["details"]["lost_rounds"], 0);
    assert!(
        e["fix_hint"]
            .as_str()
            .unwrap()
            .contains("no finished round was lost")
    );
    assert_eq!(layers(&env, "s"), ["a", "Background"]);
    env.ok("s", "gimp.layer.new", json!({"name": "after"}));
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
#[cfg_attr(
    all(sumi_hosts, not(sumi_small_machine)),
    ignore = "needs a systemd user session: limits memory with a transient slice"
)]
fn before_the_first_checkpoint_the_error_says_what_is_lost() {
    let mut env = small_machine!(1536);
    new_doomed(&mut env, "s");
    let o = env.script("s", "gimp.layer.new({name: 'b'}); gimp.filter.apply({layer: 'a', op: 'gegl:noise-rgb', props: {linear: false}})", None);
    let e = assert_memory_error(&o, "script.run > gimp.filter.apply");
    let lost = e["details"]["lost_rounds"].as_u64().unwrap();
    assert!(lost <= 1);
    if lost == 1 {
        assert!(e["fix_hint"].as_str().unwrap().contains("need redoing"));
        assert_eq!(layers(&env, "s"), ["Background"]);
    }
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
#[cfg_attr(
    all(sumi_hosts, not(sumi_small_machine)),
    ignore = "needs a systemd user session: limits memory with a transient slice"
)]
fn a_document_too_big_for_the_machine() {
    let env = small_machine!(1024);
    let new = |w: u64| {
        env.cmd(
            "s",
            "session.new",
            json!({"backend": "gimp", "width": w, "height": w}),
        )
    };
    // Cannot exist here even on disk: refused before GIMP fills memory and disk trying.
    let o = new(260_000);
    let e = o.err();
    eprintln!("{}", serde_json::to_string_pretty(e).unwrap());
    assert_eq!(e["code"], "RESOURCE_LIMIT");
    assert!(
        e["message"]
            .as_str()
            .unwrap()
            .contains("this machine has room for")
    );
    // Larger than memory: no refusal, GIMP works from its swap file.
    assert!(new(16_000).ok());
    for n in ["a", "b"] {
        env.ok("s", "gimp.layer.new", json!({"name": n, "fill": "#335577"}));
        env.ok(
            "s",
            "gimp.filter.apply",
            json!({"layer": n, "op": "gegl:noise-rgb", "props": {"red": 0.3}}),
        );
    }
    let m = env.ok("s", "session.info", json!({}))["memory"].clone();
    assert!(
        m["document_bytes"].as_u64() > m["limit_bytes"].as_u64(),
        "{m}"
    );
    assert!(m["swap_bytes"].as_u64().unwrap() > 0, "{m}");
    assert_eq!(layers(&env, "s").len(), 3);
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
#[cfg_attr(
    all(sumi_hosts, not(sumi_small_machine)),
    ignore = "needs a systemd user session: limits memory with a transient slice"
)]
fn only_the_runaway_one_of_two_sessions_is_stopped() {
    let mut env = small_machine!(2048);
    new_doomed(&mut env, "runaway");
    env.ok(
        "steady",
        "session.new",
        json!({"backend": "gimp", "width": 3000, "height": 3000}),
    );
    env.ok(
        "steady",
        "gimp.layer.new",
        json!({"name": "work", "fill": "#335577"}),
    );
    std::thread::sleep(std::time::Duration::from_millis(2800));
    std::thread::scope(|t| {
        let steady = t.spawn(|| {
            env.script(
                "steady",
                "for (let i = 0; i < 15; i++) gimp.color.adjust({layer: 'work', hue: 20}); return 'done'",
                None,
            )
        });
        let e = assert_memory_error(&runaway(&env, "runaway"), "gimp.filter.apply");
        assert_eq!(
            e["details"]["memory"]["other_sessions"][0]["name"],
            "steady"
        );
        let o = steady.join().unwrap();
        assert!(o.ok(), "the other session suffered: {}", o.stdout);
        assert_eq!(o.json["result"], "done");
    });
    assert_eq!(layers(&env, "runaway"), ["a", "Background"]);
    assert_eq!(layers(&env, "steady"), ["work", "Background"]);
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
#[cfg_attr(
    all(sumi_hosts, not(sumi_small_machine)),
    ignore = "needs a systemd user session: limits memory with a transient slice"
)]
fn a_greedy_script_ends_without_taking_the_host_along() {
    let env = small_machine!(1024);
    env.ok(
        "s",
        "session.new",
        json!({"backend": "gimp", "width": 64, "height": 64}),
    );
    let pid = |env: &Env| env.ok("s", "session.info", json!({}))["host"]["pid"].clone();
    let before = pid(&env);
    let o = env.cmd(
        "s",
        "script.run",
        json!({"max_heap_mb": 100_000, "code": "const a = []; for (;;) a.push(new Uint8Array(1e6).fill(7))"}),
    );
    assert_eq!(o.err_code(), "RESOURCE_LIMIT", "{}", o.stdout);
    assert!(
        o.err()["fix_hint"]
            .as_str()
            .unwrap()
            .contains("room for in memory")
    );
    assert_eq!(pid(&env), before);
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn a_session_limit_set_by_the_user() {
    require_e2e!();
    let mut env = Env::new().with_env("SUMI_MEMORY", "700M");
    new_doomed(&mut env, "s");
    let e = runaway(&env, "s").err().clone();
    assert_eq!(
        e["details"]["memory"]["session_limit_bytes"],
        700 << 20,
        "{e}"
    );
    assert_eq!(e["details"]["reason"], "memory");
    assert!(e["message"].as_str().unwrap().contains("SUMI_MEMORY"));
    assert!(!layers(&env, "s").is_empty());
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn named_snapshots_have_a_limit_and_undo_gives_way() {
    require_e2e!();
    let mut env = Env::new();
    env.extra_env.push(("SUMI_UNDO_LIMIT".into(), "64M".into()));
    env.ok(
        "s",
        "session.new",
        json!({"backend": "gimp", "width": 1024, "height": 1024}),
    );
    env.ok("s", "gimp.layer.new", json!({"name": "a"}));
    let fill = |i: usize| {
        env.ok(
            "s",
            "gimp.draw.fill",
            json!({"layer": "a", "color": format!("#0000{i:02x}")}),
        )
    };
    let (mut warned, mut refused) = (None, None);
    for i in 0..40 {
        fill(i);
        let o = env.cmd("s", "snapshot.save", json!({"name": format!("s{i}")}));
        if !o.ok() {
            refused = Some((i, o.err().clone()));
            break;
        }
        if warned.is_none() && o.json["warning"].is_string() {
            warned = Some(i);
        }
    }
    let (at, e) = refused.expect("refused once they fill the limit");
    assert_eq!(e["code"], "RESOURCE_LIMIT", "{e}");
    assert!(e["fix_hint"].as_str().unwrap().contains("s0"), "{e}");
    assert!((12..=20).contains(&at), "refused at {at}");
    assert!(warned.unwrap() < at - 4, "warned at {warned:?} of {at}");
    let l = env.ok("s", "snapshot.list", json!({}));
    assert_eq!(l["snapshots"].as_array().unwrap().len(), at);
    assert!(l["note"].as_str().unwrap().contains("named snapshot"));
    env.ok("s", "snapshot.restore", json!({"name": "s0"}));
    env.ok("s", "snapshot.undo", json!({}));
    for i in 0..4 {
        env.ok("s", "snapshot.delete", json!({"name": format!("s{i}")}));
    }
    env.ok("s", "snapshot.save", json!({"name": "room-again"}));

    // Only the first change after a single snapshot is its cost; the steps after it do give way.
    env.ok(
        "s",
        "session.new",
        json!({"backend": "gimp", "width": 1024, "height": 1024}),
    );
    env.ok("s", "gimp.layer.new", json!({"name": "a"}));
    env.ok("s", "snapshot.save", json!({"name": "only"}));
    (0..19).for_each(|i| {
        fill(i);
    });
    let m = env.ok("s", "session.info", json!({}))["memory"].clone();
    assert!(m["undo_dropped"].as_u64().unwrap() > 0, "{m}");
    let kept = m["undo_bytes"].as_u64().unwrap() + m["snapshot_bytes"].as_u64().unwrap();
    assert!(kept <= 72 << 20, "{m}");
    assert_eq!(
        env.ok("s", "snapshot.undo", json!({"steps": 5}))["undone"],
        5
    );
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
#[cfg_attr(
    all(sumi_hosts, not(sumi_small_machine)),
    ignore = "needs a systemd user session: limits memory with a transient slice"
)]
fn opening_over_a_large_document_makes_room_first() {
    let env = small_machine!(1536);
    let file = env.path("big.xcf");
    env.ok(
        "s",
        "session.new",
        json!({"backend": "gimp", "width": 4000, "height": 4000}),
    );
    let o = env.script(
        "s",
        "for (let i = 0; i < 6; i++) { gimp.layer.new({name: 'l' + i, fill: '#808080'}); gimp.filter.apply({layer: 'l' + i, op: 'gegl:noise-rgb', props: {red: 0.4, seed: i}}) }",
        None,
    );
    assert!(o.ok(), "{:?}", o.json);
    env.ok("s", "session.save", json!({"path": file}));
    env.ok("s", "gimp.layer.new", json!({"name": "unsaved"}));

    let junk = env.path("junk.png");
    std::fs::write(&junk, b"no image").unwrap();
    let o = env.cmd("s", "session.open", json!({"path": junk}));
    assert!(!o.ok());
    let hint = o.err()["fix_hint"].as_str().unwrap();
    assert!(hint.contains("still open"), "{hint}");
    assert_eq!(layers(&env, "s")[0], "unsaved");
    for _ in 0..3 {
        env.ok("s", "session.open", json!({"path": file}));
    }
    assert_eq!(layers(&env, "s").len(), 7);
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn opening_a_file_does_not_hold_a_copy_of_it() {
    require_e2e!();
    let env = Env::new().with_env("SUMI_MEMORY", "700M");
    env.ok(
        "s",
        "session.new",
        json!({"backend": "gimp", "width": 60, "height": 40}),
    );
    let path = env.path("big.xcf");
    env.ok("s", "session.save", json!({"path": path}));
    // GIMP ignores what follows the document, so only a reader of the whole file notices.
    let f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    f.set_len(1 << 30).unwrap();
    drop(f);
    env.ok("s", "session.open", json!({"path": path}));
    assert_eq!(layers(&env, "s").len(), 1);
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
#[cfg_attr(
    all(sumi_hosts, not(sumi_small_machine)),
    ignore = "needs a systemd user session: limits memory with a transient slice"
)]
fn files_sumi_itself_has_no_memory_for_are_refused_before_they_are_read() {
    let env = small_machine!(900);
    env.ok(
        "s",
        "session.new",
        json!({"backend": "inkscape", "width": 100, "height": 100}),
    );
    env.script_ok("s", "svg.el('rect', {id: 'mine'}); return 1", None);
    let head = r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9">"#;
    let big = env.path("big.svg");
    let rects = r#"<rect x="1" y="2" width="3" height="4"/>"#.repeat(5 << 20);
    std::fs::write(&big, format!("{head}{rects}</svg>")).unwrap();
    // 16000 x 16000 pixels in a small file.
    let flat = env.path("flat.png");
    let png = "import struct,sys,zlib
c=lambda t,d: struct.pack('>I',len(d))+t+d+struct.pack('>I',zlib.crc32(t+d))
open(sys.argv[1],'wb').write(b'\\x89PNG\\r\\n\\x1a\\n'+c(b'IHDR',struct.pack('>IIBBBBB',16000,16000,8,2,0,0,0))+c(b'IDAT',zlib.compress(bytes(48001*16000)))+c(b'IEND',b''))";
    let made = std::process::Command::new("python3")
        .args(["-c", png])
        .arg(&flat)
        .status();
    assert!(made.unwrap().success());
    for (cmd, p) in [
        ("session.open", json!({"path": big})),
        ("image.stats", json!({"path": flat})),
        ("image.compare", json!({"a": flat, "b": flat})),
    ] {
        let o = env.cmd("s", cmd, p);
        let e = o.err();
        assert_eq!(e["code"], "RESOURCE_LIMIT", "{}", o.stdout);
        assert_eq!(e["details"]["reason"], "memory");
        assert!(e["details"]["needed_bytes"].as_u64() > e["details"]["available_bytes"].as_u64());
    }
    // The daemon lives on with its document.
    let r = env.script_ok("s", "return svg.byId('mine') !== null", None);
    assert_eq!((&r["result"], &r["round"]), (&json!(true), &json!(1)));

    // What fits is opened: 40 MB of path data, half a million elements.
    let path = format!(
        "{head}<path d=\"M0 0{}\"/></svg>",
        " L12.5 33.25".repeat(3 << 20)
    );
    std::fs::write(&big, path).unwrap();
    env.ok("s", "session.open", json!({"path": big}));
    std::fs::write(&big, format!("{head}{}</svg>", &rects[..rects.len() / 10])).unwrap();
    env.ok("s", "session.open", json!({"path": big}));
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
#[cfg_attr(
    all(sumi_hosts, not(sumi_small_machine)),
    ignore = "needs a systemd user session: limits memory with a transient slice"
)]
fn with_the_guard_off_a_kill_is_still_explained() {
    let env = small_machine!(700).with_env("SUMI_MEMORY_RESERVE", "off");
    let doc = json!({"backend": "gimp", "width": 6000, "height": 6000});
    env.ok("s", "session.new", doc);
    let p = json!({"layer": "Background", "op": "gegl:gaussian-blur", "props": {"std-dev-x": 300, "std-dev-y": 300}});
    let o = env.cmd("s", "gimp.filter.apply", p);
    if o.ok() {
        return; // It fitted after all.
    }
    let m = o.err()["message"].as_str().unwrap();
    assert!(
        !m.contains("0 MiB") && m.contains("gimp.filter.apply"),
        "{m}"
    );
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn settings_that_make_no_sense_are_mentioned_where_they_are_seen() {
    require_e2e!();
    for (k, v) in [
        ("SUMI_DISK_RESERVE", "banana"),
        ("SUMI_UNDO_DEPTH", "-1"),
        ("SUMI_SCRATCH_DIR", "/proc/nope"),
    ] {
        let env = Env::new().with_env(k, v);
        let doc = json!({"backend": "inkscape", "width": 10, "height": 10});
        let r = env.ok("s", "session.new", doc);
        assert!(r["settings_warning"].as_str().unwrap().contains(k), "{r}");
        // Nor does a name get to steer the terminal.
        let o = env.cmd("s", "inkscape.query", json!({"ids": ["a\u{1b}[31mb"]}));
        assert!(!o.ok() && !o.stderr.contains('\u{1b}'), "{:?}", o.stderr);
        assert!(o.stderr.contains("u{1b}"), "{:?}", o.stderr);
    }
}

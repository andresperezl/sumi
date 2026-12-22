//! A disk without room (DESIGN.md §10.2): nothing is started on it, and what fails for it says so.

use serde_json::{Value, json};
use sumi_e2e::*;

macro_rules! small_disk {
    ($mib:expr, $reserve:expr) => {{
        require_e2e!();
        let env = Env::new().with_env("SUMI_MEMORY", "900M");
        match env.with_env("SUMI_DISK_RESERVE", $reserve).small_disk($mib) {
            Some(env) => env,
            None => panic!("the build found user namespaces, but a small disk could not be made"),
        }
    }};
}

fn layers(env: &Env, n: usize) -> Out {
    let code = format!(
        "for (let i = 0; i < {n}; i++) {{ gimp.layer.new({{name: 'n' + i, fill: '#808080'}}); gimp.filter.apply({{layer: 'n' + i, op: 'gegl:noise-rgb', props: {{seed: i}}}}); }}"
    );
    env.script("s", &code, None)
}

fn names(env: &Env) -> Vec<Value> {
    let d = env.ok("s", "doc.inspect", json!({}));
    let all = d["layers"].as_array().unwrap().iter();
    all.map(|l| l["name"].clone()).collect()
}

fn refused(o: &Out) -> &Value {
    assert!(!o.ok(), "{}", o.stdout);
    let e = o.err();
    assert_eq!(e["details"]["reason"], "disk", "{e}");
    e
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
#[cfg_attr(
    all(sumi_hosts, not(sumi_small_disk)),
    ignore = "needs user namespaces: mounts a small private disk"
)]
fn a_swap_file_that_meets_a_full_disk_is_reported_and_the_document_comes_back() {
    let env = small_disk!(300, "off");
    let doc = json!({"backend": "gimp", "width": 4000, "height": 4000});
    env.ok("s", "session.new", doc);
    env.ok("s", "gimp.layer.new", json!({"name": "mine"}));
    let before = names(&env);
    let o = layers(&env, 20);
    let e = refused(&o);
    assert_eq!(e["code"], "HOST_CRASHED");
    assert_eq!(e["details"]["lost_rounds"], 0, "{e}");
    assert_eq!(names(&env), before);
    assert!(layers(&env, 1).ok());
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
#[cfg_attr(
    all(sumi_hosts, not(sumi_small_disk)),
    ignore = "needs user namespaces: mounts a small private disk"
)]
fn nothing_is_started_on_a_disk_without_room() {
    let env = small_disk!(1000, "300M");
    let doc = json!({"backend": "gimp", "width": 400, "height": 300});
    env.ok("s", "session.new", doc);
    assert!(layers(&env, 1).ok());
    env.on_disk("printf old > disk/a.png; head -c 800M /dev/zero > disk/other");
    let before = names(&env);
    let p = json!({"path": env.path("disk/a.png"), "overwrite": true});
    for o in [
        layers(&env, 1),
        env.cmd("s", "gimp.layer.new", json!({"name": "x"})),
        env.cmd("s", "doc.export", p.clone()),
    ] {
        let e = refused(&o);
        assert_eq!(e["code"], "RESOURCE_LIMIT");
        assert!(
            e["fix_hint"]
                .as_str()
                .unwrap()
                .contains("SUMI_DISK_RESERVE")
        );
    }
    assert_eq!(names(&env), before);
    assert_eq!(env.on_disk("cat disk/a.png"), "old");
    let info = env.ok("s", "session.info", json!({}));
    let warnings = info["memory"]["warnings"].to_string();
    assert!(warnings.contains("nearly full"), "{warnings}");
    // The way out stays open, and so does everything that only looks.
    env.ok("s", "render.preview", json!({}));
    env.ok("s", "session.save", json!({"path": env.path("disk/d.xcf")}));
    env.on_disk("rm disk/other");
    assert!(env.cmd("s", "doc.export", p).ok());
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
#[cfg_attr(
    all(sumi_hosts, not(sumi_small_disk)),
    ignore = "needs user namespaces: mounts a small private disk"
)]
fn a_file_that_does_not_fit_leaves_the_old_one() {
    for (backend, name) in [("gimp", "a.bmp"), ("inkscape", "a.png")] {
        let env = small_disk!(200, "off");
        env.ok(
            "s",
            "session.new",
            json!({"backend": backend, "width": 3000, "height": 3000}),
        );
        let noise = "const s = svg.el('filter', {id: 'n'}); s.innerHTML = '<feTurbulence baseFrequency=\"0.9\"/>'; svg.el('rect', {width: 3000, height: 3000, filter: 'url(#n)'});";
        if backend == "inkscape" {
            env.script_ok("s", noise, None);
        }
        env.on_disk(&format!(
            "printf old > disk/{name}; head -c 1G /dev/zero > disk/other 2>/dev/null; truncate -s -1M disk/other"
        ));
        let p = json!({"path": env.path(&format!("disk/{name}")), "overwrite": true});
        let o = env.cmd("s", "doc.export", p);
        assert!(
            refused(&o)["message"].as_str().unwrap().contains("full"),
            "{}",
            o.stdout
        );
        assert_eq!(env.on_disk(&format!("cat disk/{name}")), "old");
        assert_eq!(env.on_disk("ls -A disk | grep -c sumi-part || true"), "0");
        assert!(!env.cmd("s", "session.info", json!({})).stdout.is_empty());
    }
}

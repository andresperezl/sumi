//! Scenario 6: ink painted in a GIMP session becomes vector paths in an Inkscape session through
//! the CLI (`inkscape.trace`), with rollback, undo, confinement and a missing potrace.

use serde_json::{Value, json};
use sumi_e2e::*;

fn path_ids(env: &Env, s: &str) -> Vec<String> {
    let v = env.ok(s, "doc.inspect", json!({}));
    let mut out = Vec::new();
    fn walk(n: &Value, out: &mut Vec<String>) {
        if n["tag"] == "path" {
            out.push(n["id"].as_str().unwrap_or("").to_string());
        }
        for c in n["children"].as_array().into_iter().flatten() {
            walk(c, out);
        }
    }
    for e in v["elements"].as_array().unwrap() {
        walk(e, &mut out);
    }
    out
}

#[test]
#[cfg_attr(
    all(sumi_hosts, not(sumi_potrace)),
    ignore = "needs potrace: it is not installed"
)]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn gimp_ink_becomes_paths_with_rollback_undo_and_confinement() {
    require_e2e!();
    let env = Env::new();

    // Paint ink in GIMP: a disc and a rectangle on white, and export it.
    env.ok(
        "g",
        "session.new",
        json!({"backend":"gimp","width":400,"height":300,"background":"#ffffff"}),
    );
    env.script_ok(
        "g",
        "gimp.select.ellipse({x:40,y:40,width:140,height:140});\n\
         gimp.draw.fill({layer:'Background', color:'#000000'});\n\
         gimp.select.rect({x:240,y:60,width:120,height:80});\n\
         gimp.draw.fill({layer:'Background', color:'#000000'});\n\
         gimp.select.set({action:'none'});\n\
         return 1;",
        None,
    );
    let ink = env.path_str("ink.png");
    env.ok("g", "doc.export", json!({"path": ink}));

    // Trace into an 800x600 Inkscape page through CLI flags.
    env.ok(
        "i",
        "session.new",
        json!({"backend":"inkscape","width":800,"height":600}),
    );
    let o = env.run_args(
        "i",
        &[
            "inkscape.trace",
            "--path",
            &ink,
            "--threshold",
            "0.5",
            "--turdsize",
            "4",
            "--id",
            "ink",
            "--width",
            "800",
            "--color",
            "#000000",
        ],
        60,
    );
    assert!(o.ok(), "{}\n{}", o.stdout, o.stderr);
    assert_eq!(o.json["ids"], json!(["ink"]));
    assert_eq!(o.json["items"][0]["subpaths"], 2, "{}", o.stdout);
    assert_eq!(o.json["box"]["height"], 600.0);
    assert_eq!(path_ids(&env, "i"), ["ink"]);
    assert_eq!(env.ok("i", "session.info", json!({}))["round"], 1);

    // The rendered paths match the GIMP raster (at 2x), on white.
    let r = env.ok(
        "i",
        "render.preview",
        json!({"max_size": 800, "background": "#ffffff"}),
    );
    let rendered = std::path::PathBuf::from(r["path"].as_str().unwrap());
    let reference = env.path("reference.png");
    magick(
        &[
            "-background",
            "white",
            &ink,
            "-alpha",
            "remove",
            "-filter",
            "point",
            "-resize",
            "800x600!",
        ],
        &reference,
    );
    let c = compare(&rendered, &reference);
    assert!(
        c.changed_pct < 1.5,
        "traced render differs from the raster: {c:?}"
    );

    // A script without a root cannot name any file.
    let o = env.cmd(
        "i",
        "script.run",
        json!({"code": format!("inkscape.trace({{path: {ink:?}, id: 'norot'}}); return 1;")}),
    );
    assert_eq!(o.cause_code(), "PERMISSION_DENIED", "{}", o.stdout);
    assert_eq!(o.err()["details"]["rolled_back"], true);
    assert_eq!(path_ids(&env, "i"), ["ink"]);

    // With a root: a relative image works, and a later throw rolls the trace back.
    let o = env.cmd(
        "i",
        "script.run",
        json!({"root": env.work, "code":
            "inkscape.trace({path: 'ink.png', id: 'second', color: '#cc0000', x: 100, y: 50, width: 200});\n\
             if (svg.$$('path').length !== 2) throw new Error('trace did not add a path');\n\
             throw new Error('boom');"}),
    );
    assert_eq!(o.err_code(), "SCRIPT_ERROR", "{}", o.stdout);
    assert_eq!(o.err()["details"]["rolled_back"], true);
    assert_eq!(
        path_ids(&env, "i"),
        ["ink"],
        "the traced path was rolled back"
    );
    assert_eq!(env.ok("i", "session.info", json!({}))["round"], 1);

    // The same script without the throw commits, mixes with DOM edits and sees the new ids.
    let o = env.cmd(
        "i",
        "script.run",
        json!({"root": env.work, "code":
            "const t = inkscape.trace({path: 'ink.png', id: 'second', color: '#cc0000', x: 100, y: 50, width: 200});\n\
             svg.byId('second').setAttribute('opacity', '0.5');\n\
             return {ids: t.ids, n: svg.$$('path').length, op: svg.byId('second').getAttribute('opacity')};"}),
    );
    assert!(o.ok(), "{}", o.stdout);
    assert_eq!(
        o.json["result"],
        json!({"ids": ["second"], "n": 2, "op": "0.5"})
    );
    assert_eq!(env.ok("i", "session.info", json!({}))["round"], 2);

    // Undo removes it in one step.
    env.ok("i", "snapshot.undo", json!({}));
    assert_eq!(path_ids(&env, "i"), ["ink"]);

    // Duplicate ids are refused and change nothing.
    let o = env.cmd("i", "inkscape.trace", json!({"path": ink, "id": "ink"}));
    assert_eq!(o.err_code(), "VALIDATION_ERROR", "{}", o.stdout);
    assert_eq!(o.err()["details"]["rolled_back"], true);
    assert_eq!(path_ids(&env, "i"), ["ink"]);

    // Several tones in one call; lighter levels are underneath.
    let o = env.cmd(
        "i",
        "inkscape.trace",
        json!({"path": ink, "id": "tone", "levels": [{"threshold": 0.3}, {"threshold": 0.7}], "color": "#223344"}),
    );
    assert!(o.ok(), "{}", o.stdout);
    assert_eq!(o.json["ids"], json!(["tone-2", "tone-1"]));

    // Confinement: a script cannot read an image outside its root, nor through a symlink.
    let outside = env.path("outside");
    let root = env.path("root");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(&root).unwrap();
    std::fs::copy(&ink, outside.join("secret.png")).unwrap();
    sumi_core::sys::symlink(outside.join("secret.png"), root.join("link.png")).unwrap();
    sumi_core::sys::symlink(&outside, root.join("linkdir")).unwrap();
    for target in [
        outside.join("secret.png").to_string_lossy().into_owned(),
        "../outside/secret.png".to_string(),
        "link.png".to_string(),
        "linkdir/secret.png".to_string(),
    ] {
        let o = env.cmd(
            "i",
            "script.run",
            json!({"root": root, "code": format!("inkscape.trace({{path: {target:?}, id: 'leak'}}); return 1;")}),
        );
        assert_eq!(
            o.cause_code(),
            "PERMISSION_DENIED",
            "{target}: {}",
            o.stdout
        );
    }
    assert!(!path_ids(&env, "i").contains(&"leak".to_string()));

    // A top-level call must name an absolute path that exists; hostile files are refused.
    let bogus = env.path("not-an-image.png");
    std::fs::write(&bogus, "<svg xmlns='http://www.w3.org/2000/svg'/>").unwrap();
    let o = env.cmd("i", "inkscape.trace", json!({"path": bogus}));
    assert_eq!(o.err_code(), "VALIDATION_ERROR", "{}", o.stdout);
    let o = env.cmd("i", "inkscape.trace", json!({"path": env.path("nope.png")}));
    assert_eq!(o.err_code(), "NOT_FOUND", "{}", o.stdout);

    // MCP-style call from the same session through `sumi_exec` is the CLI's `inkscape.trace`;
    // describe and search know the command.
    let d = env.run_args("i", &["describe", "inkscape.trace"], 30);
    assert!(d.stdout.contains("Trace a PNG or JPEG"), "{}", d.stdout);
    let s = env.run_args("i", &["search", "trace"], 30);
    assert!(s.stdout.contains("inkscape.trace"), "{}", s.stdout);

    env.cleanup();
    assert!(env.leftover_pids().is_empty(), "{:?}", env.leftover_pids());
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn missing_potrace_is_a_clear_error_and_doctor_reports_it() {
    require_e2e!();
    let env = Env::new().with_env("SUMI_POTRACE_BINARY", "/nonexistent/potrace");
    let png = env.path("in.png");
    magick(&["-size", "20x20", "xc:black"], &png);
    env.ok(
        "i",
        "session.new",
        json!({"backend":"inkscape","width":100,"height":100}),
    );
    let o = env.cmd("i", "inkscape.trace", json!({"path": png}));
    assert_eq!(o.code, 6, "{}", o.stdout);
    assert_eq!(o.err_code(), "HOST_UNAVAILABLE");
    let msg = o.err()["message"].as_str().unwrap();
    assert!(msg.contains("potrace"), "{msg}");
    let hint = o.err()["fix_hint"].as_str().unwrap();
    assert!(
        hint.contains("Install potrace") && hint.contains("sumi doctor"),
        "{hint}"
    );
    // The failed call neither changed nor broke the session.
    assert_eq!(env.ok("i", "session.info", json!({}))["round"], 0);
    env.script_ok(
        "i",
        "svg.el('rect',{id:'r',width:10,height:10}); return 1;",
        None,
    );
    let r = env.ok("i", "render.preview", json!({"max_size": 64}));
    assert!(!stats(std::path::Path::new(r["path"].as_str().unwrap())).blank);

    // doctor still succeeds overall and says tracing is unavailable.
    let d = env.run_args("x", &["doctor"], 60);
    assert_eq!(d.code, 0, "{}", d.stdout);
    let v = &d.json;
    assert_eq!(v["ok"], true);
    let p = v["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "potrace")
        .unwrap_or_else(|| panic!("no potrace check in {}", d.stdout));
    assert_eq!(p["ok"], false);
    assert!(
        p["detail"]
            .as_str()
            .unwrap()
            .contains("inkscape.trace is unavailable")
    );
    env.cleanup();
}

#[test]
#[cfg_attr(
    all(sumi_hosts, not(sumi_potrace)),
    ignore = "needs potrace: it is not installed"
)]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn doctor_reports_potrace_available() {
    require_e2e!();
    let env = Env::new();
    let d = env.run_args("x", &["doctor"], 60);
    assert_eq!(d.code, 0, "{}", d.stdout);
    let p = d.json["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "potrace")
        .unwrap()
        .clone();
    assert_eq!(p["ok"], true);
    assert!(p["detail"].as_str().unwrap().contains("potrace 1."), "{p}");
    env.cleanup();
}

#[test]
#[cfg_attr(
    all(sumi_hosts, not(sumi_potrace)),
    ignore = "needs potrace: it is not installed"
)]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn a_wash_traces_at_the_tone_gimp_showed() {
    require_e2e!();
    let env = Env::new();
    let (layer, flat) = (env.path("layer.png"), env.path("flat.png"));
    env.ok(
        "g",
        "session.new",
        json!({"backend": "gimp", "width": 60, "height": 40}),
    );
    let fill = "gimp.layer.new({name: 'w', fill: 'transparent'}); gimp.draw.fill({layer: 'w', color: 'rgba(0,0,0,0.35)'});";
    assert!(env.script("g", fill, None).ok());
    env.ok("g", "doc.export", json!({"path": layer, "layer": "w"}));
    env.ok("g", "doc.export", json!({"path": flat}));
    env.ok(
        "i",
        "session.new",
        json!({"backend": "inkscape", "width": 60, "height": 40}),
    );
    let tone = |p: &std::path::Path| {
        let v = env.ok("i", "inkscape.trace", json!({"path": p, "threshold": 0.9}));
        v["image"]["tones"]["median"].as_f64().unwrap()
    };
    let (a, b) = (tone(&layer), tone(&flat));
    assert!((a - b).abs() < 0.01 && (a - 0.827).abs() < 0.01, "{a} {b}");
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn reproducible_sessions_start_gimp_accordingly() {
    require_e2e!();
    let env = Env::new();
    let new = |r: Option<bool>| {
        let mut p = json!({"backend": "gimp", "width": 30, "height": 20});
        if let Some(r) = r {
            p["reproducible"] = json!(r);
        }
        env.ok("g", "session.new", p);
        let i = env.ok("g", "session.info", json!({}));
        let pid = i["host"]["pid"].as_u64().unwrap();
        let set = process_env(pid).contains("BABL_TOLERANCE=-1");
        assert_eq!(i["reproducible"], json!(set));
        (pid, set)
    };
    let (a, on) = new(Some(true));
    assert!(on);
    assert_eq!(new(Some(true)), (a, true));
    let (b, on) = new(None);
    assert!(b != a && !on);
    env.ok("g", "gimp.layer.new", json!({"name": "kept"}));
    // A file that does not open leaves the document, though GIMP was restarted for it.
    let bad = env.path("bad.png");
    std::fs::write(&bad, b"nope").unwrap();
    let o = env.cmd(
        "g",
        "session.open",
        json!({"path": bad, "reproducible": true}),
    );
    assert!(!o.ok());
    let layers = env.ok("g", "doc.inspect", json!({}))["layers"].to_string();
    assert!(layers.contains("kept"), "{layers}");
    let o = env.cmd(
        "i",
        "session.new",
        json!({"backend": "inkscape", "width": 9, "height": 9, "reproducible": true}),
    );
    assert_eq!(o.err_code(), "UNSUPPORTED");
}

/// The environment of a process: `/proc` on Linux, `ps -E` on macOS.
fn process_env(pid: u64) -> String {
    if cfg!(target_os = "macos") {
        let out = std::process::Command::new("ps")
            .args(["-E", "-ww", "-o", "command=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    } else {
        String::from_utf8_lossy(&std::fs::read(format!("/proc/{pid}/environ")).unwrap())
            .into_owned()
    }
}

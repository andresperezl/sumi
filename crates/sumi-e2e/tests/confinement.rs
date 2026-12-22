//! Scenario 4: what scripts, the PDB/GEGL allowlists and the Inkscape action allowlist refuse.

use serde_json::{Value, json};
use sumi_e2e::*;

struct Sandbox {
    env: Env,
    root: std::path::PathBuf,
    outside: std::path::PathBuf,
}

fn sandbox() -> Sandbox {
    let env = Env::new();
    let root = env.path("root");
    let outside = env.path("outside");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    magick(&["-size", "40x40", "xc:#00ff00"], &outside.join("pic.png"));
    magick(&["-size", "40x40", "xc:#0000ff"], &root.join("inside.png"));
    std::fs::write(outside.join("secret.txt"), "secret").unwrap();
    std::os::unix::fs::symlink(outside.join("pic.png"), root.join("link.png")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("linkdir")).unwrap();
    Sandbox { env, root, outside }
}

impl Sandbox {
    fn script_in_root(&self, session: &str, code: &str) -> Out {
        self.env.cmd(
            session,
            "script.run",
            json!({"code": code, "root": self.root}),
        )
    }
}

fn assert_denied(o: &Out, what: &str) {
    assert!(!o.ok(), "{what}: expected failure, got {}", o.stdout);
    assert_eq!(o.err_code(), "SCRIPT_ERROR", "{what}: {}", o.stdout);
    assert_eq!(o.cause_code(), "PERMISSION_DENIED", "{what}: {}", o.stdout);
    assert_eq!(o.err()["details"]["rolled_back"], true, "{what}");
}

fn layer_names(env: &Env, s: &str) -> Vec<String> {
    env.ok(s, "doc.inspect", json!({}))["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["name"].as_str().unwrap().to_string())
        .collect()
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn gimp_script_paths_outside_root_are_denied() {
    require_e2e!();
    let sb = sandbox();
    let s = "c";
    sb.env.ok(
        s,
        "session.new",
        json!({"backend":"gimp","width":100,"height":100}),
    );
    let out_pic = sb.outside.join("pic.png").to_string_lossy().into_owned();
    let out_secret = sb.outside.join("secret.txt").to_string_lossy().into_owned();
    let before = layer_names(&sb.env, s);

    // Reads: absolute, `..`, symlinked file, symlinked directory.
    for (what, path) in [
        ("absolute", out_pic.clone()),
        ("dotdot", "../outside/pic.png".to_string()),
        ("symlink file", "link.png".to_string()),
        ("symlink dir", "linkdir/pic.png".to_string()),
    ] {
        let o = sb.script_in_root(
            s,
            &format!("gimp.layer.from_file({{path:{}}})", json!(path)),
        );
        assert_denied(&o, &format!("from_file {what}"));
        let o = sb.script_in_root(s, &format!("sumi.image.stats({{path:{}}})", json!(path)));
        assert_denied(&o, &format!("image.stats {what}"));
    }
    for (what, path) in [
        ("absolute", out_secret.clone()),
        ("dotdot", "../outside/secret.txt".to_string()),
        ("symlink dir", "linkdir/secret.txt".to_string()),
    ] {
        let o = sb.script_in_root(s, &format!("return fs.read({})", json!(path)));
        assert_denied(&o, &format!("fs.read {what}"));
    }

    // Writes: export and preview destinations outside the root must not appear.
    for (what, rel, abs) in [
        (
            "absolute",
            sb.outside.join("w1.png"),
            sb.outside.join("w1.png"),
        ),
        (
            "dotdot",
            sb.root.join("../outside/w2.png"),
            sb.outside.join("w2.png"),
        ),
        (
            "symlink dir",
            sb.root.join("linkdir/w3.png"),
            sb.outside.join("w3.png"),
        ),
    ] {
        let p = rel.to_string_lossy().into_owned();
        let o = sb.script_in_root(s, &format!("sumi.doc.export({{path:{}}})", json!(p)));
        assert_denied(&o, &format!("doc.export {what}"));
        let o = sb.script_in_root(s, &format!("sumi.render.preview({{path:{}}})", json!(p)));
        assert_denied(&o, &format!("render.preview {what}"));
        let o = sb.script_in_root(s, &format!("fs.write({}, 'x')", json!(p)));
        assert_denied(&o, &format!("fs.write {what}"));
        assert!(!abs.exists(), "{what}: file created outside the root");
    }
    assert_eq!(
        std::fs::read_to_string(sb.outside.join("secret.txt")).unwrap(),
        "secret"
    );
    assert_eq!(
        layer_names(&sb.env, s),
        before,
        "denied calls changed the document"
    );

    // Sanity: the same operations work inside the root.
    let o = sb.script_in_root(
        s,
        "const r = gimp.layer.from_file({path:'inside.png'}); sumi.doc.export({path:'ok.png'}); return r;",
    );
    assert!(o.ok(), "{}", o.stdout);
    assert!(sb.root.join("ok.png").exists());
    assert_eq!(layer_names(&sb.env, s).len(), before.len() + 1);
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn script_without_root_has_no_file_access() {
    require_e2e!();
    let sb = sandbox();
    let s = "c";
    sb.env.ok(
        s,
        "session.new",
        json!({"backend":"gimp","width":100,"height":100}),
    );
    let inside = sb.root.join("inside.png").to_string_lossy().into_owned();
    let before = layer_names(&sb.env, s);
    for (what, code) in [
        (
            "from_file",
            format!("gimp.layer.from_file({{path:{}}})", json!(inside)),
        ),
        (
            "doc.export",
            format!("sumi.doc.export({{path:{}}})", json!(sb.root.join("n.png"))),
        ),
        (
            "render.preview",
            format!(
                "sumi.render.preview({{path:{}}})",
                json!(sb.root.join("n2.png"))
            ),
        ),
        (
            "image.stats",
            format!("sumi.image.stats({{path:{}}})", json!(inside)),
        ),
        ("fs.read", format!("return fs.read({})", json!(inside))),
        (
            "fs.write",
            format!("fs.write({}, 'x')", json!(sb.root.join("n3.txt"))),
        ),
    ] {
        let o = sb.env.cmd(s, "script.run", json!({"code": code}));
        assert_denied(&o, what);
    }
    for f in ["n.png", "n2.png", "n3.txt"] {
        assert!(!sb.root.join(f).exists(), "{f} was written without a root");
    }
    assert_eq!(layer_names(&sb.env, s), before);
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn script_cannot_call_session_open() {
    require_e2e!();
    let sb = sandbox();
    let s = "c";
    sb.env.ok(
        s,
        "session.new",
        json!({"backend":"gimp","width":100,"height":100}),
    );
    let o = sb.script_in_root(s, "sumi.session.open({path:'inside.png'})");
    assert_eq!(o.err_code(), "SCRIPT_ERROR");
    assert_eq!(o.cause_code(), "UNSUPPORTED", "{}", o.stdout);
    assert_eq!(o.err()["details"]["rolled_back"], true);
    // The session still holds the new 100x100 document, not inside.png.
    assert_eq!(sb.env.ok(s, "doc.inspect", json!({}))["width"], 100);
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn gimp_pdb_and_gegl_allowlists() {
    require_e2e!();
    let sb = sandbox();
    let s = "c";
    sb.env.ok(
        s,
        "session.new",
        json!({"backend":"gimp","width":100,"height":100}),
    );
    let target = sb
        .outside
        .join("pdb_out.png")
        .to_string_lossy()
        .into_owned();
    let cases: Vec<(&str, Value)> = vec![
        (
            "python-fu-eval",
            json!({"procedure":"python-fu-eval","args":{"code":"open('/tmp/pwned','w')"}}),
        ),
        (
            "gimp-file-load",
            json!({"procedure":"gimp-file-load","args":{"file":sb.outside.join("pic.png")}}),
        ),
        (
            "file-png-export",
            json!({"procedure":"file-png-export","args":{"file":target}}),
        ),
    ];
    for (name, params) in &cases {
        let o = sb.env.cmd(s, "gimp.pdb.run", params.clone());
        assert_eq!(o.code, 4, "{name}: {}", o.stdout);
        assert_eq!(o.err_code(), "PERMISSION_DENIED", "{name}: {}", o.stdout);
        // And from inside a script: wrapped as SCRIPT_ERROR with the same cause.
        let code = format!("sumi.gimp.pdb.run({})", params);
        let o = sb.script_in_root(s, &code);
        assert_denied(&o, name);
    }
    assert!(!sb.outside.join("pdb_out.png").exists());
    let o = sb.env.cmd(
        s,
        "gimp.filter.apply",
        json!({"layer":"Background","op":"gegl:load","props":{"path":sb.outside.join("pic.png")}}),
    );
    assert_eq!(o.code, 4, "{}", o.stdout);
    assert_eq!(o.err_code(), "PERMISSION_DENIED");
    let o = sb.script_in_root(
        s,
        &format!(
            "gimp.filter.apply({{layer:'Background', op:'gegl:load', props:{{path:{}}}}})",
            json!(sb.outside.join("pic.png"))
        ),
    );
    assert_denied(&o, "gegl:load in script");
    let o = sb.env.cmd(s, "gimp.filter.apply", json!({"layer":"Background","op":"gegl:png-save","props":{"path":sb.outside.join("g.png")}}));
    assert_eq!(o.err_code(), "PERMISSION_DENIED", "{}", o.stdout);
    assert!(!sb.outside.join("g.png").exists());
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn inkscape_action_allowlist() {
    require_e2e!();
    let sb = sandbox();
    let s = "ci";
    sb.env.ok(
        s,
        "session.new",
        json!({"backend":"inkscape","width":100,"height":100}),
    );
    let exported = sb.outside.join("act.png").to_string_lossy().into_owned();
    for (what, actions) in [
        (
            "file-open",
            json!([format!(
                "file-open:{}",
                sb.outside.join("pic.png").display()
            )]),
        ),
        (
            "export-do",
            json!([format!("export-filename:{exported}"), "export-do"]),
        ),
        ("quit", json!(["quit"])),
    ] {
        let o = sb
            .env
            .cmd(s, "inkscape.action.run", json!({"actions": actions}));
        assert_eq!(o.code, 4, "{what}: {}", o.stdout);
        assert_eq!(o.err_code(), "PERMISSION_DENIED", "{what}: {}", o.stdout);
        let o = sb.script_in_root(s, &format!("inkscape.action.run({{actions:{actions}}})"));
        assert_denied(&o, what);
    }
    assert!(!sb.outside.join("act.png").exists());
    // An allowlisted action still works, and the session survives the refusals.
    sb.env.script_ok(
        s,
        "svg.el('rect',{id:'r',x:1,y:1,width:5,height:5}); return 1",
        None,
    );
    let o = sb.env.cmd(
        s,
        "inkscape.action.run",
        json!({"actions": ["select-by-id:r", "select-clear"]}),
    );
    assert!(o.ok(), "{}", o.stdout);
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn infinite_loop_times_out_and_rolls_back() {
    require_e2e!();
    let sb = sandbox();
    let s = "c";
    sb.env.ok(
        s,
        "session.new",
        json!({"backend":"gimp","width":100,"height":100}),
    );
    let before = layer_names(&sb.env, s);
    let o = sb.env.cmd(
        s,
        "script.run",
        json!({"code":"gimp.layer.new({name:'zzz'}); fs.write('t.txt','x'); while(true){}","timeout_ms":1000,"root":sb.root}),
    );
    assert_eq!(o.err_code(), "TIMEOUT", "{}", o.stdout);
    assert!(o.ms < 3000, "timeout took {} ms", o.ms);
    assert_eq!(o.err()["details"]["rolled_back"], true);
    assert_eq!(
        layer_names(&sb.env, s),
        before,
        "layer survived the timeout"
    );
    assert!(!sb.root.join("t.txt").exists());
    // The session is still usable.
    assert!(sb.script_in_root(s, "return 1").ok());
}

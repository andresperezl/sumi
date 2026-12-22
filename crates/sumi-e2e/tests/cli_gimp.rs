//! Scenario 1: a GIMP session driven through the CLI, round by round, checking pixels.

use serde_json::json;
use sumi_e2e::*;

fn fixture(env: &Env) -> std::path::PathBuf {
    let p = env.path("base.png");
    magick(
        &[
            "-size",
            "320x240",
            "(",
            "gradient:red-blue",
            ")",
            "(",
            "pattern:checkerboard",
            "-resize",
            "320x240!",
            ")",
            "-compose",
            "multiply",
            "-composite",
        ],
        &p,
    );
    p
}

fn preview(env: &Env, session: &str) -> std::path::PathBuf {
    let r = env.ok(session, "render.preview", json!({"max_size": 256}));
    let p = std::path::PathBuf::from(r["path"].as_str().unwrap());
    assert!(!stats(&p).blank);
    p
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn gimp_rounds_rollback_undo_export_save() {
    require_e2e!();
    let env = Env::new();
    let s = "g";
    let base = fixture(&env);
    let open = env.ok(s, "session.open", json!({"path": base}));
    assert_eq!(open["backend"], "gimp");
    assert_eq!(open["width"], 320.0);
    assert_eq!(open["height"], 240.0);
    let p0 = preview(&env, s);

    // Round 1 via `sumi script FILE --root DIR`: selective blur, text layer, fs.write.
    let r1js = env.path("round1.js");
    std::fs::write(
        &r1js,
        "gimp.select.rect({x:0,y:0,width:160,height:240});\n\
         gimp.filter.apply({layer:'Background', op:'gegl:gaussian-blur', props:{'std-dev-x':6,'std-dev-y':6}});\n\
         gimp.select.set({action:'none'});\n\
         gimp.text.new({name:'title', text:'Hello', x:180, y:20, size:40, color:'#ffffff'});\n\
         fs.write('out1.txt','hi');\n\
         return sumi.doc.inspect({}).layers.map(l => l.name);",
    )
    .unwrap();
    let o = env.run_args(
        s,
        &[
            "script",
            r1js.to_str().unwrap(),
            "--root",
            env.work.to_str().unwrap(),
            "--json",
            r#"{"post":{"preview":{"max_size":256}}}"#,
        ],
        120,
    );
    assert!(o.ok(), "{}\n{}", o.stdout, o.stderr);
    assert_eq!(o.json["result"], json!(["title", "Background"]));
    assert_eq!(o.json["round"], 1);
    assert_eq!(o.json["mutated"], true);
    assert_eq!(std::fs::read_to_string(env.path("out1.txt")).unwrap(), "hi");
    let p1 = assert_preview(&o.json);
    let c = compare(&p0, &p1);
    assert!(c.changed_pct > 0.5, "round 1 changed {}", c.changed_pct);
    // Only the blurred half and the text region may change: the untouched right edge is identical.
    let right = tempfile::tempdir().unwrap();
    for (n, p) in [("a", &p0), ("b", &p1)] {
        magick_crop(p, &right.path().join(format!("{n}.png")), "60x192+196+60");
    }
    let rc = compare(&right.path().join("a.png"), &right.path().join("b.png"));
    assert_eq!(rc.rmse, 0.0, "selection leaked outside the blur region");

    // Round 2: gradient layer in multiply mode.
    let o = env.script(
        s,
        "gimp.layer.new({name:'grad', fill:'transparent', mode:'multiply'});\n\
         gimp.draw.gradient({layer:'grad', start:[0,0], end:[320,0], colors:['#ffffff','#3060a0']});\n\
         return sumi.doc.inspect({}).layers.find(l => l.name==='grad').mode;",
        Some(json!({"preview":{"max_size":256}})),
    );
    assert!(o.ok(), "{}", o.stdout);
    assert!(o.json["result"].as_str().unwrap().contains("multiply"));
    let p2 = assert_preview(&o.json);
    assert!(compare(&p1, &p2).changed_pct > 5.0);

    // Round 3: colour adjust.
    let o = env.script(
        s,
        "gimp.color.adjust({layer:'Background', hue:60, saturation:-30});",
        Some(json!({"preview":{"max_size":256}})),
    );
    assert!(o.ok(), "{}", o.stdout);
    let p3 = assert_preview(&o.json);
    assert!(compare(&p2, &p3).changed_pct > 1.0);
    assert_eq!(o.json["round"], 3);

    // Failing round: edits, overwrite an existing file, create a new one, then throw.
    let o = env.script(
        s,
        "gimp.layer.delete({layer:'grad'});\n\
         gimp.layer.new({name:'junk', fill:'#ff0000'});\n\
         fs.write('out1.txt','CHANGED');\n\
         fs.write('brand_new.txt','new');\n\
         throw new Error('boom');",
        None,
    );
    assert_eq!(o.code, 1, "{}", o.stdout);
    assert_eq!(o.err_code(), "SCRIPT_ERROR");
    assert_eq!(o.err()["details"]["rolled_back"], true);
    let restored = o.err()["details"]["files_restored"].to_string();
    assert!(
        restored.contains("out1.txt") && restored.contains("brand_new.txt"),
        "{restored}"
    );
    assert_eq!(std::fs::read_to_string(env.path("out1.txt")).unwrap(), "hi");
    assert!(!env.path("brand_new.txt").exists());
    let after_fail = preview(&env, s);
    assert_eq!(
        compare(&p3, &after_fail).rmse,
        0.0,
        "failed round changed pixels"
    );
    let info = env.ok(s, "session.info", json!({}));
    assert_eq!(
        info["round"], 3,
        "failed round must not advance the round counter"
    );
    let layers = env.ok(s, "doc.inspect", json!({}));
    let names: Vec<_> = layers["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["name"].as_str().unwrap().to_string())
        .collect();
    assert!(
        names.contains(&"grad".to_string()) && !names.contains(&"junk".to_string()),
        "{names:?}"
    );

    // Undo two rounds: back to the state after round 1.
    let u = env.ok(s, "snapshot.undo", json!({"steps": 2}));
    assert_eq!(u["undone"], 2);
    assert_eq!(u["round"], 1);
    let undone = preview(&env, s);
    assert_eq!(
        compare(&p1, &undone).rmse,
        0.0,
        "undo did not restore round 1"
    );

    // Export JPEG; a second export to the same path refuses.
    let jpg = env.path_str("out.jpg");
    let e = env.ok(s, "doc.export", json!({"path": jpg}));
    assert_eq!(e["width"], 320);
    let bytes = std::fs::read(&jpg).unwrap();
    assert_eq!(&bytes[..3], &[0xff, 0xd8, 0xff]);
    let e2 = env.cmd(s, "doc.export", json!({"path": jpg}));
    assert_eq!(e2.code, 5, "{}", e2.stdout);
    assert_eq!(e2.err_code(), "ALREADY_EXISTS");
    assert_eq!(
        std::fs::read(&jpg).unwrap(),
        bytes,
        "refused export modified the file"
    );

    // Save XCF, close, reopen in a new session; the pixels match.
    let xcf = env.path_str("doc.xcf");
    env.ok(s, "session.save", json!({"path": xcf}));
    assert!(std::fs::metadata(&xcf).unwrap().len() > 100);
    env.ok(s, "session.close", json!({}));
    let reopened = env.ok("g2", "session.open", json!({"path": xcf}));
    assert_eq!(reopened["format"], "xcf");
    let names: Vec<_> = env.ok("g2", "doc.inspect", json!({}))["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["name"].as_str().unwrap().to_string())
        .collect();
    assert!(
        names.contains(&"title".to_string()),
        "text layer lost: {names:?}"
    );
    let p_re = preview(&env, "g2");
    assert_eq!(
        compare(&undone, &p_re).rmse,
        0.0,
        "XCF round trip changed pixels"
    );
    env.ok("g2", "session.close", json!({}));
}

fn magick_crop(src: &std::path::Path, dst: &std::path::Path, geom: &str) {
    magick(&[src.to_str().unwrap(), "-crop", geom, "+repage"], dst);
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn gimp_invalid_call_leaves_document_unchanged() {
    require_e2e!();
    let env = Env::new();
    let s = "g";
    let base = fixture(&env);
    env.ok(s, "session.open", json!({"path": base}));
    let p0 = preview(&env, s);
    // Validation error directly (not in a script): exit 1, no round, no change.
    let o = env.cmd(s, "gimp.layer.delete", json!({"layer": "does-not-exist"}));
    assert!(!o.ok());
    assert!(
        ["NOT_FOUND", "VALIDATION_ERROR"].contains(&o.err_code().as_str()),
        "{}",
        o.stdout
    );
    // Unknown param is refused with usage-like failure, nothing mutated.
    let o = env.cmd(s, "gimp.layer.new", json!({"name": "x", "bogus": 1}));
    assert!(!o.ok());
    assert_eq!(o.err_code(), "VALIDATION_ERROR");
    // rollback:true probe restores the document and files even on success.
    let o = env.script(
        s,
        "gimp.layer.new({name:'probe', fill:'#00ff00'}); fs.write('probe.txt','p'); return 1;",
        None,
    );
    assert!(o.ok());
    let probe = env.cmd(
        s,
        "script.run",
        json!({"code":"gimp.layer.new({name:'probe2', fill:'#00ff00'}); fs.write('probe2.txt','p'); return 1;","root":env.work,"rollback":true}),
    );
    assert!(probe.ok(), "{}", probe.stdout);
    assert!(
        !env.path("probe2.txt").exists(),
        "rollback probe kept a file"
    );
    let names: Vec<_> = env.ok(s, "doc.inspect", json!({}))["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["name"].as_str().unwrap().to_string())
        .collect();
    assert!(
        names.contains(&"probe".to_string()) && !names.contains(&"probe2".to_string()),
        "{names:?}"
    );
    env.ok(s, "snapshot.undo", json!({}));
    let p1 = preview(&env, s);
    assert_eq!(compare(&p0, &p1).rmse, 0.0);
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn a_script_result_repeats_the_warnings_of_its_commands() {
    require_e2e!();
    let env = Env::new();
    env.ok(
        "w",
        "session.new",
        json!({"backend": "gimp", "width": 200, "height": 200, "background": "#4080c0"}),
    );
    env.ok(
        "w",
        "gimp.filter.apply",
        json!({"layer": "Background", "op": "gegl:noise-rgb"}),
    );
    env.ok("w", "doc.export", json!({"path": env.path("whole.jpg")}));
    let whole = std::fs::read(env.path("whole.jpg")).unwrap();
    std::fs::write(env.path("cut.jpg"), &whole[..whole.len() / 2]).unwrap();
    let r = env.script_ok(
        "w",
        "gimp.layer.from_file({path: 'cut.jpg'}); return 1",
        None,
    );
    assert_eq!(r["warnings"][0]["code"], "truncated_file", "{r}");
    let r = env.script_ok("w", "gimp.layer.new({name: 'n'}); return 1", None);
    assert!(r.get("warnings").is_none(), "{r}");
}

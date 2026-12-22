//! Scenario 3: `sumi mcp` over stdio, both backends.

use serde_json::{Value, json};
use sumi_e2e::*;

fn save(dir: &std::path::Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

fn sc(r: &Value) -> &Value {
    &r["structuredContent"]
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn mcp_both_backends_round_trip() {
    require_e2e!();
    let env = Env::new();
    let work = env.work.clone();
    let imgs = tempfile::tempdir().unwrap();
    let mut m = Mcp::spawn(&env, &work);
    let init = m.initialize();
    assert!(init["result"]["serverInfo"]["name"].is_string(), "{init}");

    let tools = m.rpc("tools/list", json!({}))["result"]["tools"].clone();
    let tools = tools.as_array().unwrap();
    assert_eq!(
        tools.len(),
        16,
        "{:?}",
        tools.iter().map(|t| t["name"].clone()).collect::<Vec<_>>()
    );
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    for n in [
        "session_new",
        "script_run",
        "render_preview",
        "snapshot_undo",
        "sumi_exec",
        "doc_export",
        "session_close",
        "session_list",
        "sumi_describe",
    ] {
        assert!(names.contains(&n), "missing tool {n}: {names:?}");
    }
    for t in tools {
        let n = t["name"].as_str().unwrap();
        if ![
            "session_list",
            "sumi_describe",
            "sumi_search",
            "sumi_guide",
            "sumi_doctor",
            "session_stop_all",
        ]
        .contains(&n)
            && !n.starts_with("sumi_")
        {
            assert!(
                t["inputSchema"]["properties"].get("session").is_some(),
                "{n} has no `session` property"
            );
        }
    }

    let cases = [
        (
            "m-gimp",
            "gimp",
            "gimp.layer.new({name:'sky', fill:'#4080c0'}); gimp.select.ellipse({x:100,y:60,width:200,height:200}); \
             gimp.draw.fill({layer:'sky', color:'#ffd040'}); gimp.select.set({action:'none'}); \
             return sumi.doc.inspect({}).layers.length",
            "gimp.layer.delete({layer:'sky'}); fs.write('mcp_bad.txt','x'); undefinedFunction()",
        ),
        (
            "m-ink",
            "inkscape",
            "svg.el('rect',{x:0,y:0,width:400,height:300,fill:'#eee'}); svg.el('circle',{id:'c',cx:200,cy:150,r:90,fill:'#c33'}); \
             svg.text('mcp',{x:20,y:50,'font-size':40}); return svg.bbox('c')",
            "svg.byId('c').remove(); fs.write('mcp_bad.txt','x'); throw new Error('bad')",
        ),
    ];
    for (sess, backend, code, bad) in cases {
        let r = m.call(
            "session_new",
            json!({"session": sess, "backend": backend, "width": 1600, "height": 1200}),
        );
        assert_ne!(r["isError"], true, "{r}");
        assert_eq!(sc(&r)["backend"], backend);

        // Round 1 with a preview: exactly one image block, a PNG no larger than 768 px.
        let r = m.call(
            "script_run",
            json!({"session": sess, "root": ".", "code": code, "post": {"preview": {}}}),
        );
        assert_ne!(r["isError"], true, "{r}");
        let images = mcp_images(&r);
        assert_eq!(images.len(), 1, "{backend}: expected one image block: {r}");
        let (w, h) = png_size(&images[0]);
        assert!(
            w.max(h) <= 768 && w.max(h) >= 200,
            "{backend}: preview {w}x{h}"
        );
        let p1 = save(imgs.path(), &format!("{backend}_1.png"), &images[0]);
        assert!(!stats(&p1).blank);
        assert_eq!(sc(&r)["round"], 1);

        // The attached image shows the document: compare it with a full-size export of the same
        // state, downscaled independently of the preview pipeline.
        let full = work.join(format!("mcp_{backend}_full.png"));
        let r_exp = m.call(
            "doc_export",
            json!({"session": sess, "path": full.to_string_lossy()}),
        );
        assert_ne!(r_exp["isError"], true, "{r_exp}");
        let small = imgs.path().join(format!("{backend}_full_small.png"));
        sumi_imaging::downscale_png(&full, &small, w.max(h)).unwrap();
        let c = compare(&p1, &small);
        eprintln!(
            "{backend}: MCP image vs export rmse {:.2} psnr {:.1}",
            c.rmse, c.psnr
        );
        assert!(
            c.rmse < 8.0,
            "{backend}: MCP image differs from the document: rmse {} psnr {}",
            c.rmse,
            c.psnr
        );
        std::fs::remove_file(&full).unwrap();

        // Failing round: isError, two text blocks, file rolled back.
        let bad_file = work.join("mcp_bad.txt");
        let r = m.call(
            "script_run",
            json!({"session": sess, "root": ".", "code": bad}),
        );
        assert_eq!(r["isError"], true, "{r}");
        let texts = mcp_texts(&r);
        assert_eq!(texts.len(), 2, "{r}");
        assert!(texts[0].starts_with("SCRIPT_ERROR"), "{}", texts[0]);
        let full: Value = serde_json::from_str(&texts[1]).expect("second block is the error JSON");
        assert_eq!(full["error"]["details"]["rolled_back"], true, "{full}");
        assert!(
            !bad_file.exists(),
            "{backend}: failed round left mcp_bad.txt"
        );

        // Preview unchanged by the failed round.
        let r = m.call("render_preview", json!({"session": sess}));
        let images = mcp_images(&r);
        assert_eq!(images.len(), 1);
        let p_after = save(
            imgs.path(),
            &format!("{backend}_after_fail.png"),
            &images[0],
        );
        assert_eq!(
            compare(&p1, &p_after).rmse,
            0.0,
            "{backend}: failed round changed the document"
        );

        // Undo the committed round: the blank starting state, compared with reference + attach:full.
        let r = m.call("snapshot_undo", json!({"session": sess}));
        assert_ne!(r["isError"], true, "{r}");
        assert_eq!(sc(&r)["round"], 0);
        let r = m.call(
            "render_preview",
            json!({"session": sess, "reference": p1, "attach": "full"}),
        );
        assert_eq!(
            mcp_images(&r).len(),
            2,
            "{backend}: reference + attach:full gives two images: {r}"
        );
        let refr = &sc(&r)["reference"];
        assert!(
            refr["rmse"].as_f64().unwrap() > 1.0,
            "{backend}: undo should differ from round 1: {refr}"
        );
        assert!(refr["changed_pct"].as_f64().unwrap() > 1.0);

        let r = m.call(
            "sumi_exec",
            json!({"session": sess, "command": "doc.inspect", "params": {}}),
        );
        assert_ne!(r["isError"], true, "{r}");
        let r = m.call(
            "doc_export",
            json!({"session": sess, "path": format!("mcp_{backend}.png")}),
        );
        assert_ne!(r["isError"], true, "{r}");
        let out = work.join(format!("mcp_{backend}.png"));
        assert!(out.exists(), "doc_export wrote relative to the server cwd");
        let r2 = m.call(
            "doc_export",
            json!({"session": sess, "path": format!("mcp_{backend}.png")}),
        );
        assert_eq!(r2["isError"], true);
        assert!(mcp_texts(&r2)[0].starts_with("ALREADY_EXISTS"));
        let r = m.call("session_close", json!({"session": sess}));
        assert_ne!(r["isError"], true, "{r}");
    }

    let r = m.call("session_list", json!({}));
    assert_ne!(r["isError"], true);
    let r = m.call("sumi_describe", json!({"command": "gimp.filter.apply"}));
    assert!(mcp_texts(&r).join("").contains("gimp.filter.apply"));
    let r = m.call(
        "sumi_exec",
        json!({"session": "nope-x", "command": "gimp.layer.new", "params": {}}),
    );
    assert_eq!(r["isError"], true);
    assert_eq!(mcp_texts(&r).len(), 2);
    assert_eq!(m.close(), 0, "closing stdin must exit 0");
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn a_round_whose_answer_was_lost_is_counted_by_the_next_session_info() {
    require_e2e!();
    let env = Env::new();
    let work = env.work.clone();
    let mut m = Mcp::spawn(&env, &work);
    m.initialize();
    let s = "lost-answer";
    let r = m.call(
        "session_new",
        json!({"session": s, "backend": "inkscape", "width": 100, "height": 100}),
    );
    assert!(r.get("isError").is_none(), "{r}");
    let before = sc(&m.call("session_info", json!({"session": s})))["round"]
        .as_u64()
        .unwrap();
    m.call_and_forget(
        "script_run",
        json!({"session": s, "timeout_ms": 30000, "code":
            "const t = Date.now(); while (Date.now() - t < 3000) {} svg.el('rect', {id: 'marker', width: 5, height: 5})"}),
    );
    std::thread::sleep(std::time::Duration::from_millis(700));
    m.child.kill().unwrap();
    m.child.wait().unwrap();

    let mut m = Mcp::spawn(&env, &work);
    m.initialize();
    let asked = std::time::Instant::now();
    let info = m.call("session_info", json!({"session": s}));
    assert!(
        asked.elapsed().as_millis() > 1500,
        "session_info must wait for the round still running"
    );
    assert_eq!(sc(&info)["round"].as_u64().unwrap(), before + 1, "{info}");
    let r = m.call(
        "script_run",
        json!({"session": s, "rollback": true, "code": "return svg.byId('marker') !== null"}),
    );
    assert_eq!(sc(&r)["result"], true, "{r}");
    m.call("session_close", json!({"session": s}));
    m.close();
}

//! Scenario 2: an Inkscape session driven through the CLI: DOM edits, geometry commands,
//! rollback, undo, exports, save/reopen and the reference sanitizer.

use serde_json::{Value, json};
use sumi_e2e::*;

const S: &str = "ink";

fn new_session(env: &Env, session: &str) {
    let r = env.ok(
        session,
        "session.new",
        json!({"backend":"inkscape","width":800,"height":600}),
    );
    assert_eq!(r["backend"], "inkscape");
    assert_eq!(r["width"], 800.0);
}

fn preview(env: &Env, session: &str) -> std::path::PathBuf {
    let r = env.ok(session, "render.preview", json!({"max_size": 256}));
    std::path::PathBuf::from(r["path"].as_str().unwrap())
}

fn bbox(env: &Env, session: &str, id: &str) -> Value {
    let r = env.ok(session, "inkscape.query", json!({"ids":[id]}));
    r["items"][0].clone()
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn inkscape_rounds_geometry_rollback_undo_export() {
    require_e2e!();
    let env = Env::new();
    new_session(&env, S);
    let p0 = preview(&env, S);

    // Round 1: DOM helpers.
    let o = env.script(
        S,
        "svg.el('rect',{id:'bg',x:0,y:0,width:800,height:600,fill:'#eeeeee'});\n\
         svg.layer('art');\n\
         svg.el('rect',{id:'a',x:100,y:100,width:200,height:100,fill:'#cc3333'});\n\
         svg.el('circle',{id:'b',cx:250,cy:200,r:80,fill:'#3333cc'});\n\
         svg.text('Hi',{id:'t',x:50,y:500,'font-size':60});\n\
         fs.write('i1.txt','one');\n\
         return doc.querySelectorAll('rect,circle,text').length;",
        Some(json!({"preview":{"max_size":256}})),
    );
    assert!(o.ok(), "{}\n{}", o.stdout, o.stderr);
    assert_eq!(o.json["result"], 4);
    let p1 = assert_preview(&o.json);
    assert!(compare(&p0, &p1).changed_pct > 5.0);
    assert_eq!(std::fs::read_to_string(env.path("i1.txt")).unwrap(), "one");

    // Round 2: union, text to path, align to page, style.
    let o = env.script(
        S,
        "const u = inkscape.path.boolean({op:'union', ids:['a','b']});\n\
         const t = inkscape.object.to_path({ids:['t']});\n\
         const al = inkscape.object.align({ids:u.ids, h:'hcenter', relative_to:'page'});\n\
         svg.style(u.ids[0], {fill:'#33aa33'});\n\
         return {u, t, al};",
        Some(json!({"preview":{"max_size":256}})),
    );
    assert!(o.ok(), "{}\n{}", o.stdout, o.stderr);
    let r = &o.json["result"];
    assert_eq!(r["u"]["ids"], json!(["a"]));
    assert_eq!(r["u"]["removed"], json!(["b"]));
    assert_eq!(r["t"]["ids"], json!(["t"]));
    let p2 = assert_preview(&o.json);
    assert!(compare(&p1, &p2).changed_pct > 1.0);
    let bb = bbox(&env, S, "a");
    let cx = bb["x"].as_f64().unwrap() + bb["width"].as_f64().unwrap() / 2.0;
    assert!((cx - 400.0).abs() < 1.0, "not centred on the page: {bb}");
    assert!(
        bb["width"].as_f64().unwrap() > 200.0,
        "union should span both shapes: {bb}"
    );
    // The text became a path (no <text> left, a path with the aria-label).
    let r = env.ok(S, "inkscape.query", json!({"selector":"text"}));
    assert_eq!(
        r["items"].as_array().unwrap().len(),
        0,
        "text survived to_path: {r}"
    );
    let t_after = bbox(&env, S, "t");
    assert!(t_after["width"].as_f64().unwrap() > 10.0);

    // Failing round: DOM edit + geometry command + file write, then throw.
    let o = env.script(
        S,
        "svg.byId('bg').remove();\n\
         inkscape.object.align({ids:['a'], h:'left', relative_to:'page'});\n\
         fs.write('i1.txt','CHANGED'); fs.write('i2.txt','new');\n\
         throw new Error('boom');",
        None,
    );
    assert_eq!(o.code, 1, "{}", o.stdout);
    assert_eq!(o.err_code(), "SCRIPT_ERROR");
    assert_eq!(o.err()["details"]["rolled_back"], true);
    let restored = o.err()["details"]["files_restored"].to_string();
    assert!(
        restored.contains("i1.txt") && restored.contains("i2.txt"),
        "{restored}"
    );
    assert_eq!(std::fs::read_to_string(env.path("i1.txt")).unwrap(), "one");
    assert!(!env.path("i2.txt").exists());
    let bb2 = bbox(&env, S, "a");
    assert_eq!(bb, bb2, "rolled back geometry differs");
    let after_fail = preview(&env, S);
    assert_eq!(
        compare(&p2, &after_fail).rmse,
        0.0,
        "failed round changed the render"
    );
    assert_eq!(env.ok(S, "session.info", json!({}))["round"], 2);

    // A script that only reads does not add an undo step; undo returns to round 1.
    env.script_ok(S, "return doc.querySelectorAll('*').length;", None);
    let u = env.ok(S, "snapshot.undo", json!({}));
    assert_eq!(u["undone"], 1);
    assert_eq!(u["round"], 1);
    let undone = preview(&env, S);
    assert_eq!(
        compare(&p1, &undone).rmse,
        0.0,
        "undo did not restore round 1"
    );

    // Exports.
    let pdf = env.path_str("out.pdf");
    env.ok(S, "doc.export", json!({"path": pdf}));
    assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF"));
    let png = env.path_str("out.png");
    let e = env.ok(S, "doc.export", json!({"path": png, "width": 1200}));
    assert_eq!(e["width"], 1200);
    assert_eq!(png_size(&std::fs::read(&png).unwrap()), (1200, 900));
    let plain = env.path_str("plain.svg");
    env.ok(
        S,
        "doc.export",
        json!({"path": plain, "format": "plain-svg"}),
    );
    let txt = std::fs::read_to_string(&plain).unwrap();
    assert!(txt.contains("<svg") && txt.contains("id=\"a\""));
    assert!(
        !txt.contains("inkscape:") && !txt.contains("sodipodi:"),
        "plain SVG kept Inkscape namespaces"
    );
    let again = env.cmd(S, "doc.export", json!({"path": pdf}));
    assert_eq!(again.code, 5);
    assert_eq!(again.err_code(), "ALREADY_EXISTS");

    // Save, close, reopen: same render.
    let svg = env.path_str("doc.svg");
    env.ok(S, "session.save", json!({"path": svg}));
    assert!(std::fs::read_to_string(&svg).unwrap().contains("id=\"a\""));
    env.ok(S, "session.close", json!({}));
    let re = env.ok("ink2", "session.open", json!({"path": svg}));
    assert_eq!(re["backend"], "inkscape");
    let reopened = preview(&env, "ink2");
    assert_eq!(
        compare(&undone, &reopened).rmse,
        0.0,
        "reopened SVG renders differently"
    );
    env.ok("ink2", "session.close", json!({}));
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn inkscape_image_under_root_renders() {
    require_e2e!();
    let env = Env::new();
    magick(&["-size", "400x300", "xc:#ff0000"], &env.path("red.png"));
    new_session(&env, S);
    let before = preview(&env, S);
    let code = format!(
        "svg.el('image',{{id:'im',x:0,y:0,width:400,height:300,href:'{}'}}); return 1;",
        env.path_str("red.png")
    );
    let o = env.script(S, &code, Some(json!({"preview":{"max_size":256}})));
    assert!(o.ok(), "{}", o.stdout);
    let after = assert_preview(&o.json);
    let c = compare(&before, &after);
    assert!(
        c.changed_pct > 20.0 && c.changed_pct < 30.0,
        "red image should cover 25%: {}",
        c.changed_pct
    );
    // The top-left pixel is red: check via image.stats mean luma drop (white 255 -> red ~54..76).
    let st = stats(&after);
    assert!(st.mean_luma < 230.0, "{st:?}");
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn inkscape_forbidden_references_are_denied() {
    require_e2e!();
    let env = Env::new();
    new_session(&env, S);
    let ok_preview = preview(&env, S);
    let nested = "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='5' height='5'><image xlink:href='/etc/hostname' width='5' height='5'/></svg>";
    for href in [
        "/etc/hostname",
        "http://127.0.0.1:9/x.png",
        "https://example.com/x.png",
        "file:///etc/hostname",
        nested,
    ] {
        let o = env.cmd(
            S,
            "script.run",
            json!({"code":"svg.el('image',{id:'bad',x:0,y:0,width:50,height:50,href:params.h}); return 1",
                   "params":{"h":href},"root":env.work,"post":{"preview":{"max_size":128}}}),
        );
        // The round that adds the reference fails and rolls back ...
        assert_eq!(o.err_code(), "SCRIPT_ERROR", "{href}: {}", o.stdout);
        assert_eq!(o.cause_code(), "PERMISSION_DENIED", "{href}: {}", o.stdout);
        assert_eq!(o.json["error"]["details"]["rolled_back"], true, "{href}");
        // ... so the document is untouched and still renders.
        let back = preview(&env, S);
        assert_eq!(
            compare(&ok_preview, &back).rmse,
            0.0,
            "{href}: document changed by a refused round"
        );
    }
    // A relative reference in an unsaved document has no directory to resolve against.
    let o = env.cmd(
        S,
        "script.run",
        json!({"code":"svg.el('image',{href:'pic.png',width:5,height:5}); return 1","root":env.work}),
    );
    assert_eq!(o.cause_code(), "PERMISSION_DENIED", "{}", o.stdout);
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn inkscape_script_fs_stays_in_root() {
    require_e2e!();
    let env = Env::new();
    new_session(&env, S);
    let o = env.script(S, "fs.write('../escape.txt','x'); return 1", None);
    assert_eq!(o.err_code(), "SCRIPT_ERROR");
    assert_eq!(o.cause_code(), "PERMISSION_DENIED", "{}", o.stdout);
    assert!(!env.work.parent().unwrap().join("escape.txt").exists());
}

/// A group and a gradient both called "skin" made url(#skin) resolve to the group,
/// and the shapes vanished from the preview without an error.
#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn duplicate_ids_fail_the_round_instead_of_vanishing() {
    require_e2e!();
    let env = Env::new();
    new_session(&env, S);
    let blank = preview(&env, S);
    let o = env.script(
        S,
        "const grp = svg.el('g', {id: 'skin'});
         const g = svg.el('linearGradient', {id: 'skin'}, svg.el('defs'));
         svg.el('circle', {cx: 100, cy: 100, r: 80, fill: 'url(#skin)'}, grp);
         return 1",
        None,
    );
    assert_eq!(o.err_code(), "SCRIPT_ERROR", "{}", o.stdout);
    assert!(
        o.stdout.contains("id 'skin' is already used"),
        "{}",
        o.stdout
    );
    assert_eq!(o.json["error"]["details"]["line"], 2);
    // The same through the plain DOM is caught when the round commits.
    let o = env.script(
        S,
        "svg.el('g', {id: 'cloud'});
         const f = doc.createElementNS('http://www.w3.org/2000/svg', 'filter');
         f.setAttribute('id', 'cloud');
         svg.root.appendChild(f);
         return 1",
        None,
    );
    assert_eq!(o.cause_code(), "VALIDATION_ERROR", "{}", o.stdout);
    assert_eq!(o.json["error"]["details"]["rolled_back"], true);
    assert_eq!(
        compare(&blank, &preview(&env, S)).rmse,
        0.0,
        "refused rounds left changes"
    );
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn export_options_reach_the_file() {
    require_e2e!();
    let env = Env::new();
    env.ok(
        "x",
        "session.new",
        json!({"backend": "inkscape", "width": 20, "height": 20}),
    );
    let dated = env.path("d.pdf");
    env.ok(
        "x",
        "doc.export",
        json!({"path": dated, "date": "2031-02-03"}),
    );
    let pdf = std::fs::read(&dated).unwrap();
    assert!(String::from_utf8_lossy(&pdf).contains("D:20310203"));
    let o = env.cmd(
        "x",
        "doc.export",
        json!({"path": env.path("e.pdf"), "embed_images": true}),
    );
    assert_eq!(o.err_code(), "VALIDATION_ERROR");
    env.ok("x", "doc.export", json!({"path": env.path("dot.png")}));
    env.ok("x", "session.save", json!({"path": env.path("a.svg")}));
    env.script_ok(
        "x",
        "svg.el('image', {href: 'dot.png', width: 9, height: 9}); return 1",
        None,
    );
    env.ok(
        "x",
        "doc.export",
        json!({"path": env.path("one.svg"), "embed_images": true}),
    );
    let one = std::fs::read_to_string(env.path("one.svg")).unwrap();
    assert!(one.contains("data:image/png;base64,"), "{one}");
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn every_warning_of_a_script_is_in_its_warnings_once() {
    require_e2e!();
    let env = Env::new();
    new_session(&env, "warn");
    let o = env.script(
        "warn",
        "svg.text('far away', {id: 'far', x: 900, y: 50});\n\
         svg.el('rect', {id: 'frame', x: 10, y: 10, width: 60, height: 20, fill: 'none'});\n\
         svg.text('far more words than a frame this small can ever hold', {id: 'flow', style: 'shape-inside:url(#frame);font-size:12px'});\n\
         const q = inkscape.query({ids: ['flow']});\n\
         return q.warnings.map(w => w.code);",
        Some(json!({"preview": {"max_size": 64}})),
    );
    assert!(o.ok(), "{}\n{}", o.stdout, o.stderr);
    assert_eq!(o.json["result"], json!(["text_overflow"]));
    let codes = |v: &Value| -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|w| format!("{} {}", w["code"].as_str().unwrap(), w["ids"]))
            .collect()
    };
    let post = codes(&o.json["post"]["preview"]["warnings"]);
    assert!(
        post.contains(&"text_off_page [\"far\"]".to_string()),
        "{post:?}"
    );
    let top = codes(&o.json["warnings"]);
    for w in ["text_off_page [\"far\"]", "text_overflow [\"flow\"]"] {
        assert_eq!(top.iter().filter(|t| *t == w).count(), 1, "{w}: {top:?}");
    }
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn one_page_previews_and_exports_alone() {
    require_e2e!();
    let env = Env::new();
    env.ok(
        "p",
        "session.new",
        json!({"backend": "inkscape", "width": 148, "height": 210, "units": "mm"}),
    );
    env.script_ok(
        "p",
        "const view = svg.el('sodipodi:namedview', {id: 'view'});\n\
         ['#f00', '#00f'].forEach((c, i) => {\n\
           svg.el('inkscape:page', {x: i * 158, y: 0, width: 148, height: 210}, view);\n\
           svg.el('rect', {id: 'p' + (i + 1), x: i * 158, y: 0, width: 148, height: 210, fill: c});\n\
         });\n\
         return true;",
        None,
    );
    let r = env.ok("p", "render.preview", json!({"max_size": 210, "page": 2}));
    assert_eq!(
        (r["width"].as_u64(), r["height"].as_u64()),
        (Some(148), Some(210))
    );
    // All blue: Rec.709 luma of #00f is 18.4.
    let s = stats(std::path::Path::new(r["path"].as_str().unwrap()));
    assert!(s.blank && (s.mean_luma - 18.4).abs() < 1.0, "{s:?}");
    let o = env.script(
        "p",
        "svg.style('p1', {fill: '#0f0'}); return 1",
        Some(json!({"preview": {"max_size": 100, "page": 1}})),
    );
    assert!(o.ok(), "{}\n{}", o.stdout, o.stderr);
    let s = stats(&preview_path(&o.json));
    assert!(s.blank && (s.mean_luma - 182.4).abs() < 1.0, "{s:?}");
    let svg = env.path("p2.svg");
    env.ok("p", "doc.export", json!({"path": svg, "page": 2}));
    let text = std::fs::read_to_string(&svg).unwrap();
    assert!(
        text.contains(r#"viewBox="0 0 148 210""#) && !text.contains("#0f0"),
        "{text}"
    );
    let o = env.cmd("p", "render.preview", json!({"page": 3}));
    assert_eq!(o.err_code(), "VALIDATION_ERROR");
}

/// On an A5 page: text-anchor end on a right-to-left line runs right of x.
#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn right_to_left_text_anchored_off_the_page_warns() {
    require_e2e!();
    let env = Env::new();
    env.ok(
        "rtl",
        "session.new",
        json!({"backend": "inkscape", "width": 148, "height": 210, "units": "mm"}),
    );
    let o = env.script(
        "rtl",
        r##"const a = {"font-family": "Noto Naskh Arabic", "font-size": 4, fill: "#000"};
svg.text("مرحبا بكم في المهرجان", {...a, id: "end-anchor", x: 140, y: 20, direction: "rtl", "text-anchor": "end"});
svg.text("مرحبا بكم في المهرجان", {...a, id: "start-anchor", x: 140, y: 30, direction: "rtl"});
return {endAnchor: svg.measure("#end-anchor"), startAnchor: svg.measure("#start-anchor")};"##,
        Some(json!({"preview": {"max_size": 64}})),
    );
    assert!(o.ok(), "{}\n{}", o.stdout, o.stderr);
    let off: Vec<&Value> = o.json["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|w| w["code"] == "text_off_page")
        .collect();
    assert_eq!(off.len(), 1, "{}", o.json);
    assert_eq!(off[0]["ids"], json!(["end-anchor"]));
    let m = off[0]["message"].as_str().unwrap();
    assert!(
        m.contains("past the right edge of the page")
            && m.contains("text-anchor: end runs rightwards"),
        "{m}"
    );
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn fail_on_rolls_back_a_round_with_those_warnings() {
    require_e2e!();
    let env = Env::new();
    new_session(&env, "fail");
    let missing = env.path("nowhere.png");
    let code = format!(
        "svg.el('rect', {{id: 'frame', x: 10, y: 10, width: 60, height: 20, fill: 'none'}});\n\
         svg.text('far more words than a frame this small can ever hold', {{id: 'flow', style: 'shape-inside:url(#frame);font-size:12px'}});\n\
         svg.el('image', {{id: 'pic', href: '{}', x: 100, y: 100, width: 50, height: 50}});\n\
         return 1;",
        missing.display()
    );
    let run = |fail_on: Value| {
        env.cmd(
            "fail",
            "script.run",
            json!({"code": code, "root": env.work, "fail_on": fail_on, "post": {"preview": {"max_size": 64}}}),
        )
    };
    let o = run(json!(["text_overflow"]));
    assert_eq!(o.err_code(), "VALIDATION_ERROR", "{}", o.stdout);
    let d = &o.err()["details"];
    assert_eq!(d["rolled_back"], true);
    assert_eq!(d["warnings"].as_array().unwrap().len(), 1, "{d}");
    assert_eq!(d["warnings"][0]["code"], "text_overflow");
    assert_eq!(d["warnings"][0]["ids"], json!(["flow"]));
    let ids = env.ok("fail", "inkscape.query", json!({}))["items"].clone();
    assert_eq!(ids, json!([]), "the round was not rolled back");

    let o = run(json!(["all"]));
    let codes: Vec<&str> = o.err()["details"]["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["code"].as_str().unwrap())
        .collect();
    assert!(
        codes.contains(&"text_overflow") && codes.contains(&"missing_image"),
        "{codes:?}"
    );

    let o = run(json!(["invisible_glyphs"]));
    assert!(o.ok(), "{}\n{}", o.stdout, o.stderr);
    assert_eq!(o.json["mutated"], true);

    if std::process::Command::new("fc-list")
        .arg(":family=Roboto")
        .output()
        .is_ok_and(|o| !o.stdout.is_empty())
    {
        new_session(&env, "glyph");
        let o = env.cmd(
            "glyph",
            "script.run",
            json!({"code": "svg.text('Go → now', {id: 'arrow', x: 5, y: 30, 'font-family': 'Roboto'}); return 1;", "fail_on": ["glyph_fallback"]}),
        );
        assert_eq!(o.err_code(), "VALIDATION_ERROR", "{}", o.stdout);
        assert_eq!(o.err()["details"]["warnings"][0]["code"], "glyph_fallback");
        assert_eq!(o.err()["details"]["warnings"][0]["ids"], json!(["arrow"]));
    }
}

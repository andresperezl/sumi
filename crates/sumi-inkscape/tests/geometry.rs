mod common;
use common::*;
use serde_json::{Value, json};
use std::process::Command;
use sumi_core::*;

const GEO: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600" viewBox="0 0 800 600"><rect id="a" x="100" y="100" width="300" height="200" fill="#ff0000" stroke="#000000" stroke-width="10"/><rect id="b" x="250" y="150" width="300" height="200" fill="#0000ff"/><circle id="c" cx="650" cy="450" r="50" fill="#00ff00"/><text id="t" x="50" y="550" font-family="sans-serif" font-size="48">Hello sumi</text></svg>"##;

fn count(text: &str, tag: &str) -> usize {
    let doc = roxmltree::Document::parse(text).unwrap();
    doc.descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == tag)
        .count()
}

fn q(r: &mut Rig, id: &str) -> Value {
    let v = r.call("inkscape.query", json!({"ids": [id]})).unwrap();
    item(&v, id).clone()
}

fn reference_boxes(svg: &str) -> Vec<(String, [f64; 4])> {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("r.svg");
    std::fs::write(&f, svg).unwrap();
    let out = Command::new("inkscape")
        .arg("--query-all")
        .arg(&f)
        .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.split(',').collect();
            (p.len() == 5).then(|| {
                (
                    p[0].to_string(),
                    [p[1], p[2], p[3], p[4]].map(|v| v.parse().unwrap()),
                )
            })
        })
        .collect()
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn query_matches_inkscape() {
    if !host_tests_enabled() {
        return;
    }
    let mut r = Rig::new();
    r.open_text("g.svg", GEO);
    let all = r.call("inkscape.query", json!({})).unwrap();
    let reference = reference_boxes(GEO);
    for id in ["a", "b", "c", "t"] {
        let mine = item(&all, id);
        let (_, want) = reference.iter().find(|(i, _)| i == id).unwrap();
        for (k, w) in ["x", "y", "width", "height"].iter().zip(want) {
            let got = mine[*k].as_f64().unwrap();
            assert!((got - w).abs() < 0.5, "{id}.{k}: {got} vs {w}");
        }
    }
    let a = item(&all, "a");
    assert_eq!(
        (
            a["x"].as_f64().unwrap(),
            a["y"].as_f64().unwrap(),
            a["width"].as_f64().unwrap(),
            a["height"].as_f64().unwrap()
        ),
        (95.0, 95.0, 310.0, 210.0),
        "visual bbox includes the stroke"
    );
    assert!(
        all["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["id"] != "svg1"),
        "no synthetic root entry"
    );
    let only = r
        .call("inkscape.query", json!({"ids": ["t", "c"]}))
        .unwrap();
    assert_eq!(only["items"].as_array().unwrap().len(), 2);
    let e = r
        .call("inkscape.query", json!({"ids": ["a", "nope"]}))
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
    assert_eq!(e.details["missing"], json!(["nope"]));
    assert_eq!(
        r.call("inkscape.query", json!({"selector": "::bad"}))
            .unwrap_err()
            .code,
        ErrorCode::ValidationError
    );
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn query_units_follow_the_viewbox() {
    if !host_tests_enabled() {
        return;
    }
    let mut r = Rig::new();
    r.open_text("mm.svg", r##"<svg xmlns="http://www.w3.org/2000/svg" width="210mm" height="297mm" viewBox="0 0 210 297"><rect id="r" x="10" y="20" width="30" height="40" fill="#f00"/></svg>"##);
    let b = q(&mut r, "r");
    for (k, v) in [("x", 10.0), ("y", 20.0), ("width", 30.0), ("height", 40.0)] {
        assert!((b[k].as_f64().unwrap() - v).abs() < 0.01, "{k}: {b}");
    }
    let ins = r.b.inspect(&json!({})).unwrap();
    assert_eq!(ins["viewBox"], json!([0.0, 0.0, 210.0, 297.0]));
    assert!((ins["units_per_px"].as_f64().unwrap() - 0.264583).abs() < 1e-3);
    assert_eq!(ins["width"], 210.0);
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn query_selector_assigns_ids() {
    if !host_tests_enabled() {
        return;
    }
    let mut r = Rig::new();
    r.open_text("s.svg", r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><rect x="10" y="10" width="20" height="20"/><rect id="keep" x="50" y="50" width="20" height="20"/></svg>"##);
    let g0 = r.b.svg().unwrap().generation();
    let v = r
        .call("inkscape.query", json!({"selector": "rect"}))
        .unwrap();
    assert_eq!(v["items"].as_array().unwrap().len(), 2);
    assert!(r.b.svg().unwrap().generation() > g0);
    let t = r.text();
    assert!(
        t.contains(r#"id="keep""#) && t.contains(r#"id="rect1""#),
        "{t}"
    );
    let b = item(&v, "rect1");
    assert!((b["x"].as_f64().unwrap() - 10.0).abs() < 0.01);
    // asking again changes nothing
    let g1 = r.b.svg().unwrap().generation();
    r.call("inkscape.query", json!({"selector": "rect"}))
        .unwrap();
    assert_eq!(r.b.svg().unwrap().generation(), g1);
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn boolean_operations() {
    if !host_tests_enabled() {
        return;
    }
    let mut r = Rig::new();
    let area_a = {
        r.open_text("g.svg", GEO);
        let b = q(&mut r, "a");
        b["width"].as_f64().unwrap() * b["height"].as_f64().unwrap()
    };
    r.set_text(GEO);
    let res = r
        .call(
            "inkscape.path.boolean",
            json!({"op": "union", "ids": ["a", "b"]}),
        )
        .unwrap();
    assert_eq!(ids_of(&res, "ids"), vec!["a"]);
    assert_eq!(ids_of(&res, "removed"), vec!["b"]);
    let t = r.text();
    assert_eq!(count(&t, "path"), 1);
    assert_eq!(count(&t, "rect"), 0);
    let u = q(&mut r, "a");
    assert!(
        (u["x"].as_f64().unwrap() - 100.0).abs() < 6.0 && u["width"].as_f64().unwrap() > 400.0,
        "{u}"
    );

    r.set_text(&GEO.replace(
        r#"id="b" x="250" y="150" width="300" height="200""#,
        r#"id="b" x="250" y="50" width="300" height="300""#,
    ));
    let res = r
        .call(
            "inkscape.path.boolean",
            json!({"op": "difference", "ids": ["a", "b"]}),
        )
        .unwrap();
    assert_eq!(ids_of(&res, "removed"), vec!["b"]);
    let d = q(&mut r, &ids_of(&res, "ids")[0]);
    let area_d = d["width"].as_f64().unwrap() * d["height"].as_f64().unwrap();
    assert!(
        area_d < area_a * 0.9,
        "difference bbox {area_d} vs {area_a}"
    );

    for (op, min_paths) in [
        ("intersection", 1),
        ("exclusion", 1),
        ("division", 2),
        ("cut", 2),
    ] {
        r.set_text(GEO);
        let res = r
            .call(
                "inkscape.path.boolean",
                json!({"op": op, "ids": ["a", "b"]}),
            )
            .unwrap();
        let t = r.text();
        assert!(count(&t, "path") >= min_paths, "{op}: {t}");
        assert!(!ids_of(&res, "ids").is_empty(), "{op}");
    }
    r.set_text(GEO);
    let res = r
        .call(
            "inkscape.path.boolean",
            json!({"op": "combine", "ids": ["a", "b"]}),
        )
        .unwrap();
    assert_eq!(count(&r.text(), "path"), 1);
    assert_eq!(ids_of(&res, "ids").len(), 1);

    // break apart a combined path of two shapes that do not overlap
    r.set_text(GEO);
    let res = r
        .call(
            "inkscape.path.boolean",
            json!({"op": "combine", "ids": ["a", "c"]}),
        )
        .unwrap();
    assert_eq!(count(&r.text(), "path"), 1);
    let id = ids_of(&res, "ids")[0].clone();
    let res = r
        .call("inkscape.path.break_apart", json!({"ids": [id]}))
        .unwrap();
    assert!(ids_of(&res, "ids").len() >= 2, "{res}");
    assert!(count(&r.text(), "path") >= 2);

    // unknown ids and bad op
    assert_eq!(
        r.call(
            "inkscape.path.boolean",
            json!({"op": "union", "ids": ["a", "zzz"]})
        )
        .unwrap_err()
        .code,
        ErrorCode::NotFound
    );
    assert_eq!(
        r.call(
            "inkscape.path.boolean",
            json!({"op": "nope", "ids": ["a", "b"]})
        )
        .unwrap_err()
        .code,
        ErrorCode::ValidationError
    );
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn other_geometry_commands() {
    if !host_tests_enabled() {
        return;
    }
    let mut r = Rig::new();
    r.open_text("g.svg", GEO);
    // object.to_path: text becomes a path keeping aria-label; rect becomes a path
    let res = r
        .call("inkscape.object.to_path", json!({"ids": ["t", "b"]}))
        .unwrap();
    let t = r.text();
    assert!(!t.contains("<text"), "{t}");
    assert!(t.contains(r#"aria-label="Hello sumi""#));
    assert_eq!(ids_of(&res, "ids").len(), 2);
    assert_eq!(count(&t, "rect"), 1);

    // stroke_to_path: the stroke becomes filled geometry
    r.set_text(GEO);
    let before = q(&mut r, "a");
    r.call("inkscape.path.stroke_to_path", json!({"ids": ["a"]}))
        .unwrap();
    let t = r.text();
    assert!(count(&t, "path") >= 1 || t.contains("<g"), "{t}");
    assert!(!t.contains(r#"stroke-width="10""#), "{t}");
    let ids = r.call("inkscape.query", json!({})).unwrap();
    let w: f64 = ids["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["id"] != "t" && i["id"] != "b" && i["id"] != "c")
        .map(|i| i["width"].as_f64().unwrap())
        .fold(0.0, f64::max);
    assert!(
        (w - before["width"].as_f64().unwrap()).abs() < 1.0,
        "outline keeps the visual width: {w} vs {before}"
    );

    // simplify keeps the shape
    r.set_text(GEO);
    r.call("inkscape.object.to_path", json!({"ids": ["c"]}))
        .unwrap();
    let c0 = q(&mut r, "c");
    r.call("inkscape.path.simplify", json!({"ids": ["c"]}))
        .unwrap();
    let c1 = q(&mut r, "c");
    assert!((c0["width"].as_f64().unwrap() - c1["width"].as_f64().unwrap()).abs() < 2.0);

    // align: visual left edges become equal
    r.set_text(GEO);
    let lefts: Vec<f64> = ["a", "c", "t"]
        .iter()
        .map(|i| q(&mut r, i)["x"].as_f64().unwrap())
        .collect();
    r.call(
        "inkscape.object.align",
        json!({"ids": ["a", "c", "t"], "h": "left"}),
    )
    .unwrap();
    let xs: Vec<f64> = ["a", "c", "t"]
        .iter()
        .map(|i| q(&mut r, i)["x"].as_f64().unwrap())
        .collect();
    assert!(xs.iter().all(|x| (x - xs[0]).abs() < 0.2), "{xs:?}");
    let min = lefts.iter().cloned().fold(f64::MAX, f64::min);
    assert!(
        (xs[0] - min).abs() < 0.5,
        "aligned to the selection's left edge: {xs:?} from {lefts:?}"
    );
    // align to the page, vertical centre
    r.set_text(GEO);
    r.call(
        "inkscape.object.align",
        json!({"ids": ["c"], "h": "hcenter", "v": "vcenter", "relative_to": "page"}),
    )
    .unwrap();
    let c = q(&mut r, "c");
    assert!(
        (c["x"].as_f64().unwrap() + c["width"].as_f64().unwrap() / 2.0 - 400.0).abs() < 0.5,
        "{c}"
    );
    assert!(
        (c["y"].as_f64().unwrap() + c["height"].as_f64().unwrap() / 2.0 - 300.0).abs() < 0.5,
        "{c}"
    );
    assert_eq!(
        r.call("inkscape.object.align", json!({"ids": ["c"]}))
            .unwrap_err()
            .code,
        ErrorCode::ValidationError
    );

    // distribute: equal gaps
    r.set_text(r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="200"><rect id="p" x="0" y="0" width="50" height="50"/><rect id="q" x="100" y="0" width="100" height="50"/><rect id="s" x="700" y="0" width="50" height="50"/></svg>"##);
    r.call(
        "inkscape.object.distribute",
        json!({"ids": ["p", "q", "s"], "mode": "hgap"}),
    )
    .unwrap();
    let (p, qq, s) = (q(&mut r, "p"), q(&mut r, "q"), q(&mut r, "s"));
    let gap1 =
        qq["x"].as_f64().unwrap() - (p["x"].as_f64().unwrap() + p["width"].as_f64().unwrap());
    let gap2 =
        s["x"].as_f64().unwrap() - (qq["x"].as_f64().unwrap() + qq["width"].as_f64().unwrap());
    assert!((gap1 - gap2).abs() < 0.2 && gap1 > 100.0, "{gap1} {gap2}");

    // sequential geometry commands keep working without an edit in between
    r.call(
        "inkscape.object.align",
        json!({"ids": ["p", "q"], "v": "top"}),
    )
    .unwrap();
    r.call(
        "inkscape.object.align",
        json!({"ids": ["p", "q"], "v": "bottom"}),
    )
    .unwrap();
    // an edit between commands is picked up by the next one
    r.set_text(r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="200"><rect id="s" x="300" y="0" width="50" height="50"/></svg>"##);
    assert!((q(&mut r, "s")["x"].as_f64().unwrap() - 300.0).abs() < 0.5);
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn action_run_and_list() {
    if !host_tests_enabled() {
        return;
    }
    let mut r = Rig::new();
    r.open_text("g.svg", GEO);
    let g0 = r.b.svg().unwrap().generation();
    let res = r
        .call(
            "inkscape.action.run",
            json!({"actions": ["select-by-id:a,c", "query-width"]}),
        )
        .unwrap();
    let out = ids_of(&res, "output");
    assert!(out.iter().any(|l| l.starts_with("310")), "{out:?}");
    assert_eq!(
        r.b.svg().unwrap().generation(),
        g0,
        "read-only actions do not touch the document"
    );

    let before = q(&mut r, "a");
    r.call(
        "inkscape.action.run",
        json!({"actions": ["select-by-id:a", "object-flip-horizontal"]}),
    )
    .unwrap();
    let after = q(&mut r, "a");
    assert!(r.b.svg().unwrap().generation() > g0);
    assert!(
        before["x"] != after["x"] || r.text().contains("transform"),
        "{before} {after}"
    );

    for denied in [
        "file-open:/etc/hostname",
        "export-do",
        "quit-immediate",
        "app.quit",
        "window-close",
        "export-filename:/tmp/x",
        "object-set-attribute:xlink:href,/etc/hostname",
    ] {
        let t = r.text();
        let e = r
            .call(
                "inkscape.action.run",
                json!({"actions": ["select-all", denied]}),
            )
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::PermissionDenied, "{denied}");
        assert!(
            e.details["denied"][0]["action"] == denied,
            "{:?}",
            e.details
        );
        assert_eq!(r.text(), t);
    }
    assert!(r.b.is_alive());
    // an action line cannot smuggle a second action
    let e = r
        .call(
            "inkscape.action.run",
            json!({"actions": ["select-all; file-open:/etc/hostname"]}),
        )
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::PermissionDenied);

    let list = r.call("inkscape.action.list", json!({})).unwrap();
    let acts = list["actions"].as_array().unwrap();
    assert!(acts.iter().all(|a| a["allowed"] == true));
    assert!(acts.iter().any(|a| a["name"] == "select-by-id"));
    assert!(!acts.iter().any(|a| a["name"] == "file-open"));
    let all = r
        .call(
            "inkscape.action.list",
            json!({"allowed_only": false, "query": "file"}),
        )
        .unwrap();
    let open = all["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "file-open")
        .unwrap();
    assert_eq!(open["allowed"], false);
    assert!(open["description"].as_str().unwrap().len() > 3);
    assert_eq!(
        r.call("inkscape.nope", json!({})).unwrap_err().code,
        ErrorCode::Unsupported
    );
    assert_eq!(
        r.call("gimp.layer.new", json!({})).unwrap_err().code,
        ErrorCode::Unsupported
    );
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn inspect_reports_structure_and_boxes() {
    if !host_tests_enabled() {
        return;
    }
    let mut r = Rig::new();
    r.open_text("i.svg", r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" width="400" height="300" viewBox="0 0 400 300"><g id="layer1" inkscape:groupmode="layer" inkscape:label="Shapes"><rect id="r1" x="10" y="20" width="30" height="40"/><g id="grp"><circle id="c1" cx="100" cy="100" r="10"/></g></g><text id="t1" x="5" y="250">Hi</text></svg>"##);
    let v = r.b.inspect(&json!({})).unwrap();
    assert_eq!(
        (v["width"].as_f64(), v["height"].as_f64()),
        (Some(400.0), Some(300.0))
    );
    assert_eq!(v["truncated"], false);
    let els = v["elements"].as_array().unwrap();
    assert_eq!(els[0]["id"], "layer1");
    assert_eq!(els[0]["label"], "Shapes");
    let r1 = &els[0]["children"][0];
    assert_eq!(r1["id"], "r1");
    assert_eq!(r1["layer"], "Shapes");
    assert!((r1["bbox"]["x"].as_f64().unwrap() - 10.0).abs() < 0.01);
    assert!(els[0]["bbox"].is_object());
    assert_eq!(els[0]["children"][1]["children"][0]["id"], "c1");
    assert_eq!(els[1]["text"], "Hi");
    let v = r.b.inspect(&json!({"depth": 0})).unwrap();
    assert!(v["elements"][0].get("children").is_none());
    assert_eq!(v["elements"][0]["child_count"], 2);
    let v = r.b.inspect(&json!({"limit": 2})).unwrap();
    assert_eq!(v["truncated"], true);
    let v = r.b.inspect(&json!({"root": "grp"})).unwrap();
    assert_eq!(v["elements"][0]["id"], "grp");
    assert_eq!(
        r.b.inspect(&json!({"root": "zz"})).unwrap_err().code,
        ErrorCode::NotFound
    );
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn boolean_results_keep_presentation_attribute_paint() {
    if !host_tests_enabled() {
        return;
    }
    let mut r = Rig::new();
    r.open_text("p.svg", GEO);
    // a: fill + stroke as presentation attributes; c: fill attribute, unrelated to the op.
    let out = r
        .call(
            "inkscape.path.boolean",
            json!({"op": "difference", "ids": ["a", "b"]}),
        )
        .unwrap();
    let id = ids_of(&out, "ids")[0].clone();
    let text = r.text();
    let doc = roxmltree::Document::parse(&text).unwrap();
    let el = doc
        .descendants()
        .find(|n| n.attribute("id") == Some(id.as_str()))
        .unwrap();
    // Paint comes back as the attributes the author wrote.
    assert_eq!(el.attribute("fill"), Some("#ff0000"), "lost fill: {text}");
    assert_eq!(
        el.attribute("stroke-width"),
        Some("10"),
        "lost stroke: {text}"
    );
    assert!(
        el.attribute("style").is_none_or(|s| !s.contains("fill")),
        "{text}"
    );
    // Untouched elements keep their attributes as written.
    assert!(text.contains(r##"fill="#00ff00""##), "{text}");
    // And it renders red, not black.
    let (png, _) = r.preview("bool.png", 800);
    assert!(
        near(pixel(&png, 150, 150), [255, 0, 0, 255], 8),
        "{:?}",
        pixel(&png, 150, 150)
    );
    // Re-colouring through the attribute afterwards still works.
    let recoloured = r
        .text()
        .replacen(r##"fill="#ff0000""##, r##"fill="#00ff00""##, 1);
    r.set_text(&recoloured);
    let (png, _) = r.preview("bool2.png", 800);
    assert!(
        near(pixel(&png, 150, 150), [0, 255, 0, 255], 8),
        "{:?}",
        pixel(&png, 150, 150)
    );
}

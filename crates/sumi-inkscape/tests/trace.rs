//! inkscape.trace: the geometry of the result, the options, and every way a hostile image,
//! parameter or potrace is kept from doing harm. Tests that need the real potrace are
//! ignored, with the reason, when it is absent; the fake-potrace tests need only `sumi-fake`. The host test at the end
//! renders the traced document in a real Inkscape (SUMI_HOST_TESTS=1).

mod common;
use common::*;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use sumi_core::*;
use sumi_fake::Fake;

const BLANK: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" viewBox="0 0 200 100">
  <g id="layer"/>
  <rect id="r" width="10" height="10"/>
</svg>
"##;

fn write_png(path: &Path, w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) {
    let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba(f(x, y)));
    img.save(path).unwrap();
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];

fn rect_png(path: &Path) {
    write_png(path, 40, 30, |x, y| {
        if (5..25).contains(&x) && (4..14).contains(&y) {
            BLACK
        } else {
            WHITE
        }
    });
}

/// Control-point extent (min x, min y, max x, max y) of a path made of M and relative l/c/z.
fn extent(d: &str) -> [f64; 4] {
    let mut e = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    let (mut cx, mut cy) = (0.0, 0.0);
    let mut cmd = ' ';
    let mut nums: Vec<f64> = Vec::new();
    let feed = |cmd: char, nums: &mut Vec<f64>, cx: &mut f64, cy: &mut f64, e: &mut [f64; 4]| {
        let per = match cmd {
            'M' | 'l' => 2,
            'c' => 6,
            _ => return,
        };
        for chunk in nums.chunks(per) {
            if chunk.len() < per {
                break;
            }
            let (bx, by) = (*cx, *cy);
            for p in chunk.chunks(2) {
                let (px, py) = if cmd == 'M' {
                    (p[0], p[1])
                } else {
                    (bx + p[0], by + p[1])
                };
                e[0] = e[0].min(px);
                e[1] = e[1].min(py);
                e[2] = e[2].max(px);
                e[3] = e[3].max(py);
                if std::ptr::eq(p.as_ptr(), chunk[per - 2..].as_ptr()) {
                    *cx = px;
                    *cy = py;
                }
            }
        }
        nums.clear();
    };
    let mut tok = String::new();
    let flush = |tok: &mut String, nums: &mut Vec<f64>| {
        if !tok.is_empty() {
            nums.push(tok.parse().unwrap());
            tok.clear();
        }
    };
    for ch in d.chars() {
        match ch {
            'M' | 'l' | 'c' | 'z' => {
                flush(&mut tok, &mut nums);
                feed(cmd, &mut nums, &mut cx, &mut cy, &mut e);
                cmd = ch;
            }
            ' ' => flush(&mut tok, &mut nums),
            '-' => {
                flush(&mut tok, &mut nums);
                tok.push('-');
            }
            _ => tok.push(ch),
        }
    }
    flush(&mut tok, &mut nums);
    feed(cmd, &mut nums, &mut cx, &mut cy, &mut e);
    e
}

fn paths(svg: &str) -> Vec<(String, String, Option<String>, String)> {
    let doc = roxmltree::Document::parse(svg).unwrap();
    doc.descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "path")
        .map(|n| {
            (
                n.attribute("id").unwrap_or("").to_string(),
                n.attribute("d").unwrap_or("").to_string(),
                n.attribute("fill-opacity").map(str::to_string),
                n.attribute("fill").unwrap_or("").to_string(),
            )
        })
        .collect()
}

fn rig(png: impl FnOnce(&Path)) -> (Rig, PathBuf) {
    let mut r = Rig::new();
    r.open_text("doc.svg", BLANK);
    let img = r.path("in.png");
    png(&img);
    (r, img)
}

fn trace(r: &mut Rig, params: Value) -> SumiResult<Value> {
    r.call("inkscape.trace", params)
}

// ------------------------------------------------------------------ results

#[test]
#[cfg_attr(
    not(sumi_potrace),
    ignore = "needs a real potrace: none on PATH, and SUMI_POTRACE_BINARY is not set"
)]
fn a_rectangle_traces_exactly_into_the_box() {
    let (mut r, img) = rig(rect_png);
    let v = trace(
        &mut r,
        json!({"path": img, "x": 100, "y": 200, "width": 80, "id": "ink", "color": "#1a1816"}),
    )
    .unwrap();
    assert_eq!(v["ids"], json!(["ink"]));
    assert_eq!(
        v["image"],
        json!({"width": 40, "height": 30, "tones": {"min": 0.0, "median": 1.0, "max": 1.0}})
    );
    // 20 x 10 of 40 x 30 pixels are ink.
    assert_eq!(v["items"][0]["coverage"], 0.1667);
    // width 80 for 40 px: 2 units per pixel, height follows (60).
    assert_eq!(
        v["box"],
        json!({"x": 100.0, "y": 200.0, "width": 80.0, "height": 60.0})
    );
    assert!(v["potrace"].as_str().unwrap().starts_with("potrace 1."));
    let svg = r.text();
    let p = paths(&svg);
    assert_eq!(p.len(), 1);
    let (id, d, op, fill) = &p[0];
    assert_eq!((id.as_str(), fill.as_str(), op), ("ink", "#1a1816", &None));
    assert!(d.starts_with('M') && d.ends_with('z'), "{d}");
    // pixels 5..25 x 4..14 -> x 100+10..100+50, y 200+8..200+28
    let e = extent(d);
    for (got, want) in e.iter().zip([110.0, 208.0, 150.0, 228.0]) {
        assert!((got - want).abs() < 0.01, "{e:?}");
    }
    assert_eq!(v["items"][0]["subpaths"], 1);
    // ordinary element: no wrapper group, no transform, nothing but the new path was added
    assert!(!svg.contains("transform"), "{svg}");
    assert_eq!(svg.matches("<g").count(), 1, "{svg}");
    assert!(svg.contains("\n  <path id=\"ink\""), "{svg}");
    assert!(svg.trim_end().ends_with("</svg>"));
}

#[test]
#[cfg_attr(
    not(sumi_potrace),
    ignore = "needs a real potrace: none on PATH, and SUMI_POTRACE_BINARY is not set"
)]
fn default_box_is_one_unit_per_pixel_and_both_dimensions_stretch() {
    let (mut r, img) = rig(rect_png);
    let v = trace(&mut r, json!({"path": img})).unwrap();
    assert_eq!(v["ids"], json!(["trace"]));
    assert_eq!(
        v["box"],
        json!({"x": 0.0, "y": 0.0, "width": 40.0, "height": 30.0})
    );
    let e = extent(&paths(&r.text())[0].1);
    assert!(
        (e[0] - 5.0).abs() < 0.01 && (e[3] - 14.0).abs() < 0.01,
        "{e:?}"
    );

    let v = trace(&mut r, json!({"path": img, "width": 80, "height": 30})).unwrap();
    assert_eq!(v["ids"], json!(["trace2"]), "a free id is chosen");
    let e = extent(&paths(&r.text())[1].1);
    assert!(
        (e[0] - 10.0).abs() < 0.01 && (e[3] - 14.0).abs() < 0.01,
        "{e:?}"
    );

    let v = trace(&mut r, json!({"path": img, "height": 15})).unwrap();
    assert_eq!(v["box"]["width"], 20.0);
}

#[test]
#[cfg_attr(
    not(sumi_potrace),
    ignore = "needs a real potrace: none on PATH, and SUMI_POTRACE_BINARY is not set"
)]
fn shapes_curves_holes_and_speckles() {
    // A ring (outer + hole), a disc, and a 1-pixel speckle.
    let (mut r, img) = rig(|p| {
        write_png(p, 100, 60, |x, y| {
            let d = |cx: f64, cy: f64| ((x as f64 - cx).powi(2) + (y as f64 - cy).powi(2)).sqrt();
            if (d(25.0, 30.0) < 22.0 && d(25.0, 30.0) > 10.0)
                || d(75.0, 30.0) < 15.0
                || (x, y) == (50, 5)
            {
                BLACK
            } else {
                WHITE
            }
        })
    });
    let v = trace(&mut r, json!({"path": img, "turdsize": 4, "id": "s"})).unwrap();
    assert_eq!(
        v["items"][0]["subpaths"], 3,
        "ring outer, hole, disc; no speckle"
    );
    let d = paths(&r.text())[0].1.clone();
    assert!(d.contains('c'), "curves expected: {d}");
    eprintln!("{d}");
    let e = extent(&d);
    assert!(
        (e[0] - 3.0).abs() < 1.0 && (e[2] - 90.0).abs() < 1.0,
        "{e:?}"
    );

    let v = trace(&mut r, json!({"path": img, "turdsize": 0, "id": "s0"})).unwrap();
    assert_eq!(v["items"][0]["subpaths"], 4, "turdsize 0 keeps the speckle");
}

#[test]
#[cfg_attr(
    not(sumi_potrace),
    ignore = "needs a real potrace: none on PATH, and SUMI_POTRACE_BINARY is not set"
)]
fn smoothing_options_change_the_curves() {
    let (mut r, img) = rig(|p| {
        write_png(p, 60, 60, |x, y| {
            if ((x as f64 - 30.0).powi(2) + (y as f64 - 30.0).powi(2)).sqrt() < 20.0 {
                BLACK
            } else {
                WHITE
            }
        })
    });
    let nodes = |r: &mut Rig, extra: Value| {
        let mut p = json!({"path": img, "id": format!("n{}", r.text().len())});
        p.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        trace(r, p).unwrap()["items"][0]["nodes"].as_u64().unwrap()
    };
    let default = nodes(&mut r, json!({}));
    let polygon = nodes(&mut r, json!({"alphamax": 0}));
    let unoptimised = nodes(&mut r, json!({"optimize_curves": false}));
    let loose = nodes(&mut r, json!({"opttolerance": 5}));
    assert!(
        polygon > default,
        "alphamax 0 gives corners: {polygon} vs {default}"
    );
    assert!(unoptimised > default, "{unoptimised} vs {default}");
    assert!(loose <= default, "{loose} vs {default}");
}

#[test]
#[cfg_attr(
    not(sumi_potrace),
    ignore = "needs a real potrace: none on PATH, and SUMI_POTRACE_BINARY is not set"
)]
fn threshold_invert_and_alpha_pick_the_ink() {
    // Bands 10 px wide: black, grey (100), light (200), white; all opaque.
    let (mut r, img) = rig(|p| {
        write_png(p, 40, 10, |x, _| {
            let v = [0u8, 100, 200, 255][(x / 10) as usize];
            [v, v, v, 255]
        })
    });
    // x extent (min, max) of the ink of one trace.
    let span = |r: &mut Rig, img: &Path, p: Value| -> (f64, f64) {
        let mut q = json!({"path": img, "alphamax": 0, "id": format!("t{}", r.text().len())});
        q.as_object_mut()
            .unwrap()
            .extend(p.as_object().unwrap().clone());
        let v = trace(r, q).unwrap();
        let id = v["ids"][0].as_str().unwrap().to_string();
        let svg = r.text();
        let d = paths(&svg).into_iter().find(|p| p.0 == id).unwrap().1;
        let e = extent(&d);
        (e[0].round(), e[2].round())
    };
    assert_eq!(span(&mut r, &img, json!({"threshold": 0.2})), (0.0, 10.0));
    assert_eq!(
        span(&mut r, &img, json!({})),
        (0.0, 20.0),
        "default threshold is 0.5"
    );
    assert_eq!(span(&mut r, &img, json!({"threshold": 0.9})), (0.0, 30.0));
    assert_eq!(
        span(&mut r, &img, json!({"threshold": 0.5, "invert": true})),
        (20.0, 40.0)
    );
    assert_eq!(
        span(&mut r, &img, json!({"threshold": 0.2, "invert": true})),
        (10.0, 40.0)
    );
    let e = trace(&mut r, json!({"path": img, "threshold": 0})).unwrap_err();
    assert_eq!(
        e.code,
        ErrorCode::ValidationError,
        "nothing is darker than black"
    );

    // Alpha: opaque, 200, 100 and fully transparent (all black underneath).
    let alpha = r.path("alpha.png");
    write_png(&alpha, 40, 10, |x, _| {
        [0, 0, 0, [255u8, 200, 100, 0][(x / 10) as usize]]
    });
    assert_eq!(
        span(&mut r, &alpha, json!({"source": "alpha"})),
        (0.0, 20.0)
    );
    assert_eq!(
        span(&mut r, &alpha, json!({"source": "alpha", "threshold": 0.2})),
        (0.0, 10.0)
    );
    assert_eq!(
        span(&mut r, &alpha, json!({"source": "alpha", "invert": true})),
        (20.0, 40.0)
    );
    // Luma composites on white: transparent is white, so only the strong alphas are ink.
    assert_eq!(span(&mut r, &alpha, json!({})), (0.0, 20.0));
    assert_eq!(span(&mut r, &alpha, json!({"threshold": 0.2})), (0.0, 10.0));
}

#[test]
#[cfg_attr(
    not(sumi_potrace),
    ignore = "needs a real potrace: none on PATH, and SUMI_POTRACE_BINARY is not set"
)]
fn levels_stack_lightest_first_with_stepped_opacity() {
    // Four vertical bands of value 40, 100, 160, 220 on white.
    let (mut r, img) = rig(|p| {
        write_png(p, 80, 20, |x, _| {
            let v = [40u8, 100, 160, 220][(x / 20) as usize];
            [v, v, v, 255]
        })
    });
    let v = trace(
        &mut r,
        json!({"path": img, "id": "wash", "color": "#223344", "alphamax": 0,
               "levels": [{"threshold": 0.2}, {"threshold": 0.45}, {"threshold": 0.7}, {"threshold": 1.0}]}),
    )
    .unwrap();
    // Bigger ink areas are painted first; ids follow the order given in levels.
    assert_eq!(v["ids"], json!(["wash-4", "wash-3", "wash-2", "wash-1"]));
    let ops: Vec<f64> = v["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["opacity"].as_f64().unwrap())
        .collect();
    assert_eq!(
        ops,
        [0.25, 1.0 / 3.0, 0.5, 1.0]
            .iter()
            .map(|o| (o * 1e4f64).round() / 1e4)
            .collect::<Vec<_>>()
    );
    let svg = r.text();
    let p = paths(&svg);
    let order: Vec<&str> = p.iter().map(|p| p.0.as_str()).collect();
    assert_eq!(
        order,
        ["wash-4", "wash-3", "wash-2", "wash-1"],
        "document order is paint order"
    );
    assert_eq!(p[3].2, None, "the top level is fully opaque");
    assert_eq!(p[0].2.as_deref(), Some("0.25"));
    assert!(p.iter().all(|p| p.3 == "#223344"));
    let widths: Vec<f64> = p
        .iter()
        .map(|p| {
            let e = extent(&p.1);
            e[2] - e[0]
        })
        .collect();
    assert_eq!(
        widths.iter().map(|w| w.round() as i32).collect::<Vec<_>>(),
        vec![80, 60, 40, 20]
    );

    // Explicit per-level colour and opacity win; an empty level is skipped and reported.
    let v = trace(
        &mut r,
        json!({"path": img, "id": "x",
               "levels": [{"threshold": 0.05}, {"threshold": 0.3, "color": "red", "opacity": 0.4}]}),
    )
    .unwrap();
    assert_eq!(v["ids"], json!(["x-2"]));
    assert_eq!(v["skipped"][0]["threshold"], 0.05);
    let p = paths(&r.text());
    assert_eq!(
        (p.last().unwrap().3.as_str(), p.last().unwrap().2.as_deref()),
        ("#ff0000", Some("0.4"))
    );
}

#[test]
#[cfg_attr(
    not(sumi_potrace),
    ignore = "needs a real potrace: none on PATH, and SUMI_POTRACE_BINARY is not set"
)]
fn color_alpha_becomes_fill_opacity() {
    let (mut r, img) = rig(rect_png);
    trace(
        &mut r,
        json!({"path": img, "color": "rgba(10, 20, 30, 0.5)"}),
    )
    .unwrap();
    let p = &paths(&r.text())[0];
    assert_eq!((p.3.as_str(), p.2.as_deref()), ("#0a141e", Some("0.5")));
}

#[test]
#[cfg_attr(
    not(sumi_potrace),
    ignore = "needs a real potrace: none on PATH, and SUMI_POTRACE_BINARY is not set"
)]
fn jpeg_is_accepted() {
    let (mut r, _) = rig(|_| {});
    let jpg = r.path("in.jpg");
    image::RgbImage::from_fn(40, 30, |x, y| {
        if (8..30).contains(&x) && (6..20).contains(&y) {
            image::Rgb([10, 10, 10])
        } else {
            image::Rgb([250, 250, 250])
        }
    })
    .save(&jpg)
    .unwrap();
    let v = trace(&mut r, json!({"path": jpg})).unwrap();
    assert_eq!(v["items"][0]["subpaths"], 1);
    let e = extent(&paths(&r.text())[0].1);
    assert!(
        (e[0] - 8.0).abs() < 1.5 && (e[2] - 30.0).abs() < 1.5,
        "{e:?}"
    );
}

// ------------------------------------------------------------------ placement in the document

#[test]
#[cfg_attr(
    not(sumi_potrace),
    ignore = "needs a real potrace: none on PATH, and SUMI_POTRACE_BINARY is not set"
)]
fn parent_namespaces_and_self_closing_parents() {
    let (mut r, img) = rig(rect_png);
    // Into an empty self-closing group: it gets a closing tag.
    trace(&mut r, json!({"path": img, "parent": "layer", "id": "a"})).unwrap();
    let svg = r.text();
    assert!(
        svg.contains("<g id=\"layer\">\n    <path id=\"a\""),
        "{svg}"
    );
    assert!(svg.contains("\n  </g>"), "{svg}");
    roxmltree::Document::parse(&svg).unwrap();
    // Appended after existing children of the root.
    trace(&mut r, json!({"path": img, "id": "b"})).unwrap();
    let svg = r.text();
    assert!(svg.find("id=\"b\"").unwrap() > svg.find("id=\"r\"").unwrap());

    // A document that spells SVG with a prefix gets prefixed paths.
    r.open_text(
        "p.svg",
        "<svg:svg xmlns:svg=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><svg:g id=\"g\"></svg:g></svg:svg>",
    );
    trace(&mut r, json!({"path": img, "id": "p", "parent": "g"})).unwrap();
    let svg = r.text();
    assert!(svg.contains("<svg:path id=\"p\""), "{svg}");
    let doc = roxmltree::Document::parse(&svg).unwrap();
    let n = doc
        .descendants()
        .find(|n| n.attribute("id") == Some("p"))
        .unwrap();
    assert_eq!(n.tag_name().namespace(), Some("http://www.w3.org/2000/svg"));

    // Default namespace declared on the root only.
    r.open_text(
        "q.svg",
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"/>",
    );
    trace(&mut r, json!({"path": img, "id": "q"})).unwrap();
    let svg = r.text();
    let doc = roxmltree::Document::parse(&svg).unwrap();
    let n = doc
        .descendants()
        .find(|n| n.attribute("id") == Some("q"))
        .unwrap();
    assert_eq!(n.tag_name().namespace(), Some("http://www.w3.org/2000/svg"));
}

#[test]
fn bad_parents_and_duplicate_ids_are_refused_before_any_work() {
    let (mut r, img) = rig(rect_png);
    let before = r.text();
    let gen_before = r.b.svg().unwrap().generation();
    // These fail before potrace is even looked for, so no potrace is needed.
    let e = trace(&mut r, json!({"path": img, "parent": "nope"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
    let e = trace(&mut r, json!({"path": img, "parent": "r"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::ValidationError);
    let e = trace(&mut r, json!({"path": img, "id": "r"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::ValidationError);
    assert!(e.message.contains("duplicate id 'r'"), "{}", e.message);
    let e = trace(&mut r, json!({"path": img, "id": "layer"})).unwrap_err();
    assert_eq!(e.details["duplicate_ids"], json!(["layer"]));
    assert_eq!(r.text(), before);
    assert_eq!(r.b.svg().unwrap().generation(), gen_before);
}

#[test]
#[cfg_attr(
    not(sumi_potrace),
    ignore = "needs a real potrace: none on PATH, and SUMI_POTRACE_BINARY is not set"
)]
fn ids_never_collide_across_calls_or_levels() {
    let (mut r, img) = rig(rect_png);
    let two = json!([{"threshold": 0.5}, {"threshold": 0.6}]);
    trace(&mut r, json!({"path": img, "id": "x", "levels": two})).unwrap();
    for id in ["x-1", "x-2"] {
        let e = trace(&mut r, json!({"path": img, "id": id})).unwrap_err();
        assert_eq!(e.code, ErrorCode::ValidationError, "{id}");
    }
    // Same base again: a level id is taken.
    let before = r.text();
    let e = trace(&mut r, json!({"path": img, "id": "x", "levels": two})).unwrap_err();
    assert_eq!(e.code, ErrorCode::ValidationError);
    assert_eq!(r.text(), before);
    // Automatic ids skip what is taken, including after a manual "trace".
    trace(&mut r, json!({"path": img, "id": "trace"})).unwrap();
    let v = trace(&mut r, json!({"path": img})).unwrap();
    assert_eq!(v["ids"], json!(["trace2"]));
    let v = trace(&mut r, json!({"path": img, "levels": two})).unwrap();
    assert_eq!(v["ids"], json!(["trace-1", "trace-2"]));
    let text = r.text();
    let doc = roxmltree::Document::parse(&text).unwrap();
    let mut seen = std::collections::HashSet::new();
    for n in doc.descendants().filter(|n| n.is_element()) {
        if let Some(id) = n.attribute("id") {
            assert!(seen.insert(id.to_string()), "duplicate {id}");
        }
    }
}

// ------------------------------------------------------------------ parameters

#[test]
fn parameters_are_validated_numbers_enums_and_ids() {
    let (mut r, img) = rig(rect_png);
    let before = r.text();
    let bad = [
        json!({"path": img, "threshold": 1.5}),
        json!({"path": img, "threshold": -0.1}),
        json!({"path": img, "threshold": "0.5; rm -rf /"}),
        json!({"path": img, "threshold": 0.5, "levels": [{"threshold": 0.5}]}),
        json!({"path": img, "levels": []}),
        json!({"path": img, "levels": vec![json!({"threshold": 0.1}); 9]}),
        json!({"path": img, "levels": [{"color": "red"}]}),
        json!({"path": img, "levels": [{"threshold": 0.5, "opacity": 2}]}),
        json!({"path": img, "turdsize": -1}),
        json!({"path": img, "turdsize": 1.5}),
        json!({"path": img, "turdsize": "2 -o /tmp/pwn"}),
        json!({"path": img, "alphamax": 5}),
        json!({"path": img, "opttolerance": -1}),
        json!({"path": img, "source": "luma; id"}),
        json!({"path": img, "color": "red\" onload=\"alert(1)"}),
        json!({"path": img, "color": "url(#x)"}),
        json!({"path": img, "color": "none"}),
        json!({"path": img, "color": "<script>"}),
        json!({"path": img, "id": "a\" onload=\"x"}),
        json!({"path": img, "id": "a b"}),
        json!({"path": img, "id": "1abc"}),
        json!({"path": img, "id": ""}),
        json!({"path": img, "width": 0}),
        json!({"path": img, "width": -5}),
        json!({"path": img, "height": 1e12}),
        json!({"path": img, "x": 1e12}),
        json!({"path": img, "levels": [{"threshold": 0.5, "color": "x\"/><script/>"}]}),
        json!({}),
    ];
    for p in bad {
        let e = trace(&mut r, p.clone()).unwrap_err();
        assert_eq!(e.code, ErrorCode::ValidationError, "{p}: {}", e.message);
    }
    assert_eq!(r.text(), before);
}

// ------------------------------------------------------------------ image attacks

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for b in data {
        crc ^= *b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut body = kind.to_vec();
    body.extend_from_slice(data);
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32(&body).to_be_bytes());
}

/// A PNG that claims w x h pixels but carries (almost) no data: what a decompression bomb
/// looks like to a header check.
fn png_claiming(w: u32, h: u32) -> Vec<u8> {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 0, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(
        &mut out,
        b"IDAT",
        &[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
    );
    chunk(&mut out, b"IEND", &[]);
    out
}

#[test]
fn hostile_images_are_refused_without_harm() {
    // potrace is located first, so a fake that merely answers --version stands in for it.
    let fake = FakePotrace::new("refuse");
    let mut r = Rig::with_env(|e| e.potrace_binary = fake.bin.clone());
    r.open_text("doc.svg", BLANK);
    let before = r.text();
    let t = |r: &mut Rig, p: &Path| trace(r, json!({"path": p})).unwrap_err();

    // Not an image at all, an SVG pretending, other formats, empty and truncated files.
    let junk = r.path("junk.png");
    std::fs::write(
        &junk,
        "<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>",
    )
    .unwrap();
    assert_eq!(t(&mut r, &junk).code, ErrorCode::ValidationError);
    std::fs::write(&junk, b"").unwrap();
    assert_eq!(t(&mut r, &junk).code, ErrorCode::ValidationError);
    std::fs::write(&junk, b"BM\0\0\0\0").unwrap();
    assert_eq!(t(&mut r, &junk).code, ErrorCode::ValidationError);
    std::fs::write(&junk, b"GIF89a\x01\0\x01\0").unwrap();
    assert_eq!(t(&mut r, &junk).code, ErrorCode::ValidationError);
    let ok = r.path("ok.png");
    rect_png(&ok);
    let bytes = std::fs::read(&ok).unwrap();
    std::fs::write(&junk, &bytes[..bytes.len() / 2]).unwrap();
    assert_eq!(t(&mut r, &junk).code, ErrorCode::ValidationError);
    let mut bad = bytes.clone();
    let n = bad.len();
    for b in &mut bad[n / 2..] {
        *b ^= 0x5a;
    }
    std::fs::write(&junk, &bad).unwrap();
    assert_eq!(t(&mut r, &junk).code, ErrorCode::ValidationError);

    // Header claims: a decompression-bomb-sized canvas is refused from the header alone.
    std::fs::write(&junk, png_claiming(i32::MAX as u32, 2)).unwrap();
    assert!(matches!(
        t(&mut r, &junk).code,
        ErrorCode::ResourceLimit | ErrorCode::ValidationError
    ));
    for (w, h) in [(65_000, 65_000), (70_000, 10)] {
        std::fs::write(&junk, png_claiming(w, h)).unwrap();
        let started = Instant::now();
        let e = t(&mut r, &junk);
        assert_eq!(e.code, ErrorCode::ResourceLimit, "{w}x{h}: {e:?}");
        assert!(started.elapsed() < Duration::from_secs(2));
    }
    // Not a regular file: a directory.
    let dir = r.dir.path().to_path_buf();
    assert_eq!(t(&mut r, &dir).code, ErrorCode::ValidationError);
    let missing = r.path("missing.png");
    assert_eq!(t(&mut r, &missing).code, ErrorCode::NotFound);

    // An oversize file is refused on size alone.
    let big = r.path("big.png");
    let f = std::fs::File::create(&big).unwrap();
    f.set_len(sumi_core::memory::physical_memory() / 4 + 1)
        .unwrap();
    assert_eq!(t(&mut r, &big).code, ErrorCode::ResourceLimit);

    assert_eq!(r.text(), before, "no failed trace touched the document");
    assert!(!fake.ran(), "potrace never saw any of these files");
}

#[test]
#[cfg_attr(windows, ignore = "FIFOs and /dev/zero do not exist on Windows")]
fn a_fifo_and_an_endless_device_are_refused_without_waiting() {
    let fake = Fake::new("fake-potrace-refuse");
    let bin = fake.bin.clone();
    let mut r = Rig::with_env(move |e| e.potrace_binary = bin);
    r.open_text("doc.svg", BLANK);
    let t = |r: &mut Rig, p: &Path| trace(r, json!({"path": p})).unwrap_err();
    // A FIFO would block forever and /dev/zero never ends.
    let fifo = r.path("fifo.png");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let started = Instant::now();
    assert_eq!(t(&mut r, &fifo).code, ErrorCode::ValidationError);
    assert_eq!(
        t(&mut r, Path::new("/dev/zero")).code,
        ErrorCode::ValidationError
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn an_all_white_image_has_no_ink_and_says_how_to_fix_it() {
    let fake = FakePotrace::new("refuse");
    let mut r = Rig::with_env(|e| e.potrace_binary = fake.bin.clone());
    r.open_text("doc.svg", BLANK);
    let img = r.path("w.png");
    write_png(&img, 10, 10, |_, _| WHITE);
    let e = trace(&mut r, json!({"path": img})).unwrap_err();
    assert_eq!(e.code, ErrorCode::ValidationError);
    assert!(e.message.contains("no ink"), "{}", e.message);
    assert!(e.fix_hint.unwrap().contains("Raise the threshold"));
    assert_eq!(e.details["image_value_range"]["min"], 1.0);
    assert!(!fake.ran());
}

// ------------------------------------------------------------------ potrace missing or wrong

#[test]
fn missing_or_wrong_potrace_is_host_unavailable_and_nothing_else_breaks() {
    let dir = tempfile::tempdir().unwrap();
    let hello = Fake::new("fake-says-hello");
    let not_potrace = hello.bin.clone();
    let plain = dir.path().join("plain");
    std::fs::write(&plain, "x").unwrap();
    for bin in [
        PathBuf::from("/nonexistent/potrace"),
        PathBuf::from("potrace"),
        PathBuf::from("./potrace"),
        dir.path().to_path_buf(),
        plain,
        not_potrace,
    ] {
        let b2 = bin.clone();
        let mut r = Rig::with_env(move |e| e.potrace_binary = b2);
        r.open_text("doc.svg", BLANK);
        let img = r.path("in.png");
        rect_png(&img);
        let before = r.text();
        let e = trace(&mut r, json!({"path": img})).unwrap_err();
        assert_eq!(e.code, ErrorCode::HostUnavailable, "{bin:?}: {e:?}");
        assert!(e.message.contains("potrace"), "{}", e.message);
        let hint = e.fix_hint.unwrap();
        assert!(
            hint.contains("potrace 1.16") && hint.contains("SUMI_POTRACE_BINARY"),
            "{hint}"
        );
        assert_eq!(r.text(), before);
        // Everything else still works (no host is started for these).
        let q = r.b.doc_info().unwrap();
        assert_eq!(q.width, 200.0);
        r.set_text(&before.replace("id=\"r\"", "id=\"r2\""));
    }
}

// ------------------------------------------------------------------ fake potrace

/// `sumi-fake` standing in for potrace: answers --version, then acts out `mode` (see its source). It
/// records that it ran in `log`; what it needs or leaves besides lives next to it (`file`).
struct FakePotrace {
    fake: Fake,
    bin: PathBuf,
}

impl FakePotrace {
    fn new(mode: &str) -> FakePotrace {
        let fake = Fake::new(&format!("fake-potrace-{mode}"));
        fake.write("log", "");
        let bin = fake.bin.clone();
        FakePotrace { fake, bin }
    }
    /// One that discards the bitmap and answers with `svg` (and then `mode`'s own doing, if any).
    fn answering(mode: &str, svg: &str) -> FakePotrace {
        let p = FakePotrace::new(mode);
        p.fake.write("answer.svg", svg);
        p
    }
    fn ran(&self) -> bool {
        std::fs::read_to_string(self.file("log"))
            .unwrap()
            .contains("ran")
    }
    fn file(&self, name: &str) -> PathBuf {
        self.fake.file(name)
    }
}

/// The SVG a well-behaved potrace would answer for an image of this size.
fn svg_for(w: u32, h: u32, extra_in_g: &str, d: &str, extra: &str) -> String {
    format!(
        "<?xml version=\"1.0\" standalone=\"no\"?>\n<svg version=\"1.0\" xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}pt\" height=\"{h}pt\" viewBox=\"0 0 {w}.000000 {h}.000000\">{extra}<g transform=\"translate(0.000000,{h}.000000) scale(0.010000,-0.010000)\" fill=\"#000000\" stroke=\"none\"{extra_in_g}><path d=\"{d}\"/></g></svg>\n"
    )
}

fn run_fake(
    fake: FakePotrace,
    params: Value,
    tweak: impl FnOnce(&mut BackendEnv) + Send + 'static,
) -> (FakePotrace, Rig, SumiResult<Value>) {
    let bin = fake.bin.clone();
    let mut r = Rig::with_env(move |e| {
        e.potrace_binary = bin;
        tweak(e);
    });
    r.open_text("doc.svg", BLANK);
    let img = r.path("in.png");
    write_png(&img, 10, 10, |_, _| BLACK);
    let mut p = json!({"path": img});
    p.as_object_mut()
        .unwrap()
        .extend(params.as_object().unwrap().clone());
    let v = trace(&mut r, p);
    (fake, r, v)
}

#[test]
fn potrace_gets_fixed_arguments_a_sumi_written_bitmap_and_no_environment() {
    // Every attacker-controlled string: weird file name, id, parent id, colour.
    let fake = FakePotrace::new("record");
    let bin = fake.bin.clone();
    let mut r = Rig::with_env(move |e| e.potrace_binary = bin);
    r.open_text("doc.svg", BLANK);
    let name = if cfg!(windows) {
        "-o $(touch PWNED) ; `touch PWNED2` 'x.png"
    } else {
        "-o $(touch PWNED) ; `touch PWNED2` '\"x.png"
    };
    let nasty = r.path(name);
    write_png(&nasty, 13, 5, |x, _| if x < 6 { BLACK } else { WHITE });
    let original = std::fs::read(&nasty).unwrap();
    let e = trace(
        &mut r,
        json!({"path": nasty, "binary": "/bin/false", "potrace": "/bin/false", "args": ["--help"], "id": "id1", "turdsize": 7, "alphamax": 0.25, "opttolerance": 0.75, "optimize_curves": false, "parent": "layer",
               "threshold": 0.4, "color": "#abc"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::HostError, "{e:?}");
    let argv = std::fs::read_to_string(fake.file("argv")).unwrap();
    assert_eq!(
        argv.lines().collect::<Vec<_>>().join(" "),
        "-b svg --flat -u 100 -t 7 -a 0.2500 -O 0.7500 -n -o -"
    );
    assert!(!argv.contains("PWNED") && !argv.contains("id1") && !argv.contains("layer"));
    // Only a PBM written by sumi arrived on stdin: not the PNG, not any of its bytes.
    let stdin = std::fs::read(fake.file("stdin")).unwrap();
    assert!(
        stdin.starts_with(b"P4\n13 5\n"),
        "{:?}",
        &stdin[..12.min(stdin.len())]
    );
    assert_eq!(stdin.len(), 8 + 2 * 5);
    assert_eq!(&stdin[8..10], &[0b1111_1100, 0]);
    assert!(!stdin.windows(4).any(|w| w == b"\x89PNG"));
    assert_ne!(stdin, original);
    // A scrubbed environment (the shell adds PWD and friends, nothing of ours).
    let env = std::fs::read_to_string(fake.file("env")).unwrap();
    assert!(env.contains("LC_ALL=C"));
    for secret in ["HOME=", "SUMI_", "LD_PRELOAD", "XDG_", "DISPLAY", "USER="] {
        assert!(!env.contains(secret), "{secret} leaked:\n{env}");
    }
    assert!(!r.path("PWNED").exists() && !r.path("PWNED2").exists());
    assert!(!std::env::current_dir().unwrap().join("PWNED").exists());
}

#[test]
fn hostile_potrace_output_never_reaches_the_document() {
    // Extra elements and attributes around a valid path are dropped unread.
    let svg = svg_for(
        10,
        10,
        " onload=\"alert(1)\" style=\"background:url(http://evil/x)\"",
        "M0 0 l1000 0 0 1000 -1000 0z",
        "<script>alert(1)</script><image href=\"file:///etc/passwd\"/><metadata><x/></metadata>",
    );
    let svg = svg.replace(
        "<path d",
        "<path onclick=\"x()\" id=\"evil\" fill=\"url(#x)\" d",
    );
    let (_, mut r, v) = run_fake(
        FakePotrace::answering("answer", &svg),
        json!({"id": "ok"}),
        |_| {},
    );
    let v = v.unwrap();
    assert_eq!(v["ids"], json!(["ok"]));
    let out = r.text();
    for bad in [
        "script", "alert", "onload", "onclick", "evil", "passwd", "image", "metadata", "url(",
    ] {
        assert!(!out.contains(bad), "{bad} reached the document:\n{out}");
    }
    assert_eq!(paths(&out)[0].1, "M0 10l10 0 0-10-10 0z");

    // Malformed or injecting path data, wrong geometry, multiple paths: refused, document intact.
    let bads = [
        svg_for(
            10,
            10,
            "",
            "M0 0 l1000 0\"/><script>alert(1)</script><path d=\"M0 0z",
            "",
        ),
        svg_for(10, 10, "", "M0 0 l1000 0 &#x3C;script&#x3E;", ""),
        svg_for(10, 10, "", "M0 0 A5 5 0 0 1 100 100z", ""),
        svg_for(10, 10, "", "M0 0 l1000 0 0 1000e999z", ""),
        svg_for(10, 10, "", "M0 0 l1000", ""),
        svg_for(10, 10, "", "M0 0 l1000 0 0 1000z", "<path d=\"M0 0z\"/>"),
        svg_for(11, 10, "", "M0 0 l1000 0 0 1000z", ""),
        svg_for(10, 10, "", "M0 0 l1000 0 0 1000z", "")
            .replace("scale(0.010000,-0.010000)", "scale(0.010000,0.010000)"),
        svg_for(10, 10, "", "M0 0 l1000 0 0 1000z", "").replace(
            "translate(0.000000,10.000000)",
            "translate(5.000000,10.000000)",
        ),
        svg_for(10, 10, "", "M0 0 l1000 0 0 1000z", "").replace("scale(", "rotate(9) scale("),
        "<html>not svg</html>".to_string(),
        "<!DOCTYPE svg [<!ENTITY a \"b\">]><svg>&a;</svg>".to_string(),
        "\u{0}\u{1}garbage".to_string(),
        String::new(),
    ];
    for (i, bad) in bads.iter().enumerate() {
        let (_, mut r, v) = run_fake(FakePotrace::answering("answer", bad), json!({}), |_| {});
        let before_len = r.text().len();
        let e = v.unwrap_err();
        assert!(matches!(e.code, ErrorCode::HostError), "case {i}: {e:?}");
        assert!(
            e.message.contains("unexpected potrace output"),
            "case {i}: {}",
            e.message
        );
        assert_eq!(r.text().len(), before_len, "case {i}");
        assert!(!r.text().contains("script"), "case {i}");
    }
}

#[test]
fn a_potrace_that_hangs_is_killed_with_its_children() {
    let t = Instant::now();
    let (fake, mut r, v) = run_fake(FakePotrace::new("tree"), json!({}), |e| {
        e.op_timeout = Duration::from_secs(2)
    });
    let e = v.unwrap_err();
    assert_eq!(e.code, ErrorCode::Timeout, "{e:?}");
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
    for f in ["pid", "child"] {
        let pid: u32 = std::fs::read_to_string(fake.file(f))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let dead = (0..50).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            leftover_inkscape(&[pid]).is_empty()
        });
        assert!(dead, "{f} {pid} is still running");
    }
    assert_eq!(r.text(), BLANK, "the document is unchanged");
}

#[test]
fn the_script_deadline_also_bounds_potrace() {
    let fake = FakePotrace::new("sleep");
    let bin = fake.bin.clone();
    let mut r = Rig::with_env(move |e| e.potrace_binary = bin);
    r.open_text("doc.svg", BLANK);
    let img = r.path("in.png");
    rect_png(&img);
    let ctx = CallContext {
        session_dir: r.dir.path().to_path_buf(),
        scratch_dir: r.dir.path().to_path_buf(),
        in_script: true,
        deadline: Some(Instant::now() + Duration::from_millis(700)),
    };
    let t = Instant::now();
    let e =
        r.b.call("inkscape.trace", json!({"path": img}), &ctx)
            .unwrap_err();
    assert_eq!(e.code, ErrorCode::Timeout);
    assert!(t.elapsed() < Duration::from_secs(5));
}

#[test]
fn runaway_output_is_cut_off_and_killed() {
    let t = Instant::now();
    let (fake, mut r, v) = run_fake(FakePotrace::new("flood"), json!({}), |_| {});
    let e = v.unwrap_err();
    assert_eq!(e.code, ErrorCode::ResourceLimit, "{e:?}");
    assert!(t.elapsed() < Duration::from_secs(20), "{:?}", t.elapsed());
    let pid: u32 = std::fs::read_to_string(fake.file("pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!((0..50).any(|_| {
        std::thread::sleep(Duration::from_millis(100));
        leftover_inkscape(&[pid]).is_empty()
    }));
    assert_eq!(r.text(), BLANK);

    // A path that is valid but enormous after conversion is refused too.
    let mut d = String::from("M0 0");
    while d.len() < 17 << 20 {
        d.push_str(" l1 1 1 -1");
    }
    let svg = svg_for(10, 10, "", &d, "");
    let t = Instant::now();
    let (_, mut r, v) = run_fake(FakePotrace::answering("answer", &svg), json!({}), |_| {});
    let e = v.unwrap_err();
    assert_eq!(e.code, ErrorCode::ResourceLimit, "{e:?}");
    assert!(t.elapsed() < Duration::from_secs(60));
    assert_eq!(r.text(), BLANK);
}

#[test]
fn a_failing_potrace_reports_its_message_and_leaves_the_document() {
    let (_, mut r, v) = run_fake(FakePotrace::new("bad-bitmap"), json!({}), |_| {});
    let e = v.unwrap_err();
    assert_eq!(e.code, ErrorCode::HostError);
    assert!(e.message.contains("bad bitmap"), "{}", e.message);
    assert_eq!(r.text(), BLANK);
    // Killed by a signal.
    let (_, mut r, v) = run_fake(FakePotrace::new("killed"), json!({}), |_| {});
    assert_eq!(v.unwrap_err().code, ErrorCode::HostError);
    assert_eq!(r.text(), BLANK);
}

#[test]
fn a_trace_of_several_levels_is_all_or_nothing() {
    // The second potrace run fails: the first level's path must not be left behind.
    let svg = svg_for(10, 10, "", "M0 0 l1000 0 0 1000z", "");
    let fake = FakePotrace::answering("once", &svg);
    let bin = fake.bin.clone();
    let mut r = Rig::with_env(move |e| e.potrace_binary = bin);
    r.open_text("doc.svg", BLANK);
    let img = r.path("in.png");
    write_png(&img, 10, 10, |x, _| {
        let v = (x * 25) as u8;
        [v, v, v, 255]
    });
    let gen_before = r.b.svg().unwrap().generation();
    let e = trace(
        &mut r,
        json!({"path": img, "levels": [{"threshold": 0.3}, {"threshold": 0.9}]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::HostError, "{e:?}");
    assert_eq!(r.text(), BLANK);
    assert_eq!(r.b.svg().unwrap().generation(), gen_before);
}

// ------------------------------------------------------------------ real Inkscape

/// Fraction of pixels whose ink/no-ink classification differs between two same-size images.
fn mismatch(a: &image::GrayImage, b: &image::GrayImage) -> f64 {
    assert_eq!(a.dimensions(), b.dimensions());
    let bad = a
        .pixels()
        .zip(b.pixels())
        .filter(|(p, q)| (p.0[0] < 128) != (q.0[0] < 128))
        .count();
    bad as f64 / (a.width() * a.height()) as f64
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_potrace)),
    ignore = "needs a real potrace: none on PATH, and SUMI_POTRACE_BINARY is not set"
)]
fn traced_shapes_render_like_the_source_in_real_inkscape() {
    require_hosts();
    // Distinct shapes: disc, ring (hole), rectangle, triangle, thin diagonal line, two blobs.
    let (w, h) = (400u32, 300u32);
    let shape = |x: u32, y: u32| -> bool {
        let (xf, yf) = (x as f64, y as f64);
        let dist = |cx: f64, cy: f64| ((xf - cx).powi(2) + (yf - cy).powi(2)).sqrt();
        let disc = dist(70.0, 70.0) < 50.0;
        let ring = dist(200.0, 70.0) < 55.0 && dist(200.0, 70.0) > 30.0;
        let rect = (290..380).contains(&x) && (30..110).contains(&y);
        let tri = y > 160
            && y < 280
            && (x as f64) > 20.0 + (y as f64 - 160.0) * 0.4
            && (x as f64) < 140.0 - (y as f64 - 160.0) * 0.4;
        let line = (xf - 160.0 - (yf - 180.0)).abs() < 3.0 && (180..270).contains(&y);
        let blobs = dist(260.0, 220.0) < 25.0 || dist(330.0, 235.0) < 32.0;
        disc || ring || rect || tri || line || blobs
    };
    let mut r = Rig::new();
    r.open_text(
        "doc.svg",
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"800\" height=\"600\" viewBox=\"0 0 800 600\"><rect id=\"bg\" width=\"800\" height=\"600\" fill=\"#ffffff\"/></svg>",
    );
    let img = r.path("ink.png");
    write_png(&img, w, h, |x, y| if shape(x, y) { BLACK } else { WHITE });
    // Place the 400x300 image at 1:2 on the 800x600 page.
    let v = trace(&mut r, json!({"path": img, "x": 0, "y": 0, "width": 800, "id": "ink", "alphamax": 1, "turdsize": 2})).unwrap();
    assert_eq!(
        v["items"][0]["subpaths"], 8,
        "disc, ring and its hole, rect, triangle, line, two blobs: {v}"
    );
    let (png, pv) = r.preview("traced.png", 800);
    assert_eq!((pv.width, pv.height), (800, 600));
    // The page is rendered on white; compare against the source scaled 2x by nearest pixel.
    let got = image::open(&png).unwrap().to_luma8();
    let want = image::GrayImage::from_fn(800, 600, |x, y| {
        image::Luma([if shape(x / 2, y / 2) { 0 } else { 255 }])
    });
    let m = mismatch(&got, &want);
    eprintln!(
        "traced render differs from the source in {:.3}% of pixels",
        m * 100.0
    );
    assert!(
        m < 0.01,
        "{:.3}% of pixels differ from the source",
        m * 100.0
    );
    // Inkscape agrees about where the ink is.
    let q = r.call("inkscape.query", json!({"ids": ["ink"]})).unwrap();
    let b = item(&q, "ink");
    // Source ink spans x 20..380, y 15..280 pixels (the page is at 2x).
    for (k, want) in [
        ("x", 40.0),
        ("y", 30.0),
        ("width", 720.0),
        ("height", 530.0),
    ] {
        assert!((b[k].as_f64().unwrap() - want).abs() < 4.0, "{k}: {b}");
    }
    // The document is still a normal one: an Inkscape geometry command accepts the new path.
    r.call("inkscape.path.break_apart", json!({"ids": ["ink"]}))
        .unwrap();
    assert!(paths(&r.text()).len() >= 7, "broken into subpaths");
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_potrace)),
    ignore = "needs a real potrace: none on PATH, and SUMI_POTRACE_BINARY is not set"
)]
fn stacked_levels_render_as_tones_in_real_inkscape() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text(
        "doc.svg",
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"400\" height=\"100\" viewBox=\"0 0 400 100\"><rect id=\"bg\" width=\"400\" height=\"100\" fill=\"#ffffff\"/></svg>",
    );
    let img = r.path("wash.png");
    write_png(&img, 400, 100, |x, _| {
        let v = [30u8, 90, 150, 210][(x / 100) as usize];
        [v, v, v, 255]
    });
    trace(
        &mut r,
        json!({"path": img, "id": "w", "color": "#000000",
               "levels": [{"threshold": 0.2}, {"threshold": 0.45}, {"threshold": 0.7}, {"threshold": 0.9}]}),
    )
    .unwrap();
    let (png, _) = r.preview("wash-out.png", 400);
    let got = image::open(&png).unwrap().to_luma8();
    let tone = |x: u32| got.get_pixel(x, 50).0[0] as i32;
    let tones = [tone(50), tone(150), tone(250), tone(350)];
    // Darkest band is darkest, strictly lighter to the right, evenly stepped.
    assert!(
        tones[0] < tones[1] && tones[1] < tones[2] && tones[2] < tones[3],
        "{tones:?}"
    );
    assert!(tones[0] < 5, "full ink: {tones:?}");
    let step = (tones[3] - tones[0]) as f64 / 3.0;
    for i in 0..3 {
        assert!(
            ((tones[i + 1] - tones[i]) as f64 - step).abs() < 12.0,
            "{tones:?}"
        );
    }
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_potrace)),
    ignore = "needs a real potrace: none on PATH, and SUMI_POTRACE_BINARY is not set"
)]
fn trace_survives_inkscape_sync_and_save() {
    require_hosts();
    let (mut r, img) = rig(rect_png);
    trace(
        &mut r,
        json!({"path": img, "id": "k", "parent": "layer", "width": 100}),
    )
    .unwrap();
    let q = r.call("inkscape.query", json!({"ids": ["k"]})).unwrap();
    let b = item(&q, "k");
    assert!((b["x"].as_f64().unwrap() - 12.5).abs() < 0.6, "{b}");
    assert!((b["width"].as_f64().unwrap() - 50.0).abs() < 0.6, "{b}");
    let _: Value = r.call("inkscape.query", json!({})).unwrap();
}

#[test]
fn a_potrace_that_exits_but_leaves_a_child_holding_its_output_does_not_hang() {
    // The leader answers and exits; a background child keeps stdout open.
    let svg = svg_for(10, 10, "", "M0 0 l1000 0 0 1000 -1000 0z", "");
    let t = Instant::now();
    let (fake, _r, v) = run_fake(
        FakePotrace::answering("answer-leave-child", &svg),
        json!({}),
        |e| e.op_timeout = Duration::from_secs(3),
    );
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
    assert!(v.is_ok(), "{v:?}");
    let pid: u32 = std::fs::read_to_string(fake.file("child"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(
        (0..50).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            leftover_inkscape(&[pid]).is_empty()
        }),
        "the left-behind child {pid} is still running"
    );
}

#[test]
#[cfg_attr(
    windows,
    ignore = "reads /proc/self/limits; Windows limits are a job object"
)]
#[cfg_attr(
    target_os = "macos",
    ignore = "reads /proc/self/limits; the macOS limits are checked in sumi_core::sys::macos"
)]
fn potrace_runs_under_resource_limits() {
    let svg = svg_for(10, 10, "", "M0 0 l1000 0 0 1000 -1000 0z", "");
    let (fake, _r, v) = run_fake(
        FakePotrace::answering("answer-limits", &svg),
        json!({}),
        |_| {},
    );
    v.unwrap();
    let limits = std::fs::read_to_string(fake.file("limits")).unwrap();
    let row = |name: &str| -> Vec<String> {
        let line = limits
            .lines()
            .find(|l| l.starts_with(name))
            .unwrap_or_else(|| panic!("{name} missing:\n{limits}"));
        line[name.len()..]
            .split_whitespace()
            .take(2)
            .map(str::to_string)
            .collect()
    };
    assert_eq!(row("Max core file size"), ["0", "0"]);
    assert_eq!(row("Max open files"), ["32", "32"]);
    assert_eq!(row("Max file size"), ["1048576", "1048576"]);
    let memory = sumi_core::memory::physical_memory().to_string();
    assert_eq!(row("Max address space"), [memory.clone(), memory]);
    let cpu = row("Max cpu time");
    assert_eq!(cpu[0], cpu[1]);
    let secs: u64 = cpu[0].parse().unwrap();
    assert!((1..=62).contains(&secs), "{secs}");
}

#[test]
fn a_level_with_only_speckles_is_skipped_not_an_error() {
    // What potrace answers when turdsize removed every shape: a group without a path.
    let empty = svg_for(10, 10, "", "", "");
    let (_, _r, v) = run_fake(FakePotrace::answering("answer", &empty), json!({}), |_| {});
    let e = v.unwrap_err();
    assert_eq!(e.code, ErrorCode::ValidationError, "{e:?}");
    assert!(
        e.fix_hint
            .as_deref()
            .unwrap_or("")
            .contains("lower turdsize"),
        "{e:?}"
    );
}

#[test]
#[cfg_attr(
    not(sumi_potrace),
    ignore = "needs a real potrace: none on PATH, and SUMI_POTRACE_BINARY is not set"
)]
fn a_level_of_real_speckles_is_skipped_and_the_solid_one_kept() {
    // A level holding only 1-pixel dots is skipped, the solid square is kept.
    let (mut r, img) = rig(|p| {
        write_png(p, 60, 60, |x, y| {
            if x == 50 && y % 10 == 5 {
                BLACK
            } else if (10..40).contains(&x) && (10..40).contains(&y) {
                [100, 100, 100, 255]
            } else {
                WHITE
            }
        })
    });
    let v = trace(
        &mut r,
        json!({"path": img, "turdsize": 4,
        "levels": [{"threshold": 0.2}, {"threshold": 0.6}]}),
    )
    .unwrap();
    assert_eq!(v["ids"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(v["skipped"][0]["threshold"], 0.2, "{v}");
    assert!(
        v["skipped"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("turdsize")
    );
    let e = trace(&mut r, json!({"path": img, "turdsize": 100000})).unwrap_err();
    assert_eq!(e.code, ErrorCode::ValidationError);
    assert!(
        e.fix_hint.as_deref().unwrap_or("").contains("turdsize"),
        "{e:?}"
    );
}

#[test]
#[cfg_attr(
    not(sumi_potrace),
    ignore = "needs a real potrace: none on PATH, and SUMI_POTRACE_BINARY is not set"
)]
fn translucent_ink_is_read_as_the_program_that_painted_it_shows_it() {
    let (mut r, png) = rig(|p| write_png(p, 8, 8, |_, _| [0, 0, 0, 89]));
    let at = |r: &mut Rig, blend: &str| {
        let v = trace(
            r,
            json!({"path": png, "threshold": 0.9, "alpha_blend": blend}),
        )
        .unwrap();
        (
            v["image"]["tones"]["median"].as_f64().unwrap(),
            v["image"]["alpha_blend"].as_str().unwrap().to_string(),
        )
    };
    assert_eq!(at(&mut r, "auto"), (0.651, "srgb".into()));
    assert_eq!(at(&mut r, "linear"), (0.827, "linear".into()));
    // As sumi's GIMP export marks it.
    let mut data = std::fs::read(&png).unwrap();
    let mut tag = Vec::new();
    chunk(&mut tag, b"tEXt", b"sumi:alpha\0linear");
    data.splice(33..33, tag);
    std::fs::write(&png, data).unwrap();
    assert_eq!(at(&mut r, "auto"), (0.827, "linear".into()));
    assert_eq!(at(&mut r, "srgb"), (0.651, "srgb".into()));
}

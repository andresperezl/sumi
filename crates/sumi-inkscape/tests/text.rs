//! Warnings about text Inkscape does not draw.
mod common;
use common::*;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const DOC: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="300" viewBox="0 0 400 300"><defs><rect id="box" x="10" y="10" width="120" height="30"/></defs>
<text id="over" style="font-size:12px;shape-inside:url(#box)">one two three four five six seven eight nine ten eleven twelve thirteen</text>
<text id="moon" x="10" y="100" font-size="20">a🌙b ❤️</text>
<g font-size="20"><text id="mixed" x="10" y="140">ok <tspan id="span" font-weight="bold">7️⃣</tspan></text></g>
<text id="plain" x="10" y="180">plain 7 © ® ❤ ✓ ☺ # *</text></svg>"##;

const ORDINARY: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="400" viewBox="0 0 400 400"><defs><rect id="box" x="10" y="10" width="160" height="120"/><circle id="round" cx="280" cy="80" r="70"/><path id="arc" d="M10 300 C100 250 200 350 390 300"/></defs>
<text style="font-size:12px;shape-inside:url(#box);text-align:justify">alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu</text>
<text id="rtl" style="font-size:12px;shape-inside:url(#round);direction:rtl">שלום עולם שלום עולם שלום</text>
<text x="10" y="160" style="font-size:12px;inline-size:80px">one two three four five six seven eight nine ten eleven twelve</text>
<text x="10" y="260" letter-spacing="3" font-size="9">Office 0123 © 2026 — “quoted” … 漢字 नमस्ते مرحبا é</text>
<text font-size="14"><textPath href="#arc">along the path</textPath></text>
<text x="200" y="200" text-anchor="middle" stroke="red" stroke-width="3" transform="rotate(20 200 200)">turned</text>
<g display="none"><text x="0" y="0">hidden 🌙</text></g>
<text transform="skewX(20) translate(20 150) scale(1.5,0.7)" style="font-size:14px;shape-inside:url(#box);stroke:#f00;stroke-width:3;stroke-linejoin:miter">VAW gjpqy alpha beta gamma</text>
<flowRoot style="font-size:12px"><flowRegion><rect x="220" y="220" width="160" height="160"/></flowRegion><flowPara>alpha beta gamma delta epsilon zeta</flowPara></flowRoot>
<text x="10" y="380"></text></svg>"##;

/// The warnings by code and ids. A machine without the fonts the documents name adds `missing_font`,
/// which is not what these tests are about.
fn codes(warnings: &[Value]) -> Vec<(&str, Vec<&str>)> {
    warnings
        .iter()
        .filter(|w| w["code"] != "missing_font")
        .map(|w| {
            (
                w["code"].as_str().unwrap(),
                w["ids"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|i| i.as_str().unwrap())
                    .collect(),
            )
        })
        .collect()
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_colour_emoji)),
    ignore = "needs a colour emoji font"
)]
fn invisible_and_overflowing_text_is_reported_where_it_matters() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text("w.svg", DOC);
    let both = vec![
        ("invisible_glyphs", vec!["moon", "mixed"]),
        ("text_overflow", vec!["over"]),
    ];
    let (_, img) = r.preview("p.png", 400);
    assert_eq!(codes(&img.warnings), both);
    let message = img.warnings[0]["message"].as_str().unwrap();
    assert!(
        message.contains("🌙") && message.contains("7️⃣"),
        "{message}"
    );

    let png = r.export("a.png", "png", json!({})).unwrap();
    assert_eq!(codes(&png.warnings), both);
    let pdf = r.export("a.pdf", "pdf", json!({})).unwrap();
    assert_eq!(codes(&pdf.warnings), vec![("text_overflow", vec!["over"])]);
    let outlined = r
        .export("o.pdf", "pdf", json!({"text_to_path": true}))
        .unwrap();
    assert_eq!(codes(&outlined.warnings), both);
    let svg = r.export("a.svg", "svg", json!({})).unwrap();
    assert!(svg.warnings.is_empty());
    let one = r
        .export("one.png", "png", json!({"ids": ["plain"], "id_only": true}))
        .unwrap();
    assert!(one.warnings.is_empty(), "{:?}", one.warnings);

    let q = r
        .call("inkscape.query", json!({"ids": ["over", "plain"]}))
        .unwrap();
    assert_eq!(q["overflow"], json!(["over"]));
    assert_eq!(
        codes(q["warnings"].as_array().unwrap()),
        vec![("text_overflow", vec!["over"])]
    );
    let q = r.call("inkscape.query", json!({"ids": ["plain"]})).unwrap();
    assert!(q.get("overflow").is_none() && q.get("warnings").is_none());

    // The check leaves the document and the next render alone.
    let before = r.text();
    let (_, again) = r.preview("p2.png", 400);
    assert_eq!(codes(&again.warnings), both);
    assert_eq!(r.text(), before);

    let v = r
        .call("inkscape.object.to_path", json!({"ids": ["moon", "plain"]}))
        .unwrap();
    assert_eq!(
        codes(v["warnings"].as_array().unwrap()),
        vec![("invisible_glyphs", vec!["moon"])]
    );
    let v = r
        .call("inkscape.object.to_path", json!({"ids": ["over"]}))
        .unwrap();
    assert_eq!(
        codes(v["warnings"].as_array().unwrap()),
        vec![("text_overflow", vec!["over"])]
    );
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn flowed_text_without_an_id_is_still_reported() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text(
        "n.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><rect id="b" x="10" y="10" width="60" height="20" fill="none"/><text style="font-size:12px;shape-inside:url(#b)">one two three four five six seven</text></svg>"##,
    );
    let (_, img) = r.preview("p.png", 200);
    let message = img.warnings[0]["message"].as_str().unwrap();
    assert!(message.contains("without id (\"one two"), "{message}");
    assert!(!r.text().contains("sumiprobe"));
}

fn page_preview(r: &mut Rig, name: &str, page: u32) -> Vec<Value> {
    use sumi_core::Backend;
    let request = sumi_core::PreviewRequest {
        path: r.path(name),
        max_size: 100,
        region: None,
        page: Some(page),
        background: None,
        apart: false,
    };
    r.b.preview(&request).unwrap().warnings
}

fn message(warnings: &[Value]) -> &str {
    warnings[0]["message"].as_str().unwrap()
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    target_os = "macos",
    ignore = "expects exactly one warning, but macOS has no Noto Naskh Arabic and adds missing_font"
)]
fn text_off_the_page_is_reported() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text(
        "rtl.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="140mm" height="60mm" viewBox="0 0 140 60" font-family="Noto Naskh Arabic, sans-serif" font-size="4">
<text id="end-anchor" x="140" y="20" direction="rtl" text-anchor="end">مرحبا بكم في المهرجان</text>
<text id="start-anchor" x="140" y="30" direction="rtl">مرحبا بكم في المهرجان</text>
<text id="edge" x="135" y="40">partly off</text>
<text id="corner" x="0" y="3">Ag</text>
<defs><text id="defined" x="400" y="20">in defs</text></defs>
<g style="display:none"><text id="hidden" x="400" y="20">hidden</text></g>
<text x="20" y="-30">no id</text></svg>"##,
    );
    let (_, img) = r.preview("p.png", 200);
    assert_eq!(
        codes(&img.warnings),
        vec![("text_off_page", vec!["end-anchor", "edge"])]
    );
    let m = message(&img.warnings);
    for part in [
        "text 'end-anchor' lies wholly outside the page",
        // How far it runs is the font's business: 12.x with DejaVu, 13.4 with Windows' fallback.
        "text 'edge' runs ",
        " past the right edge of the page",
        "without id (\"no id\") lies wholly outside",
        "start is its right end",
    ] {
        assert!(m.contains(part), "{part}: {m}");
    }
    assert!(!r.text().contains("sumiprobe"));
    let pdf = r.export("a.pdf", "pdf", json!({})).unwrap();
    assert_eq!(codes(&pdf.warnings), codes(&img.warnings));
    let one = r
        .export("one.png", "png", json!({"ids": ["end-anchor"]}))
        .unwrap();
    assert!(codes(&one.warnings).is_empty(), "{:?}", one.warnings);

    r.open_text(
        "ltr.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><text id="far" x="200" y="50">far</text><text id="low" x="10" y="104" font-size="12">low</text></svg>"##,
    );
    let (_, img) = r.preview("q.png", 100);
    assert_eq!(
        codes(&img.warnings),
        vec![("text_off_page", vec!["far", "low"])]
    );
    let m = message(&img.warnings);
    assert!(
        m.contains("past the bottom edge") && !m.contains("right-to-left"),
        "{m}"
    );
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn text_is_judged_by_the_page_it_is_on() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text(
        "pages.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" width="148mm" height="210mm" viewBox="0 0 148 210" font-size="4">
<inkscape:namedview><inkscape:page x="0" y="0" width="148" height="210"/><inkscape:page x="160" y="0" width="148" height="210"/><inkscape:page x="320" y="0" width="148" height="210"/></inkscape:namedview>
<text id="one" x="10" y="20">page one</text>
<text id="three" x="330" y="20">page three</text>
<text id="gap" x="150" y="20">x</text>
<text id="cross" x="300" y="40">cross</text></svg>"##,
    );
    let (_, img) = r.preview("p.png", 200);
    assert_eq!(
        codes(&img.warnings),
        vec![("text_off_page", vec!["gap", "cross"])]
    );
    let m = message(&img.warnings);
    assert!(
        m.contains("'gap' lies wholly outside every page") && m.contains("right edge of page 2"),
        "{m}"
    );
    assert!(page_preview(&mut r, "1.png", 1).is_empty());
    assert!(page_preview(&mut r, "3.png", 3).is_empty());
    let two = page_preview(&mut r, "2.png", 2);
    assert_eq!(codes(&two), vec![("text_off_page", vec!["cross"])]);
    assert!(message(&two).contains("of the page"), "{}", message(&two));
    let pdf = r.export("2.pdf", "pdf", json!({"page": 2})).unwrap();
    assert_eq!(codes(&pdf.warnings), vec![("text_off_page", vec!["cross"])]);
    let png = r.export("3.png", "png", json!({"page": 3})).unwrap();
    assert!(png.warnings.is_empty(), "{:?}", png.warnings);
    // The whole document is judged again after a page export.
    let (_, again) = r.preview("p2.png", 200);
    assert_eq!(codes(&again.warnings), codes(&img.warnings));
}

fn svg_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            if !matches!(e.file_name().to_str(), Some("target" | ".git")) {
                svg_files(&p, out);
            }
        } else if p.extension().is_some_and(|x| x == "svg") {
            out.push(p);
        }
    }
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn ordinary_documents_have_no_warnings() {
    require_hosts();
    let mut files = Vec::new();
    svg_files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
        &mut files,
    );
    let mut r = Rig::new();
    let mut checked = 0;
    for f in &files {
        use sumi_core::Backend;
        if r.b.open_document(f).is_err() {
            continue;
        }
        let p = r.path("x.png");
        let request = sumi_core::PreviewRequest {
            path: p,
            max_size: 64,
            region: None,
            page: None,
            background: None,
            apart: false,
        };
        let Ok(img) = r.b.preview(&request) else {
            continue;
        };
        assert!(img.warnings.is_empty(), "{f:?}: {:?}", img.warnings);
        checked += 1;
    }
    assert!(checked >= 5, "only {checked} of {} rendered", files.len());
    for (name, text) in [("simple", SIMPLE), ("ordinary", ORDINARY)] {
        r.open_text(&format!("{name}.svg"), text);
        let (_, img) = r.preview(&format!("{name}.png"), 400);
        assert!(img.warnings.is_empty(), "{name}: {:?}", img.warnings);
    }
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn stroke_to_path_keeps_the_stroke_paint_as_fill_without_noise() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text(
        "s.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><path id="p" d="M3 3h10" stroke="#000" stroke-width="2" fill="none"/><path id="s" d="M3 20h30" style="fill:none;stroke:#008000;stroke-width:4;stroke-opacity:0.4;display:inline"/></svg>"##,
    );
    r.call("inkscape.path.stroke_to_path", json!({"ids": ["p", "s"]}))
        .unwrap();
    let text = r.text();
    let doc = roxmltree::Document::parse(&text).unwrap();
    let by_id = |id: &str| {
        doc.descendants()
            .find(|n| n.attribute("id") == Some(id))
            .unwrap()
    };
    let p = by_id("p");
    assert_eq!(p.attribute("fill"), Some("#000000"), "{text}");
    assert_eq!(p.attribute("style"), None, "{text}");
    assert_eq!(
        by_id("s").attribute("style"),
        Some("fill:#008000;fill-opacity:0.4"),
        "{text}"
    );
    let (png, _) = r.preview("p.png", 40);
    assert_eq!(pixel(&png, 8, 3), [0, 0, 0, 255]);
    let green = pixel(&png, 18, 20);
    assert!(
        green[1] > 100 && (95..=110).contains(&green[3]),
        "{green:?}"
    );
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_colour_emoji)),
    ignore = "needs a colour emoji font"
)]
fn strings_are_measured_with_their_emoji() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text(
        "m.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"/>"##,
    );
    let attrs = json!({"font-family": "sans-serif", "font-size": 3});
    let v = r
        .call(
            "inkscape.text.measure",
            json!({"items": [
                {"text": "🍜 Noodles", "attrs": attrs},
                {"text": "Noodles", "attrs": attrs},
                {"text": "🍜", "attrs": attrs},
            ]}),
        )
        .unwrap();
    let width = |i: usize| v["items"][i]["width"].as_f64().unwrap();
    assert!(width(2) > 2.5, "{v}");
    assert!(width(0) > width(1) + width(2), "{v}");
    assert!(v.get("warnings").is_none(), "{v}");
}

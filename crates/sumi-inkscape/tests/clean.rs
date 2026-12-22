//! `doc.export clean` renders the same as the uncleaned export, checked with Inkscape itself.
mod common;
use common::*;
use serde_json::json;
use std::path::{Path, PathBuf};
use sumi_core::Backend;

const NASTY: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<!-- nasty -->
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd" width="600" height="400" viewBox="0 0 600 400" sodipodi:docname="n.svg">
  <sodipodi:namedview pagecolor="#ffffff"/>
  <title>Nasty</title><desc>Everything at once</desc>
  <style>
    #byid { fill: #c2185b; } .byclass { stroke: #004d40; stroke-width: 2.5; fill: none }
    g > .dot { fill: #ff6f00 }
  </style>
  <defs id="defs1">
    <linearGradient id="lg" x1="0.1234567" y1="0" x2="0.9876543" y2="1">
      <stop offset="0.0000001" stop-color="#0d47a1"/><stop offset="0.5012345" stop-color="#fff176"/><stop offset="1" stop-color="#b71c1c"/>
    </linearGradient>
    <linearGradient id="lg2" xlink:href="#lg" gradientUnits="userSpaceOnUse" gradientTransform="matrix(0.0123456789,0.0045678901,-0.0045678901,0.0123456789,300.1234567,20.7654321)" x1="0" y1="0" x2="10000" y2="0"/>
    <radialGradient id="rg" gradientUnits="userSpaceOnUse" cx="100" cy="300" r="80.5555555" gradientTransform="translate(0 150.1234567) scale(1 0.5000001)"><stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="#4a148c"/></radialGradient>
    <clipPath id="cp" clipPathUnits="objectBoundingBox"><circle cx="0.5012345" cy="0.4987654" r="0.4512345"/></clipPath>
    <mask id="mk" maskUnits="userSpaceOnUse" x="0" y="0" width="600" height="400"><rect width="600" height="400" fill="url(#lg)"/></mask>
    <symbol id="sym" viewBox="0 0 1 1"><path d="M0.0512345 0.9512345 L0.5 0.0487654 L0.9487655 0.9512345 Z" fill="#2e7d32"/><circle cx="0.5" cy="0.6512345" r="0.1512345" fill="#fff"/></symbol>
    <path id="curve" d="M 30.1234567,200.7654321 C 150.5555555,60.4444444 350.3333333,340.6666666 560.1111111,190.9999999"/>
    <path id="tiny" d="M 0.0012345,0.0012345 h 0.0100001 v 0.0100001 h -0.0100001 z"/>
    <marker id="arrow" markerWidth="4" markerHeight="4" refX="2" refY="2" orient="auto"><path d="M0.1234567 0.1234567 L3.8765432 2 L0.1234567 3.8765432 Z"/></marker>
    <pattern id="pat" patternUnits="userSpaceOnUse" width="12.3456789" height="12.3456789" patternTransform="rotate(33.3333333)"><rect width="6.1728394" height="6.1728394" fill="#00838f"/></pattern>
    <filter id="blur"><feGaussianBlur stdDeviation="2.3456789"/></filter>
    <linearGradient id="unused"/>
  </defs>
  <metadata>junk</metadata>
  <g inkscape:groupmode="layer" inkscape:label="L1" id="layer1">
    <rect id="byid" x="10.0000001" y="10.4999999" width="80.123456" height="60.654321" rx="7.7777777"/>
    <rect x="100.5555555" y="10" width="90" height="60" fill="url(#lg)" opacity="0.8765432"/>
    <rect x="200" y="10" width="90" height="60" fill="url(#lg2)"/>
    <rect x="300" y="10" width="90" height="60" fill="url(#pat)" class="byclass" id="unref"/>
    <rect x="400" y="10" width="90" height="60" fill="url(#lg)" clip-path="url(#cp)"/>
    <rect x="500" y="10" width="90" height="60" fill="#333" mask="url(#mk)"/>
    <use xlink:href="#sym" x="10.3333333" y="90" width="90" height="90"/>
    <use href="#tiny" transform="translate(120,90) scale(7000.123)" fill="#5d4037"/>
    <g transform="translate(200.1234567,90.7654321) scale(0.0123456)"><g transform="rotate(10.1234567) scale(3.3333333)">
      <path d="m 100.123456,200.654321 c 300.111111,-150.222222 600.333333,100.444444 900.555555,0.666666 s 400.777777,900.888888 -300.999999,1200.111111 q -500.222222,300.333333 -900.444444,-100.555555 t 100.666666,-400.777777 z" fill="#6a1b9a"/>
    </g></g>
    <g transform="matrix(40.1234567,0,0,40.1234567,330,90)"><g class="x"><circle class="dot" cx="1.0123456" cy="1.0987654" r="0.9012345"/></g></g>
    <path d="M420 130a40.0004 40.0004 0 0179.9996 0A40 40 0 1 1 420 130zM440.5.5a1 1 0 01.5.5" fill="#ffb300" stroke="#000" stroke-width="0.7654321"/>
    <path d="M520,100 a30,50 33.333333 1,0 40.123456,60.654321" class="byclass"/>
    <polyline points="10.1234567,230 40.7654321,250.5 70,229.9999999 100.0000001,250" class="byclass" marker-end="url(#arrow)" marker-mid="url(#arrow)"/>
    <circle cx="100" cy="300" r="80" fill="url(#rg)"/>
    <circle cx="240.1234567" cy="300" r="40" fill="#1565c0" filter="url(#blur)"/>
    <use href="#curve" fill="none" stroke="#999"/>
    <text font-family="DejaVu Sans" font-size="21.3333333" fill="#000"><textPath xlink:href="#curve" startOffset="5.5555555%">text on a path keeps following it</textPath></text>
    <text xml:space="preserve" x="300.1234567" y="330" font-size="22" font-family="DejaVu Sans">  two  <tspan fill="#c00">spaces</tspan>   here  </text>
    <text x="300" y="370" font-size="18" font-family="DejaVu Sans" style="white-space:pre"><tspan sodipodi:role="line" x="300" y="370">line one</tspan><tspan sodipodi:role="line" x="300" y="392">line two</tspan></text>
    <g id="empty"><g/></g>
  </g>
</svg>
"##;

struct Diff {
    max: u8,
    /// Share of pixels with any channel off by more than 16.
    share: f64,
    rmse: f64,
}

fn compare(a: &Path, b: &Path) -> Diff {
    let (a, b) = (
        image::open(a).unwrap().to_rgba8(),
        image::open(b).unwrap().to_rgba8(),
    );
    assert_eq!(a.dimensions(), b.dimensions());
    let (mut max, mut off, mut sq) = (0u8, 0usize, 0f64);
    for (p, q) in a.pixels().zip(b.pixels()) {
        let mut worst = 0;
        for c in 0..4 {
            let d = p.0[c].abs_diff(q.0[c]);
            worst = worst.max(d);
            sq += f64::from(d) * f64::from(d);
        }
        max = max.max(worst);
        off += usize::from(worst > 16);
    }
    let n = (a.width() * a.height()) as f64;
    Diff {
        max,
        share: off as f64 / n,
        rmse: (sq / n / 4.0).sqrt(),
    }
}

fn render(r: &mut Rig, svg: &str, name: &str) -> PathBuf {
    // opened, not replaced: documents with duplicate ids cannot be committed
    let doc = r.path("render.svg");
    std::fs::write(&doc, svg).unwrap();
    r.b.open_document(&doc).unwrap();
    let p = r.path(name);
    r.b.preview(&sumi_core::PreviewRequest {
        path: p.clone(),
        max_size: 1200,
        region: None,
        page: None,
        background: Some("#ffffff".into()),
        apart: false,
    })
    .unwrap();
    p
}

fn read(p: &Path) -> String {
    let data = std::fs::read(p).unwrap();
    String::from_utf8(data).unwrap()
}

/// Returns (bytes before, bytes after, difference) for one source and format.
fn check(r: &mut Rig, source: &Path, format: &str) -> (u64, u64, Diff) {
    r.b.open_document(source).unwrap();
    // These have shapes whose stored `d` differs from what Inkscape regenerates from `sodipodi:`
    // parameters; its own plain SVG, browsers and `clean` draw the stored one.
    let stale = format == "svg"
        && ["text-on-path.svg", "filters.svg"]
            .iter()
            .any(|f| source.ends_with(f));
    let reference = if stale { "plain-svg" } else { format };
    r.export("plain.svg", reference, json!({})).unwrap();
    let res = r
        .export("clean.svg", format, json!({"clean": true}))
        .unwrap();
    let (plain, clean) = (read(&r.path("plain.svg")), read(&r.path("clean.svg")));
    assert_eq!(res.bytes, clean.len() as u64);
    if !stale {
        assert_eq!(res.bytes_before, Some(plain.len() as u64));
    }

    // cleaning a clean file changes nothing
    std::fs::write(r.path("render.svg"), &clean).unwrap();
    r.b.open_document(&r.path("render.svg")).unwrap();
    r.export("again.svg", "svg", json!({"clean": true}))
        .unwrap();
    assert_eq!(read(&r.path("again.svg")), clean, "{source:?} {format}");

    let a = render(r, &plain, "a.png");
    let b = render(r, &clean, "b.png");
    if let Some(dir) = std::env::var_os("SUMI_CLEAN_KEEP") {
        let stem = source.file_stem().unwrap().to_string_lossy();
        for f in ["plain.svg", "clean.svg", "a.png", "b.png"] {
            let to = Path::new(&dir).join(format!("{stem}-{format}-{f}"));
            std::fs::copy(r.path(f), to).unwrap();
        }
    }
    (plain.len() as u64, clean.len() as u64, compare(&a, &b))
}

fn assert_same(name: &str, format: &str, sizes: (u64, u64), d: &Diff) {
    println!(
        "{name:40} {format:9} {:>9} -> {:>9}  max {:3}  >16 {:.4}%  rmse {:.3}",
        sizes.0,
        sizes.1,
        d.max,
        d.share * 100.0,
        d.rmse
    );
    // only antialiasing may move: a sub-thousandth shift of an edge
    assert!(
        d.share < 0.0005 && d.rmse < 0.6,
        "{name} {format} renders differently"
    );
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn nasty_document_renders_the_same() {
    require_hosts();
    let mut r = Rig::new();
    let src = r.path("nasty.svg");
    std::fs::write(&src, NASTY).unwrap();
    for format in ["svg", "plain-svg"] {
        let (before, after, d) = check(&mut r, &src, format);
        assert_same("nasty", format, (before, after), &d);
    }
    let out = read(&r.path("clean.svg"));
    for keep in ["<title", "<desc", "textPath", "xml:space", "id=\"byid\""] {
        assert!(out.contains(keep), "{keep}: {out}");
    }
    for gone in ["sodipodi", "inkscape", "metadata", "<!--", "unref"] {
        assert!(!out.contains(gone), "{gone}: {out}");
    }
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn cleaning_combines_with_the_other_export_options() {
    require_hosts();
    let mut r = Rig::new();
    let src = r.path("nasty.svg");
    std::fs::write(&src, NASTY).unwrap();
    r.b.open_document(&src).unwrap();
    for options in [
        json!({"clean": true, "text_to_path": true}),
        json!({"clean": true, "ids": ["byid"]}),
        json!({"clean": true, "ids": ["byid"], "id_only": true, "precision": 1}),
        json!({"clean": true, "keep_ids": true, "area": "drawing"}),
    ] {
        for format in ["svg", "plain-svg"] {
            let res = r.export("o.svg", format, options.clone()).unwrap();
            let out = read(&r.path("o.svg"));
            assert_eq!(res.bytes, out.len() as u64);
            assert!(res.bytes < res.bytes_before.unwrap(), "{format} {options}");
            assert!(!out.contains("<metadata"), "{format} {options}");
        }
    }
    let res = r.export("o.svgz", "svg", json!({"clean": true})).unwrap();
    let data = std::fs::read(r.path("o.svgz")).unwrap();
    assert!(data.starts_with(&[0x1f, 0x8b]) && res.bytes == data.len() as u64);
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn inkscape_examples_render_the_same() {
    require_hosts();
    let examples = if cfg!(windows) {
        sumi_core::default_binary("SUMI_INKSCAPE_BINARY")
            .ancestors()
            .nth(2)
            .map(|prefix| prefix.join("share/inkscape/examples"))
            .unwrap_or_default()
    } else {
        PathBuf::from("/usr/share/inkscape/examples")
    };
    let mut files: Vec<PathBuf> = std::fs::read_dir(examples)
        .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    files.retain(|p| p.extension().is_some_and(|e| e == "svg" || e == "svgz"));
    if let Some(dir) = std::env::var_os("SUMI_CLEAN_EXTRA") {
        files.extend(
            std::fs::read_dir(dir)
                .unwrap()
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|e| e == "svg")),
        );
    }
    files.sort();
    let mut bad = Vec::new();
    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        for format in ["svg", "plain-svg"] {
            let mut r = Rig::new();
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let (before, after, d) = check(&mut r, f, format);
                assert_same(&name, format, (before, after), &d);
            }));
            if run.is_err() {
                bad.push(format!("{name} {format}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

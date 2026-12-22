//! Export defects found in real use.
mod common;
use common::*;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use sumi_core::Backend;
use sumi_core::ExportResult;
use sumi_core::PreviewRequest;

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn broken_linked_images_are_reported() {
    require_hosts();
    let mut r = Rig::new();
    let png = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/dot.png")).unwrap();
    std::fs::write(r.path("ok.png"), &png).unwrap();
    std::fs::write(r.path("cut.png"), &png[..40]).unwrap();
    std::fs::create_dir(r.path("dir.png")).unwrap();
    let image = |id: &str, href: &str| {
        format!(r#"<image id="{id}" width="20" height="20" href="{href}"/>"#)
    };
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">{}{}{}{}{}<image id="none" width="5" height="5"/><g display="none">{}</g></svg>"#,
        image("ok", "ok.png"),
        image("gone", "nope.png"),
        image("cut", "cut.png"),
        image("dir", "dir.png"),
        image("junk", "data:image/png;base64,Zm9v"),
        image("hidden", "nope.png"),
    );
    r.open_text("i.svg", &svg);
    let ids = |w: &[Value]| -> Vec<String> {
        w.iter()
            .inspect(|w| assert_eq!(w["code"], "missing_image"))
            .map(|w| w["ids"][0].as_str().unwrap().to_string())
            .collect()
    };
    let (_, img) = r.preview("p.png", 100);
    assert_eq!(ids(&img.warnings), ["gone", "cut", "dir", "junk", "none"]);
    assert!(
        img.warnings[0]["path"]
            .as_str()
            .unwrap()
            .ends_with("nope.png")
    );
    let pdf = r.export("a.pdf", "pdf", json!({})).unwrap();
    assert_eq!(ids(&pdf.warnings), ["gone", "cut", "dir", "junk", "none"]);
    let one = r
        .export("one.png", "png", json!({"ids": ["ok"], "id_only": true}))
        .unwrap();
    assert!(one.warnings.is_empty(), "{:?}", one.warnings);
}

fn svg(body: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="200" viewBox="0 0 300 200">{body}</svg>"#
    )
}

/// The exported PDF as pdftoppm draws it, one pixel per user unit.
fn raster(r: &mut Rig, name: &str, options: Value) -> (PathBuf, ExportResult) {
    let done = r.export(&format!("{name}.pdf"), "pdf", options).unwrap();
    let ok = Command::new("pdftoppm")
        .args(["-r", "96", "-png", "-singlefile"])
        .arg(r.path(&format!("{name}.pdf")))
        .arg(r.path(&format!("{name}-pdf")))
        .status()
        .unwrap();
    assert!(ok.success());
    (r.path(&format!("{name}-pdf.png")), done)
}

/// (width in pixels, ppi) of every image in the PDF.
fn images(path: &Path) -> Vec<(u32, u32)> {
    let out = Command::new("pdfimages")
        .arg("-list")
        .arg(path)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .skip(2)
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f[3].parse().unwrap(), f[12].parse().unwrap())
        })
        .collect()
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_poppler)),
    ignore = "needs poppler's pdftoppm, pdfinfo and pdfimages"
)]
fn pdf_applies_text_opacity_once() {
    require_hosts();
    let mut r = Rig::new();
    let text = r##"<text x="10" y="80" font-size="80" opacity="0.5">██</text><text x="10" y="180" font-size="80" style="fill:#000;opacity:50%">██</text>"##;
    r.open_text("o.svg", &svg(text));
    let before = r.text();
    let (png, done) = raster(&mut r, "live", json!({}));
    assert!(done.warnings.is_empty(), "{:?}", done.warnings);
    for y in [50, 150] {
        let got = pixel(&png, 40, y);
        assert!(near(got, [127, 127, 127, 255], 3), "{y} {got:?}");
    }
    raster(&mut r, "paths", json!({"text_to_path": true}));
    assert_eq!(r.text(), before);
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_poppler)),
    ignore = "needs poppler's pdftoppm, pdfinfo and pdfimages"
)]
fn pdf_keeps_filtered_content_under_a_use_with_x_y() {
    require_hosts();
    let mut r = Rig::new();
    let body = r##"<defs><filter id="f"><feGaussianBlur stdDeviation="1"/></filter><rect id="b" width="60" height="40"/><g id="g"><use href="#b" x="20" y="20" filter="url(#f)"/></g><symbol id="s" overflow="visible"><use href="#b" x="20" y="20" filter="url(#f)"/></symbol></defs><use href="#g" x="20" y="60"/><use href="#s" x="150" y="0" width="100" height="100" transform="translate(0 60)"/>"##;
    r.open_text("u.svg", &svg(body));
    let (png, done) = raster(&mut r, "u", json!({}));
    assert!(done.warnings.is_empty(), "{:?}", done.warnings);
    assert!(near(pixel(&png, 70, 100), [0, 0, 0, 255], 3));
    assert!(near(pixel(&png, 200, 100), [0, 0, 0, 255], 3));
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_poppler)),
    ignore = "needs poppler's pdftoppm, pdfinfo and pdfimages"
)]
fn pdf_rasterises_at_the_requested_dpi() {
    require_hosts();
    let mut r = Rig::new();
    let body = r##"<defs><mask id="m"><rect width="300" height="200" fill="#808080"/></mask><filter id="f"><feGaussianBlur stdDeviation="2"/></filter></defs><g transform="translate(10 10)"><line x1="0" y1="20" x2="200" y2="20" stroke="#000" stroke-width="20" mask="url(#m)"/></g><rect x="50" y="100" width="80" height="60" filter="url(#f)"/>"##;
    r.open_text("m.svg", &svg(body));
    let (png, _) = raster(&mut r, "m", json!({}));
    let found = images(&r.path("m.pdf"));
    assert!(
        !found.is_empty() && found.iter().all(|i| i.1.abs_diff(300) <= 1),
        "{found:?}"
    );
    let grey = pixel(&png, 100, 30);
    assert!(near(grey, [127, 127, 127, 255], 6), "{grey:?}");
    assert_eq!(pixel(&png, 100, 60), [255, 255, 255, 255]);
    raster(&mut r, "low", json!({"dpi": 150}));
    assert!(
        images(&r.path("low.pdf"))
            .iter()
            .all(|i| i.1.abs_diff(150) <= 1)
    );
    r.export("m.eps", "eps", json!({"dpi": 150})).unwrap();
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_poppler)),
    ignore = "needs poppler's pdftoppm, pdfinfo and pdfimages"
)]
fn pdf_gets_trim_and_bleed_boxes() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text(
        "t.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="96mm" height="56mm" viewBox="0 0 96 56"><rect width="96" height="56" fill="red"/></svg>"#,
    );
    let boxes = |r: &Rig, name: &str| -> Vec<(String, Vec<i64>)> {
        let out = Command::new("pdfinfo")
            .arg("-box")
            .arg(r.path(name))
            .output()
            .unwrap();
        assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| {
                let (k, v) = l.split_once(':')?;
                ["MediaBox", "TrimBox", "BleedBox"].contains(&k).then(|| {
                    let n = v.split_whitespace().map(|n| n.parse::<f64>().unwrap());
                    (k.to_string(), n.map(|n| n.round() as i64).collect())
                })
            })
            .collect()
    };
    let expect = |trim: [i64; 4], bleed: [i64; 4]| {
        vec![
            ("MediaBox".to_string(), vec![0, 0, 272, 159]),
            ("BleedBox".to_string(), bleed.to_vec()),
            ("TrimBox".to_string(), trim.to_vec()),
        ]
    };
    // 3 mm is 8.5 pt, 10 mm is 28.3 pt.
    r.export("a.pdf", "pdf", json!({"bleed": 3})).unwrap();
    assert_eq!(
        boxes(&r, "a.pdf"),
        expect([9, 9, 264, 150], [0, 0, 272, 159])
    );
    let trim = json!({"x": 10, "y": 10, "width": 40, "height": 20});
    r.export("b.pdf", "pdf", json!({"trim": trim, "bleed": 3}))
        .unwrap();
    assert_eq!(
        boxes(&r, "b.pdf"),
        expect([28, 74, 142, 130], [20, 65, 150, 139])
    );
    let err = r
        .export("c.pdf", "pdf", json!({"trim": trim, "bleed": 20}))
        .unwrap_err();
    assert_eq!(err.code, sumi_core::ErrorCode::ValidationError);
    assert!(!r.path("c.pdf").exists());
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_poppler)),
    ignore = "needs poppler's pdftoppm, pdfinfo and pdfimages"
)]
fn inkscape_pages_all_export_to_pdf() {
    require_hosts();
    let mut r = Rig::new();
    let doc = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd" width="200" height="100" viewBox="0 0 200 100"><sodipodi:namedview id="nv"><inkscape:page x="0" y="0" width="200" height="100"/><inkscape:page x="220" y="0" width="100" height="100"/></sodipodi:namedview><defs><mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="400" height="100"><rect width="400" height="100" fill="#fff"/></mask></defs><rect x="230" y="10" width="50" height="50" fill="#00f" mask="url(#m)"/></svg>"##;
    r.open_text("p.svg", doc);
    r.export("p.pdf", "pdf", json!({"bleed": 4})).unwrap();
    let info = Command::new("pdfinfo")
        .args(["-f", "1", "-l", "2", "-box"])
        .arg(r.path("p.pdf"))
        .output()
        .unwrap();
    let info = String::from_utf8_lossy(&info.stdout);
    assert!(info.contains("Pages:           2"), "{info}");
    assert_eq!(info.matches("3.00     3.00").count(), 2, "{info}");
    let ok = Command::new("pdftoppm")
        .args(["-r", "96", "-png", "-f", "2"])
        .arg(r.path("p.pdf"))
        .arg(r.path("page"))
        .status()
        .unwrap();
    assert!(ok.success());
    assert!(near(
        pixel(&r.path("page-2.png"), 30, 30),
        [0, 0, 255, 255],
        1
    ));
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn an_unpainted_rect_frames_an_export_by_id() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text(
        "f.svg",
        &svg(
            r#"<rect id="frame" x="20" y="20" width="40" height="30" fill="none" stroke="none"/>"#,
        ),
    );
    let done = r.export("f.png", "png", json!({"ids": ["frame"]})).unwrap();
    assert_eq!((done.width, done.height), (Some(40), Some(30)));
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn ids_with_spaces_open_but_are_refused_by_geometry_commands() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text(
        "s.svg",
        &svg(r#"<rect id="p q" width="10" height="10"/><rect id="r" width="10" height="10"/>"#),
    );
    let err = r
        .call("inkscape.object.to_path", json!({"ids": ["p q"]}))
        .unwrap_err();
    assert_eq!(err.code, sumi_core::ErrorCode::ValidationError);
    r.call("inkscape.object.to_path", json!({"ids": ["r"]}))
        .unwrap();
    assert!(r.text().contains(r#"id="p q""#));
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn a_png_larger_than_cairo_draws_is_refused_and_svgz_is_compressed() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text("i.svg", r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"><rect width="9" height="9"/></svg>"#);
    for o in [
        json!({"width": 40000}),
        json!({"height": 20000}),
        json!({"dpi": 40000}),
    ] {
        let e = r.export("big.png", "png", o).unwrap_err();
        assert_eq!(e.code, sumi_core::ErrorCode::ResourceLimit, "{e:?}");
    }
    let done = r.export("a.svgz", "svg", json!({})).unwrap();
    assert_eq!(&std::fs::read(done.path).unwrap()[..2], [0x1f, 0x8b]);
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_poppler)),
    ignore = "needs poppler's pdftoppm, pdfinfo and pdfimages"
)]
fn a_pdf_takes_a_date_and_is_fixed_without() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text("d.svg", &svg("<rect width='9' height='9'/>"));
    let date = |r: &Rig, name: &str| {
        let o = Command::new("pdfinfo")
            .args(["-isodates", "-box"])
            .arg(r.path(name))
            .output()
            .unwrap();
        assert!(o.status.success() && o.stderr.is_empty(), "{o:?}");
        let text = String::from_utf8_lossy(&o.stdout).to_string();
        let line = text.lines().find(|l| l.starts_with("CreationDate"));
        line.unwrap().split_whitespace().nth(1).unwrap().to_string()
    };
    r.export("a.pdf", "pdf", json!({})).unwrap();
    assert!(date(&r, "a.pdf").starts_with("2026-01-01"));
    r.export("b.pdf", "pdf", json!({"date": "2027-03-14"}))
        .unwrap();
    assert!(date(&r, "b.pdf").starts_with("2027-03-14"));
    let o = json!({"date": "2027-03-14T20:15:00+01:00", "bleed": 3});
    r.export("c.pdf", "pdf", o).unwrap();
    assert!(
        date(&r, "c.pdf").starts_with("2027-03-14T20:15:00+01"),
        "{}",
        date(&r, "c.pdf")
    );
    let e = r
        .export("e.pdf", "pdf", json!({"date": "soon"}))
        .unwrap_err();
    assert_eq!(e.code, sumi_core::ErrorCode::ValidationError);
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_poppler)),
    ignore = "needs poppler's pdftoppm, pdfinfo and pdfimages"
)]
fn masks_cost_their_own_area_and_not_the_page() {
    require_hosts();
    let rects: String = (0..60)
        .map(|i| {
            let (x, y) = (10 + i % 10 * 25, 10 + i / 10 * 25);
            format!("<rect x='{x}' y='{y}' width='16' height='16' fill='#d9482b' stroke='#000' stroke-width='4' mask='url(#m)'/>")
        })
        .collect();
    let doc = svg(&format!(
        "<defs><mask id='m' maskUnits='userSpaceOnUse' x='-900' y='-900' width='1800' height='1800'><rect x='-900' y='-900' width='1800' height='1800' fill='#999'/></mask></defs><g transform='translate(20 5) rotate(10) scale(.5)'><g transform='skewX(5) matrix(2 0 0 2 1 1)'>{rects}</g></g>"
    ));
    let mut r = Rig::new();
    r.open_text("d.svg", &doc);
    let (png, res) = raster(&mut r, "m", json!({}));
    assert!(res.warnings.is_empty(), "{:?}", res.warnings);
    let found = images(&r.path("m.pdf"));
    assert!(found.len() >= 60, "{found:?}");
    assert!(found.iter().all(|i| i.0 < 200), "{found:?}");
    // Nothing is cut off: the same ink as in Inkscape's own rendering, cell by cell.
    r.export("ref.png", "png", json!({"background": "white"}))
        .unwrap();
    let grey = |p: PathBuf| image::open(p).unwrap().to_luma8();
    let (a, b) = (grey(png), grey(r.path("ref.png")));
    assert_eq!(a.dimensions(), b.dimensions());
    let mean = |i: &image::GrayImage, cx: u32, cy: u32| {
        (0..400)
            .map(|k| i.get_pixel(cx * 20 + k % 20, cy * 20 + k / 20).0[0] as i32)
            .sum::<i32>()
            / 400
    };
    for (cx, cy) in (0..150).map(|k| (k % 15, k / 15)) {
        let d = mean(&a, cx, cy) - mean(&b, cx, cy);
        assert!(d.abs() < 16, "cell {cx},{cy} is off by {d}");
    }
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn an_unnamed_element_does_not_take_the_id_of_a_later_one() {
    require_hosts();
    let mut r = Rig::new();
    let body = "<defs><clipPath id='c'><rect width='9' height='9'/></clipPath></defs><rect width='10' height='10'/><rect id='rect1' x='100' y='50' width='40' height='20'/><rect class='k' x='5' y='5' width='30' height='20'/>";
    r.open_text("d.svg", &svg(body));
    let q = r.call("inkscape.query", json!({"ids": ["rect1"]})).unwrap();
    assert_eq!(q["items"][0]["width"], 40.0, "{q}");
    let q = r.call("inkscape.query", json!({"selector": ".k"})).unwrap();
    assert_eq!(q["items"][0]["width"], 30.0, "{q}");
    let res = r
        .export("one.png", "png", json!({"ids": ["rect1"]}))
        .unwrap();
    assert_eq!((res.width, res.height), (Some(40), Some(20)));
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_poppler)),
    ignore = "needs poppler's pdftoppm, pdfinfo and pdfimages"
)]
fn pages_of_a_pdf_keep_their_exact_size() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text("p.svg", r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd" width="210mm" height="297mm" viewBox="0 0 210 297"><sodipodi:namedview id="nv"><inkscape:page x="0" y="0" width="210" height="297"/><inkscape:page x="220" y="0" width="105" height="75"/></sodipodi:namedview><rect x="220" y="0" width="105" height="75" fill="#00f"/></svg>"##);
    for (name, options) in [
        ("plain", json!({})),
        ("boxes", json!({"bleed": 3})),
        ("drawing", json!({"area": "page", "date": "2027-01-02"})),
    ] {
        let file = format!("{name}.pdf");
        r.export(&file, "pdf", options).unwrap();
        let o = Command::new("pdfinfo")
            .args(["-f", "1", "-l", "2", "-box"])
            .arg(r.path(&file))
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&o.stdout).to_string();
        assert!(o.stderr.is_empty(), "{o:?}");
        assert!(text.contains("595.276 x 841.89"), "{text}");
        assert!(text.contains("297.638 x 212.598"), "{text}");
    }
    // The content fills the second page to its edges.
    let ok = Command::new("pdftoppm")
        .args(["-r", "96", "-png", "-f", "2"])
        .arg(r.path("plain.pdf"))
        .arg(r.path("page"))
        .status()
        .unwrap();
    assert!(ok.success());
    let page = image::open(r.path("page-2.png")).unwrap().to_rgb8();
    let (w, h) = page.dimensions();
    for (x, y) in [(1, 1), (w - 2, 1), (1, h - 2), (w - 2, h - 2)] {
        assert_eq!(page.get_pixel(x, y).0, [0, 0, 255], "{x},{y}");
    }
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_poppler)),
    ignore = "needs poppler's pdftoppm, pdfinfo and pdfimages"
)]
fn text_exported_by_id_keeps_its_opacity_and_its_mask_resolution() {
    require_hosts();
    let mut r = Rig::new();
    let body = r##"<defs><mask id="m"><rect width="300" height="200" fill="#fff"/></mask></defs><text id="t" x="10" y="80" font-size="80" opacity=".5">██</text><rect id="r" width="90" height="90" opacity=".5" mask="url(#m)"/>"##;
    r.open_text("t.svg", &svg(body));
    let (png, _) = raster(&mut r, "t", json!({"ids": ["t"], "id_only": true}));
    assert!(near(pixel(&png, 20, 20), [127, 127, 127, 255], 3));
    let (png, _) = raster(&mut r, "r", json!({"ids": ["r"], "id_only": true}));
    assert!(
        near(pixel(&png, 20, 20), [127, 127, 127, 255], 3),
        "{:?} {:?}",
        pixel(&png, 20, 20),
        image::open(&png).unwrap().to_rgb8().dimensions()
    );
    let found = images(&r.path("r.pdf"));
    assert!(found.iter().all(|i| i.1.abs_diff(300) <= 4), "{found:?}");
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_poppler)),
    ignore = "needs poppler's pdftoppm, pdfinfo and pdfimages"
)]
fn filters_and_masks_in_translucent_groups_print_at_their_strength() {
    require_hosts();
    let r = |a: &str| format!(r#"<rect x="5" y="5" width="50" height="30" {a}/>"#);
    let f = r##"filter="url(#f)""##;
    let m = r##"mask="url(#ma)""##;
    let cases = [
        format!("<g opacity='.5'>{}</g>", r(f)),
        format!("<g class='h'>{}</g>", r("class='b'")),
        format!("<g opacity='.5'><g opacity='.5'>{}</g></g>", r(f)),
        format!(
            "<g opacity='.5'><g>{}</g><circle cx='65' cy='20' r='5'/></g>",
            r(m)
        ),
        "<g opacity='.5'><use href='#q'/></g>".into(),
        "<g opacity='.5'><use href='#w'/></g>".into(),
        "<use href='#w' opacity='.5'/>".into(),
        format!("<g opacity='.5' {f}>{}</g>", r(m)),
        format!("<g opacity='.5' {m}>{}</g>", r(f)),
        format!(
            "<g opacity='.5'>{}<text y='30' opacity='.5' font-size='30'>██</text></g>",
            r(f)
        ),
        r(&format!("{m} opacity='.5'")),
        r(&format!("{f} opacity='.5'")),
    ];
    let cells: String = cases
        .iter()
        .enumerate()
        .map(|(i, c)| {
            format!(
                "<g transform='translate({} {})'>{c}</g>",
                i % 4 * 75,
                i / 4 * 50
            )
        })
        .collect();
    let doc = svg(&format!(
        "<style>.h{{opacity:.5}} .b{{filter:url(#f)}}</style><defs><filter id='f'><feGaussianBlur stdDeviation='1'/></filter><mask id='ma' maskUnits='userSpaceOnUse' x='0' y='0' width='75' height='50'><rect width='75' height='50' fill='#fff'/></mask><g id='q'>{}</g><g id='w'><use href='#q'/></g></defs>{cells}",
        r(f)
    ));
    let mut rig = Rig::new();
    rig.open_text("g.svg", &doc);
    rig.export("ref.png", "png", json!({"background": "white"}))
        .unwrap();
    let (pdf, done) = raster(&mut rig, "g", json!({}));
    assert!(done.warnings.is_empty(), "{:?}", done.warnings);
    for (i, c) in cases.iter().enumerate() {
        let i = i as u32;
        let cell = |p: &Path| ink(p, i % 4 * 75, i / 4 * 50, 75, 50);
        let (got, want) = (cell(&pdf), cell(&rig.path("ref.png")));
        assert!((got / want - 1.0).abs() < 0.08, "{c}: {got} for {want}");
    }
}

/// Mean darkness of a cell of the picture.
fn ink(path: &Path, x: u32, y: u32, w: u32, h: u32) -> f64 {
    let i = image::open(path).unwrap().to_luma8();
    let sum: u64 = (y..y + h)
        .flat_map(|y| (x..x + w).map(move |x| (x, y)))
        .map(|(x, y)| 255 - i.get_pixel(x, y).0[0] as u64)
        .sum();
    sum as f64 / (w * h) as f64
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_poppler)),
    ignore = "needs poppler's pdftoppm, pdfinfo and pdfimages"
)]
fn translucent_text_prints_as_it_previews_wherever_the_opacity_comes_from() {
    require_hosts();
    let cases = [
        r#"<text x="5" y="30" opacity=".5">HH</text>"#,
        r#"<text x="5" y="30" class="m">HH</text>"#,
        r#"<text x="5" y="30" class="m" style="opacity:.8">HH</text>"#,
        r#"<text x="5" y="30" class="i" style="opacity:1">HH</text>"#,
        r#"<text x="5" y="30" class="m" opacity=".2"><tspan font-style="italic">H</tspan>H</text>"#,
        r#"<text x="5" y="30"><tspan opacity=".4">HH</tspan></text>"#,
        r#"<text x="5" y="30">H<tspan class="m">H</tspan></text>"#,
        r#"<g opacity=".5"><text x="5" y="30">HH</text></g>"#,
        r#"<g class="m"><text x="5" y="30" class="m">HH</text></g>"#,
        r##"<use href="#sy" opacity=".3"/>"##,
        r##"<use href="#dg" class="m"/>"##,
        r##"<use href="#st"/>"##,
        r#"<text x="5" y="30" fill-opacity=".5">HH</text>"#,
        r#"<text x="5" y="30" class="m" transform="rotate(4)">HH</text>"#,
        r##"<text x="5" y="30" mask="url(#ma)" class="m">HH</text>"##,
        r#"<svg:text x="5" y="30" class="m">HH</svg:text>"#,
        r#"<text x="5" y="30" class="q">HH</text>"#,
        r#"<text x="5" y="30" class="m"><tspan class="q">H</tspan>H</text>"#,
        r#"<text x="5" y="30" class="m" style="opacity:1">HH</text>"#,
        r#"<text x="5" y="30" stroke="red" stroke-width="3" class="m">HH</text>"#,
    ];
    let cells: String = cases
        .iter()
        .enumerate()
        .map(|(i, c)| {
            format!(
                r#"<g transform="translate({} {})">{c}</g>"#,
                i % 4 * 75,
                i / 4 * 50
            )
        })
        .collect();
    let doc = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:svg="http://www.w3.org/2000/svg" width="300" height="250" viewBox="0 0 300 250" font-family="DejaVu Sans" font-weight="bold" font-size="32"><style>/* .m{{opacity:.1}} */ .m{{opacity:.6}} text.i{{opacity:.5 !important}} text.q,tspan.q{{fill:#0a0}}</style><defs><symbol id="sy" viewBox="0 0 75 50" width="75" height="50"><text x="5" y="30">HH</text></symbol><g id="dg"><text x="5" y="30">HH</text></g><text id="st" class="m" x="5" y="30">HH</text><mask id="ma" maskUnits="userSpaceOnUse" x="0" y="0" width="75" height="50"><rect width="75" height="50" fill="#fff"/></mask></defs>{cells}</svg>"##
    );
    let mut r = Rig::new();
    r.open_text("t.svg", &doc);
    r.export("ref.png", "png", json!({"background": "white"}))
        .unwrap();
    let (live, done) = raster(&mut r, "live", json!({}));
    let codes: Vec<_> = done.warnings.iter().map(|w| w["code"].clone()).collect();
    assert_eq!(codes, ["ignored_opacity"]);
    let (paths, _) = raster(&mut r, "paths", json!({"text_to_path": true}));
    r.export("o.svg", "svg", json!({"text_to_path": true}))
        .unwrap();
    let outlined = std::fs::read_to_string(r.path("o.svg")).unwrap();
    assert!(
        !outlined.contains("<text") && !outlined.contains(":text"),
        "{outlined}"
    );
    assert!(outlined.contains(r#"<symbol id="sy""#), "{outlined}");
    r.open_text("again.svg", &outlined);
    r.export("svg.png", "png", json!({"background": "white"}))
        .unwrap();
    for (i, c) in cases.iter().enumerate() {
        let i = i as u32;
        let cell = |p: &Path| ink(p, i % 4 * 75, i / 4 * 50, 75, 50);
        let want = cell(&r.path("ref.png"));
        assert!(want > 5.0, "{c} is not drawn");
        for (how, p) in [
            ("live", &live),
            ("paths", &paths),
            ("svg", &r.path("svg.png")),
        ] {
            let got = cell(p);
            assert!(
                (got / want - 1.0).abs() < 0.12,
                "{how} {c}: {got} for {want}"
            );
        }
    }
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn opacity_from_rules_the_fix_cannot_follow_is_reported() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text("a.svg", &svg("<style>g > .k{opacity:.5} @media print{text{opacity:.4}}</style><g><text id='t' class='k' y='30'>H</text></g>"));
    let done = r.export("a.pdf", "pdf", json!({})).unwrap();
    assert_eq!(
        done.warnings[0]["code"], "pdf_opacity",
        "{:?}",
        done.warnings
    );
    assert_eq!(done.warnings[0]["ids"], json!(["t"]));
}

/// Every page box of a PDF in points, page by page.
fn boxes(path: &Path, name: &str) -> Vec<[f64; 4]> {
    let o = Command::new("pdfinfo")
        .args(["-f", "1", "-l", "99", "-box"])
        .arg(path)
        .output()
        .unwrap();
    assert!(o.stderr.is_empty(), "{o:?}");
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| l.split_once(&format!("{name}:")))
        .map(|(_, v)| {
            let v: Vec<f64> = v.split_whitespace().map(|n| n.parse().unwrap()).collect();
            [v[0], v[1], v[2], v[3]]
        })
        .collect()
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_poppler)),
    ignore = "needs poppler's pdftoppm, pdfinfo and pdfimages"
)]
fn every_page_of_a_pdf_is_its_own_rectangle() {
    require_hosts();
    // x, y, width, height in millimetres; the canvas is none of them.
    let layouts: [&[[f64; 4]]; 4] = [
        &[
            [0., 0., 100.3, 70.7],
            [110., 0., 210., 297.],
            [-60., 150., 50., 33.3],
        ],
        &[
            [12.5, 4., 85., 55.],
            [0., 0., 55., 85.],
            [400., 0., 148., 105.],
        ],
        &[[0., 0., 300., 100.], [0., 110., 300., 100.]],
        &[[0., 0., 40., 30.]],
    ];
    for (k, pages) in layouts.iter().enumerate() {
        let mut view = String::new();
        let mut art = String::new();
        for [x, y, w, h] in pages.iter() {
            view += &format!(r#"<inkscape:page x="{x}" y="{y}" width="{w}" height="{h}"/>"#);
            art += &format!(r##"<rect x="{x}" y="{y}" width="{w}" height="{h}" fill="#00f"/>"##);
        }
        let mut r = Rig::new();
        r.open_text("p.svg", &format!(r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd" width="300mm" height="100mm" viewBox="0 0 300 100"><sodipodi:namedview id="nv">{view}</sodipodi:namedview>{art}</svg>"#));
        for (name, bleed) in [("plain", 0.0), ("bleed", 3.0)] {
            let options = if bleed > 0.0 {
                json!({"bleed": bleed})
            } else {
                json!({})
            };
            let (_, done) = raster(&mut r, name, options);
            assert!(done.warnings.is_empty());
            let pdf = r.path(&format!("{name}.pdf"));
            let pt = 72.0 / 25.4;
            for (kind, inset) in [
                ("MediaBox", 0.0),
                ("CropBox", 0.0),
                ("BleedBox", 0.0),
                ("TrimBox", bleed),
            ] {
                let found = boxes(&pdf, kind);
                assert_eq!(found.len(), pages.len(), "{k} {kind}");
                for (b, [_, _, w, h]) in found.iter().zip(pages.iter()) {
                    let off = [
                        b[2] - b[0] - (w - 2.0 * inset) * pt,
                        b[3] - b[1] - (h - 2.0 * inset) * pt,
                    ];
                    assert!(
                        off.iter().all(|o| o.abs() < 0.02),
                        "{k} {name} {kind} {b:?} {off:?}"
                    );
                }
            }
        }
        // Each page shows its own rectangle and nothing else.
        let ok = Command::new("pdftoppm")
            .args(["-r", "72", "-png"])
            .arg(r.path("plain.pdf"))
            .arg(r.path("page"))
            .status()
            .unwrap();
        assert!(ok.success());
        for n in 1..=pages.len() {
            let page = image::open(r.path(&format!("page-{n}.png")))
                .unwrap()
                .to_rgb8();
            let (w, h) = page.dimensions();
            for (x, y) in [
                (1, 1),
                (w - 3, 1),
                (1, h - 3),
                (w - 3, h - 3),
                (w / 2, h / 2),
            ] {
                assert_eq!(
                    page.get_pixel(x, y).0,
                    [0, 0, 255],
                    "{k} page {n} at {x},{y}"
                );
            }
        }
    }
    // A crop is one page whatever pages the document has.
    let mut r = Rig::new();
    r.open_text("p.svg", r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd" width="300" height="100" viewBox="0 0 300 100"><sodipodi:namedview id="nv"><inkscape:page x="0" y="0" width="100" height="100"/><inkscape:page x="200" y="0" width="100" height="100"/></sodipodi:namedview><rect id="b" x="210" y="10" width="40" height="20" opacity=".5"/></svg>"#);
    r.export("one.pdf", "pdf", json!({"ids": ["b"], "id_only": true}))
        .unwrap();
    assert_eq!(
        boxes(&r.path("one.pdf"), "MediaBox"),
        [[0.0, 0.0, 30.0, 15.0]]
    );
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn svg_exports_keep_their_links_and_tell_no_paths() {
    require_hosts();
    let mut r = Rig::new();
    let dir = r.path("a");
    std::fs::create_dir_all(dir.join("img")).unwrap();
    std::fs::create_dir_all(r.path("b/c")).unwrap();
    image::RgbImage::from_pixel(8, 8, image::Rgb([255, 0, 0]))
        .save(dir.join("img/red dot.png"))
        .unwrap();
    r.open_text("a/d.svg", &svg("<image id='i' href='img/red%20dot.png' width='50' height='50'/><rect id='r' width='9' height='9'/>"));
    let home = r.path("").canonicalize().unwrap();
    for (n, format, options) in [
        (0, "svg", json!({})),
        (1, "svg", json!({"clean": true})),
        (2, "svg", json!({"ids": ["i"], "id_only": true})),
        (
            3,
            "plain-svg",
            json!({"ids": ["i"], "id_only": true, "clean": true}),
        ),
        (4, "plain-svg", json!({})),
        (5, "svg", json!({"text_to_path": true})),
        (6, "svg", json!({"embed_images": true})),
        (7, "plain-svg", json!({"embed_images": true, "ids": ["i"]})),
    ] {
        let name = format!("b/c/{n}.svg");
        let done = r.export(&name, format, options.clone()).unwrap();
        assert!(done.warnings.is_empty(), "{options} {:?}", done.warnings);
        let text = std::fs::read_to_string(r.path(&name)).unwrap();
        assert!(!text.contains(home.to_str().unwrap()), "{options} {text}");
        let link = if n < 6 {
            "../../a/img/red%20dot.png"
        } else {
            "data:image/png;base64,"
        };
        assert!(text.contains(link), "{options} {text}");
        let mut other = Rig::new();
        other.b.allow_reference_dir(&home);
        other.b.open_document(&r.path(&name)).unwrap();
        let (png, shown) = other.preview("p.png", 300);
        assert!(shown.warnings.is_empty(), "{options} {:?}", shown.warnings);
        assert!(near(pixel(&png, 20, 20), [255, 0, 0, 255], 2), "{options}");
    }
    // Saved elsewhere, the document goes on showing its images.
    std::fs::create_dir_all(r.path("s")).unwrap();
    let to = r.path("s/d.svg");
    r.b.save_document(&to).unwrap();
    assert!(r.text().contains("../a/img/red%20dot.png"));
    let (png, _) = r.preview("p.png", 300);
    assert!(near(pixel(&png, 20, 20), [255, 0, 0, 255], 2));
    // What is gone is said.
    std::fs::remove_file(dir.join("img/red dot.png")).unwrap();
    let done = r.export("b/gone.svg", "svg", json!({})).unwrap();
    assert_eq!(done.warnings[0]["code"], "missing_image");
}

const NS: &str = r#"xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd""#;

/// Four A5 pages in a row, 10 mm apart, each filled with its colour; a white square on page 2.
fn programme() -> String {
    let colours = ["#ff0000", "#0000ff", "#00ff00", "#ffff00"];
    let mut view = String::new();
    let mut art = String::new();
    for (i, c) in colours.iter().enumerate() {
        let x = i as f64 * 158.0;
        view += &format!(r#"<inkscape:page x="{x}" y="0" width="148" height="210"/>"#);
        art += &format!(
            r#"<rect id="p{}" x="{x}" y="0" width="148" height="210" fill="{c}"/>"#,
            i + 1
        );
    }
    format!(
        r##"<svg {NS} width="148mm" height="210mm" viewBox="0 0 148 210"><sodipodi:namedview id="nv">{view}</sodipodi:namedview><g id="layer1" inkscape:groupmode="layer" inkscape:label="Art">{art}<rect id="mark" x="178" y="20" width="20" height="20" fill="#fff"/></g><text id="far" x="500" y="100" font-size="9">P3</text></svg>"##
    )
}

fn corners(path: &Path) -> (u32, u32, Vec<[u8; 4]>) {
    let i = image::open(path).unwrap().to_rgba8();
    let (w, h) = i.dimensions();
    let at = [(1, 1), (w - 2, 1), (1, h - 2), (w - 2, h - 2)];
    (
        w,
        h,
        at.iter().map(|(x, y)| i.get_pixel(*x, *y).0).collect(),
    )
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn one_page_exports_to_png_and_previews_alone() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text("prog.svg", &programme());
    let before = r.text();
    let pages = r.b.inspect(&json!({})).unwrap()["pages"].clone();
    assert_eq!(pages.as_array().unwrap().len(), 4, "{pages}");
    assert_eq!(
        pages[1],
        json!({"x": 158.0, "y": 0.0, "width": 148.0, "height": 210.0})
    );
    let done = r.export("p2.png", "png", json!({"page": 2})).unwrap();
    // 148 x 210 mm at 96 dpi.
    assert_eq!((done.width, done.height), (Some(559), Some(794)));
    let (_, _, c) = corners(&r.path("p2.png"));
    assert!(c.iter().all(|p| *p == [0, 0, 255, 255]), "{c:?}");
    // The white square sits 20 mm into page 2.
    assert_eq!(pixel(&r.path("p2.png"), 113, 113), [255, 255, 255, 255]);
    let img =
        r.b.preview(&PreviewRequest {
            path: r.path("v4.png"),
            max_size: 200,
            region: None,
            page: Some(4),
            background: None,
            apart: false,
        })
        .unwrap();
    assert_eq!((img.width, img.height), (141, 200));
    let (_, _, c) = corners(&r.path("v4.png"));
    assert!(c.iter().all(|p| *p == [255, 255, 0, 255]), "{c:?}");
    assert_eq!(r.text(), before);
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn one_page_exports_to_svg_that_reopens_as_that_page() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text("prog.svg", &programme());
    let before = r.text();
    r.export("p2.png", "png", json!({"page": 2})).unwrap();
    for (name, format, options) in [
        ("p2.svg", "svg", json!({"page": 2})),
        ("p2-plain.svg", "plain-svg", json!({"page": 2})),
        ("p2-clean.svg", "svg", json!({"page": 2, "clean": true})),
        (
            "p2-paths.svg",
            "svg",
            json!({"page": 2, "text_to_path": true}),
        ),
    ] {
        r.export(name, format, options).unwrap();
        let text = std::fs::read_to_string(r.path(name)).unwrap();
        assert!(text.contains(r#"viewBox="0 0 148 210""#), "{name} {text}");
        assert!(text.contains(r#"width="148mm""#), "{name} {text}");
        assert!(!text.contains("inkscape:page"), "{name} {text}");
        // Pages 1, 3 and 4 and what lies on them are left out.
        for gone in ["#ff0000", "#00ff00", "#ffff00", "P3"] {
            assert!(!text.contains(gone), "{name} {gone} {text}");
        }
        let mut again = Rig::new();
        again.open_text("again.svg", &text);
        let done = again.export("again.png", "png", json!({})).unwrap();
        assert_eq!((done.width, done.height), (Some(559), Some(794)), "{name}");
        let want = image::open(r.path("p2.png")).unwrap().to_rgba8();
        let got = image::open(again.path("again.png")).unwrap().to_rgba8();
        let differ = want
            .pixels()
            .zip(got.pixels())
            .filter(|(a, b)| !near(a.0, b.0, 2))
            .count();
        assert!(differ < 50, "{name}: {differ} pixels differ");
        // The layer is still a layer.
        assert!(
            name != "p2.svg" || text.contains(r#"inkscape:groupmode="layer""#),
            "{name} {text}"
        );
    }
    assert_eq!(r.text(), before);
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_poppler)),
    ignore = "needs poppler's pdftoppm, pdfinfo and pdfimages"
)]
fn one_page_exports_to_a_one_page_pdf() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text("prog.svg", &programme());
    let (png, _) = raster(&mut r, "p3", json!({"page": 3, "bleed": 3}));
    let media = boxes(&r.path("p3.pdf"), "MediaBox");
    assert_eq!(media.len(), 1, "{media:?}");
    let pt = 72.0 / 25.4;
    assert!((media[0][2] - 148.0 * pt).abs() < 0.02, "{media:?}");
    assert!((media[0][3] - 210.0 * pt).abs() < 0.02, "{media:?}");
    let trim = boxes(&r.path("p3.pdf"), "TrimBox");
    assert!((trim[0][0] - 3.0 * pt).abs() < 0.02, "{trim:?}");
    let (_, _, c) = corners(&png);
    assert!(c.iter().all(|p| *p == [0, 255, 0, 255]), "{c:?}");
    // The whole document still prints four pages.
    r.export("all.pdf", "pdf", json!({})).unwrap();
    assert_eq!(boxes(&r.path("all.pdf"), "MediaBox").len(), 4);
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn a_page_that_does_not_exist_or_does_not_combine_is_refused() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text("prog.svg", &programme());
    for format in ["png", "svg", "pdf"] {
        let e = r
            .export(&format!("x.{format}"), format, json!({"page": 5}))
            .unwrap_err();
        assert_eq!(e.code, sumi_core::ErrorCode::ValidationError);
        assert!(e.message.contains("4 pages"), "{}", e.message);
        assert_eq!(e.details["pages"], 4);
    }
    let e = r
        .export("x.png", "png", json!({"page": 1, "ids": ["mark"]}))
        .unwrap_err();
    assert_eq!(e.code, sumi_core::ErrorCode::ValidationError);
    let e = r
        .export("x.png", "png", json!({"page": 1, "area": "drawing"}))
        .unwrap_err();
    assert_eq!(e.code, sumi_core::ErrorCode::ValidationError);
    let e = r.export("x.png", "png", json!({"page": 0})).unwrap_err();
    assert_eq!(e.code, sumi_core::ErrorCode::ValidationError);
    let e =
        r.b.preview(&PreviewRequest {
            path: r.path("v.png"),
            max_size: 64,
            region: Some(sumi_core::Rect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            }),
            page: Some(1),
            background: None,
            apart: false,
        })
        .unwrap_err();
    assert_eq!(e.code, sumi_core::ErrorCode::ValidationError);
    assert!(!r.path("x.png").exists() && !r.path("v.png").exists());
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn a_document_without_pages_is_page_one() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text("o.svg", &svg(r##"<rect width="300" height="200" fill="#00f"/><rect id="off" x="400" width="50" height="50" fill="#f00"/>"##));
    let done = r.export("one.png", "png", json!({"page": 1})).unwrap();
    assert_eq!((done.width, done.height), (Some(300), Some(200)));
    r.export("one.svg", "svg", json!({"page": 1})).unwrap();
    let text = std::fs::read_to_string(r.path("one.svg")).unwrap();
    assert!(
        text.contains(r#"viewBox="0 0 300 200""#) && !text.contains("#f00"),
        "{text}"
    );
    let e = r.export("two.png", "png", json!({"page": 2})).unwrap_err();
    assert_eq!(e.code, sumi_core::ErrorCode::ValidationError);
    assert!(e.message.contains("1 page"), "{}", e.message);
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn pages_are_placed_from_the_document_corner_whatever_the_view_box() {
    require_hosts();
    // Inkscape adds the viewBox origin: page 2 starts at user x 100, which is red.
    let mut r = Rig::new();
    r.open_text("v.svg", &format!(r##"<svg {NS} width="600" height="200" viewBox="-50 0 300 100"><sodipodi:namedview id="nv"><inkscape:page x="10" y="0" width="40" height="100"/><inkscape:page x="150" y="0" width="50" height="100"/></sodipodi:namedview><rect id="red" x="100" y="0" width="50" height="100" fill="#f00"/><rect id="blue" x="150" y="0" width="50" height="100" fill="#00f" transform="translate(0 0)"/></svg>"##));
    let done = r.export("p2.png", "png", json!({"page": 2})).unwrap();
    assert_eq!((done.width, done.height), (Some(100), Some(200)));
    let (_, _, c) = corners(&r.path("p2.png"));
    assert!(c.iter().all(|p| *p == [255, 0, 0, 255]), "{c:?}");
    r.export("p2.svg", "svg", json!({"page": 2})).unwrap();
    let text = std::fs::read_to_string(r.path("p2.svg")).unwrap();
    assert!(!text.contains("blue"), "{text}");
    let mut again = Rig::new();
    again.open_text("again.svg", &text);
    let done = again.export("again.png", "png", json!({})).unwrap();
    assert_eq!((done.width, done.height), (Some(100), Some(200)));
    let (_, _, c) = corners(&again.path("again.png"));
    assert!(c.iter().all(|p| *p == [255, 0, 0, 255]), "{c:?}");
}

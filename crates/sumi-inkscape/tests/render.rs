mod common;
use common::*;
use serde_json::json;
use std::time::Instant;
use sumi_core::*;

const MM_DOC: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="210mm" height="297mm" viewBox="0 0 210 297"><rect id="r" x="10" y="20" width="30" height="40" fill="#ff0000"/><rect id="g" x="100" y="100" width="20" height="20" fill="#00ff00"/></svg>"##;

fn region(x: f64, y: f64, w: f64, h: f64) -> Option<Rect> {
    Some(Rect {
        x,
        y,
        width: w,
        height: h,
    })
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn preview_sizes_regions_and_background() {
    if !host_tests_enabled() {
        return;
    }
    let mut r = Rig::new();
    r.open_text("wide.svg", SIMPLE);
    for max in [64, 400, 1000, 1024] {
        let (p, img) = r.preview("w.png", max);
        assert_eq!(img.width, max, "wide doc, max {max}");
        assert_eq!(img.height, (max as f64 * 0.75).round() as u32);
        assert_eq!(png_size_of(&p), (img.width, img.height));
    }
    r.open_text("tall.svg", r##"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="900"><rect width="300" height="900" fill="#123456"/></svg>"##);
    let (_, img) = r.preview("t.png", 450);
    assert_eq!((img.width, img.height), (150, 450));
    let (p, _) = r.preview("t2.png", 300);
    assert!(near(pixel(&p, 10, 10), [0x12, 0x34, 0x56, 255], 1));

    // page 210mm x 297mm, viewBox in mm: regions are in user units (mm here)
    r.open_text("mm.svg", MM_DOC);
    let (_, img) = r.preview("full.png", 594);
    assert_eq!((img.width, img.height), (420, 594));
    let p = r.path("reg1.png");
    let img =
        r.b.preview(&PreviewRequest {
            path: p.clone(),
            max_size: 600,
            region: region(0.0, 0.0, 60.0, 80.0),
            page: None,
            background: None,
            apart: false,
        })
        .unwrap();
    assert_eq!((img.width, img.height), (450, 600));
    // scale 7.5 px/unit: the red rect covers x 75..300, y 150..450
    assert!(near(pixel(&p, 180, 300), [255, 0, 0, 255], 1));
    assert_eq!(pixel(&p, 20, 20)[3], 0);
    assert_eq!(pixel(&p, 400, 550)[3], 0);
    let p = r.path("reg2.png");
    let img =
        r.b.preview(&PreviewRequest {
            path: p.clone(),
            max_size: 400,
            region: region(90.0, 90.0, 40.0, 40.0),
            page: None,
            background: Some("#ff00ff".into()),
            apart: false,
        })
        .unwrap();
    assert_eq!((img.width, img.height), (400, 400));
    assert!(
        near(pixel(&p, 200, 200), [0, 255, 0, 255], 1),
        "{:?}",
        pixel(&p, 200, 200)
    );
    assert!(
        near(pixel(&p, 10, 10), [255, 0, 255, 255], 1),
        "{:?}",
        pixel(&p, 10, 10)
    );
    // rgba background with half alpha, and a wide region
    let p = r.path("reg3.png");
    r.b.preview(&PreviewRequest {
        path: p.clone(),
        max_size: 300,
        region: region(0.0, 0.0, 120.0, 60.0),
        page: None,
        background: Some("rgba(0,0,255,0.5)".into()),
        apart: false,
    })
    .unwrap();
    assert_eq!(png_size_of(&p), (300, 150));
    let px = pixel(&p, 290, 10);
    assert!((px[3] as i32 - 128).abs() <= 2 && px[2] > 250, "{px:?}");
    assert_eq!(
        r.b.preview(&PreviewRequest {
            path: r.path("x.png"),
            max_size: 100,
            region: None,
            page: None,
            background: Some("not a colour!".into()),
            apart: false
        })
        .unwrap_err()
        .code,
        ErrorCode::ValidationError
    );
    // a later full preview is unaffected by the region state of the earlier ones
    let (_, img) = r.preview("full2.png", 594);
    assert_eq!((img.width, img.height), (420, 594));
}

fn png_size_of(p: &std::path::Path) -> (u32, u32) {
    let d = std::fs::read(p).unwrap();
    (
        u32::from_be_bytes(d[16..20].try_into().unwrap()),
        u32::from_be_bytes(d[20..24].try_into().unwrap()),
    )
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn edit_preview_cycles_are_fast() {
    if !host_tests_enabled() {
        return;
    }
    let mut r = Rig::new();
    r.open_text("cycle.svg", SIMPLE);
    r.preview("warm.png", 512);
    let mut times = Vec::new();
    for i in 0..50 {
        let text = SIMPLE.replace("Hello sumi", &format!("round {i}")).replace(
            r#"x="100" y="100""#,
            &format!(r#"x="{}" y="100""#, 10 + i * 5),
        );
        let t = Instant::now();
        r.set_text(&text);
        r.preview("cyc.png", 512);
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median = times[25];
    println!(
        "edit+preview 512px x50: median {median:.1} ms, max {:.1} ms",
        times[49]
    );
    assert!(median < 50.0, "median {median} ms");
    // the last preview shows the last edit: rect at x=255
    let p = r.path("cyc.png");
    assert!(near(
        pixel(&p, (300.0 * 512.0 / 800.0) as u32, 100),
        [255, 0, 0, 255],
        2
    ));
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn exports() {
    if !host_tests_enabled() {
        return;
    }
    let mut r = Rig::new();
    r.open_text("e.svg", SIMPLE);
    let res = r.export("w.png", "png", json!({"width": 200})).unwrap();
    assert_eq!((res.width, res.height), (Some(200), Some(150)));
    assert_eq!(res.bytes, std::fs::metadata(r.path("w.png")).unwrap().len());
    let res = r.export("h.png", "png", json!({"height": 300})).unwrap();
    assert_eq!((res.width, res.height), (Some(400), Some(300)));
    let res = r
        .export("both.png", "png", json!({"width": 100, "height": 100}))
        .unwrap();
    assert_eq!((res.width, res.height), (Some(100), Some(100)));
    let res = r.export("dpi.png", "png", json!({"dpi": 192})).unwrap();
    assert_eq!((res.width, res.height), (Some(1600), Some(1200)));
    let res = r.export("def.png", "png", json!({})).unwrap();
    assert_eq!(
        (res.width, res.height),
        (Some(800), Some(600)),
        "options must not leak between exports"
    );
    let res = r
        .export(
            "bg.png",
            "png",
            json!({"width": 80, "background": "#00ff00"}),
        )
        .unwrap();
    assert!(res.bytes > 0);
    assert!(
        near(pixel(&r.path("bg.png"), 0, 0), [255, 255, 255, 255], 1),
        "doc has a white bg rect"
    );

    let res = r.export("o.pdf", "pdf", json!({})).unwrap();
    assert!(res.bytes > 0);
    assert!(std::fs::read(r.path("o.pdf")).unwrap().starts_with(b"%PDF"));
    r.export("o.eps", "eps", json!({})).unwrap();
    assert!(std::fs::read(r.path("o.eps")).unwrap().starts_with(b"%!PS"));
    r.export("o.ps", "ps", json!({})).unwrap();
    assert!(std::fs::read(r.path("o.ps")).unwrap().starts_with(b"%!PS"));

    r.export("o.svg", "svg", json!({})).unwrap();
    assert_eq!(std::fs::read_to_string(r.path("o.svg")).unwrap(), r.text());

    r.export("plain.svg", "plain-svg", json!({})).unwrap();
    let plain = std::fs::read_to_string(r.path("plain.svg")).unwrap();
    assert!(
        !plain.contains("inkscape:") && !plain.contains("sodipodi"),
        "{plain}"
    );
    assert!(plain.contains("<rect") && plain.contains("<text"));

    // ids: area of the element; id_only hides the rest
    let mut ext = Rig::new();
    ext.open_text("ids.svg", SIMPLE);
    let res = ext
        .export("one.png", "png", json!({"ids": ["a"], "width": 310}))
        .unwrap();
    // rect a is 300x200 plus a 10px stroke
    assert_eq!((res.width, res.height), (Some(310), Some(210)));
    let p = ext.path("one.png");
    assert!(near(pixel(&p, 155, 105), [255, 0, 0, 255], 1));
    ext.export(
        "only.png",
        "png",
        json!({"ids": ["a"], "id_only": true, "width": 310}),
    )
    .unwrap();
    let p = ext.path("only.png");
    assert!(near(pixel(&p, 155, 105), [255, 0, 0, 255], 1));
    assert!(pixel(&p, 2, 2)[3] == 0 || near(pixel(&p, 2, 2), [0, 0, 0, 255], 1)); // stroke or nothing, not the white bg
    assert_eq!(
        ext.export("x.png", "png", json!({"ids": ["missing"]}))
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
    // the drawing area is the bounding box of the content
    let res = ext
        .export("draw.png", "png", json!({"area": "drawing", "width": 100}))
        .unwrap();
    assert_eq!(res.width, Some(100));
    // a normal export afterwards is whole page again
    let res = ext
        .export("page.png", "png", json!({"width": 100}))
        .unwrap();
    assert_eq!((res.width, res.height), (Some(100), Some(75)));

    // text_to_path: no <text> in the output, the document keeps its text
    let before = ext.text();
    ext.export("t2p.svg", "svg", json!({"text_to_path": true}))
        .unwrap();
    let out = std::fs::read_to_string(ext.path("t2p.svg")).unwrap();
    assert!(!out.contains("<text"), "{out}");
    assert!(out.contains("aria-label"));
    assert_eq!(ext.text(), before);
    ext.export("t2p.pdf", "pdf", json!({"text_to_path": true}))
        .unwrap();
    // a later export still sees the text
    ext.export("plain2.svg", "plain-svg", json!({})).unwrap();
    assert!(
        std::fs::read_to_string(ext.path("plain2.svg"))
            .unwrap()
            .contains("<text")
    );
    let (p, _) = ext.preview("after.png", 200);
    assert!(near(pixel(&p, 40, 40), [255, 0, 0, 255], 2));

    assert_eq!(
        ext.export("x.jpg", "jpg", json!({})).unwrap_err().code,
        ErrorCode::ValidationError
    );
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn relative_images_in_the_document_directory_render() {
    if !host_tests_enabled() {
        return;
    }
    let mut r = Rig::new();
    let png = r.path("red.png");
    // 2x2 red PNG written by Inkscape itself
    {
        let mut helper = Rig::new();
        helper.open_text("h.svg", r##"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2"><rect width="2" height="2" fill="#ff0000"/></svg>"##);
        helper
            .export("red.png", "png", json!({"width": 2}))
            .unwrap();
        std::fs::copy(helper.path("red.png"), &png).unwrap();
    }
    let doc = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100" height="100"><image id="im" x="0" y="0" width="100" height="100" xlink:href="red.png"/></svg>"##;
    r.open_text("doc.svg", doc);
    let (p, _) = r.preview("p.png", 50);
    assert!(
        near(pixel(&p, 25, 25), [255, 0, 0, 255], 2),
        "{:?}",
        pixel(&p, 25, 25)
    );
    // a write command round-trips through Inkscape and keeps the reference relative to the doc
    r.call(
        "inkscape.object.align",
        json!({"ids": ["im"], "h": "left", "relative_to": "page"}),
    )
    .unwrap();
    let text = r.text();
    assert!(text.contains(r#"href="red.png""#), "{text}");
    let (p, _) = r.preview("p2.png", 50);
    assert!(near(pixel(&p, 25, 25), [255, 0, 0, 255], 2));
    // data: images and fragment references are fine
    let uri = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAEklEQVR4nGP4z8Dwn4GBgQEAFAAE/6Y8WAAAAABJRU5ErkJggg==";
    let doc2 = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100" height="100"><defs><linearGradient id="g"><stop offset="0" stop-color="#0f0"/></linearGradient></defs><rect width="100" height="100" fill="url(#g)"/><image x="0" y="0" width="10" height="10" xlink:href="{uri}"/></svg>"##
    );
    r.set_text(&doc2);
    let (p, _) = r.preview("p3.png", 50);
    assert!(
        near(pixel(&p, 40, 40), [0, 255, 0, 255], 2),
        "{:?}",
        pixel(&p, 40, 40)
    );
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn exports_are_reproducible() {
    if !host_tests_enabled() {
        return;
    }
    let mut r = Rig::new();
    r.open_text(
        "doc.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect id="a" x="10" y="10" width="60" height="40" fill="#b0472a"/><text x="10" y="75" font-size="12">sumi</text></svg>"##,
    );
    let fmts = [
        ("png", "png"),
        ("pdf", "pdf"),
        ("eps", "eps"),
        ("ps", "ps"),
        ("svg", "svg"),
        ("plain-svg", "p.svg"),
    ];
    for (f, ext) in fmts {
        r.export(&format!("a.{ext}"), f, json!({})).unwrap();
    }
    std::thread::sleep(std::time::Duration::from_millis(1200));
    for (f, ext) in fmts {
        r.export(&format!("b.{ext}"), f, json!({})).unwrap();
        let a = std::fs::read(r.path(&format!("a.{ext}"))).unwrap();
        let b = std::fs::read(r.path(&format!("b.{ext}"))).unwrap();
        assert!(a == b, "{f} export differs between runs");
    }
    let ps = std::fs::read_to_string(r.path("a.ps")).unwrap();
    assert!(
        ps.starts_with("%!PS") && !ps.contains("%%CreationDate"),
        "{}",
        &ps[..200]
    );
}

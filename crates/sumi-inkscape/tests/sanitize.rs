mod common;
use common::*;
use serde_json::json;
use std::path::Path;
use std::process::Command;
use sumi_core::*;

fn wrap(body: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd" width="100" height="100"><rect id="r" width="100" height="100" fill="#00ff00"/>{body}</svg>"##
    )
}

fn refused(e: &SumiError) -> bool {
    e.code == ErrorCode::PermissionDenied
        && e.details["references"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
}

/// The sanitizer's public contract, without any host.
#[test]
fn public_sanitize_function() {
    let none = |s: &str| sumi_inkscape::sanitize_references(s, None, &[]);
    assert!(!none(&wrap(r#"<image href="/etc/hostname"/>"#)).is_empty());
    assert!(!none(&wrap(r#"<image xlink:href="file:///etc/x"/>"#)).is_empty());
    assert!(!none(&wrap(r#"<rect style="fill:url(http://x/y)"/>"#)).is_empty());
    assert!(!none(&wrap(r#"<style>@import url(/etc/x)</style>"#)).is_empty());
    assert!(!none(r#"<!DOCTYPE svg [<!ENTITY x SYSTEM "file:///etc/hostname">]><svg xmlns="http://www.w3.org/2000/svg"><text>&x;</text></svg>"#).is_empty());
    assert!(
        none(&wrap(
            r##"<use href="#r"/><image href="data:image/png;base64,iVBORw0KGgo="/>"##
        ))
        .is_empty()
    );
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.png"), b"x").unwrap();
    let rel = wrap(r#"<image href="a.png"/>"#);
    assert!(sumi_inkscape::sanitize_references(&rel, Some(dir.path()), &[]).is_empty());
    assert!(!sumi_inkscape::sanitize_references(&rel, None, &[]).is_empty());
    let elsewhere = tempfile::tempdir().unwrap();
    let slashed = dir.path().display().to_string().replace('\\', "/");
    let abs = wrap(&format!(r#"<image href="{slashed}/a.png"/>"#));
    assert!(!sumi_inkscape::sanitize_references(&abs, Some(elsewhere.path()), &[]).is_empty());
    assert!(
        sumi_inkscape::sanitize_references(
            &abs,
            Some(elsewhere.path()),
            &[dir.path().to_path_buf()]
        )
        .is_empty()
    );
    assert!(sumi_inkscape::action_allowed("select-by-id"));
    assert!(sumi_inkscape::action_allowed("object-flip-horizontal"));
    for n in [
        "file-open",
        "export-do",
        "quit-immediate",
        "app.quit",
        "app-quit",
        "window-open",
        "",
        // These segfault Inkscape 1.4.4 without a window.
        "text-convert-to-glyphs",
        "text-convert-to-regular",
        "text-remove-from-path",
        "text-unkern",
    ] {
        assert!(!sumi_inkscape::action_allowed(n), "{n}");
    }
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn hostile_documents_are_refused_everywhere() {
    require_hosts();
    // Control: Inkscape itself happily renders an outside file when asked directly.
    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("secret.png");
    {
        let mut h = Rig::new();
        h.open_text("h.svg", &wrap(""));
        h.export("x.png", "png", json!({"width": 10})).unwrap();
        std::fs::copy(h.path("x.png"), &secret).unwrap();
    }
    let docdir = tempfile::tempdir().unwrap();
    std::fs::create_dir(docdir.path().join("sub")).unwrap();
    sumi_core::sys::symlink(&secret, docdir.path().join("link.png")).unwrap();
    sumi_core::sys::symlink(outside.path(), docdir.path().join("up")).unwrap();
    std::fs::write(
        docdir.path().join("evil.svg"),
        wrap(&format!(
            r#"<image href="{}" x="0" y="0" width="10" height="10"/>"#,
            secret.display()
        )),
    )
    .unwrap();
    let ctl = docdir.path().join("control.svg");
    std::fs::write(
        &ctl,
        wrap(&format!(
            r#"<image href="{}" x="0" y="0" width="100" height="100"/>"#,
            secret.display()
        )),
    )
    .unwrap();
    let ctl_png = docdir.path().join("control.png");
    sumi_core::testing::require_private_home();
    let st = Command::new("inkscape")
        .arg(format!("--export-filename={}", ctl_png.display()))
        .arg(&ctl)
        .env("INKSCAPE_PROFILE_DIR", docdir.path().join("profile"))
        .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
        .output()
        .unwrap();
    assert!(
        ctl_png.exists(),
        "control render failed: {}",
        String::from_utf8_lossy(&st.stderr)
    );

    let s = secret.display();
    let attacks: Vec<(&str, String)> = vec![
        ("absolute path", wrap(r#"<image href="/etc/hostname"/>"#)),
        ("absolute secret", wrap(&format!(r#"<image href="{s}"/>"#))),
        (
            "file url",
            wrap(&format!(r#"<image xlink:href="file://{s}"/>"#)),
        ),
        (
            "FILE url",
            wrap(&format!(r#"<image xlink:href="FILE://{s}"/>"#)),
        ),
        (
            "localhost url",
            wrap(&format!(r#"<image xlink:href="file://localhost{s}"/>"#)),
        ),
        ("http", wrap(r#"<image href="http://127.0.0.1:9/x.png"/>"#)),
        (
            "percent-encoded",
            wrap(&format!(
                r#"<image href="{}"/>"#,
                s.to_string().replace('/', "%2F")
            )),
        ),
        (
            "traversal",
            wrap(r#"<image href="../../../../../../etc/hostname"/>"#),
        ),
        ("symlink file", wrap(r#"<image href="link.png"/>"#)),
        ("symlink dir", wrap(r#"<image href="up/secret.png"/>"#)),
        (
            "absref fallback",
            wrap(&format!(
                r#"<image href="missing.png" sodipodi:absref="{s}"/>"#
            )),
        ),
        ("nested svg", wrap(r#"<image href="evil.svg"/>"#)),
        ("use external", wrap(&format!(r#"<use href="{s}#x"/>"#))),
        (
            "css url",
            wrap(&format!(
                r#"<rect width="9" height="9" style="fill:url({s})"/>"#
            )),
        ),
        (
            "css url http",
            wrap(r#"<rect width="9" height="9" style="fill:url(http://x/y)"/>"#),
        ),
        (
            "css uppercase + quotes",
            wrap(r#"<rect width="9" height="9" style="fill:URL( 'http://x/y' )"/>"#),
        ),
        (
            "css escape",
            wrap(r#"<rect width="9" height="9" style="fill:\75rl(http://x/y)"/>"#),
        ),
        (
            "presentation attr",
            wrap(&format!(
                r#"<rect width="9" height="9" filter="url({s})"/>"#
            )),
        ),
        ("style import", wrap("<style>@import url(/etc/x);</style>")),
        (
            "style import string",
            wrap("<style>@import 'http://x/y.css';</style>"),
        ),
        (
            "style cdata",
            wrap(&format!(
                "<style><![CDATA[ rect{{fill:url({s})}} ]]></style>"
            )),
        ),
        (
            "data svg nesting",
            wrap(&format!(
                r#"<image href="data:image/svg+xml;utf8,%3Csvg xmlns='http://www.w3.org/2000/svg'%3E%3Cimage href='{s}'/%3E%3C/svg%3E"/>"#
            )),
        ),
        (
            "doctype entity",
            format!(
                r#"<!DOCTYPE svg [<!ENTITY x SYSTEM "file://{s}">]>{}"#,
                wrap("<text>&x;</text>")
            ),
        ),
        (
            "doctype external dtd",
            format!(r#"<!DOCTYPE svg SYSTEM "file://{s}">{}"#, wrap("")),
        ),
        (
            "entity hides path",
            format!(
                r#"<!DOCTYPE svg [<!ENTITY p "{s}">]>{}"#,
                wrap(r#"<image href="&p;"/>"#)
            ),
        ),
        (
            "stylesheet pi",
            format!(r#"<?xml-stylesheet href="file://{s}"?>{}"#, wrap("")),
        ),
        (
            "xml:base",
            wrap(&format!(
                r#"<g xml:base="{}/"><image href="secret.png"/></g>"#,
                outside.path().display()
            )),
        ),
    ];
    let mut r = Rig::new();
    r.open_text(
        "doc.svg",
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"/>",
    );
    // move the document into docdir so relative references resolve there
    let doc_path = docdir.path().join("doc.svg");
    r.b.save_document(&doc_path).unwrap();
    for (name, svg) in &attacks {
        // A script committing this text is refused outright ...
        let e = r.b.svg().unwrap().replace_text(svg.clone()).unwrap_err();
        assert!(refused(&e), "{name}: replace_text gave {e:?}");
        // ... and a file that already contains it opens but cannot be rendered.
        let file = docdir.path().join("attack.svg");
        std::fs::write(&file, svg).unwrap();
        if let Err(e) = r.b.open_document(&file) {
            assert!(refused(&e), "{name}: open gave {e:?}");
            continue;
        }
        let before = r.text();
        let e = match r.b.preview(&PreviewRequest {
            path: r.path("p.png"),
            max_size: 50,
            region: None,
            page: None,
            background: None,
            apart: false,
        }) {
            Err(e) => e,
            Ok(_) => panic!("{name}: the preview was rendered"),
        };
        assert!(refused(&e), "{name}: preview gave {e:?}");
        assert!(!r.path("p.png").exists());
        let e = r.export("e.png", "png", json!({})).unwrap_err();
        assert!(refused(&e), "{name}: export png {e:?}");
        let e = r.export("e.pdf", "pdf", json!({})).unwrap_err();
        assert!(refused(&e), "{name}: export pdf {e:?}");
        let e = r.call("inkscape.query", json!({})).unwrap_err();
        assert!(refused(&e), "{name}: query {e:?}");
        let e = r
            .call(
                "inkscape.object.align",
                json!({"ids": ["r"], "h": "left", "relative_to": "page"}),
            )
            .unwrap_err();
        assert!(refused(&e), "{name}: align {e:?}");
        let e = r
            .call("inkscape.action.run", json!({"actions": ["select-all"]}))
            .unwrap_err();
        assert!(refused(&e), "{name}: action {e:?}");
        // inspect still describes the structure, without boxes
        let v = r.b.inspect(&json!({})).unwrap();
        assert!(v["bbox_unavailable"].is_array(), "{name}: {v}");
        assert_eq!(
            r.text(),
            before,
            "{name}: a refused command must not change the document"
        );
        assert!(r.b.is_alive());
    }
    // the exact-text exports do not involve Inkscape and stay possible
    r.export("raw.svg", "svg", json!({})).unwrap();

    // what is allowed: fragments, data: and a relative file inside the document directory
    std::fs::write(
        docdir.path().join("sub/ok.png"),
        std::fs::read(&secret).unwrap(),
    )
    .unwrap();
    for (name, svg) in [
        (
            "fragment",
            wrap(
                r##"<defs><linearGradient id="g"/></defs><use href="#r"/><rect width="9" height="9" fill="url(#g)"/>"##,
            ),
        ),
        (
            "data",
            wrap(
                r#"<image href="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAEklEQVR4nGP4z8Dwn4GBgQEAFAAE/6Y8WAAAAABJRU5ErkJggg==" width="10" height="10"/>"#,
            ),
        ),
        (
            "relative",
            wrap(r#"<image href="sub/ok.png" width="10" height="10"/>"#),
        ),
        (
            "relative dot",
            wrap(r#"<image href="./sub/../sub/ok.png" width="10" height="10"/>"#),
        ),
        (
            "external link element",
            wrap(r#"<a href="https://example.com"><rect width="5" height="5"/></a>"#),
        ),
        (
            "w3c doctype",
            format!(
                r#"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">{}"#,
                wrap("")
            ),
        ),
    ] {
        r.set_text(&svg);
        r.b.preview(&PreviewRequest {
            path: r.path("ok.png"),
            max_size: 50,
            region: None,
            page: None,
            background: None,
            apart: false,
        })
        .unwrap_or_else(|e| panic!("{name} should render: {e:?}"));
    }
    // after all that, plain edits and renders keep working
    r.set_text(&wrap(""));
    let (p, _) = r.preview("final.png", 50);
    assert!(near(pixel(&p, 5, 5), [0, 255, 0, 255], 1));
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn actions_cannot_introduce_references() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text("d.svg", &wrap(r##"<image id="im" width="10" height="10" href="data:image/png;base64,iVBORw0KGgo="/>"##));
    for a in [
        "object-set-attribute:xlink:href,/etc/hostname",
        "object-set-attribute:href,file:///etc/hostname",
        "object-set-attribute:style,fill:url(http://x/y)",
        "object-set-property:fill,url(file:///etc/hostname)",
        "object-set-property:filter,url(/etc/x.svg#f)",
        "object-set-attribute:sodipodi:absref,/etc/hostname",
        "file-open:/etc/hostname",
        "export-filename:/tmp/sumi-test-should-not-exist.png",
    ] {
        let e = r
            .call(
                "inkscape.action.run",
                json!({"actions": ["select-by-id:im", a]}),
            )
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::PermissionDenied, "{a}: {e:?}");
    }
    assert!(!std::path::Path::new("/tmp/sumi-test-should-not-exist.png").exists());
    r.call(
        "inkscape.action.run",
        json!({"actions": ["select-by-id:im", "object-set-attribute:opacity,0.5"]}),
    )
    .unwrap();
    assert!(r.text().contains("opacity"));
}

/// Red is outside the allowed directory, green inside: whatever is accepted must render green or
/// the broken-image cross, never red.
#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn what_is_checked_is_what_inkscape_reads() {
    require_hosts();
    let mut r = Rig::new();
    let outside = tempfile::tempdir().unwrap();
    let png = |path: &Path, rgb: [u8; 3]| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image::RgbImage::from_pixel(8, 8, image::Rgb(rgb))
            .save_with_format(path, image::ImageFormat::Png)
            .unwrap();
    };
    let (green, blue) = ([0, 255, 0], [0, 0, 255]);
    let secret = outside.path().join("secret.png");
    png(&secret, [255, 0, 0]);
    std::fs::create_dir(outside.path().join("d")).unwrap();
    png(&outside.path().join("i.png"), [255, 0, 0]);
    let root = r.path("");
    let root = root.to_str().unwrap().replace('\\', "/");
    let root = root.trim_end_matches('/').to_string();
    let file_url = if cfg!(windows) { "file:///" } else { "file://" };
    // `?` cannot be in a Windows file name.
    let nameable = |n: &&str| !(cfg!(windows) && n.contains('?'));
    sumi_core::sys::symlink(outside.path().join("d"), r.path("link")).unwrap();
    png(&r.path("i.png"), green);
    for name in [
        "ha#sh.png",
        "qu?ery.png",
        "pct%41.png",
        "per%cent.png",
        "a%23b.png",
        "x%2541.png",
    ]
    .into_iter()
    .filter(nameable)
    {
        png(&r.path(name), blue);
    }
    png(&r.path("pctA.png"), green);
    png(&r.path("a#b.png"), green);
    let out = outside.path().to_str().unwrap();
    // A literal name that looks like a traversal, and a literal symlink that leads out.
    png(&r.path("%2e%2e%2fsecret.png"), blue);
    sumi_core::sys::symlink(&secret, r.path("out%41.png")).unwrap();
    png(&r.path("outA.png"), green);

    let svg = |attrs: &str| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd" width="8" height="8"><image width="8" height="8" {attrs}/></svg>"#
        )
    };
    let refused = |r: &mut Rig, attrs: String| {
        // Windows takes `link/..` out of a path before it looks at the file system, so what is read
        // there is `i.png` of the allowed directory, as the picture shows (not red).
        let doc = svg(&attrs);
        r.open_text("c.svg", &doc);
        let out = r.path("c.png");
        let _ = std::fs::remove_file(&out);
        let got = r.export("c.png", "png", json!({}));
        if cfg!(windows) && attrs.contains("link/") {
            assert!(got.is_ok(), "{attrs}: {got:?}");
            assert!(
                near(pixel(&out, 4, 4), [0, 255, 0, 255], 1),
                "{attrs}: {:?}",
                pixel(&out, 4, 4)
            );
            return;
        }
        match got {
            Err(e) => assert_eq!(e.code, ErrorCode::PermissionDenied, "{attrs}: {e}"),
            Ok(_) => panic!("accepted: {attrs}: {:?}", pixel(&out, 4, 4)),
        }
        assert_eq!(r.text(), doc);
    };
    for href in [
        "%2e%2e%2fsecret-not-here.png".to_string(),
        "%2e%2e/secret.png".to_string(),
        format!("{root}/link/../i.png"),
        format!("{file_url}{root}/link/../i.png"),
        format!("{root}/link/%2e%2e/i.png"),
        "out%41.png".to_string(),
    ] {
        refused(&mut r, format!(r#"href="{href}""#));
    }
    for absref in [
        format!("{root}/link/../i.png"),
        format!("#x/../..{out}/secret.png"),
        format!("{root}/x#/../..{out}/secret.png"),
        format!("{root}/x?/../..{out}/secret.png"),
        "out%41.png".to_string(),
        "#&#10;/../secret.png".to_string(),
    ] {
        refused(
            &mut r,
            format!(r#"href="nope.png" sodipodi:absref="{absref}""#),
        );
    }

    let drawn = |r: &mut Rig, attrs: &str| {
        let doc = svg(attrs);
        r.open_text("c.svg", &doc);
        let _ = std::fs::remove_file(r.path("c.png"));
        r.export("c.png", "png", json!({}))
            .unwrap_or_else(|e| panic!("{attrs}: {e}"));
        assert_eq!(r.text(), doc);
        let p = pixel(&r.path("c.png"), 4, 4);
        [p[0], p[1], p[2]]
    };
    // An existing file is that file, whatever its name looks like.
    for name in [
        "ha#sh.png",
        "qu?ery.png",
        "pct%41.png",
        "per%cent.png",
        "a%23b.png",
        "x%2541.png",
        "%2e%2e%2fsecret.png",
    ]
    .into_iter()
    .filter(nameable)
    {
        assert_eq!(drawn(&mut r, &format!(r#"href="{name}""#)), blue, "{name}");
        assert_eq!(
            drawn(&mut r, &format!(r#"href="{root}/{name}""#)),
            blue,
            "{name}"
        );
    }
    // Otherwise it is a URL, decoded once.
    for (href, want) in [
        ("pct%2541.png", blue),
        ("%69.png", green),
        ("i.png#frag", green),
    ] {
        assert_eq!(drawn(&mut r, &format!(r#"href="{href}""#)), want, "{href}");
    }
    let plain = format!(r#"href="nope.png" sodipodi:absref="{root}/pct%41.png""#);
    assert_eq!(drawn(&mut r, &plain), blue);
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn geometry_commands_keep_the_references_as_written() {
    require_hosts();
    let mut r = Rig::new();
    let png = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/dot.png");
    for name in ["ha#sh.png", "pct%41.png", "p q.png"] {
        std::fs::copy(png, r.path(name)).unwrap();
    }
    let abs = r.path("p q.png").display().to_string().replace('\\', "/");
    let hrefs = ["ha#sh.png", "pct%41.png", "./p%20q.png", abs.as_str()];
    let images: String = hrefs
        .iter()
        .map(|h| format!(r#"<image width="8" height="8" href="{h}"/>"#))
        .collect();
    r.open_text(
        "k.svg",
        &format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20">{images}<rect id="r" width="4" height="4"/></svg>"#),
    );
    r.call("inkscape.object.to_path", json!({"ids": ["r"]}))
        .unwrap();
    let text = r.text();
    assert!(text.contains("<path"), "{text}");
    // The last two name one file, so both get the first spelling.
    for href in &hrefs[..3] {
        assert!(
            text.contains(&format!(r#"href="{href}""#)),
            "{href}: {text}"
        );
    }
}

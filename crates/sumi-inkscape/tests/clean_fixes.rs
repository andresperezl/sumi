//! Clean export and font warnings against a real Inkscape.
mod common;
use common::*;
use serde_json::{Value, json};
use sumi_core::Backend;

const HEAD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd" width="100" height="100" viewBox="0 0 100 100">"#;

fn codes(warnings: &[Value]) -> Vec<&str> {
    warnings.iter().filter_map(|w| w["code"].as_str()).collect()
}

fn star(id: &str, d: &str) -> String {
    format!(
        r#"<path id="{id}" sodipodi:type="star" sodipodi:sides="5" sodipodi:cx="50" sodipodi:cy="50" sodipodi:r1="40" sodipodi:r2="20" sodipodi:arg1="0" sodipodi:arg2="0.62831853" d="{d}"/>"#
    )
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn a_clean_export_says_when_a_shape_will_look_different() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text(
        "s.svg",
        &format!("{HEAD}{}</svg>", star("st", "M 1,1 H 20 V 20 Z")),
    );
    for format in ["svg", "plain-svg"] {
        let out = r.export("c.svg", format, json!({"clean": true})).unwrap();
        assert_eq!(codes(&out.warnings), ["redrawn_shape"], "{format}");
        assert_eq!(out.warnings[0]["ids"], json!(["st"]));
    }
    assert!(
        r.export("u.svg", "svg", json!({}))
            .unwrap()
            .warnings
            .is_empty()
    );

    // the d Inkscape itself writes for this star
    let points: Vec<String> = (0..10)
        .map(|i| {
            let (radius, turn) = if i % 2 == 0 {
                (40.0, 0.0)
            } else {
                (20.0, 0.62831853)
            };
            let a: f64 = turn + std::f64::consts::TAU * f64::from(i / 2) / 5.0;
            format!(
                "{:.8},{:.8}",
                50.0 + radius * a.cos(),
                50.0 + radius * a.sin()
            )
        })
        .collect();
    let d = format!("M {} Z", points.join(" L "));
    r.open_text("t.svg", &format!("{HEAD}{}</svg>", star("st", &d)));
    let out = r
        .export("c.svg", "plain-svg", json!({"clean": true}))
        .unwrap();
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn an_isolated_clean_export_keeps_what_the_element_uses() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text(
        "i.svg",
        &format!(
            r##"{HEAD}<style>.a {{ fill: url(#g) }} .b {{ fill: url(#h) }}</style><defs><linearGradient id="g"><stop offset="0" stop-color="#f00"/></linearGradient><linearGradient id="h"><stop offset="0"/></linearGradient></defs><view id="v" viewBox="0 0 1 1"/><rect id="one" class="a" width="10" height="10"/><rect id="two" class="b" x="20" width="10" height="10"/></svg>"##
        ),
    );
    r.export(
        "c.svg",
        "plain-svg",
        json!({"clean": true, "ids": ["one"], "id_only": true}),
    )
    .unwrap();
    let out = std::fs::read_to_string(r.path("c.svg")).unwrap();
    assert!(
        out.contains(".a {") && out.contains("linearGradient id=\"g\""),
        "{out}"
    );
    for gone in [".b", "id=\"h\"", "<view", "version="] {
        assert!(!out.contains(gone), "{gone}: {out}");
    }
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    all(sumi_hosts, not(sumi_fontconfig)),
    ignore = "needs fontconfig's fc-match"
)]
fn a_font_that_is_not_installed_is_named_once() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text(
        "f.svg",
        &format!(
            r#"{HEAD}<g id="g" font-family="Sumi Nowhere, sans-serif"><text id="t" y="40">abc</text></g><text y="80" font-family="monospace">abc</text><text y="90" font-family="Sumi Blank">  </text><text y="95" fill="none" font-family="Sumi Unpainted">x</text></svg>"#
        ),
    );
    let (_, preview) = r.preview("p.png", 100);
    assert_eq!(codes(&preview.warnings), ["missing_font"]);
    assert_eq!(preview.warnings[0]["ids"], json!(["g"]));
    let message = preview.warnings[0]["message"].as_str().unwrap();
    assert!(
        message.contains("'Sumi Nowhere'") && message.contains("drawn with '"),
        "{message}"
    );
    let pdf = r.export("f.pdf", "pdf", json!({})).unwrap();
    assert_eq!(codes(&pdf.warnings), ["missing_font"]);

    assert_eq!(codes(&r.b.round_warnings()), ["missing_font"]);
    assert!(r.b.round_warnings().is_empty());
    let text = r.text().replace("Sumi Nowhere, ", "");
    r.set_text(&text);
    assert!(r.b.round_warnings().is_empty());
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
#[cfg_attr(
    target_os = "macos",
    ignore = "macOS draws the arrows and the CJK character with other fonts than the test expects"
)]
#[cfg_attr(
    all(sumi_hosts, not(sumi_fontconfig)),
    ignore = "needs fontconfig's fc-match"
)]
fn characters_a_family_lacks_name_the_font_that_draws_them() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text(
        "g.svg",
        &format!(
            r#"{HEAD}<text id="a" y="30" font-family="Roboto" font-weight="900">Go → 汉 ✓ a b</text><text id="own" y="50" font-family="Roboto, sans-serif">→</text><text id="fine" y="70" font-family="Roboto">plain 123</text><text id="later" y="90" font-family="Roboto, DejaVu Sans">→</text><text id="none" y="110" fill="none" font-family="Roboto">→</text></svg>"#
        ),
    );
    let only = |ws: &[Value]| -> Vec<Value> {
        ws.iter()
            .filter(|w| w["code"] == "glyph_fallback")
            .cloned()
            .collect()
    };
    let (_, preview) = r.preview("g.png", 100);
    let found = only(&preview.warnings);
    assert_eq!(found.len(), 1, "{:?}", preview.warnings);
    let w = &found[0];
    assert_eq!(w["ids"], json!(["a"]));
    let message = w["message"].as_str().unwrap();
    assert!(
        message.contains("'Roboto' (weight 900") && message.contains("'→✓' (U+2192 U+2713) by '"),
        "{message}"
    );
    assert!(message.contains("'汉' (U+6C49)"), "{message}");
    assert!(!message.contains("U+0061"), "{message}");
    let pdf = r.export("g.pdf", "pdf", json!({})).unwrap();
    assert_eq!(only(&pdf.warnings).len(), 1);
    assert_eq!(only(&r.b.round_warnings()).len(), 1);
    let text = r.text().replace(" font-weight=\"900\">Go → 汉 ✓", ">Go");
    r.set_text(&text);
    assert!(only(&r.b.round_warnings()).is_empty());
}

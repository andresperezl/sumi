//! `svg.measure`, `svg.wrap`, `svg.fit` and wrapped `svg.text`, run as scripts.
mod common;
use common::*;
use serde_json::{Value, json};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use sumi_core::script::{ScriptHost, ScriptRequest};
use sumi_core::*;
use sumi_inkscape::InkscapeBackend;
use sumi_script::ScriptEngine;

struct Host<'a>(&'a mut InkscapeBackend, std::path::PathBuf);

impl ScriptHost for Host<'_> {
    fn backend(&self) -> Option<BackendKind> {
        Some(BackendKind::Inkscape)
    }
    fn call(&mut self, cmd: &str, params: Value) -> SumiResult<Value> {
        let ctx = CallContext {
            session_dir: self.1.clone(),
            scratch_dir: self.1.clone(),
            in_script: true,
            deadline: None,
        };
        self.0.call(cmd, params, &ctx)
    }
    fn svg_generation(&mut self) -> Option<u64> {
        self.0.svg().map(|s| s.generation())
    }
    fn svg_text(&mut self) -> Option<Arc<str>> {
        self.0.svg().map(|s| s.text())
    }
    fn svg_replace(&mut self, text: String) -> SumiResult<u64> {
        self.0.svg().unwrap().replace_text(text)
    }
}

/// The script's return value and the codes of its warnings.
fn script(r: &mut Rig, code: &str) -> (Value, Vec<String>) {
    let dir = r.dir.path().to_path_buf();
    let req = ScriptRequest {
        code: code.into(),
        filename: "<inline>".into(),
        params: json!({}),
        root: None,
        module_paths: vec![],
        timeout: Duration::from_secs(60),
        max_heap_bytes: 256 << 20,
        guard: Default::default(),
        files: Default::default(),
        max_result_bytes: 1 << 20,
        max_log_bytes: 1 << 20,
        rollback_probe: false,
    };
    let out = ScriptEngine::new()
        .unwrap()
        .run(&mut Host(&mut r.b, dir), &req)
        .unwrap_or_else(|e| panic!("{e:?}"));
    let codes = out
        .warnings
        .iter()
        .map(|w| w["code"].as_str().unwrap().to_string())
        .collect();
    (out.result, codes)
}

fn blank(width: u32, height: u32) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}"></svg>"#
    )
}

fn has_font(family: &str) -> bool {
    Command::new("fc-list")
        .args([&format!(":family={family}"), "family"])
        .output()
        .is_ok_and(|o| !o.stdout.is_empty())
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn measuring_uses_what_the_text_will_inherit() {
    if !host_tests_enabled() || !has_font("Liberation Serif") {
        return;
    }
    let mut r = Rig::new();
    r.open_text("m.svg", &blank(1000, 600));
    let (v, warned) = script(
        &mut r,
        r##"
        svg.el("style", {}).textContent = ".labels text{font-family:'Liberation Serif'}";
        const g = svg.el("g", {id: "g", class: "labels", transform: "translate(50,20) scale(2)", "font-size": 40});
        const t = svg.text("Rainfall 2026", {id: "t", x: 10, y: 80}, g);
        const drawn = inkscape.query({ids: ["t"]}).items[0];
        const fit = svg.fit("Rainfall 2026", 200, {}, g);
        const lines = svg.wrap("one two three four five six", 150, {}, "#g");
        const body = svg.text("one two three four five six", {x: 0, y: 200, width: 150}, g);
        return {drawn, string: svg.measure("Rainfall 2026", {}, g), element: svg.measure(t),
          id: svg.measure("#t"), fit, lines, widest: Math.max(...svg.measure(lines, {}, g).map(b => b.width)),
          body: body.textContent};
        "##,
    );
    assert!(warned.is_empty(), "{warned:?}");
    // Boxes are in the group's units: the drawn one without the scale.
    let drawn = num(&v["drawn"]["width"]) / 2.0;
    assert!((num(&v["string"]["width"]) - drawn).abs() < 0.5, "{v}");
    assert!((num(&v["element"]["width"]) - drawn).abs() < 0.5, "{v}");
    assert_eq!(v["id"], v["element"]);
    assert!((num(&v["element"]["x"]) - num(&v["string"]["x"]) - 10.0).abs() < 0.5);
    assert!((num(&v["element"]["y"]) - num(&v["string"]["y"]) - 80.0).abs() < 0.5);
    assert!((num(&v["fit"]) - 40.0 * 200.0 / drawn).abs() < 1.0, "{v}");
    assert!(v["lines"].as_array().unwrap().len() > 1);
    assert!(num(&v["widest"]) <= 150.0, "{v}");
    assert_eq!(v["body"], "one two three four five six");

    let (_, warned) = script(&mut r, r#"return svg.measure("Rainfall 2026", {});"#);
    assert_eq!(warned, ["measured_without_parent"]);
    let (_, warned) = script(
        &mut r,
        r##"return [svg.measure("#nothing"), svg.measure("x", {"font-size": 9, "font-family": "serif"})];"##,
    );
    assert_eq!(warned, ["measured_as_text", "measured_without_parent"]);
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn wrapped_lines_are_shaped_alone_and_keep_their_spaces() {
    if !host_tests_enabled() || !has_font("Noto Naskh Arabic") {
        return;
    }
    let mut r = Rig::new();
    r.open_text("a.svg", &blank(400, 250));
    let text = "تركها أحدهم مفتوحة على الطاولة قرب النافذة الكبيرة";
    for anchor in ["start", "middle", "end"] {
        r.set_text(&blank(400, 250));
        let (v, _) = script(
            &mut r,
            &format!(
                r#"const f = {{"font-family": "Noto Naskh Arabic", "font-size": 32, direction: "rtl", "text-anchor": "{anchor}"}};
                const e = svg.text("{text}", {{...f, x: 200, y: 50, width: 220}});
                return {{content: e.textContent, lines: svg.wrap("{text}", 220, f), again: svg.wrap(e.textContent, 220, f)}};"#
            ),
        );
        assert_eq!(v["content"], text);
        assert_eq!(v["lines"], v["again"]);
        let (wrapped, _) = r.preview("w.png", 400);
        let lines = v["lines"].as_array().unwrap();
        assert!(lines.len() > 2);
        let separate: String = lines
            .iter()
            .enumerate()
            .map(|(i, l)| {
                format!(
                    r#"<text x="200" y="{}" font-family="Noto Naskh Arabic" font-size="32" direction="rtl" text-anchor="{anchor}">{}</text>"#,
                    50 + 40 * i,
                    l.as_str().unwrap()
                )
            })
            .collect();
        r.set_text(&blank(400, 250).replace("</svg>", &format!("{separate}</svg>")));
        let (alone, _) = r.preview("s.png", 400);
        let pixels = |p: &std::path::Path| image::open(p).unwrap().to_rgba8().into_raw();
        assert!(pixels(&wrapped) == pixels(&alone), "{anchor}");
    }
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn colour_emoji_take_their_room() {
    if !host_tests_enabled() || !has_font("Noto Color Emoji") {
        return;
    }
    let mut r = Rig::new();
    r.open_text("e.svg", &blank(400, 200));
    let (v, warned) = script(
        &mut r,
        r#"const f = {"font-family": "serif", "font-size": 100};
        const m = (s, a) => svg.measure(s, {...f, ...a});
        return {moon: m("🌙"), two: m("🌙🌙"), word: m("moon"), trailing: m("moon 🌙"), leading: m("🌙 moon"),
          family: m("👨‍👩‍👧"), keycap: m("7️⃣"), heart: m("❤️"), middle: m("🌙🌙", {"text-anchor": "middle"}),
          fit: svg.fit("moon 🌙🌙🌙", 300, f), lines: svg.wrap("🌙 🌙 🌙 🌙", 300, f)};"#,
    );
    assert!(warned.is_empty(), "{warned:?}");
    let w = |k: &str| num(&v[k]["width"]);
    // Noto Color Emoji advances 1.25 em.
    for k in ["moon", "family", "keycap", "heart"] {
        assert!((110.0..130.0).contains(&w(k)), "{k}: {v}");
        assert!(num(&v[k]["height"]) > 80.0, "{k}: {v}");
    }
    assert!((w("two") - w("moon") - 125.0).abs() < 3.0, "{v}");
    assert!(w("trailing") > w("word") + 130.0, "{v}");
    assert!(w("leading") > w("word") + 130.0, "{v}");
    assert!(
        (num(&v["middle"]["x"]) + w("middle") / 2.0).abs() < 8.0,
        "{v}"
    );
    assert!(num(&v["fit"]) < 60.0, "{v}");
    assert_eq!(v["lines"].as_array().unwrap().len(), 2, "{v}");
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn lines_break_where_the_script_allows() {
    if !host_tests_enabled() {
        return;
    }
    let mut r = Rig::new();
    r.open_text("b.svg", &blank(400, 200));
    let (v, warned) = script(
        &mut r,
        r#"const f = {"font-size": 30};
        const e = svg.text("extra\u00adordinarily so", {...f, x: 0, y: 40, width: 100});
        return {ja: svg.wrap("春の川。「舟」、百（ひゃく）の声！ちょっと", 150, f),
          th: svg.wrap("บทกวีคือแม่น้ำยามรุ่งอรุณที่พาเสียงร้อยเสียง", 150, f),
          zwsp: svg.wrap("alpha\u200bbeta\u200bgamma", 100, f),
          shy: e.textContent, again: svg.wrap(e.textContent, 1000, f),
          whole: svg.wrap("extra\u00adordinarily", 1000, f)};"#,
    );
    let lines = |k: &str| -> Vec<&str> {
        v[k].as_array()
            .unwrap()
            .iter()
            .map(|l| l.as_str().unwrap())
            .collect()
    };
    assert!(
        lines("ja").iter().all(|l| !l.ends_with(['「', '（'])),
        "{v}"
    );
    assert!(lines("th").len() > 2, "{v}");
    assert_eq!(lines("zwsp").len(), 3, "{v}");
    assert_eq!(v["shy"], "extra\u{ad}\u{2010}ordinarily so");
    assert_eq!(lines("again"), ["extra\u{ad}ordinarily so"]);
    assert_eq!(lines("whole"), ["extra\u{ad}ordinarily"]);
    assert_eq!(warned, ["wrap_overflow"; 2].get(..warned.len()).unwrap());
}

//! Runs scripts through `ScriptEngine` with a test host that wraps
//! `InkscapeBackend`.
mod common;
use common::*;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use sumi_core::script::{ScriptHost, ScriptRequest};
use sumi_core::*;
use sumi_inkscape::InkscapeBackend;
use sumi_script::ScriptEngine;

struct Host<'a> {
    b: &'a mut InkscapeBackend,
    scratch: std::path::PathBuf,
    calls: Vec<String>,
}

impl ScriptHost for Host<'_> {
    fn backend(&self) -> Option<BackendKind> {
        Some(BackendKind::Inkscape)
    }
    fn call(&mut self, cmd: &str, params: Value) -> SumiResult<Value> {
        self.calls.push(cmd.to_string());
        let ctx = CallContext {
            session_dir: self.scratch.clone(),
            scratch_dir: self.scratch.clone(),
            in_script: true,
            deadline: None,
        };
        self.b.call(cmd, params, &ctx)
    }
    fn svg_generation(&mut self) -> Option<u64> {
        self.b.svg().map(|s| s.generation())
    }
    fn svg_text(&mut self) -> Option<Arc<str>> {
        self.b.svg().map(|s| s.text())
    }
    fn svg_replace(&mut self, text: String) -> SumiResult<u64> {
        self.b.svg().unwrap().replace_text(text)
    }
}

fn req(code: &str) -> ScriptRequest {
    ScriptRequest {
        code: code.into(),
        filename: "<inline>".into(),
        params: json!({}),
        root: None,
        module_paths: vec![],
        timeout: Duration::from_secs(30),
        max_heap_bytes: 256 << 20,
        guard: Default::default(),
        files: Default::default(),
        max_result_bytes: 1 << 20,
        max_log_bytes: 1 << 20,
        rollback_probe: false,
    }
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn every_svg_helper_works_and_bbox_matches_query() {
    if !host_tests_enabled() {
        return;
    }
    let mut r = Rig::new();
    r.open_text("p.svg", SIMPLE);
    let scratch = r.dir.path().to_path_buf();
    let mut engine = ScriptEngine::new().unwrap();
    let mut host = Host {
        b: &mut r.b,
        scratch,
        calls: vec![],
    };
    let out = engine
        .run(
            &mut host,
            &req(
                r#"
        const a = svg.el('rect', {x: 10, y: 20, width: 30, height: 40, fill: 'red', stroke: 'black', 'stroke-width': 4});
        const layer = svg.layer('Shapes');
        const b = svg.el('circle', {cx: 100, cy: 100, r: 20}, layer);
        svg.text('hello', {x: 5, y: 300, 'font-size': 20});
        svg.path('M 0 0 L 50 50', {stroke: 'blue'});
        svg.style(a, {opacity: 0.5, fill: null});
        const box = svg.bbox(a);
        const q = inkscape.query({ids: [a.getAttribute('id')]}).items[0];
        const ids = Array.from(doc.querySelectorAll('[id]')).map(e => e.getAttribute('id'));
        return {box, q, unique: new Set(ids).size === ids.length, size: svg.size(), layers: svg.layers().length,
                found: svg.$$('circle').includes(b) && svg.$('#' + b.getAttribute('id')) === b, all: svg.$$('rect').length, str: svg.toString().length > 100};
    "#,
            ),
        )
        .unwrap();
    let v = &out.result;
    assert_eq!(v["unique"], true);
    assert_eq!(v["layers"], 1);
    assert_eq!(v["found"], true);
    for k in ["x", "y", "width", "height"] {
        assert!(
            (v["box"][k].as_f64().unwrap() - v["q"][k].as_f64().unwrap()).abs() < 0.01,
            "{k}: {v}"
        );
    }
    assert_eq!(v["size"]["viewBox"], json!([0, 0, 800, 600]));
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn measure_wrap_and_fit_use_inkscape_and_leave_no_residue() {
    if !host_tests_enabled() {
        return;
    }
    let mut r = Rig::new();
    r.open_text(
        "m.svg",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="210mm" height="297mm" viewBox="0 0 210 297"><style>.big { font-size: 20px }</style><rect id="bg" width="210" height="297" fill="#fff"/></svg>"##,
    );
    let before = r.text();
    let scratch = r.dir.path().to_path_buf();
    let mut engine = ScriptEngine::new().unwrap();
    let mut host = Host {
        b: &mut r.b,
        scratch,
        calls: vec![],
    };
    let out = engine
        .run(
            &mut host,
            &req(r#"
        const a = {'font-size': 6, 'font-family': 'sans-serif'};
        const words = 'the quick brown fox jumps over the lazy dog again and again until the page is full'.split(' ');
        const lines = svg.wrap(words.join(' '), 50, a);
        const greedy = [words[0]];
        for (const w of words.slice(1)) {
          const longer = greedy[greedy.length - 1] + ' ' + w;
          if (svg.measure(longer, a).width <= 50) greedy[greedy.length - 1] = longer; else greedy.push(w);
        }
        const size = svg.fit('POLYGLOT', 150, {'letter-spacing': 1});
        return {lines, greedy, size,
                fitted: svg.measure('POLYGLOT', {'font-size': size, 'letter-spacing': 1}).width,
                css: svg.measure('H', {class: 'big'}).height, attr: svg.measure('H', {'font-size': 20}).height,
                start: svg.measure('abc', a).x, mid: svg.measure('abc', {'text-anchor': 'middle', ...a}).x};
    "#),
        )
        .unwrap();
    let v = &out.result;
    assert_eq!(v["lines"], v["greedy"]);
    let fitted = v["fitted"].as_f64().unwrap();
    assert!((149.0..=150.0).contains(&fitted), "{v}");
    assert_eq!(v["css"], v["attr"]);
    assert!(v["mid"].as_f64().unwrap() < v["start"].as_f64().unwrap());
    assert_eq!(r.text(), before);

    // Measuring and then rendering sees the real document again.
    let (png, _) = r.preview("p.png", 100);
    assert!(near(pixel(&png, 50, 50), [255, 255, 255, 255], 2));
}

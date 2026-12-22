mod common;
use common::*;
use serde_json::json;
use std::time::{Duration, Instant};
use sumi_script::ScriptEngine;

/// A host whose commands do nothing: measures the engine, not the test double.
struct Trivial(u64);

impl sumi_core::script::ScriptHost for Trivial {
    fn backend(&self) -> Option<sumi_core::BackendKind> {
        Some(sumi_core::BackendKind::Gimp)
    }
    fn call(
        &mut self,
        _cmd: &str,
        params: serde_json::Value,
    ) -> sumi_protocol::SumiResult<serde_json::Value> {
        self.0 += 1;
        Ok(params)
    }
    fn svg_generation(&mut self) -> Option<u64> {
        None
    }
    fn svg_text(&mut self) -> Option<std::sync::Arc<str>> {
        None
    }
    fn svg_replace(&mut self, _: String) -> sumi_protocol::SumiResult<u64> {
        unreachable!()
    }
}

#[test]
fn ten_thousand_host_calls_take_under_200ms() {
    let mut e = ScriptEngine::new().unwrap();
    e.run(
        &mut Trivial(0),
        &req("for (let i = 0; i < 100; i++) sumi.session.ping({})"),
    )
    .unwrap();
    // Best of three: other test binaries share the machine.
    let mut best = Duration::MAX;
    for _ in 0..3 {
        let mut h = Trivial(0);
        let t = Instant::now();
        let o = e
            .run(&mut h, &req("let n = 0; for (let i = 0; i < 10000; i++) { n += sumi.session.ping({i}).i % 2 } return n"))
            .unwrap();
        best = best.min(t.elapsed());
        assert_eq!(o.result, json!(5000));
        assert_eq!(o.host_calls, 10_000);
        assert_eq!(h.0, 10_000);
    }
    println!("10k calls: best {best:?}");
    assert!(best < Duration::from_millis(200), "{best:?}");
}

#[test]
fn linkedom_bundle_loads_once_per_engine_under_60ms() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><rect id="a"/></svg>"#;
    let mut e = ScriptEngine::new().unwrap();
    let mut h = FakeHost::inkscape(svg);
    let t = Instant::now();
    e.run(&mut h, &req("return 1")).unwrap();
    let first = t.elapsed();
    let mut later = Duration::MAX;
    for _ in 0..5 {
        let t = Instant::now();
        e.run(&mut h, &req("return 1")).unwrap();
        later = later.min(t.elapsed());
    }
    let t = Instant::now();
    e.run(&mut h, &req("return doc.querySelectorAll('rect').length"))
        .unwrap();
    let parse = t.elapsed();
    println!("first {first:?}, later {later:?}, first parse {parse:?}");
    // QuickJS compiles the 400 KB bundle ~3x slower unoptimised; the workspace Cargo.toml builds
    // rquickjs at opt-level 2 in dev, and the debug budget leaves room for slower machines.
    let budget = if cfg!(debug_assertions) { 250 } else { 60 };
    assert!(
        first < Duration::from_millis(budget),
        "bundle load took {first:?}"
    );
    assert!(
        later * 8 < first,
        "the bundle was loaded again? first {first:?}, later {later:?}"
    );
}

#[test]
fn a_gimp_engine_never_loads_the_bundle() {
    let mut e = ScriptEngine::new().unwrap();
    e.run(&mut FakeHost::gimp(), &req("return 1")).unwrap();
    assert!(!e.dom_bundle_loaded());
    e.run(
        &mut FakeHost::inkscape("<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
        &req("return 1"),
    )
    .unwrap();
    assert!(e.dom_bundle_loaded());
}

#[test]
fn run_overhead_is_small() {
    let mut e = ScriptEngine::new().unwrap();
    let mut h = FakeHost::gimp();
    e.run(&mut h, &req("return 1")).unwrap();
    let mut best = Duration::MAX;
    for _ in 0..5 {
        let t = Instant::now();
        for _ in 0..100 {
            e.run(&mut h, &req("return 1")).unwrap();
        }
        best = best.min(t.elapsed() / 100);
    }
    println!("per-run overhead {best:?}");
    let budget = if cfg!(debug_assertions) { 15 } else { 3 };
    assert!(best < Duration::from_millis(budget), "{best:?}");
}

#[test]
fn large_svg_edit_cycle_is_usable() {
    let mut s = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg">"#);
    for i in 0..3000 {
        s.push_str(&format!(
            r##"<rect id="r{i}" x="{i}" y="2" width="3" height="4" fill="#123456"/>"##
        ));
    }
    s.push_str("</svg>");
    let mut h = FakeHost::inkscape(&s);
    let mut e = ScriptEngine::new().unwrap();
    let t = Instant::now();
    e.run(
        &mut h,
        &req("for (const r of doc.querySelectorAll('rect')) r.setAttribute('x', '0'); return 1"),
    )
    .unwrap();
    println!("3000-rect edit run: {:?}", t.elapsed());
    assert_eq!(h.replaces, 1);
    assert!(h.text().matches(r#"x="0""#).count() == 3000);
}

#[test]
fn thousands_of_svg_el_calls_are_near_linear() {
    let mut h = FakeHost::inkscape(r#"<svg xmlns="http://www.w3.org/2000/svg"/>"#);
    let mut e = ScriptEngine::new().unwrap();
    e.run(&mut h, &req("return 1")).unwrap();
    let t = Instant::now();
    e.run(
        &mut h,
        &req(
            "svg.el('g', {id: 'g'}); for (let i = 0; i < 4000; i++) { svg.el('rect', {}, 'g'); \
             svg.el('rect', {id: 'n' + i}, '#g') } return 1",
        ),
    )
    .unwrap();
    // A second run over an existing document must not rescan per generated id.
    e.run(
        &mut h,
        &req("for (let i = 0; i < 4000; i++) svg.el('rect', {}); return 1"),
    )
    .unwrap();
    println!("12000 svg.el calls: {:?}", t.elapsed());
    let budget = if cfg!(debug_assertions) { 15 } else { 5 };
    assert!(
        t.elapsed() < Duration::from_secs(budget),
        "{:?}",
        t.elapsed()
    );
}

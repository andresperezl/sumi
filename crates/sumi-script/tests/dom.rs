mod common;
use common::*;
use serde_json::json;
use sumi_protocol::{ErrorCode, SumiError};
use sumi_script::ScriptEngine;

const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" width="100" height="50" viewBox="0 0 100 50"><g id="layer1" inkscape:groupmode="layer" inkscape:label="Layer 1"><rect id="a" x="1" y="2" width="30" height="40" fill="#ff0000"/><circle id="c" cx="50" cy="25" r="10"/></g></svg>"##;

fn eng() -> ScriptEngine {
    ScriptEngine::new().unwrap()
}

#[test]
fn edit_run_replaces_exactly_once_at_the_end() {
    let mut h = FakeHost::inkscape(SVG);
    let mut e = eng();
    let o = e
        .run(&mut h, &req("const r = doc.querySelector('#a'); r.setAttribute('fill', '#00ff00'); doc.querySelector('#c').setAttribute('r', '12'); r.setAttribute('x', '9'); return r.getAttribute('fill')"))
        .unwrap();
    assert_eq!(o.result, json!("#00ff00"));
    assert_eq!(h.replaces, 1);
    let t = h.text();
    assert!(
        t.contains(r##"fill="#00ff00""##) && t.contains(r#"r="12""#) && t.contains(r#"x="9""#),
        "{t}"
    );
    assert!(t.contains("inkscape:label=\"Layer 1\""));
    assert_eq!(h.svg.as_ref().unwrap().0, 2);
}

#[test]
fn read_only_runs_call_replace_zero_times() {
    let mut h = FakeHost::inkscape(SVG);
    let mut e = eng();
    let o = e
        .run(&mut h, &req("return [doc.querySelectorAll('rect').length, doc.documentElement.getAttribute('viewBox'), doc.querySelector('[inkscape\\\\:label=\"Layer 1\"]').id]"))
        .unwrap();
    assert_eq!(o.result, json!([1, "0 0 100 50", "layer1"]));
    assert_eq!(h.replaces, 0);
    assert_eq!(h.svg.as_ref().unwrap().0, 1);
    e.run(&mut h, &req("return 1")).unwrap();
    assert_eq!(h.replaces, 0);
}

#[test]
fn runs_that_do_not_touch_doc_never_parse() {
    let mut h = FakeHost::inkscape(SVG);
    let mut e = eng();
    e.run(&mut h, &req("return inkscape.query({}).cmd"))
        .unwrap();
    e.run(&mut h, &req("return typeof inkscape.query")).unwrap();
    assert_eq!(e.dom_parse_count(), 0);
    assert_eq!(h.replaces, 0);
}

#[test]
fn second_run_reuses_the_dom_until_the_generation_changes() {
    let mut h = FakeHost::inkscape(SVG);
    let mut e = eng();
    e.run(&mut h, &req("return doc.querySelectorAll('*').length"))
        .unwrap();
    assert_eq!(e.dom_parse_count(), 1);
    e.run(&mut h, &req("return doc.querySelectorAll('*').length"))
        .unwrap();
    e.run(
        &mut h,
        &req("doc.querySelector('#a').setAttribute('x', '5')"),
    )
    .unwrap();
    assert_eq!(
        e.dom_parse_count(),
        1,
        "unchanged generation reuses the parsed DOM"
    );
    // Our own flush moved the generation, but the cache followed it.
    let o = e
        .run(
            &mut h,
            &req("return doc.querySelector('#a').getAttribute('x')"),
        )
        .unwrap();
    assert_eq!(o.result, json!("5"));
    assert_eq!(e.dom_parse_count(), 1);
    // Something else (the daemon: undo, restore, a native command) changes the text.
    let g = h.svg.as_ref().unwrap().0 + 1;
    h.svg = Some((
        g,
        std::sync::Arc::from(SVG.replace(r#"id="a""#, r#"id="renamed""#).as_str()),
    ));
    let o = e
        .run(
            &mut h,
            &req("return [!!doc.querySelector('#a'), !!doc.querySelector('#renamed')]"),
        )
        .unwrap();
    assert_eq!(o.result, json!([false, true]));
    assert_eq!(e.dom_parse_count(), 2);
}

#[test]
fn reset_drops_the_cache() {
    let mut h = FakeHost::inkscape(SVG);
    let mut e = eng();
    e.run(&mut h, &req("return doc.querySelectorAll('*').length"))
        .unwrap();
    e.reset();
    e.run(&mut h, &req("return doc.querySelectorAll('*').length"))
        .unwrap();
    assert_eq!(
        e.dom_parse_count(),
        2,
        "reset forces a re-parse (the counter is cumulative)"
    );
    e.run(&mut h, &req("return doc.querySelectorAll('*').length"))
        .unwrap();
    assert_eq!(e.dom_parse_count(), 2);
}

#[test]
fn write_command_flushes_before_and_rebinds_after() {
    let rewritten = SVG.replace(r#"id="a""#, r#"id="boolean-result""#);
    let mut h = FakeHost::inkscape(SVG);
    h.rewrite.push(("inkscape.path.boolean".into(), rewritten));
    let mut e = eng();
    let o = e
        .run(
            &mut h,
            &req(
                "doc.querySelector('#a').setAttribute('x', '77');
                 const before = doc;
                 const r = inkscape.path.boolean({op: 'union', ids: ['a']});
                 const after = doc;
                 return {same: before === after, hasOld: !!doc.querySelector('#a'), hasNew: !!doc.querySelector('#boolean-result'), cmd: r.cmd};",
            ),
        )
        .unwrap();
    assert_eq!(o.result["same"], json!(false));
    assert_eq!(o.result["hasOld"], json!(false));
    assert_eq!(o.result["hasNew"], json!(true));
    // The edit made before the write command reached the host first (replace #1), the command
    // saw it, and nothing was left to flush afterwards (no edit after the rebind).
    assert_eq!(h.replaces, 1);
    assert_eq!(h.calls.len(), 1);
    assert_eq!(e.dom_parse_count(), 2);
    assert!(h.text().contains("boolean-result"));
    assert!(
        !h.text().contains(r#"x="77""#),
        "the command's output replaced the text"
    );
}

#[test]
fn edits_after_a_write_command_are_flushed_at_the_end() {
    let rewritten = SVG.replace(r#"id="a""#, r#"id="b""#);
    let mut h = FakeHost::inkscape(SVG);
    h.rewrite.push(("inkscape.path.simplify".into(), rewritten));
    let mut e = eng();
    e.run(
        &mut h,
        &req("inkscape.path.simplify({ids:['a']}); doc.querySelector('#b').setAttribute('stroke', 'blue'); return 1"),
    )
    .unwrap();
    assert_eq!(h.replaces, 1);
    assert!(h.text().contains(r#"stroke="blue""#));
    assert!(h.text().contains(r#"id="b""#));
}

#[test]
fn read_commands_flush_pending_edits_first() {
    let mut h = FakeHost::inkscape(SVG);
    let mut e = eng();
    e.run(
        &mut h,
        &req("doc.querySelector('#a').setAttribute('x', '8'); inkscape.query({ids:['a']}); inkscape.query({ids:['c']}); doc.querySelector('#a').setAttribute('x', '9'); return 1"),
    )
    .unwrap();
    // First query flushes the first edit; the second query has nothing new; the last edit is
    // flushed at the end of the run.
    assert_eq!(h.replaces, 2);
    assert!(h.text().contains(r#"x="9""#));
}

#[test]
fn commands_without_doc_access_do_not_flush() {
    let mut h = FakeHost::inkscape(SVG);
    let mut e = eng();
    e.run(
        &mut h,
        &req("doc.querySelector('#a').setAttribute('x', '8'); inkscape.action.list({}); return 1"),
    )
    .unwrap();
    assert_eq!(h.replaces, 1, "only the end-of-run flush");
}

#[test]
fn failure_does_not_flush_and_drops_the_dom() {
    let mut h = FakeHost::inkscape(SVG);
    let mut e = eng();
    let err = e
        .run(
            &mut h,
            &req("doc.querySelector('#a').setAttribute('x', '666'); throw new Error('nope')"),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::ScriptError);
    assert_eq!(h.replaces, 0);
    assert_eq!(h.text(), SVG);
    let o = e
        .run(
            &mut h,
            &req("return doc.querySelector('#a').getAttribute('x')"),
        )
        .unwrap();
    assert_eq!(o.result, json!("1"), "the half-edited DOM was not kept");
    assert_eq!(e.dom_parse_count(), 2);
}

#[test]
fn timeout_drops_the_dom_too() {
    let mut h = FakeHost::inkscape(SVG);
    let mut e = eng();
    let mut r = req("doc.querySelector('#a').setAttribute('x', '666'); while(true){}");
    r.timeout = std::time::Duration::from_millis(200);
    assert_eq!(e.run(&mut h, &r).unwrap_err().code, ErrorCode::Timeout);
    let o = e
        .run(
            &mut h,
            &req("return doc.querySelector('#a').getAttribute('x')"),
        )
        .unwrap();
    assert_eq!(o.result, json!("1"));
}

#[test]
fn rollback_probe_flushes_then_forgets_the_dom() {
    let mut h = FakeHost::inkscape(SVG);
    let mut e = eng();
    let mut r = req("doc.querySelector('#a').setAttribute('x', '31'); return 1");
    r.rollback_probe = true;
    e.run(&mut h, &r).unwrap();
    assert_eq!(h.replaces, 1);
    // The daemon restores the pre-run text (a new generation).
    let g = h.svg.as_ref().unwrap().0 + 1;
    h.svg = Some((g, std::sync::Arc::from(SVG)));
    let o = e
        .run(
            &mut h,
            &req("return doc.querySelector('#a').getAttribute('x')"),
        )
        .unwrap();
    assert_eq!(o.result, json!("1"));
}

#[test]
fn host_error_from_replace_fails_the_run() {
    struct Refusing(FakeHost);
    impl sumi_core::script::ScriptHost for Refusing {
        fn backend(&self) -> Option<sumi_core::BackendKind> {
            self.0.backend()
        }
        fn call(
            &mut self,
            c: &str,
            p: serde_json::Value,
        ) -> sumi_protocol::SumiResult<serde_json::Value> {
            self.0.call(c, p)
        }
        fn svg_generation(&mut self) -> Option<u64> {
            self.0.svg_generation()
        }
        fn svg_text(&mut self) -> Option<std::sync::Arc<str>> {
            self.0.svg_text()
        }
        fn svg_replace(&mut self, _: String) -> sumi_protocol::SumiResult<u64> {
            Err(SumiError::validation("not well-formed"))
        }
    }
    let mut h = Refusing(FakeHost::inkscape(SVG));
    let err = eng()
        .run(
            &mut h,
            &req("doc.documentElement.setAttribute('width', '5'); return 1"),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::ScriptError);
    assert_eq!(cause_code(&err), "VALIDATION_ERROR");
}

#[test]
fn svg_prelude_is_lazy_and_sees_the_current_doc() {
    let mut h = FakeHost::inkscape(SVG);
    let mut e = eng();
    let o = e.run(&mut h, &req("return typeof svg")).unwrap();
    assert_eq!(o.result, json!("object"));
    assert_eq!(e.dom_parse_count(), 0, "the prelude does not touch doc");
}

#[test]
fn dom_survives_unusual_markup_roundtrip_without_edits() {
    let weird = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\"?>\n<!-- comment -->\n<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"10\" height=\"10\">\n  <defs><linearGradient id=\"g\"><stop offset=\"0\" style=\"stop-color:#fff\"/></linearGradient></defs>\n  <text x=\"1\" y=\"2\">h\u{e9}llo &amp; &lt;world&gt;</text>\n  <use xlink:href=\"#g\"/>\n  <style><![CDATA[ .a { fill: red } ]]></style>\n</svg>\n";
    let mut h = FakeHost::inkscape(weird);
    let mut e = eng();
    let o = e
        .run(&mut h, &req("return doc.querySelector('text').textContent"))
        .unwrap();
    assert_eq!(o.result, json!("h\u{e9}llo & <world>"));
    assert_eq!(h.replaces, 0, "an untouched document is never rewritten");
}

#[test]
fn many_dom_runs_do_not_leak_globals_or_state() {
    let mut h = FakeHost::inkscape(SVG);
    let mut e = eng();
    for i in 0..30 {
        let o = e.run(&mut h, &req(&format!("globalThis.x = {i}; const el = doc.createElementNS('http://www.w3.org/2000/svg', 'rect'); el.setAttribute('id', 'n{i}'); doc.documentElement.appendChild(el); return doc.querySelectorAll('rect').length"))).unwrap();
        assert_eq!(o.result, json!(2 + i));
    }
    assert_eq!(h.replaces, 30);
    assert_eq!(e.dom_parse_count(), 1);
}

#[test]
fn writes_through_stale_handles_throw_and_reads_still_work() {
    let rewritten = SVG.replace(r#"id="a""#, r#"id="boolean-result""#);
    for (what, code) in [
        (
            "appendChild",
            "old.appendChild(doc.createElementNS('http://www.w3.org/2000/svg', 'rect'))",
        ),
        (
            "svg.el parent",
            "svg.el('rect', {width: 1, height: 1}, old)",
        ),
        ("setAttribute", "old.setAttribute('x', '1')"),
        ("remove", "old.remove()"),
        ("textContent", "old.textContent = 'x'"),
        ("stale child", "svg.root.appendChild(old)"),
    ] {
        let mut h = FakeHost::inkscape(SVG);
        h.rewrite
            .push(("inkscape.path.boolean".into(), rewritten.clone()));
        let full = format!(
            "const old = doc.documentElement.firstElementChild || doc.documentElement;
             const id = old.getAttribute('id');
             inkscape.path.boolean({{op: 'union', ids: ['a']}});
             {code};
             return id;"
        );
        let e = run(&mut h, &full).unwrap_err();
        assert_eq!(e.code, ErrorCode::ScriptError, "{what}");
        assert!(e.message.contains("stale element"), "{what}: {}", e.message);
        assert_eq!(e.details["line"], 4, "{what}");
    }
    // Reading a stale handle and re-finding the element are fine.
    let mut h = FakeHost::inkscape(SVG);
    h.rewrite.push(("inkscape.path.boolean".into(), rewritten));
    let o = run(
        &mut h,
        "const old = svg.byId('a');
         inkscape.path.boolean({op: 'union', ids: ['a']});
         const fresh = svg.byId('boolean-result');
         fresh.setAttribute('x', '5');
         return [old.getAttribute('id'), fresh.getAttribute('x')];",
    )
    .unwrap();
    assert_eq!(o.result, json!(["a", "5"]));
}

#[test]
fn svg_el_refuses_an_id_already_in_the_document() {
    // SVG already has id="a" (a rect) and id="layer1".
    let mut h = FakeHost::inkscape(SVG);
    let e = run(&mut h, "svg.el('linearGradient', {id: 'a'}); return 1").unwrap_err();
    assert_eq!(e.code, ErrorCode::ScriptError);
    assert!(
        e.message.contains("id 'a' is already used"),
        "{}",
        e.message
    );
    assert_eq!(e.details["line"], 1);
    assert_eq!(h.replaces, 0, "nothing was committed");
    // A fresh id and auto-assigned ids are fine.
    let o = run(
        &mut h,
        "const g = svg.el('g', {id: svg.uid('a')}); return [g.id, svg.el('g').id]",
    )
    .unwrap();
    assert_ne!(o.result[0], json!("a"));
}

#[test]
fn id_index_follows_every_way_an_id_can_change() {
    let mut h = FakeHost::inkscape(
        r#"<svg xmlns="http://www.w3.org/2000/svg"><g id="a"/><g id="dup"/><g id="dup"/></svg>"#,
    );
    let code = r##"
        const root = svg.root, NS = 'http://www.w3.org/2000/svg';
        const taken = (id) => { try { svg.el('rect', {id}); } catch (e) { return true; } svg.byId(id).remove(); return false; };
        const mk = () => doc.createElementNS(NS, 'rect');
        const out = [];
        const expect = (name, got, want) => { if (got !== want) out.push(name + ': ' + got); };
        expect('parsed', taken('a'), true);
        expect('absent', taken('n1'), false);
        const x = mk(); root.appendChild(x);
        x.setAttribute('id', 's'); expect('setAttribute', taken('s'), true);
        x.id = 'p'; expect('id setter', taken('p'), true); expect('old name', taken('s'), false);
        x.getAttributeNode('id').value = 'av'; expect('attr value', taken('av'), true);
        x.removeAttribute('id'); expect('removeAttribute', taken('av'), false);
        x.innerHTML = '<g id="h1"><g id="h2"/></g>'; expect('innerHTML', taken('h2'), true);
        x.innerHTML = ''; expect('innerHTML cleared', taken('h2'), false);
        x.insertAdjacentHTML('afterend', '<g id="adj"/>'); expect('insertAdjacentHTML', taken('adj'), true);
        const d = mk(); d.setAttribute('id', 'later'); expect('detached', taken('later'), false);
        root.appendChild(d); expect('attached', taken('later'), true);
        d.remove(); expect('removed', taken('later'), false); expect('byId removed', svg.byId('later'), null);
        const box = mk(); const inner = mk(); inner.setAttribute('id', 'deep'); box.appendChild(inner);
        root.append(box); expect('subtree', taken('deep'), true);
        box.remove(); expect('subtree removed', taken('deep'), false);
        root.prepend(box); expect('subtree back', taken('deep'), true);
        const other = new DOMParser().parseFromString('<svg xmlns="http://www.w3.org/2000/svg"><g id="far"/></svg>');
        root.appendChild(other.documentElement.firstElementChild); expect('foreign', taken('far'), true);
        const frag = doc.createDocumentFragment(); const f = mk(); f.setAttribute('id', 'fr'); frag.appendChild(f);
        root.appendChild(frag); expect('fragment', taken('fr'), true);
        svg.byId('dup').remove(); expect('one duplicate left', taken('dup'), true);
        svg.byId('dup').remove(); expect('no duplicate left', taken('dup'), false);
        const c = svg.byId('a').cloneNode(true); svg.byId('a').remove(); root.appendChild(c);
        expect('clone', svg.byId('a') === c, true);
        expect('hash parent', svg.el('rect', {}, '#a').parentNode === c, true);
        let msg = ''; try { svg.el('rect', {}, '#nope'); } catch (e) { msg = e.message; }
        expect('unknown parent', msg.includes("no element with id 'nope'"), true);
        return out;
    "##;
    let o = ScriptEngine::new()
        .unwrap()
        .run(&mut h, &req(code))
        .unwrap();
    assert_eq!(o.result, serde_json::json!([]));
}

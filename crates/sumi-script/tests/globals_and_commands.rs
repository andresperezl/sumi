mod common;
use common::*;
use serde_json::json;
use sumi_core::BackendKind;
use sumi_protocol::{ErrorCode, SumiError};
use sumi_script::ScriptEngine;

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect id="a" width="5" height="5"/></svg>"#;

#[test]
fn ambient_globals_are_absent() {
    let r = result(
        "return ['require','process','fetch','XMLHttpRequest','setTimeout','setInterval','Deno','Bun','std','os','Intl','__dom','WebAssembly','import_','module','exports','__filename','print','scriptArgs']
          .filter(k => typeof globalThis[k] !== 'undefined')",
    );
    assert_eq!(r, json!([]));
    assert_eq!(
        result("return typeof sumi.gimp.layer.new"),
        json!("function")
    );
}

#[test]
fn backend_specific_globals() {
    let probe = "return ['gimp','inkscape','doc','svg','sumi','params','console','fs'].map(k => typeof globalThis[k])";
    let g = run(&mut FakeHost::gimp(), probe).unwrap().result;
    assert_eq!(
        g,
        json!([
            "object",
            "undefined",
            "undefined",
            "undefined",
            "object",
            "object",
            "object",
            "object"
        ])
    );
    let i = run(&mut FakeHost::inkscape(SVG), probe).unwrap().result;
    assert_eq!(
        i,
        json!([
            "undefined",
            "object",
            "object",
            "object",
            "object",
            "object",
            "object",
            "object"
        ])
    );
    let none = run(&mut FakeHost::new(None), probe).unwrap().result;
    assert_eq!(
        none,
        json!([
            "undefined",
            "undefined",
            "undefined",
            "undefined",
            "object",
            "object",
            "object",
            "object"
        ])
    );
}

#[test]
fn doc_and_svg_do_not_leak_into_a_following_gimp_run() {
    let mut e = ScriptEngine::new().unwrap();
    e.run(
        &mut FakeHost::inkscape(SVG),
        &req("return doc.documentElement.tagName"),
    )
    .unwrap();
    let r = e
        .run(
            &mut FakeHost::gimp(),
            &req("return [typeof doc, typeof svg, typeof inkscape, typeof gimp]"),
        )
        .unwrap();
    assert_eq!(
        r.result,
        json!(["undefined", "undefined", "undefined", "object"])
    );
}

#[test]
fn local_commands_are_absent_and_registry_commands_present() {
    let r = result(
        "return {guide: typeof sumi.guide, describe: typeof sumi.describe, search: typeof sumi.search, list: typeof (sumi.session && sumi.session.list), stop: typeof (sumi.session && sumi.session.stop_all), doctor: typeof sumi.doctor, preview: typeof sumi.render.preview, run: typeof sumi.script.run, undo: typeof sumi.snapshot.undo, pdb: typeof sumi.gimp.pdb.run, inkq: typeof sumi.inkscape.query}",
    );
    assert_eq!(
        r,
        json!({"guide":"undefined","describe":"undefined","search":"undefined","list":"undefined","stop":"undefined","doctor":"undefined","preview":"function","run":"function","undo":"function","pdb":"function","inkq":"function"})
    );
}

#[test]
fn every_registry_command_is_reachable_exactly_once() {
    use sumi_spec::{Registry, Scope};
    for s in Registry::global().all() {
        let path = s.name;
        let r = result(&format!(
            "let o = sumi; for (const p of {:?}.split('.')) o = o && o[p]; return typeof o",
            path
        ));
        let expect = if s.scope == Scope::Local {
            "undefined"
        } else {
            "function"
        };
        assert_eq!(r, json!(expect), "{path}");
    }
}

#[test]
fn params_pass_through_unchanged_and_result_is_hosts() {
    let mut h = FakeHost::gimp();
    let params = json!({"name":"L","w":2.5,"n":3,"nested":{"a":[1,2,{"b":null}]},"s":"héllo \u{1f600}","t":true});
    let mut r = req("return gimp.layer.new(params.p)");
    r.params = json!({"p": params});
    let out = ScriptEngine::new().unwrap().run(&mut h, &r).unwrap();
    assert_eq!(
        h.calls,
        vec![("gimp.layer.new".to_string(), params.clone())]
    );
    assert_eq!(out.result, json!({"cmd":"gimp.layer.new","params":params}));
    assert_eq!(out.host_calls, 1);
}

#[test]
fn undefined_params_become_empty_object_and_aliases_are_the_same_function() {
    let mut h = FakeHost::gimp();
    run(&mut h, "sumi.render.preview(); sumi.gimp.layer.new(null); return gimp.layer.new === sumi.gimp.layer.new").unwrap();
    assert_eq!(h.calls[0], ("render.preview".into(), json!({})));
    assert_eq!(h.calls[1], ("gimp.layer.new".into(), json!({})));
}

#[test]
fn host_error_is_a_catchable_error_with_code() {
    let mut h = FakeHost::gimp();
    h.fail.push((
        "gimp.layer.delete".into(),
        SumiError::not_found("no layer 'x'")
            .with_hint("list them")
            .with_details(json!({"layer":"x"})),
    ));
    let r = run(
        &mut h,
        "try { gimp.layer.delete({layer:'x'}); return 'no' } catch (e) { return {isErr: e instanceof Error, code: e.code, msg: e.message, hint: e.fix_hint, details: e.details, retry: e.retryable} }",
    )
    .unwrap();
    assert_eq!(
        r.result,
        json!({"isErr":true,"code":"NOT_FOUND","msg":"no layer 'x'","hint":"list them","details":{"layer":"x"},"retry":false})
    );
}

#[test]
fn uncaught_host_error_is_script_error_with_cause_and_user_line() {
    let mut h = FakeHost::gimp();
    h.fail.push((
        "gimp.layer.delete".into(),
        SumiError::not_found("no layer 'x'"),
    ));
    let e = run(
        &mut h,
        "const a = 1;\nconsole.log('before');\n\ngimp.layer.delete({layer:'x'});\nreturn a;",
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::ScriptError);
    assert_eq!(e.details["cause"]["code"], "NOT_FOUND");
    assert_eq!(e.details["line"], 4);
    assert!(
        e.details["stack"].as_str().unwrap().contains("<inline>:4"),
        "{}",
        e.details["stack"]
    );
    assert!(!e.details["stack"].as_str().unwrap().contains("sumi-core"));
    assert_eq!(e.details["logs"][0]["message"], "before");
    assert!(e.message.contains("NOT_FOUND"));
}

#[test]
fn thrown_errors_report_line_name_and_message() {
    let e = run(
        &mut FakeHost::gimp(),
        "\n\nfunction f(){\n  throw new TypeError('bad thing');\n}\nf();",
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::ScriptError);
    assert!(e.message.contains("TypeError: bad thing"), "{}", e.message);
    assert_eq!(e.details["line"], 4);
    let e = run(&mut FakeHost::gimp(), "return notDefined + 1").unwrap_err();
    assert!(e.message.contains("ReferenceError"), "{}", e.message);
    assert_eq!(e.details["line"], 1);
}

#[test]
fn throwing_a_non_error_value_still_fails_cleanly() {
    let e = run(&mut FakeHost::gimp(), "throw {a: 1}").unwrap_err();
    assert_eq!(e.code, ErrorCode::ScriptError);
    assert!(e.message.contains("{\"a\":1}"), "{}", e.message);
    let e = run(&mut FakeHost::gimp(), "throw 'boom'").unwrap_err();
    assert!(e.message.contains("boom"));
}

#[test]
fn syntax_errors_report_the_user_line() {
    let e = run(&mut FakeHost::gimp(), "let a = 1;\nlet b = ;\nreturn a").unwrap_err();
    assert_eq!(e.code, ErrorCode::ScriptError);
    assert!(e.message.contains("SyntaxError"), "{}", e.message);
    assert_eq!(e.details["line"], 2, "{:#?}", e.details);
}

#[test]
fn filename_appears_in_stack_and_line_matches_the_file() {
    let mut r = req("let x = 1;\nthrow new Error('here');");
    r.filename = "/work/script.js".into();
    let e = ScriptEngine::new()
        .unwrap()
        .run(&mut FakeHost::gimp(), &r)
        .unwrap_err();
    assert_eq!(e.details["line"], 2);
    assert!(
        e.details["stack"]
            .as_str()
            .unwrap()
            .contains("/work/script.js:2")
    );
}

#[test]
fn return_and_top_level_await() {
    assert_eq!(result("return {a:[1,2,3]}"), json!({"a":[1,2,3]}));
    assert_eq!(
        result("const v = await Promise.resolve(41); return v + 1"),
        json!(42)
    );
    assert_eq!(
        result("const r = await gimp.layer.new({name:'q'}); return r.params.name"),
        json!("q")
    );
    assert_eq!(
        result("await null; await null; return [await (async () => 5)()]"),
        json!([5])
    );
}

#[test]
fn undefined_functions_and_non_json_values() {
    assert_eq!(result("return undefined"), json!(null));
    assert_eq!(result("let x = 1;"), json!(null));
    assert_eq!(result("return () => 1"), json!(null));
    assert_eq!(
        result("return {a: undefined, b: () => 1, c: 2, d: NaN, e: new Date(0)}"),
        json!({"c":2,"d":null,"e":"1970-01-01T00:00:00.000Z"})
    );
    assert_eq!(result("return new Uint8Array([1,2])"), json!({"0":1,"1":2}));
}

#[test]
fn cyclic_result_is_script_error() {
    let e = run(&mut FakeHost::gimp(), "const a = {}; a.self = a; return a").unwrap_err();
    assert_eq!(e.code, ErrorCode::ScriptError);
    let e = run(&mut FakeHost::gimp(), "return 10n").unwrap_err();
    assert_eq!(e.code, ErrorCode::ScriptError);
}

#[test]
fn never_settling_promise_is_an_error_not_a_hang() {
    let e = run(
        &mut FakeHost::gimp(),
        "await new Promise(() => {}); return 1",
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::ScriptError);
    assert!(e.message.contains("never settle"), "{}", e.message);
}

#[test]
fn console_collects_levels_and_truncates() {
    let o = run(
        &mut FakeHost::gimp(),
        "console.log('a', 1, {x:2}); console.info('i'); console.warn('w'); console.error(new Error('e').message); console.debug('d'); return 1",
    )
    .unwrap();
    let lines: Vec<(&str, &str)> = o
        .logs
        .iter()
        .map(|l| (l.level.as_str(), l.message.as_str()))
        .collect();
    assert_eq!(
        lines,
        vec![
            ("log", "a 1 {\"x\":2}"),
            ("info", "i"),
            ("warn", "w"),
            ("error", "e"),
            ("log", "d")
        ]
    );
    assert!(!o.logs_truncated);

    let mut r = req("for (let i = 0; i < 100; i++) console.log('0123456789'); return 1");
    r.max_log_bytes = 95;
    let o = ScriptEngine::new()
        .unwrap()
        .run(&mut FakeHost::gimp(), &r)
        .unwrap();
    assert_eq!(o.logs.len(), 9);
    assert!(o.logs_truncated);
}

#[test]
fn params_global_and_result_size_limit() {
    let mut r = req("return params.x * 2");
    r.params = json!({"x": 21});
    assert_eq!(
        ScriptEngine::new()
            .unwrap()
            .run(&mut FakeHost::gimp(), &r)
            .unwrap()
            .result,
        json!(42)
    );
    let mut r = req("return 'x'.repeat(1000)");
    r.max_result_bytes = 100;
    let e = ScriptEngine::new()
        .unwrap()
        .run(&mut FakeHost::gimp(), &r)
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::ResourceLimit);
}

#[test]
fn user_globals_do_not_leak_between_runs_and_builtins_are_restored() {
    let mut e = ScriptEngine::new().unwrap();
    e.run(
        &mut FakeHost::gimp(),
        &req("globalThis.leak = 1; JSON = {}; globalThis.params = 5; sumi = null; return 1"),
    )
    .unwrap();
    let r = e
        .run(
            &mut FakeHost::gimp(),
            &req("return [typeof leak, typeof JSON.parse, typeof params, typeof sumi.gimp]"),
        )
        .unwrap();
    assert_eq!(
        r.result,
        json!(["undefined", "function", "object", "object"])
    );
}

#[test]
fn sumi_tree_cannot_be_modified() {
    let r = result(
        "try { sumi.gimp.layer.new = 1 } catch (e) {} try { sumi.extra = 1 } catch (e) {} return [typeof sumi.gimp.layer.new, typeof sumi.extra]",
    );
    assert_eq!(r, json!(["function", "undefined"]));
}

#[test]
fn host_that_panics_becomes_an_error() {
    struct P;
    impl sumi_core::script::ScriptHost for P {
        fn backend(&self) -> Option<BackendKind> {
            Some(BackendKind::Gimp)
        }
        fn call(
            &mut self,
            _: &str,
            _: serde_json::Value,
        ) -> sumi_protocol::SumiResult<serde_json::Value> {
            panic!("boom")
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
    let mut e = ScriptEngine::new().unwrap();
    let err = e
        .run(
            &mut P,
            &req("try { gimp.layer.new({}) } catch (x) { return x.code }"),
        )
        .unwrap();
    assert_eq!(err.result, json!("INTERNAL_ERROR"));
}

#[test]
fn non_serializable_params_throw_typeerror() {
    let r = result("try { gimp.layer.new(() => 1) } catch (e) { return e instanceof TypeError }");
    assert_eq!(r, json!(true));
}

#[test]
fn built_in_tampering_does_not_leak_into_later_runs() {
    let mut e = ScriptEngine::new().unwrap();
    for evil in [
        "Object.prototype.toJSON = () => ({evil: 1}); return 1",
        "Array.prototype.push = () => { throw new Error('poisoned') }; return 1",
        "JSON.stringify = () => '\"x\"'; JSON.parse = () => 5; return 1",
        "Object.defineProperty(Object.prototype, 'polluted', {value: 1, configurable: true}); return 1",
        "String.prototype.split = null; Function.prototype.call = 1; return 1",
        "Promise.prototype.then = () => {}; return 1",
        "Object.keys = () => []; Reflect.ownKeys = () => []; return 1",
        "Object.freeze(Object.prototype); Object.freeze(Array.prototype); Object.freeze(JSON); return 1",
        "Object.seal(Promise); return 1",
    ] {
        e.run(&mut FakeHost::gimp(), &req(evil)).unwrap();
        let mut h = FakeHost::gimp();
        let r = e
            .run(
                &mut h,
                &req("const a = []; a.push(1); const o = {x: [1,2]}; const c = gimp.layer.new({name: 'ok', n: [3]}); await Promise.resolve(); return [a.length, JSON.parse(JSON.stringify(o)), 'a,b'.split(','), c.params, typeof o.polluted, typeof ({}).toJSON, Object.keys({q:1})]"),
            )
            .unwrap_or_else(|err| panic!("after `{evil}`: {err}"));
        assert_eq!(
            r.result,
            json!([1, {"x":[1,2]}, ["a","b"], {"name":"ok","n":[3]}, "undefined", "undefined", ["q"]]),
            "after `{evil}`"
        );
        assert_eq!(h.calls[0].1, json!({"name":"ok","n":[3]}), "after `{evil}`");
    }
}

#[test]
fn error_after_await_keeps_the_user_line() {
    let e = run(
        &mut FakeHost::gimp(),
        "const a = await Promise.resolve(1);\nawait null;\n\nconst b = a +\n  nope.value;\nreturn b;",
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::ScriptError);
    assert_eq!(e.details["line"], 5, "{:#?}", e.details);
}

#[test]
fn every_failure_kind_carries_logs_and_files_restored() {
    let mut r = req("console.log('seen'); while (true) {}");
    r.timeout = std::time::Duration::from_millis(100);
    let e = ScriptEngine::new()
        .unwrap()
        .run(&mut FakeHost::gimp(), &r)
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::Timeout);
    assert_eq!(e.details["logs"][0]["message"], "seen");
    assert_eq!(e.details["files_restored"], json!([]));
    let mut r = req("console.log('seen'); const a = []; while (true) a.push('x'.repeat(1 << 20))");
    r.max_heap_bytes = 32 << 20;
    let e = ScriptEngine::new()
        .unwrap()
        .run(&mut FakeHost::gimp(), &r)
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::ResourceLimit);
    assert_eq!(e.details["logs"][0]["message"], "seen");
    assert_eq!(e.details["files_restored"], json!([]));
}

#[test]
fn bad_root_is_reported_before_running() {
    let mut r = req("return 1");
    r.root = Some("/nonexistent/sumi/root".into());
    let e = ScriptEngine::new()
        .unwrap()
        .run(&mut FakeHost::gimp(), &r)
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
}

#[test]
fn text_encoding_everywhere_and_dom_parser_with_the_dom() {
    let coding = r#"
      const e = new TextEncoder().encode("sumı ✓ 😀");
      const bad = new TextDecoder().decode(new Uint8Array([0x61, 0xff, 0xc3]));
      let frozen = false;
      try { TextEncoder.prototype.encode = null; } catch (_) { frozen = true; }
      return [e.length, new TextDecoder().decode(e), bad, frozen, typeof TextEncoder.prototype.encode, typeof DOMParser];
    "#;
    let base = |dom: &str| json!([14, "sumı ✓ 😀", "a\u{fffd}\u{fffd}", true, "function", dom]);
    assert_eq!(
        run(&mut FakeHost::gimp(), coding).unwrap().result,
        base("undefined")
    );
    assert_eq!(
        run(&mut FakeHost::new(None), coding).unwrap().result,
        base("undefined")
    );
    let mut ink = FakeHost::inkscape(SVG);
    assert_eq!(run(&mut ink, coding).unwrap().result, base("function"));
    let parse = r#"
      const d = new DOMParser().parseFromString('<svg xmlns="http://www.w3.org/2000/svg"><g id="x"><path d="M0 0"/></g></svg>', 'image/svg+xml');
      return [d.documentElement.tagName, d.querySelectorAll('path').length, d.getElementById('x') !== null,
              doc.querySelectorAll('path').length];
    "#;
    assert_eq!(
        run(&mut ink, parse).unwrap().result,
        json!(["svg", 1, true, 0])
    );
}

#[test]
fn the_other_programs_commands_are_explained() {
    let mut e = ScriptEngine::new().unwrap();
    let err = e
        .run(&mut FakeHost::inkscape(SVG), &req("gimp.layer.new({})"))
        .unwrap_err();
    assert!(err.fix_hint.unwrap().contains("a document of GIMP"));
}

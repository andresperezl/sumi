mod common;
use common::*;
use serde_json::json;
use std::time::{Duration, Instant};
use sumi_protocol::ErrorCode;
use sumi_script::ScriptEngine;

fn timed(ms: u64, code: &str) -> sumi_core::script::ScriptRequest {
    let mut r = req(code);
    r.timeout = Duration::from_millis(ms);
    r
}

#[test]
fn infinite_loop_times_out_fast_and_engine_recovers() {
    let mut e = ScriptEngine::new().unwrap();
    let t = Instant::now();
    let err = e
        .run(&mut FakeHost::gimp(), &timed(300, "while(true){}"))
        .unwrap_err();
    let took = t.elapsed();
    assert_eq!(err.code, ErrorCode::Timeout);
    assert!(
        took >= Duration::from_millis(280) && took < Duration::from_millis(600),
        "{took:?}"
    );
    let ok = e.run(&mut FakeHost::gimp(), &req("return 1")).unwrap();
    assert_eq!(ok.result, json!(1));
}

#[test]
fn timeout_cannot_be_caught_or_finally_escaped() {
    let mut e = ScriptEngine::new().unwrap();
    let t = Instant::now();
    let err = e
        .run(
            &mut FakeHost::gimp(),
            &timed(
                200,
                "try { while(true){} } catch (x) { return 'caught' } finally { while(true){} }",
            ),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Timeout);
    assert!(t.elapsed() < Duration::from_millis(700));
}

#[test]
fn timeout_inside_async_job_and_promise_chains() {
    let mut e = ScriptEngine::new().unwrap();
    for code in [
        "await null; while(true){}",
        "await Promise.resolve().then(() => { while(true){} })",
        "function f(){ return Promise.resolve().then(f) } await f()",
        "for(;;) { await null }",
    ] {
        let t = Instant::now();
        let err = e.run(&mut FakeHost::gimp(), &timed(250, code)).unwrap_err();
        assert_eq!(err.code, ErrorCode::Timeout, "{code}");
        assert!(
            t.elapsed() < Duration::from_millis(800),
            "{code}: {:?}",
            t.elapsed()
        );
    }
    assert_eq!(
        e.run(&mut FakeHost::gimp(), &req("return 2"))
            .unwrap()
            .result,
        json!(2)
    );
}

#[test]
fn expensive_builtins_are_interruptible() {
    let mut e = ScriptEngine::new().unwrap();
    for code in [
        "const a = []; for (let i = 0; i < 1e9; i++) a.push(i % 7); return a.length",
        // QuickJS polls the interrupt every ~10k jumps, so keep native work per iteration small.
        "for (;;) 'a'.repeat(100).split('').sort().join('')",
        "let s=''; for(;;){ s = JSON.parse(JSON.stringify({s})).s + 'x'; if (s.length > 1e12) break }",
        "const re = /(a+)+$/; return re.test('a'.repeat(40)+'b')",
    ] {
        let t = Instant::now();
        let mut r = timed(300, code);
        r.max_heap_bytes = 512 << 20;
        let err = e.run(&mut FakeHost::gimp(), &r).unwrap_err();
        assert!(
            matches!(err.code, ErrorCode::Timeout | ErrorCode::ResourceLimit),
            "{code}: {err}"
        );
        assert!(
            t.elapsed() < Duration::from_millis(1500),
            "{code}: {:?}",
            t.elapsed()
        );
    }
    assert_eq!(
        e.run(&mut FakeHost::gimp(), &req("return 3"))
            .unwrap()
            .result,
        json!(3)
    );
}

#[test]
fn allocation_bomb_is_resource_limit_and_engine_reusable() {
    let mut e = ScriptEngine::new().unwrap();
    for code in [
        "const a = []; while (true) a.push('x'.repeat(1 << 20));",
        "const a = []; while (true) a.push(new Array(1e6).fill(1));",
        "let s = 'x'; while (true) s = s + s;",
        "const b = []; while (true) b.push(new ArrayBuffer(1 << 24));",
        "const m = new Map(); for (let i = 0; ; i++) m.set(i, {i});",
        "return 'x'.repeat(1 << 30)",
        "return new Array(1e9).fill(0).length",
    ] {
        let mut r = req(code);
        r.max_heap_bytes = 64 << 20;
        let t = Instant::now();
        let err = e.run(&mut FakeHost::gimp(), &r).unwrap_err();
        assert_eq!(err.code, ErrorCode::ResourceLimit, "{code}: {err}");
        assert!(
            t.elapsed() < Duration::from_secs(8),
            "{code}: {:?}",
            t.elapsed()
        );
        let ok = e
            .run(
                &mut FakeHost::gimp(),
                &req("const a = new Array(1000).fill(1); return a.length"),
            )
            .unwrap();
        assert_eq!(ok.result, json!(1000), "after {code}");
    }
}

#[test]
fn caught_oom_cannot_corrupt_later_runs() {
    let mut e = ScriptEngine::new().unwrap();
    let mut r = req(
        "const a = []; try { while (true) a.push('x'.repeat(1 << 20)) } catch (x) { a.length = 0 } return 'survived'",
    );
    r.max_heap_bytes = 64 << 20;
    let out = e.run(&mut FakeHost::gimp(), &r);
    // Catching the OOM is allowed; either outcome must leave the engine usable.
    assert!(out.is_ok() || out.unwrap_err().code == ErrorCode::ResourceLimit);
    assert_eq!(
        e.run(&mut FakeHost::gimp(), &req("return 7"))
            .unwrap()
            .result,
        json!(7)
    );
}

#[test]
fn heap_limit_is_per_run() {
    let mut e = ScriptEngine::new().unwrap();
    let alloc = "const a = new Array(3e6).fill(1.5); return a.length";
    let mut small = req(alloc);
    small.max_heap_bytes = 16 << 20;
    assert_eq!(
        e.run(&mut FakeHost::gimp(), &small).unwrap_err().code,
        ErrorCode::ResourceLimit
    );
    let mut big = req(alloc);
    big.max_heap_bytes = 512 << 20;
    assert_eq!(
        e.run(&mut FakeHost::gimp(), &big).unwrap().result,
        json!(3_000_000)
    );
}

#[test]
fn deep_recursion_is_an_error_not_a_crash() {
    let mut e = ScriptEngine::new().unwrap();
    let err = e
        .run(
            &mut FakeHost::gimp(),
            &req("function f(n){ return f(n+1) + 1 } return f(0)"),
        )
        .unwrap_err();
    assert!(
        matches!(err.code, ErrorCode::ScriptError | ErrorCode::ResourceLimit),
        "{err}"
    );
    let err = e
        .run(
            &mut FakeHost::gimp(),
            &req("let o = {}; for (let i = 0; i < 1e6; i++) o = {o}; return o"),
        )
        .unwrap_err();
    assert!(
        matches!(err.code, ErrorCode::ScriptError | ErrorCode::ResourceLimit),
        "{err}"
    );
    assert_eq!(
        e.run(&mut FakeHost::gimp(), &req("return 1"))
            .unwrap()
            .result,
        json!(1)
    );
}

#[test]
fn dynamic_code_has_no_extra_power() {
    let mut e = ScriptEngine::new().unwrap();
    let r = e
        .run(
            &mut FakeHost::gimp(),
            &req("const F = (function(){}).constructor; const g = new F('return this')(); const c = [].constructor.constructor('return typeof process + typeof require + typeof fetch + typeof Deno')(); return [eval('typeof std'), c, typeof g.process]"),
        )
        .unwrap();
    assert_eq!(
        r.result,
        json!([
            "undefined",
            "undefinedundefinedundefinedundefined",
            "undefined"
        ])
    );
}

#[test]
fn no_timers_or_event_loop_escape() {
    let mut e = ScriptEngine::new().unwrap();
    let r = e
        .run(
            &mut FakeHost::gimp(),
            &req(
                "let done = false; queueMicrotask(() => { done = true }); await null; return done",
            ),
        )
        .unwrap();
    assert_eq!(r.result, json!(true));
    let r = e.run(&mut FakeHost::gimp(), &req("return typeof setTimeout + typeof setImmediate + typeof setInterval + typeof clearTimeout")).unwrap();
    assert_eq!(r.result, json!("undefinedundefinedundefinedundefined"));
}

#[test]
fn a_timeout_after_a_host_call_still_fires() {
    struct Slow(FakeHost);
    impl sumi_core::script::ScriptHost for Slow {
        fn backend(&self) -> Option<sumi_core::BackendKind> {
            self.0.backend()
        }
        fn call(
            &mut self,
            c: &str,
            p: serde_json::Value,
        ) -> sumi_protocol::SumiResult<serde_json::Value> {
            std::thread::sleep(Duration::from_millis(300));
            self.0.call(c, p)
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
            &mut Slow(FakeHost::gimp()),
            &timed(100, "gimp.layer.new({name:'a'}); return 'finished'"),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Timeout);
}

#[test]
fn engine_can_move_between_threads() {
    fn assert_send<T: Send>() {}
    assert_send::<ScriptEngine>();
    let mut e = ScriptEngine::new().unwrap();
    assert_eq!(
        e.run(&mut FakeHost::gimp(), &req("return 1"))
            .unwrap()
            .result,
        json!(1)
    );
    let t = std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || {
            let mut e = e;
            let ok = e
                .run(&mut FakeHost::gimp(), &req("return 2"))
                .unwrap()
                .result;
            let err = e
                .run(
                    &mut FakeHost::gimp(),
                    &req("function f(n){ return f(n+1) + 1 } return f(0)"),
                )
                .unwrap_err();
            (ok, err.code, e)
        })
        .unwrap();
    let (ok, code, mut e) = t.join().unwrap();
    assert_eq!(ok, json!(2));
    assert!(matches!(
        code,
        ErrorCode::ScriptError | ErrorCode::ResourceLimit
    ));
    assert_eq!(
        e.run(&mut FakeHost::gimp(), &req("return 3"))
            .unwrap()
            .result,
        json!(3)
    );
}

#[test]
fn built_ins_that_never_come_up_for_air_end_in_time_too() {
    let mut e = ScriptEngine::new().unwrap();
    let mut slow = false;
    let tree = "let t = [1]; for (let i = 0; i < 40; i++) t = [t, t];";
    for code in [
        "return JSON.stringify(t).length",
        "return t",
        "return t.flat(Infinity).length",
        "return String(t)",
        "try { JSON.stringify(t) } catch {} return 'went on'",
        "for (;;) try { JSON.stringify(t) } catch {}",
        "return 'x'.repeat(1e8).split('').map(String).sort().reverse().join(',').length",
        "return new Array(4294967295).indexOf(1)",
        "return JSON.parse('[' + '[1],'.repeat(5e7) + '1]').length",
    ] {
        let t = Instant::now();
        let mut r = timed(1000, &format!("{tree} {code}"));
        r.max_heap_bytes = 4 << 30;
        let err = e.run(&mut FakeHost::gimp(), &r).unwrap_err();
        let took = t.elapsed();
        eprintln!("{took:?} {:?} {code}", err.code);
        assert!(
            matches!(err.code, ErrorCode::Timeout | ErrorCode::ResourceLimit),
            "{err:?}"
        );
        slow |= took > Duration::from_secs(4);
        let r = e.run(
            &mut FakeHost::gimp(),
            &req("return JSON.stringify([1, {a: 2}])"),
        );
        assert_eq!(r.unwrap().result, json!("[1,{\"a\":2}]"));
    }
    assert!(!slow);
}

#[test]
fn a_result_too_large_for_the_heap_says_so() {
    let mut e = ScriptEngine::new().unwrap();
    for code in [
        "const s = 'x'.repeat(1 << 20); return Array(2000).fill(s)",
        "const a = []; for (;;) a.push('x'.repeat(1000) + a.length)",
    ] {
        let mut r = req(code);
        r.max_heap_bytes = 128 << 20;
        let err = e.run(&mut FakeHost::gimp(), &r).unwrap_err();
        assert_eq!(err.code, ErrorCode::ResourceLimit, "{err:?}");
        assert!(err.message.contains("heap limit"), "{err:?}");
    }
    let err = e
        .run(&mut FakeHost::gimp(), &req("throw null"))
        .unwrap_err();
    assert_eq!(
        (err.code, err.message.as_str()),
        (ErrorCode::ScriptError, "Uncaught null")
    );
    let err = e.run(&mut FakeHost::gimp(), &req("throw {}")).unwrap_err();
    assert_eq!(err.code, ErrorCode::ScriptError);
}

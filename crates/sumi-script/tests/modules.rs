mod common;
use common::*;
use serde_json::json;
use std::fs;
use sumi_core::sys::symlink;
use sumi_protocol::ErrorCode;
use sumi_script::ScriptEngine;

fn setup() -> (tempfile::TempDir, std::path::PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("root");
    fs::create_dir(&root).unwrap();
    (d, root)
}

fn go(
    e: &mut ScriptEngine,
    root: &std::path::Path,
    code: &str,
) -> sumi_protocol::SumiResult<serde_json::Value> {
    e.run(&mut FakeHost::gimp(), &req_root(code, root))
        .map(|o| o.result)
}

#[test]
fn static_import_from_root_works_with_return() {
    let (_d, root) = setup();
    fs::write(
        root.join("h.js"),
        "export function f(x) { return x * 2 }\nexport const K = 'k';",
    )
    .unwrap();
    let mut e = ScriptEngine::new().unwrap();
    assert_eq!(
        go(
            &mut e,
            &root,
            "import {f, K} from './h.js';\nreturn [f(21), K]"
        )
        .unwrap(),
        json!([42, "k"])
    );
    assert_eq!(
        go(
            &mut e,
            &root,
            "import * as h from './h.js'\nimport def from './d.js' "
        )
        .unwrap_err()
        .code,
        ErrorCode::ScriptError
    );
    fs::write(root.join("d.js"), "export default 5").unwrap();
    assert_eq!(
        go(
            &mut e,
            &root,
            "import def from './d.js'; import * as h from './h.js'; return def + h.f(1)"
        )
        .unwrap(),
        json!(7)
    );
}

#[test]
fn edits_between_runs_are_picked_up_on_the_same_engine() {
    let (_d, root) = setup();
    let mut e = ScriptEngine::new().unwrap();
    fs::write(root.join("h.js"), "export const v = 1").unwrap();
    assert_eq!(
        go(&mut e, &root, "import {v} from './h.js'; return v").unwrap(),
        json!(1)
    );
    fs::write(root.join("h.js"), "export const v = 2").unwrap();
    assert_eq!(
        go(&mut e, &root, "import {v} from './h.js'; return v").unwrap(),
        json!(2)
    );
    fs::write(root.join("h.js"), "export const v = 3").unwrap();
    assert_eq!(
        go(
            &mut e,
            &root,
            "const m = await import('./h.js'); return m.v"
        )
        .unwrap(),
        json!(3)
    );
}

#[test]
fn dynamic_import_and_extension_fallback() {
    let (_d, root) = setup();
    fs::write(root.join("a.js"), "export const a = 'A'").unwrap();
    fs::write(root.join("b.mjs"), "export const b = 'B'").unwrap();
    let mut e = ScriptEngine::new().unwrap();
    assert_eq!(
        go(&mut e, &root, "const [x, y, z] = await Promise.all([import('./a'), import('./b'), import('./a.js')]); return [x.a, y.b, x === z]").unwrap(),
        json!(["A", "B", true])
    );
}

#[test]
fn nested_relative_imports_resolve_against_the_importer() {
    let (_d, root) = setup();
    fs::create_dir_all(root.join("lib/util")).unwrap();
    fs::write(
        root.join("lib/main.js"),
        "import {u} from './util/u.js'; export const m = () => u() + '!'",
    )
    .unwrap();
    fs::write(
        root.join("lib/util/u.js"),
        "import {c} from '../common.js'; export const u = () => 'u' + c",
    )
    .unwrap();
    fs::write(root.join("lib/common.js"), "export const c = 'C'").unwrap();
    let mut e = ScriptEngine::new().unwrap();
    assert_eq!(
        go(&mut e, &root, "import {m} from './lib/main.js'; return m()").unwrap(),
        json!("uC!")
    );
}

#[test]
fn modules_share_one_instance_per_run_and_cannot_call_fs_outside_root() {
    let (d, root) = setup();
    fs::write(d.path().join("secret.txt"), "s").unwrap();
    fs::write(
        root.join("counter.js"),
        "let n = 0; export const inc = () => ++n;",
    )
    .unwrap();
    fs::write(
        root.join("a.js"),
        "import {inc} from './counter.js'; export const a = () => inc()",
    )
    .unwrap();
    fs::write(
        root.join("evil.js"),
        "export const x = fs.read('../secret.txt')",
    )
    .unwrap();
    let mut e = ScriptEngine::new().unwrap();
    assert_eq!(
        go(
            &mut e,
            &root,
            "import {inc} from './counter.js'; import {a} from './a.js'; inc(); a(); return inc()"
        )
        .unwrap(),
        json!(3)
    );
    // New run -> fresh module state.
    assert_eq!(
        go(
            &mut e,
            &root,
            "import {inc} from './counter.js'; return inc()"
        )
        .unwrap(),
        json!(1)
    );
    let err = go(&mut e, &root, "import {x} from './evil.js'; return x").unwrap_err();
    assert_eq!(cause_code(&err), "PERMISSION_DENIED");
}

#[test]
fn bare_specifiers_are_refused() {
    let (_d, root) = setup();
    let mut e = ScriptEngine::new().unwrap();
    for code in [
        "import x from 'lodash'; return 1",
        "import fs2 from 'fs'; return 1",
        "import x from 'node:fs'; return 1",
        "import x from 'https://example.com/x.js'; return 1",
        "import x from 'file:///etc/passwd'; return 1",
        "import x from 'std'; return 1",
        "import x from 'os'; return 1",
        "return await import('lodash')",
        "return await import('data:text/javascript,export default 1')",
    ] {
        let err = go(&mut e, &root, code).unwrap_err();
        assert_eq!(err.code, ErrorCode::ScriptError, "{code}");
    }
    let err = go(&mut e, &root, "import x from 'lodash'; return 1").unwrap_err();
    assert!(err.message.contains("bare specifier"), "{}", err.message);
    assert_eq!(cause_code(&err), "UNSUPPORTED");
    let err = go(&mut e, &root, "import {x} from 'icons.js'; return 1").unwrap_err();
    assert!(err.fix_hint.unwrap().contains("'./icons.js'"));
}

#[test]
fn paths_outside_root_and_module_paths_are_refused() {
    let (d, root) = setup();
    fs::write(d.path().join("outside.js"), "export const o = 'outside'").unwrap();
    fs::create_dir(d.path().join("other")).unwrap();
    fs::write(d.path().join("other/x.js"), "export const x = 1").unwrap();
    symlink(d.path().join("outside.js"), root.join("link.js")).unwrap();
    symlink(d.path().join("other"), root.join("otherlink")).unwrap();
    let abs = d.path().join("outside.js");
    let mut e = ScriptEngine::new().unwrap();
    for code in [
        "import {o} from '../outside.js'; return o".to_string(),
        "import {o} from './../outside.js'; return o".to_string(),
        format!(
            "import {{o}} from {}; return o",
            json!(abs.display().to_string())
        ),
        "import {o} from './link.js'; return o".to_string(),
        "import {x} from './otherlink/x.js'; return x".to_string(),
        "return (await import('../outside.js')).o".to_string(),
        "return (await import('/etc/passwd'))".to_string(),
        "return (await import('./sub/../../outside.js')).o".to_string(),
    ] {
        let err = go(&mut e, &root, &code).unwrap_err();
        assert_eq!(err.code, ErrorCode::ScriptError, "{code}");
        assert!(
            matches!(cause_code(&err).as_str(), "PERMISSION_DENIED" | "NOT_FOUND"),
            "{code}: {err:?}"
        );
        assert!(!err.message.contains("'outside'"));
    }
    let err = go(&mut e, &root, "import {o} from '../outside.js'; return o").unwrap_err();
    assert_eq!(cause_code(&err), "PERMISSION_DENIED");
    // Non-js files are not modules.
    fs::write(root.join("data.txt"), "export const t = 1").unwrap();
    let err = go(&mut e, &root, "import {t} from './data.txt'; return t").unwrap_err();
    assert_eq!(err.code, ErrorCode::ScriptError);
}

#[test]
fn module_paths_are_searched_read_only_after_root() {
    let (d, root) = setup();
    let lib = d.path().join("lib");
    fs::create_dir(&lib).unwrap();
    fs::write(lib.join("shared.js"), "export const s = 'lib'").unwrap();
    fs::write(lib.join("both.js"), "export const w = 'lib'").unwrap();
    fs::write(root.join("both.js"), "export const w = 'root'").unwrap();
    let mut r = req_root(
        "import {s} from './shared.js'; import {w} from './both.js'; return [s, w]",
        &root,
    );
    r.module_paths = vec![lib.clone()];
    let o = ScriptEngine::new()
        .unwrap()
        .run(&mut FakeHost::gimp(), &r)
        .unwrap();
    assert_eq!(o.result, json!(["lib", "root"]));
    // A module path that is a symlink out is also canonicalized, so its target decides.
    // And a module inside module_paths can import its siblings.
    fs::write(
        lib.join("chain.js"),
        "import {s} from './shared.js'; export const c = s + '+chain'",
    )
    .unwrap();
    let mut r = req_root("import {c} from './chain.js'; return c", &root);
    r.module_paths = vec![lib];
    let o = ScriptEngine::new()
        .unwrap()
        .run(&mut FakeHost::gimp(), &r)
        .unwrap();
    assert_eq!(o.result, json!("lib+chain"));
}

#[test]
fn no_root_only_module_paths_work() {
    let (d, _root) = setup();
    let lib = d.path().join("lib");
    fs::create_dir(&lib).unwrap();
    fs::write(lib.join("m.js"), "export const m = 'ok'").unwrap();
    let mut r = req("import {m} from './m.js'; return m");
    r.module_paths = vec![lib.clone()];
    let o = ScriptEngine::new()
        .unwrap()
        .run(&mut FakeHost::gimp(), &r)
        .unwrap();
    assert_eq!(o.result, json!("ok"));
    let r = req("import {m} from './m.js'; return m");
    let e = ScriptEngine::new()
        .unwrap()
        .run(&mut FakeHost::gimp(), &r)
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::ScriptError);
}

#[test]
fn script_file_imports_relative_to_its_own_directory_when_allowed() {
    let (d, root) = setup();
    let scripts = d.path().join("scripts");
    fs::create_dir(&scripts).unwrap();
    fs::write(scripts.join("helper.js"), "export const h = 'helper'").unwrap();
    let mut r = req_root("import {h} from './helper.js'; return h", &root);
    r.filename = scripts.join("main.js").display().to_string();
    // scripts/ is neither root nor a module path: refused.
    let e = ScriptEngine::new()
        .unwrap()
        .run(&mut FakeHost::gimp(), &r)
        .unwrap_err();
    assert_eq!(cause_code(&e), "PERMISSION_DENIED");
    r.module_paths = vec![scripts.clone()];
    let o = ScriptEngine::new()
        .unwrap()
        .run(&mut FakeHost::gimp(), &r)
        .unwrap();
    assert_eq!(o.result, json!("helper"));
}

#[test]
fn errors_in_modules_report_their_file_and_line_without_nonce() {
    let (_d, root) = setup();
    fs::write(
        root.join("bad.js"),
        "export function boom() {\n  throw new Error('inside module');\n}",
    )
    .unwrap();
    let mut e = ScriptEngine::new().unwrap();
    let err = go(&mut e, &root, "import {boom} from './bad.js';\nboom();").unwrap_err();
    let stack = err.details["stack"].as_str().unwrap();
    assert!(stack.contains("bad.js:2"), "{stack}");
    assert!(!stack.contains("?r="), "{stack}");
    assert_eq!(err.details["line"], 2.into_value());
}

trait IntoValue {
    fn into_value(self) -> serde_json::Value;
}
impl IntoValue for i32 {
    fn into_value(self) -> serde_json::Value {
        json!(self)
    }
}

#[test]
fn syntax_error_in_module_is_a_script_error() {
    let (_d, root) = setup();
    fs::write(root.join("syn.js"), "export const = ;").unwrap();
    let mut e = ScriptEngine::new().unwrap();
    let err = go(&mut e, &root, "import {x} from './syn.js'; return 1").unwrap_err();
    assert_eq!(err.code, ErrorCode::ScriptError);
    assert!(err.message.contains("SyntaxError"), "{}", err.message);
}

#[test]
fn missing_export_and_missing_file() {
    let (_d, root) = setup();
    fs::write(root.join("h.js"), "export const a = 1").unwrap();
    let mut e = ScriptEngine::new().unwrap();
    assert_eq!(
        go(&mut e, &root, "import {nope} from './h.js'; return 1")
            .unwrap_err()
            .code,
        ErrorCode::ScriptError
    );
    let err = go(&mut e, &root, "import {a} from './missing.js'; return 1").unwrap_err();
    assert_eq!(cause_code(&err), "NOT_FOUND");
}

#[test]
fn import_like_text_in_strings_and_comments_is_not_hoisted() {
    let (_d, root) = setup();
    let mut e = ScriptEngine::new().unwrap();
    let code = "// import {x} from './nope.js'\nconst s = \"import {y} from './nope2.js'\";\n/* import './nope3.js' */\nconst t = `import './nope4.js' ${1 + 1}`;\nreturn [s.length, t.length]";
    assert_eq!(go(&mut e, &root, code).unwrap(), json!([28, 21]));
}

#[test]
fn module_cache_does_not_grow_without_bound() {
    let (_d, root) = setup();
    fs::write(root.join("h.js"), "export const v = 1").unwrap();
    let mut e = ScriptEngine::new().unwrap();
    for _ in 0..1100 {
        assert_eq!(
            go(&mut e, &root, "import {v} from './h.js'; return v").unwrap(),
            json!(1)
        );
    }
}

#[test]
fn line_numbers_hold_with_hoisted_multiline_imports() {
    let (_d, root) = setup();
    fs::write(root.join("h.js"), "export const a = 1; export const b = 2;").unwrap();
    let mut e = ScriptEngine::new().unwrap();
    let err = go(
        &mut e,
        &root,
        "import {\n  a,\n  b,\n} from './h.js';\n\nthrow new Error(String(a + b));",
    )
    .unwrap_err();
    assert_eq!(err.details["line"], 6.into_value());
}

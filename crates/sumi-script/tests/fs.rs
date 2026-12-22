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
    root: &std::path::Path,
    code: &str,
) -> sumi_protocol::SumiResult<sumi_core::script::ScriptOutcome> {
    ScriptEngine::new()
        .unwrap()
        .run(&mut FakeHost::gimp(), &req_root(code, root))
}

#[test]
fn write_creates_parents_and_read_roundtrips() {
    let (_d, root) = setup();
    let o = go(&root, "fs.write('a/b/c.txt', 'héllo'); return [fs.read('a/b/c.txt'), fs.exists('a/b/c.txt'), fs.exists('a/nope')]").unwrap();
    assert_eq!(o.result, json!(["héllo", true, false]));
    assert_eq!(fs::read_to_string(root.join("a/b/c.txt")).unwrap(), "héllo");
    assert_eq!(o.files_written, vec![canon(&root).join("a/b/c.txt")]);
}

#[test]
fn escapes_are_permission_denied() {
    let (d, root) = setup();
    fs::write(d.path().join("x"), "secret").unwrap();
    fs::write(d.path().join("outside.txt"), "secret").unwrap();
    for code in [
        "fs.read('../x')",
        "fs.read('a/../../x')",
        "fs.write('../pwned', 'x')",
        "fs.read('/etc/passwd')",
        "fs.list('..')",
        "fs.list('/')",
        "fs.exists('../x')",
        "fs.stat('../x')",
        "fs.mkdir('../newdir')",
        "fs.remove('../x')",
        "fs.read_bytes('../x')",
        "fs.write_bytes('../x', new Uint8Array([1]))",
        "fs.read('/proc/self/environ')",
    ] {
        let e = go(&root, code).unwrap_err();
        assert_eq!(e.code, ErrorCode::ScriptError, "{code}: {e}");
        assert_eq!(cause_code(&e), "PERMISSION_DENIED", "{code}: {e}");
    }
    assert_eq!(fs::read_to_string(d.path().join("x")).unwrap(), "secret");
    assert!(!d.path().join("pwned").exists());
    assert!(!d.path().join("newdir").exists());
}

#[test]
fn symlink_escapes_are_refused_for_every_operation() {
    let (d, root) = setup();
    let outside = d.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("secret.txt"), "secret").unwrap();
    symlink(&outside, root.join("dirlink")).unwrap();
    symlink(outside.join("secret.txt"), root.join("filelink")).unwrap();
    symlink(d.path().join("not-yet"), root.join("dangling")).unwrap();
    symlink(d.path().join("not-yet-dir"), root.join("dangdir")).unwrap();
    symlink("..", root.join("up")).unwrap();
    for code in [
        "fs.read('dirlink/secret.txt')",
        "fs.read('filelink')",
        "fs.list('dirlink')",
        "fs.write('dirlink/new.txt', 'x')",
        "fs.write('filelink', 'overwritten')",
        "fs.write('dangling', 'x')",
        "fs.write_bytes('dangling', new Uint8Array([1]))",
        "fs.write('dangdir/x.txt', 'x')",
        "fs.mkdir('dangdir/sub')",
        "fs.mkdir('dangling')",
        "fs.remove('filelink')",
        "fs.remove('dangling')",
        "fs.read('up/outside/secret.txt')",
        "fs.write('up/pwned', 'x')",
        "fs.stat('filelink')",
        "fs.exists('dirlink')",
    ] {
        let e = go(&root, code).unwrap_err();
        assert_eq!(e.code, ErrorCode::ScriptError, "{code}: {e}");
        assert_eq!(cause_code(&e), "PERMISSION_DENIED", "{code}: {e}");
    }
    assert_eq!(
        fs::read_to_string(outside.join("secret.txt")).unwrap(),
        "secret"
    );
    assert!(!outside.join("new.txt").exists());
    assert!(!d.path().join("not-yet").exists());
    assert!(!d.path().join("not-yet-dir").exists());
    assert!(!d.path().join("pwned").exists());
    // The links themselves are untouched.
    assert!(fs::symlink_metadata(root.join("dangling")).is_ok());
}

#[test]
fn symlink_inside_root_to_inside_root_works_for_reads() {
    let (_d, root) = setup();
    fs::write(root.join("real.txt"), "ok").unwrap();
    symlink(root.join("real.txt"), root.join("alias.txt")).unwrap();
    assert_eq!(
        go(&root, "return fs.read('alias.txt')").unwrap().result,
        json!("ok")
    );
}

#[test]
fn no_root_means_every_call_is_denied() {
    for call in [
        "fs.read('a')",
        "fs.read_bytes('a')",
        "fs.write('a','x')",
        "fs.write_bytes('a', new Uint8Array(1))",
        "fs.list('.')",
        "fs.exists('a')",
        "fs.stat('a')",
        "fs.mkdir('a')",
        "fs.remove('a')",
        "fs.read('/etc/passwd')",
    ] {
        let r = run(&mut FakeHost::gimp(), call);
        assert_eq!(cause_code(&r.unwrap_err()), "PERMISSION_DENIED", "{call}");
    }
    let r = run(
        &mut FakeHost::gimp(),
        "try { fs.read('a') } catch (e) { return [e.code, e instanceof Error] }",
    )
    .unwrap();
    assert_eq!(r.result, json!(["PERMISSION_DENIED", true]));
}

#[test]
fn failure_restores_prior_content_and_absence() {
    let (_d, root) = setup();
    fs::write(root.join("keep.txt"), "original").unwrap();
    fs::write(root.join("gone.txt"), "to be removed").unwrap();
    let e = go(
        &root,
        "fs.write('keep.txt', 'changed'); fs.write('keep.txt', 'changed twice'); fs.write('new/deep/f.txt', 'x'); fs.write_bytes('b.bin', new Uint8Array([1,2,3])); fs.remove('gone.txt'); fs.mkdir('emptydir/x'); throw new Error('boom')",
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::ScriptError);
    assert_eq!(
        fs::read_to_string(root.join("keep.txt")).unwrap(),
        "original"
    );
    assert_eq!(
        fs::read_to_string(root.join("gone.txt")).unwrap(),
        "to be removed"
    );
    assert!(!root.join("new").exists());
    assert!(!root.join("b.bin").exists());
    assert!(!root.join("emptydir").exists());
    let restored: Vec<String> =
        serde_json::from_value(e.details["files_restored"].clone()).unwrap();
    let r = canon(&root);
    for f in ["keep.txt", "gone.txt", "new/deep/f.txt", "b.bin"] {
        let p: std::path::PathBuf = f.split('/').collect();
        assert!(
            restored.contains(&r.join(p).display().to_string()),
            "{f} in {restored:?}"
        );
    }
    assert_eq!(
        restored.iter().filter(|p| p.ends_with("keep.txt")).count(),
        1
    );
}

#[test]
fn timeout_and_oom_also_restore_files() {
    let (_d, root) = setup();
    fs::write(root.join("f.txt"), "before").unwrap();
    let mut r = req_root(
        "fs.write('f.txt', 'after'); fs.write('g.txt', 'new'); while (true) {}",
        &root,
    );
    r.timeout = std::time::Duration::from_millis(200);
    let e = ScriptEngine::new()
        .unwrap()
        .run(&mut FakeHost::gimp(), &r)
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::Timeout);
    assert_eq!(fs::read_to_string(root.join("f.txt")).unwrap(), "before");
    assert!(!root.join("g.txt").exists());
    assert_eq!(e.details["files_restored"].as_array().unwrap().len(), 2);

    let mut r = req_root(
        "fs.write('f.txt', 'after'); const a = []; while (true) a.push('x'.repeat(1 << 20))",
        &root,
    );
    r.max_heap_bytes = 64 << 20;
    let e = ScriptEngine::new()
        .unwrap()
        .run(&mut FakeHost::gimp(), &r)
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::ResourceLimit);
    assert_eq!(fs::read_to_string(root.join("f.txt")).unwrap(), "before");
}

#[test]
fn cyclic_result_rolls_files_back_too() {
    let (_d, root) = setup();
    let e = go(
        &root,
        "fs.write('a.txt', 'x'); const o = {}; o.o = o; return o",
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::ScriptError);
    assert!(!root.join("a.txt").exists());
}

#[test]
fn success_keeps_files_and_probe_restores_them() {
    let (_d, root) = setup();
    fs::write(root.join("f.txt"), "before").unwrap();
    let o = go(
        &root,
        "fs.write('f.txt', 'after'); fs.write('n.txt', 'n'); return 1",
    )
    .unwrap();
    assert_eq!(o.files_written.len(), 2);
    assert_eq!(fs::read_to_string(root.join("f.txt")).unwrap(), "after");

    let mut r = req_root(
        "fs.write('f.txt', 'probe'); fs.write('p/q.txt', 'n'); fs.remove('n.txt'); return fs.read('f.txt')",
        &root,
    );
    r.rollback_probe = true;
    let o = ScriptEngine::new()
        .unwrap()
        .run(&mut FakeHost::gimp(), &r)
        .unwrap();
    assert_eq!(o.result, json!("probe"));
    assert_eq!(fs::read_to_string(root.join("f.txt")).unwrap(), "after");
    assert_eq!(fs::read_to_string(root.join("n.txt")).unwrap(), "n");
    assert!(!root.join("p").exists());
}

#[test]
fn caught_fs_errors_do_not_trigger_rollback() {
    let (_d, root) = setup();
    let o = go(
        &root,
        "fs.write('ok.txt','1'); try { fs.read('missing.txt') } catch (e) { return e.code }",
    )
    .unwrap();
    assert_eq!(o.result, json!("NOT_FOUND"));
    assert!(root.join("ok.txt").exists());
}

#[test]
fn read_bytes_offset_length_and_binary_roundtrip() {
    let (_d, root) = setup();
    fs::write(root.join("d.bin"), (0u8..=255).collect::<Vec<_>>()).unwrap();
    let o = go(
        &root,
        "const a = fs.read_bytes('d.bin', {offset: 250}); const b = fs.read_bytes('d.bin', {offset: 10, length: 3}); const c = fs.read_bytes('d.bin'); const z = fs.read_bytes('d.bin', {offset: 1000});
         return {a: Array.from(a), b: Array.from(b), n: c.length, isU8: c instanceof Uint8Array, z: z.length}",
    )
    .unwrap();
    assert_eq!(
        o.result,
        json!({"a":[250,251,252,253,254,255],"b":[10,11,12],"n":256,"isU8":true,"z":0})
    );
    let o = go(&root, "const u = new Uint8Array([0,255,7]); fs.write_bytes('w.bin', u); fs.write_bytes('w2.bin', u.buffer); const big = new Uint8Array(8).map((_, i) => i); fs.write_bytes('w3.bin', big.subarray(2, 5)); return 1").unwrap();
    assert_eq!(o.result, json!(1));
    assert_eq!(fs::read(root.join("w.bin")).unwrap(), vec![0, 255, 7]);
    assert_eq!(fs::read(root.join("w2.bin")).unwrap(), vec![0, 255, 7]);
    assert_eq!(fs::read(root.join("w3.bin")).unwrap(), vec![2, 3, 4]);
}

#[test]
fn list_stat_exists_remove_mkdir() {
    let (_d, root) = setup();
    fs::write(root.join("b.txt"), "12345").unwrap();
    fs::write(root.join("a.txt"), "").unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    let o = go(
        &root,
        "const l = fs.list('.'); const s = fs.stat('b.txt'); const d = fs.stat('sub');
         fs.mkdir('x/y/z'); fs.mkdir('x/y/z'); const had = fs.exists('x/y/z');
         fs.remove('a.txt'); fs.remove('x/y/z');
         return {l, s: {kind: s.kind, bytes: s.bytes, recent: Math.abs(s.mtime_ms - Date.now()) < 60000}, d: d.kind, had, gone: fs.exists('a.txt'), z: fs.exists('x/y/z'), y: fs.exists('x/y')}",
    )
    .unwrap();
    assert_eq!(
        o.result,
        json!({"l":[{"name":"a.txt","kind":"file","bytes":0},{"name":"b.txt","kind":"file","bytes":5},{"name":"sub","kind":"dir","bytes":0}],
               "s":{"kind":"file","bytes":5,"recent":true},"d":"dir","had":true,"gone":false,"z":false,"y":true})
    );
}

#[test]
fn remove_refuses_nonempty_dirs_the_root_and_missing_files() {
    let (_d, root) = setup();
    fs::create_dir(root.join("d")).unwrap();
    fs::write(root.join("d/f"), "x").unwrap();
    assert_eq!(
        cause_code(&go(&root, "fs.remove('d')").unwrap_err()),
        "IO_ERROR"
    );
    assert_eq!(
        cause_code(&go(&root, "fs.remove('.')").unwrap_err()),
        "PERMISSION_DENIED"
    );
    assert_eq!(
        cause_code(&go(&root, "fs.remove('')").unwrap_err()),
        "VALIDATION_ERROR"
    );
    assert_eq!(
        cause_code(&go(&root, "fs.remove('nope')").unwrap_err()),
        "NOT_FOUND"
    );
    assert!(root.join("d/f").exists());
}

#[test]
fn removing_an_empty_dir_is_rolled_back() {
    let (_d, root) = setup();
    fs::create_dir(root.join("keepdir")).unwrap();
    let _ = go(&root, "fs.remove('keepdir'); throw 1").unwrap_err();
    assert!(root.join("keepdir").is_dir());
}

#[test]
fn bad_arguments_are_type_errors() {
    let (_d, root) = setup();
    assert_eq!(
        go(
            &root,
            "try { fs.read(5) } catch (e) { return e instanceof TypeError }"
        )
        .unwrap()
        .result,
        json!(true)
    );
    assert_eq!(
        go(
            &root,
            "try { fs.write('a', 5) } catch (e) { return e instanceof TypeError }"
        )
        .unwrap()
        .result,
        json!(true)
    );
    assert_eq!(
        go(
            &root,
            "try { fs.write_bytes('a', 'str') } catch (e) { return e instanceof TypeError }"
        )
        .unwrap()
        .result,
        json!(true)
    );
    assert_eq!(
        go(
            &root,
            "try { fs.read_bytes('a', {offset: -1}) } catch (e) { return e instanceof TypeError }"
        )
        .unwrap()
        .result,
        json!(true)
    );
    let e = go(&root, "fs.read('a\\u0000b')").unwrap_err();
    assert_eq!(cause_code(&e), "VALIDATION_ERROR");
}

#[test]
fn reading_a_file_bigger_than_half_the_heap_is_refused_before_allocating() {
    let (_d, root) = setup();
    fs::write(root.join("big.bin"), vec![7u8; 4 << 20]).unwrap();
    let mut r = req_root("return fs.read_bytes('big.bin').length", &root);
    r.max_heap_bytes = 4 << 20;
    let e = ScriptEngine::new()
        .unwrap()
        .run(&mut FakeHost::gimp(), &r)
        .unwrap_err();
    assert_eq!(cause_code(&e), "RESOURCE_LIMIT");
    let mut r = req_root(
        "return fs.read_bytes('big.bin', {length: 1024}).length",
        &root,
    );
    r.max_heap_bytes = 4 << 20;
    assert_eq!(
        ScriptEngine::new()
            .unwrap()
            .run(&mut FakeHost::gimp(), &r)
            .unwrap()
            .result,
        json!(1024)
    );
}

#[test]
fn invalid_utf8_text_read_points_at_read_bytes() {
    let (_d, root) = setup();
    fs::write(root.join("b"), [0xff, 0xfe, 0xfd]).unwrap();
    let e = go(&root, "fs.read('b')").unwrap_err();
    assert_eq!(e.code, ErrorCode::ScriptError);
    assert_eq!(e.details["cause"]["code"], "IO_ERROR");
}

#[test]
fn module_paths_are_not_writable_through_fs() {
    let (d, root) = setup();
    let lib = d.path().join("lib");
    fs::create_dir(&lib).unwrap();
    fs::write(lib.join("h.js"), "export const f = 1;").unwrap();
    let mut r = req_root("const a = fs.read('".to_string().as_str(), &root);
    r.code = format!(
        "const t = fs.read({0}); let w = 'no'; try {{ fs.write({0}, 'x') }} catch (e) {{ w = e.code }} return [t, w]",
        json!(lib.join("h.js").display().to_string())
    );
    r.module_paths = vec![lib.clone()];
    let o = ScriptEngine::new()
        .unwrap()
        .run(&mut FakeHost::gimp(), &r)
        .unwrap();
    assert_eq!(
        o.result,
        json!(["export const f = 1;", "PERMISSION_DENIED"])
    );
}

#[test]
fn relative_paths_resolve_against_root_not_cwd() {
    let (_d, root) = setup();
    let o = go(&root, "fs.write('rel.txt', 'x'); return 1").unwrap();
    assert_eq!(o.files_written[0], canon(&root).join("rel.txt"));
    assert!(!std::env::current_dir().unwrap().join("rel.txt").exists());
}

#[test]
fn odd_path_spellings_stay_confined() {
    let (d, root) = setup();
    fs::write(d.path().join("x"), "secret").unwrap();
    fs::create_dir(root.join("a")).unwrap();
    fs::write(root.join("a/f.txt"), "in").unwrap();
    for ok in [
        "a/f.txt",
        "./a/f.txt",
        "a//f.txt",
        "a/./f.txt",
        "a/../a/f.txt",
        "a/f.txt/../f.txt",
    ] {
        let o =
            go(&root, &format!("return fs.read({ok:?})")).unwrap_or_else(|e| panic!("{ok}: {e}"));
        assert_eq!(o.result, json!("in"), "{ok}");
    }
    let abs_in = canon(&root).join("a/f.txt");
    assert_eq!(
        go(
            &root,
            &format!("return fs.read({:?})", abs_in.display().to_string())
        )
        .unwrap()
        .result,
        json!("in")
    );
    for bad in [
        "a/../../x",
        "a/../..//x",
        "./../x",
        "a/f.txt/../../../x",
        "..",
        "../root/../x",
        "//etc/passwd",
        "a/\\u0000",
        "~/x",
        "$HOME/x",
    ] {
        let r = go(&root, &format!("return fs.read({bad:?})"));
        let e = r.unwrap_err();
        assert!(
            matches!(
                cause_code(&e).as_str(),
                "PERMISSION_DENIED" | "NOT_FOUND" | "VALIDATION_ERROR"
            ),
            "{bad}: {e}"
        );
        assert!(!e.message.contains("secret"));
    }
    // Writing to the root itself or a directory is an error, never a clobber.
    assert!(go(&root, "fs.write('.', 'x')").is_err());
    assert!(go(&root, "fs.write('a', 'x')").is_err());
    assert!(root.join("a/f.txt").exists());
}

#[test]
fn no_path_in_the_error_leaks_file_contents_and_denied_means_denied_even_if_missing() {
    let (_d, root) = setup();
    let e = go(&root, "fs.read('/nonexistent/very/deep/path')").unwrap_err();
    assert_eq!(cause_code(&e), "PERMISSION_DENIED");
    let e = go(&root, "fs.exists('/etc/shadow')").unwrap_err();
    assert_eq!(cause_code(&e), "PERMISSION_DENIED");
}

#[test]
fn data_uri_embeds_images_by_their_content() {
    let (_d, root) = setup();
    let png: Vec<u8> = b"\x89PNG\r\n\x1a\n"
        .iter()
        .copied()
        .chain((0..20_000u32).map(|i| (i * 7) as u8))
        .collect();
    fs::write(root.join("a.dat"), &png).unwrap();
    fs::write(root.join("t.png"), "not an image").unwrap();
    let o = go(
        &root,
        "const u = fs.data_uri('a.dat'); const [head, data] = u.split(','); const s = atob(data);
         let same = s.length === 20008; fs.read_bytes('a.dat').forEach((v, i) => { same = same && s.charCodeAt(i) === v });
         let no; try { fs.data_uri('t.png') } catch (e) { no = e.code + ' ' + e.message }
         return {head, same, no}",
    )
    .unwrap();
    assert_eq!(o.result["head"], "data:image/png;base64");
    assert_eq!(o.result["same"], true);
    let no = o.result["no"].as_str().unwrap();
    assert!(
        no.starts_with("VALIDATION_ERROR t.png is not a PNG"),
        "{no}"
    );
}

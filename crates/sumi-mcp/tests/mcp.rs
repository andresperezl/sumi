use base64::Engine;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use sumi_core::runtime::RuntimeLayout;
use sumi_daemon::testing::serve_fake;
use sumi_mcp::{McpArgs, McpServer};
use sumi_protocol::{Request, SumiError};

fn server(rt: &RuntimeLayout, default_session: Option<&str>, no_schema: bool) -> McpServer {
    McpServer::new(McpArgs {
        runtime: rt.clone(),
        default_session: default_session.map(str::to_string),
        no_output_schema: no_schema,
    })
}

fn rpc(s: &mut McpServer, method: &str, params: Value) -> Value {
    s.handle(json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
        .expect("reply")
}

fn call(s: &mut McpServer, name: &str, args: Value) -> Value {
    rpc(s, "tools/call", json!({"name": name, "arguments": args}))["result"].clone()
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    let mut body = kind.to_vec();
    body.extend(data);
    out.extend(&body);
    out.extend(crc32(&body).to_be_bytes());
}

/// Gray 8-bit PNG with stored (uncompressed) deflate blocks.
fn write_png(path: &std::path::Path, w: u32, h: u32) {
    write_png_with(path, w, h, |x, y| ((x + y) % 251) as u8);
}

/// Smooth tones with a little grain, as in a photograph.
fn photo(x: u32, y: u32) -> u8 {
    let (fx, fy) = (x as f64, y as f64);
    let grain = (x.wrapping_mul(7919) ^ y.wrapping_mul(104_729)) % 9;
    (110.0 + 50.0 * (fx / 37.0).sin() + 40.0 * (fy / 23.0 + fx / 91.0).cos() + grain as f64) as u8
}

fn write_png_with(path: &std::path::Path, w: u32, h: u32, f: impl Fn(u32, u32) -> u8) {
    let mut raw = vec![];
    for y in 0..h {
        raw.push(0);
        raw.extend((0..w).map(|x| f(x, y)));
    }
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, b) in blocks.iter().enumerate() {
        z.push((i + 1 == blocks.len()) as u8);
        z.extend((b.len() as u16).to_le_bytes());
        z.extend((!(b.len() as u16)).to_le_bytes());
        z.extend(*b);
    }
    let (mut a, mut bb) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65521;
        bb = (bb + a) % 65521;
    }
    z.extend(((bb << 16) | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = vec![];
    ihdr.extend(w.to_be_bytes());
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 0, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    std::fs::write(path, out).unwrap();
}

fn png_dims(b64: &str) -> (u32, u32) {
    let b = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .unwrap();
    assert_eq!(&b[1..4], b"PNG");
    (
        u32::from_be_bytes(b[16..20].try_into().unwrap()),
        u32::from_be_bytes(b[20..24].try_into().unwrap()),
    )
}

fn downscale_available(png: &std::path::Path) -> bool {
    let tmp = png.with_extension("probe.png");
    let r = sumi_imaging::downscale_png(png, &tmp, 768);
    let _ = std::fs::remove_file(tmp);
    r.expect("downscale_png");
    true
}

#[test]
fn initialize_and_protocol_errors() {
    let rt = RuntimeLayout::new(tempfile::tempdir().unwrap().path());
    let mut s = server(&rt, None, false);
    let r = rpc(
        &mut s,
        "initialize",
        json!({"protocolVersion": "2025-03-26", "capabilities": {}}),
    );
    let res = &r["result"];
    assert_eq!(res["serverInfo"]["name"], "sumi");
    assert!(res["capabilities"]["tools"].is_object());
    assert_eq!(res["protocolVersion"], "2025-03-26");
    let ins = res["instructions"].as_str().unwrap();
    assert!(!ins.is_empty() && ins.len() <= 2048, "{}", ins.len());

    assert!(
        s.handle(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .is_none()
    );
    let r = rpc(&mut s, "nope/nothing", json!({}));
    assert_eq!(r["error"]["code"], -32601);
    assert_eq!(rpc(&mut s, "ping", json!({}))["result"], json!({}));
    let r = rpc(&mut s, "tools/call", json!({"name": "no_such_tool"}));
    assert_eq!(r["error"]["code"], -32602);
}

#[test]
fn tools_list_shape_and_size() {
    let rt = RuntimeLayout::new(tempfile::tempdir().unwrap().path());
    let mut s = server(&rt, None, false);
    let r = rpc(&mut s, "tools/list", json!({}));
    let tools = r["result"]["tools"].as_array().unwrap();
    let reg = sumi_spec::Registry::global();
    let mut want: Vec<String> = reg.mcp_tools().map(|c| c.mcp_tool_name()).collect();
    want.push("sumi_exec".into());
    want.push("sumi_describe".into());
    let mut got: Vec<String> = tools
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    want.sort();
    got.sort();
    assert_eq!(got, want);
    for t in tools {
        let name = t["name"].as_str().unwrap();
        assert_eq!(t["inputSchema"]["type"], "object", "{name}");
        if let Some(spec) = reg.get_by_mcp_name(name) {
            assert!(t["outputSchema"].is_object(), "{name}");
            if spec.scope != sumi_spec::Scope::Local {
                assert_eq!(
                    t["inputSchema"]["properties"]["session"]["type"], "string",
                    "{name}"
                );
                for k in spec.param_names() {
                    assert!(
                        t["inputSchema"]["properties"].get(k).is_some(),
                        "{name}.{k}"
                    );
                }
            }
        }
    }
    let size = serde_json::to_string(&r["result"]).unwrap().len();
    eprintln!("tools/list: {} tools, {size} bytes", tools.len());
    assert!(size < 40_000, "tools/list is {size} bytes");

    let mut s2 = server(&rt, None, true);
    let r2 = rpc(&mut s2, "tools/list", json!({}));
    for t in r2["result"]["tools"].as_array().unwrap() {
        assert!(t.get("outputSchema").is_none());
    }
    eprintln!(
        "tools/list without outputSchema: {} bytes",
        serde_json::to_string(&r2["result"]).unwrap().len()
    );
}

type Seen = Arc<Mutex<Vec<Request>>>;

fn fake(
    rt: &RuntimeLayout,
    session: &str,
    png: std::path::PathBuf,
) -> (Seen, std::thread::JoinHandle<()>) {
    let seen: Seen = Arc::default();
    let s2 = seen.clone();
    let h = serve_fake(rt, session, move |req| {
        s2.lock().unwrap().push(req.clone());
        match req.cmd.as_str() {
            "render.preview" => Ok(json!({
                "path": png, "width": 2000, "height": 1000,
                "stats": {}, "reference": {"path": png}
            })),
            "script.run" => Ok(json!({
                "result": 1, "logs": [], "round": 1, "mutated": true, "elapsed_ms": 1.0,
                "previews": ["/nonexistent/first.png", png],
                "post": {"preview": {"path": png, "reference": {"path": png}}},
            })),
            "gimp.layer.new" => Ok(json!({"name": "x"})),
            "session.info" => {
                Err(SumiError::invalid_state("no document open").with_hint("Run session.open"))
            }
            "session.close" => Ok(json!({"closed": true})),
            other => Err(SumiError::unknown_command(other)),
        }
    });
    (seen, h)
}

fn text(r: &Value) -> String {
    r["content"][0]["text"].as_str().unwrap().to_string()
}

fn images(r: &Value) -> Vec<&Value> {
    r["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["type"] == "image")
        .collect()
}

#[test]
fn tools_call_success_error_session_and_paths() {
    let dir = tempfile::tempdir().unwrap();
    let rt = RuntimeLayout::new(dir.path());
    let png = dir.path().join("big.png");
    write_png(&png, 40, 20);
    let (seen, h) = fake(&rt, "t", png);
    let mut s = server(&rt, None, false);

    let r = call(
        &mut s,
        "gimp_layer_new",
        json!({"session": "t", "name": "x"}),
    );
    assert!(r.get("isError").is_none());
    assert_eq!(r["structuredContent"]["name"], "x");
    assert_eq!(
        serde_json::from_str::<Value>(&text(&r)).unwrap()["name"],
        "x"
    );
    let req = seen.lock().unwrap().last().unwrap().clone();
    assert_eq!(
        req.params,
        json!({"name": "x"}),
        "session must not be forwarded"
    );

    let r = call(&mut s, "session_info", json!({"session": "t"}));
    assert_eq!(r["isError"], true);
    let t = text(&r);
    assert!(
        t.starts_with("INVALID_STATE: no document open\nfix: Run session.open"),
        "{t}"
    );
    assert!(r.get("structuredContent").is_none());
    let full: Value = serde_json::from_str(r["content"][1]["text"].as_str().unwrap()).unwrap();
    assert_eq!(full["error"]["code"], "INVALID_STATE");

    let r = call(&mut s, "session_info", json!({}));
    assert_eq!(r["isError"], true);
    assert!(text(&r).contains("session"), "{}", text(&r));

    let mut s2 = server(&rt, Some("t"), false);
    let r = call(&mut s2, "gimp_layer_new", json!({"name": "y"}));
    assert!(r.get("isError").is_none(), "{r}");

    let r = call(
        &mut s2,
        "sumi_exec",
        json!({"command": "gimp.layer.new", "params": {"name": "z"}}),
    );
    assert!(r.get("isError").is_none(), "{r}");
    let r = call(&mut s2, "sumi_exec", json!({"command": "gimp.layer.nwe"}));
    assert_eq!(r["isError"], true);
    assert!(
        text(&r).contains("UNKNOWN_COMMAND") && text(&r).contains("gimp.layer.new"),
        "{}",
        text(&r)
    );

    let _ = call(&mut s2, "session_open", json!({"path": "rel/photo.jpg"}));
    let cwd = std::env::current_dir().unwrap();
    let req = seen.lock().unwrap().last().unwrap().clone();
    assert_eq!(req.cmd, "session.open");
    assert_eq!(
        req.params["path"],
        cwd.join("rel/photo.jpg").to_string_lossy().as_ref()
    );

    call(&mut s2, "session_close", json!({}));
    h.join().unwrap();
}

#[test]
fn image_attachment() {
    let dir = tempfile::tempdir().unwrap();
    let rt = RuntimeLayout::new(dir.path());
    let png = dir.path().join("big.png");
    // Flat colours, like a drawing: these stay PNG.
    write_png_with(&png, 2000, 1000, |x, y| {
        ((x / 100 + y / 100) % 2 * 200) as u8
    });
    let can_scale = downscale_available(&png);
    let (seen, h) = fake(&rt, "t", png);
    let mut s = server(&rt, Some("t"), false);

    let r = call(&mut s, "render_preview", json!({}));
    assert!(r.get("isError").is_none(), "{r}");
    let imgs = images(&r);
    if can_scale {
        assert_eq!(imgs.len(), 1);
        assert_eq!(imgs[0]["mimeType"], "image/png");
        let (w, hh) = png_dims(imgs[0]["data"].as_str().unwrap());
        assert!(w <= 768 && hh <= 384, "{w}x{hh}");
    }
    assert!(
        seen.lock()
            .unwrap()
            .last()
            .unwrap()
            .params
            .get("attach")
            .is_none()
    );

    let r = call(&mut s, "render_preview", json!({"attach": "none"}));
    assert!(images(&r).is_empty());
    assert!(
        seen.lock()
            .unwrap()
            .last()
            .unwrap()
            .params
            .get("attach")
            .is_none()
    );

    let r = call(
        &mut s,
        "render_preview",
        json!({"attach": "full", "reference": "/x.png"}),
    );
    if can_scale {
        assert_eq!(images(&r).len(), 2);
        let dims = png_dims(images(&r)[0]["data"].as_str().unwrap());
        assert_eq!(dims, (2000, 1000), "full is not scaled down to 768");
    }

    let r = call(
        &mut s,
        "script_run",
        json!({"code": "1", "post": {"preview": {}}}),
    );
    assert!(r.get("isError").is_none(), "{r}");
    if can_scale {
        assert_eq!(images(&r).len(), 1, "last of previews only");
    }
    let r = call(
        &mut s,
        "script_run",
        json!({"code": "1", "post": {"preview": {"attach": "none"}}}),
    );
    assert!(images(&r).is_empty());
    assert_eq!(
        seen.lock().unwrap().last().unwrap().params["post"]["preview"],
        json!({})
    );

    call(&mut s, "session_close", json!({}));
    h.join().unwrap();
}

#[test]
fn photographs_are_attached_as_jpeg_and_full_views_as_png() {
    let dir = tempfile::tempdir().unwrap();
    let rt = RuntimeLayout::new(dir.path());
    let png = dir.path().join("photo.png");
    write_png_with(&png, 1200, 800, photo);
    let (_, h) = fake(&rt, "t", png);
    let mut s = server(&rt, Some("t"), false);
    let r = call(&mut s, "render_preview", json!({}));
    let small = images(&r)[0].clone();
    assert_eq!(small["mimeType"], "image/jpeg");
    let r = call(&mut s, "render_preview", json!({"attach": "full"}));
    let full = images(&r)[0].clone();
    assert_eq!(full["mimeType"], "image/png");
    let len = |v: &Value| v["data"].as_str().unwrap().len();
    // Full is also four times the pixels; the JPEG still has to be far smaller than that alone explains.
    assert!(
        len(&small) * 8 < len(&full),
        "{} {}",
        len(&small),
        len(&full)
    );
    call(&mut s, "session_close", json!({}));
    h.join().unwrap();
}

#[test]
fn the_callers_labels_reach_the_daemon_and_history_needs_none() {
    let dir = tempfile::tempdir().unwrap();
    let rt = RuntimeLayout::new(dir.path());
    let (seen, h) = fake(&rt, "a", dir.path().join("p.png"));
    let mut s = server(&rt, Some("a"), false);
    let meta = json!({"com.example/chat": "c-17", "progressToken": "7", "com.example/depth": 2});
    let layer = json!({"command": "gimp.layer.new", "params": {}});
    let p = json!({"name": "sumi_exec", "arguments": layer, "_meta": meta});
    rpc(&mut s, "tools/call", p);
    call(&mut s, "sumi_exec", layer);
    let origins: Vec<_> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|r| json!(r.origin))
        .collect();
    assert_eq!(origins, [json!({"com.example/chat": "c-17"}), Value::Null]);

    std::fs::create_dir(rt.history_dir("a")).unwrap();
    let look = |s: &mut McpServer, command: &str| call(s, "sumi_exec", json!({"command": command}));
    let r = look(&mut s, "session.history");
    assert_eq!(
        r["structuredContent"],
        json!({"seq": 0, "changes": [], "more": false})
    );
    assert_eq!(look(&mut s, "session.watch")["isError"], true);
    assert_eq!(seen.lock().unwrap().len(), 2);
    call(&mut s, "session_close", json!({}));
    h.join().unwrap();
}

#[test]
fn lookups_need_no_session() {
    let dir = tempfile::tempdir().unwrap();
    let rt = RuntimeLayout::new(dir.path());
    let seen: Seen = Arc::default();
    let s2 = seen.clone();
    let h = serve_fake(&rt, "lookup-inkscape", move |req| {
        s2.lock().unwrap().push(req.clone());
        match req.cmd.as_str() {
            "inkscape.font.list" => Ok(json!({"families": []})),
            "session.close" => Ok(json!({"closed": true})),
            other => Err(SumiError::unknown_command(other)),
        }
    });
    let mut s = server(&rt, None, false);
    let r = call(
        &mut s,
        "sumi_exec",
        json!({"command": "inkscape.font.list", "params": {"query": "Montserrat"}}),
    );
    assert!(r.get("isError").is_none(), "{r}");
    let r = call(&mut s, "session_info", json!({}));
    assert_eq!(
        r["isError"], true,
        "a command that needs a document still needs a session"
    );
    call(
        &mut s,
        "session_close",
        json!({"session": "lookup-inkscape"}),
    );
    h.join().unwrap();
    assert_eq!(seen.lock().unwrap()[0].cmd, "inkscape.font.list");
}

#[test]
fn describe_tool() {
    let rt = RuntimeLayout::new(tempfile::tempdir().unwrap().path());
    let mut s = server(&rt, None, false);
    let mut t = |args: Value| {
        let r = call(&mut s, "sumi_describe", args);
        assert!(r.get("isError").is_none(), "{r}");
        text(&r)
    };
    let short = t(json!({"command": "gimp.layer.new"}));
    assert!(short.contains("gimp.layer.new"));
    let full = t(json!({"command": "gimp.layer.new", "full": true}));
    assert!(full.len() > short.len());

    assert!(t(json!({"topic": "Model"})).contains("Model"));
    assert!(!t(json!({"query": "blur"})).is_empty());
    assert!(t(json!({})).contains("Guide topics"));
    let r = call(
        &mut s,
        "sumi_describe",
        json!({"command": "gimp.select.polygon", "full": true}),
    );
    let schema = &r["structuredContent"];
    assert!(
        schema["params"]["properties"].is_object(),
        "a typed object, not a string: {r}"
    );
    assert!(
        !schema["description"]
            .as_str()
            .unwrap_or_default()
            .is_empty(),
        "{schema}"
    );
}

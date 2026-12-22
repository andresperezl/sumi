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
        no_card: false,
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

#[test]
fn the_card_is_offered_only_to_clients_that_draw_it() {
    let rt = RuntimeLayout::new(tempfile::tempdir().unwrap().path());
    let plain =
        |s: &mut McpServer| rpc(s, "initialize", json!({"capabilities": {}}))["result"].clone();
    let mut s = server(&rt, None, false);
    let before = (plain(&mut s), rpc(&mut s, "tools/list", json!({})));
    let ui = json!({"capabilities": {"extensions": {"io.modelcontextprotocol/ui":
        {"mimeTypes": ["text/html;profile=mcp-app"]}}}});
    let r = rpc(&mut s, "initialize", ui)["result"].clone();
    assert!(r["capabilities"]["resources"].is_object());
    assert!(r["capabilities"]["extensions"]["io.modelcontextprotocol/ui"].is_object());
    let tools = rpc(&mut s, "tools/list", json!({}))["result"]["tools"].clone();
    let get = |n: &str| {
        tools
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == n)
            .cloned()
    };
    assert_eq!(
        get("session_open").unwrap()["_meta"]["ui"]["resourceUri"],
        "ui://sumi/card.html"
    );
    assert_eq!(
        get("session_card").unwrap()["_meta"]["ui"]["visibility"],
        json!(["app"])
    );
    let html = rpc(
        &mut s,
        "resources/read",
        json!({"uri": "ui://sumi/card.html"}),
    );
    let c = &html["result"]["contents"][0];
    assert_eq!(c["mimeType"], "text/html;profile=mcp-app");
    assert!(c["text"].as_str().unwrap().len() < 24_000);
    let after = (plain(&mut s), rpc(&mut s, "tools/list", json!({})));
    assert_eq!(before, after, "unchanged for clients without the extension");
    assert_eq!(
        rpc(
            &mut s,
            "resources/read",
            json!({"uri": "ui://sumi/card.html"})
        )["error"]["code"],
        -32601
    );
}

#[test]
fn a_card_of_an_unknown_session_says_so() {
    let rt = RuntimeLayout::new(tempfile::tempdir().unwrap().path());
    let mut s = server(&rt, None, false);
    let ui = json!({"capabilities": {"extensions": {"io.modelcontextprotocol/ui":
        {"mimeTypes": ["text/html;profile=mcp-app"]}}}});
    rpc(&mut s, "initialize", ui);
    let r = call(&mut s, "session_card", json!({"session": "nobody"}));
    assert_eq!(r["isError"], true);
    assert!(
        r["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("no session")
    );
}

const UI: &str = "io.modelcontextprotocol/ui";

fn ui_init() -> Value {
    json!({"capabilities": {"extensions": {UI: {"mimeTypes": ["text/html;profile=mcp-app"]}}}})
}

#[test]
fn no_card_keeps_it_off_for_a_client_that_draws_it() {
    let rt = RuntimeLayout::new(tempfile::tempdir().unwrap().path());
    let mut plain = server(&rt, None, false);
    let want = (
        rpc(&mut plain, "initialize", json!({"capabilities": {}}))["result"].clone(),
        rpc(&mut plain, "tools/list", json!({})),
    );
    let mut s = McpServer::new(McpArgs {
        runtime: rt.clone(),
        default_session: None,
        no_output_schema: false,
        no_card: true,
    });
    let got = (
        rpc(&mut s, "initialize", ui_init())["result"].clone(),
        rpc(&mut s, "tools/list", json!({})),
    );
    assert_eq!(want, got);
    let r = rpc(
        &mut s,
        "tools/call",
        json!({"name": "session_card", "arguments": {"session": "t"}}),
    );
    assert!(
        r["error"].is_object() || r["result"]["isError"] == true,
        "{r}"
    );
}

/// A real daemon with the pretended backend, for one session.
struct Card {
    name: &'static str,
    dir: tempfile::TempDir,
    rt: RuntimeLayout,
    factory: sumi_core::mock::MockFactory,
    daemon: Option<std::thread::JoinHandle<sumi_core::SumiResult<()>>>,
}

impl Card {
    fn start(name: &'static str) -> Card {
        let dir = tempfile::tempdir().unwrap();
        let rt = RuntimeLayout::new(dir.path());
        let factory = sumi_core::mock::MockFactory::default();
        let mut a = sumi_daemon::DaemonArgs::new(rt.clone(), name);
        a.idle_timeout = std::time::Duration::ZERO;
        let daemon = Some(sumi_daemon::testing::spawn_in_thread(
            a,
            Arc::new(factory.clone()),
        ));
        Card {
            name,
            dir,
            rt,
            factory,
            daemon,
        }
    }

    fn server(&self) -> McpServer {
        let mut s = server(&self.rt, Some(self.name), false);
        rpc(&mut s, "initialize", ui_init());
        s
    }

    /// A round whose result is previewed whole, which gives the change its picture.
    fn round(&self, s: &mut McpServer, name: &str) {
        let code = format!("gimp.layer.new({{name:'{name}'}})");
        let r = call(
            s,
            "script_run",
            json!({"code": code, "post": {"preview": {}}}),
        );
        assert_ne!(r["isError"], true, "{r}");
        self.settle();
    }

    /// The daemon answers first and records the change and its picture after, before it serves
    /// the next request: after a ping, the history holds everything asked so far.
    fn settle(&self) {
        let mut o = sumi_daemon::client::ConnectOptions::new(self.rt.clone(), self.name);
        o.spawn = false;
        sumi_daemon::client::Client::connect(&o)
            .unwrap()
            .call("session.ping", json!({}))
            .unwrap();
    }

    fn stop(mut self, s: &mut McpServer) {
        call(s, "session_close", json!({}));
        self.daemon.take().unwrap().join().unwrap().unwrap();
        drop(self.dir);
    }
}

fn card_of(r: &Value) -> Value {
    r["_meta"]["io.github.andresperezl.sumi/card"].clone()
}

fn image(r: &Value) -> Option<String> {
    r["content"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["type"] == "image")
        .map(|c| c["data"].as_str().unwrap().to_string())
}

#[test]
fn a_card_follows_its_session_and_steps_back() {
    let h = Card::start("follow");
    let mut s = h.server();
    let opened = call(
        &mut s,
        "session_new",
        json!({"backend": "gimp", "width": 2, "height": 2}),
    );
    let id = card_of(&opened);
    assert_eq!(id["session"], "follow");
    h.round(&mut s, "a");
    h.round(&mut s, "b");
    let ask = |s: &mut McpServer, extra: Value| {
        let mut a = json!({"session": "follow", "card": id["card"]});
        a.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        h.settle();
        call(s, "session_card", a)
    };

    let before = h.factory.control.lock().unwrap().calls.len();
    let r = ask(&mut s, json!({}));
    let st = &r["structuredContent"];
    assert_eq!(st["state"], "running");
    assert_eq!(st["superseded"], false);
    let seqs: Vec<u64> = st["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["seq"].as_u64().unwrap())
        .collect();
    assert_eq!(seqs, [1, 2, 3]);
    assert_eq!(st["changes"][2]["picture"], true);
    assert!(!st.to_string().contains("path"), "{st}");
    assert_eq!(st["picture"], 3);
    assert!(image(&r).is_some());

    // The picture it shows is not sent again; new changes come after `after`.
    let r = ask(&mut s, json!({"after": 3, "shown": 3}));
    assert!(image(&r).is_none());
    assert_eq!(r["structuredContent"]["changes"], json!([]));
    let calls = h.factory.control.lock().unwrap().calls.clone();
    assert_eq!(
        calls.len(),
        before,
        "the card reached the session: {calls:?}"
    );
    h.round(&mut s, "c");
    let r = ask(&mut s, json!({"after": 3, "shown": 3}));
    assert_eq!(r["structuredContent"]["changes"][0]["seq"], 4);
    assert_eq!(r["structuredContent"]["picture"], 4);

    // Stepping back: the picture of that change, or of the nearest one before it.
    let r = ask(&mut s, json!({"frame": 2}));
    assert_eq!(r["structuredContent"]["picture"], 2);
    assert!(image(&r).is_some());
    let r = ask(&mut s, json!({"frame": 1}));
    assert_eq!(r["structuredContent"]["picture"], Value::Null);
    assert!(image(&r).is_none());
    let r = ask(&mut s, json!({"before": 3}));
    assert_eq!(
        r["structuredContent"]["changes"].as_array().unwrap().len(),
        2
    );
    assert!(image(&r).is_none());

    // A newer card for the session: the old one learns of it.
    let newer = card_of(&call(
        &mut s,
        "session_open",
        json!({"path": h.dir.path().join("nope.xcf")}),
    ));
    assert_eq!(newer, Value::Null, "a failed open gets no card");
    let again = card_of(&call(
        &mut s,
        "session_new",
        json!({"backend": "gimp", "width": 2, "height": 2}),
    ));
    assert!(again["card"].as_u64() > id["card"].as_u64());
    assert_eq!(
        ask(&mut s, json!({}))["structuredContent"]["superseded"],
        true
    );
    h.stop(&mut s);
}

#[test]
fn a_new_document_shows_none_of_the_old_ones_pictures() {
    let h = Card::start("replaced");
    let mut s = h.server();
    let new = json!({"backend": "gimp", "width": 2, "height": 2});
    call(&mut s, "session_new", new.clone());
    h.round(&mut s, "a");
    let id = card_of(&call(&mut s, "session_new", new));
    let ask = |s: &mut McpServer, extra: Value| {
        let mut a = json!({"session": "replaced", "card": id["card"]});
        a.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        h.settle();
        call(s, "session_card", a)
    };
    let r = ask(&mut s, json!({"frame": 3}));
    assert_eq!(r["structuredContent"]["picture"], Value::Null, "{r}");
    assert!(image(&r).is_none());
    let r = ask(&mut s, json!({}));
    assert_eq!(r["structuredContent"]["picture"], Value::Null, "{r}");
    assert!(image(&r).is_none());
    let r = ask(&mut s, json!({"frame": 2}));
    assert_eq!(r["structuredContent"]["picture"], 2);
    h.stop(&mut s);
}

#[test]
fn a_large_picture_is_made_small_enough() {
    let h = Card::start("large");
    let mut s = h.server();
    call(
        &mut s,
        "session_new",
        json!({"backend": "gimp", "width": 2, "height": 2}),
    );
    h.round(&mut s, "a");
    let frames = h.rt.history_dir("large");
    let png = std::fs::read_dir(&frames)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == "png"))
        .unwrap();
    write_png_with(&png, 3000, 2000, photo);
    let r = call(&mut s, "session_card", json!({"session": "large"}));
    let data = image(&r).unwrap();
    assert!(data.len() <= 100_000, "{}", data.len());
    h.stop(&mut s);
}

/// Lines written by `serve`, one at a time.
#[derive(Clone)]
struct Lines(std::sync::mpsc::Sender<Value>, Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Lines {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let mut buf = self.1.lock().unwrap();
        buf.extend_from_slice(b);
        while let Some(i) = buf.iter().position(|c| *c == b'\n') {
            let line: Vec<u8> = buf.drain(..=i).collect();
            let _ = self
                .0
                .send(serde_json::from_slice(&line).expect("one whole line"));
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn the_card_is_answered_while_a_round_runs() {
    use std::io::Write;
    let h = Card::start("busy");
    let (rx_in, mut tx_in) = std::io::pipe().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let args = McpArgs {
        runtime: h.rt.clone(),
        default_session: Some("busy".into()),
        no_output_schema: false,
        no_card: false,
    };
    let out = Lines(tx, Arc::default());
    let served = std::thread::spawn(move || {
        sumi_mcp::serve(args, std::io::BufReader::new(rx_in), out).unwrap()
    });
    let mut send = |id: u64, method: &str, params: Value| {
        let m = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(tx_in, "{m}").unwrap();
    };
    let next = || rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
    send(1, "initialize", ui_init());
    assert_eq!(next()["id"], 1);
    let tool = |name: &str, a: Value| json!({"name": name, "arguments": a});
    send(
        2,
        "tools/call",
        tool(
            "session_new",
            json!({"backend": "gimp", "width": 2, "height": 2}),
        ),
    );
    assert_eq!(next()["id"], 2);
    h.factory.control.lock().unwrap().delay_next_call_ms = 2000;
    let started = std::time::Instant::now();
    send(
        3,
        "tools/call",
        tool(
            "script_run",
            json!({"code": "gimp.layer.new({name:'slow'})"}),
        ),
    );
    std::thread::sleep(std::time::Duration::from_millis(200));
    send(
        4,
        "tools/call",
        tool("session_card", json!({"session": "busy"})),
    );
    let first = next();
    assert_eq!(first["id"], 4, "{first}");
    assert!(started.elapsed() < std::time::Duration::from_millis(1500));
    assert_eq!(first["result"]["structuredContent"]["state"], "running");
    assert_eq!(next()["id"], 3);
    send(5, "tools/call", tool("session_close", json!({})));
    assert_eq!(next()["id"], 5);
    drop(send);
    drop(tx_in);
    served.join().unwrap();
    let mut h = h;
    h.daemon.take().unwrap().join().unwrap().unwrap();
}

#[test]
#[cfg_attr(
    not(sumi_node),
    ignore = "needs node on PATH: runs the card's own script"
)]
fn the_cards_script() {
    let out = std::process::Command::new("node")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/card_view.mjs"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

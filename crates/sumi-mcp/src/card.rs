//! The live card (docs/live-card.md): an MCP Apps view on `session_new` and `session_open`, fed
//! by `session_card`, which reads `history/` and never reaches a session as a command.

use base64::Engine;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use sumi_core::runtime::RuntimeLayout;
use sumi_protocol::{SumiError, SumiResult};

pub const EXTENSION: &str = "io.modelcontextprotocol/ui";
pub const MIME: &str = "text/html;profile=mcp-app";
pub const URI: &str = "ui://sumi/card.html";
pub const TOOL: &str = "session_card";
pub const META_KEY: &str = "io.github.andresperezl.sumi/card";
pub const VIEW: &str = include_str!("card.html");

/// Characters of base64 a picture may take.
const MAX_PICTURE: usize = 100_000;
/// The longest side a picture is sent at.
const PICTURE_SIDE: u32 = 768;
/// How long a session is watched after the last poll of any of its cards.
const KEEP_WATCHING: Duration = Duration::from_secs(30);
/// Changes in one answer.
const PAGE: u64 = 50;
/// How far back the newest picture is looked for: pictures are drawn only when somebody watches.
const NEAR: u64 = 1000;

/// Whether the client's `initialize` declared the extension with our view type.
pub fn declared(params: &Value) -> bool {
    params["capabilities"]["extensions"][EXTENSION]["mimeTypes"]
        .as_array()
        .is_some_and(|m| m.iter().any(|t| t == MIME))
}

pub fn tool() -> Value {
    let int = |d: &str| json!({"type": "integer", "minimum": 0, "description": d});
    json!({
        "name": TOOL,
        "description": "State, changes and picture of a session, for sumi's own card",
        "annotations": {"readOnlyHint": true},
        "inputSchema": {
            "type": "object",
            "required": ["session"],
            "properties": {
                "session": {"type": "string"},
                "card": int("the card asking, from the result it hangs on"),
                "after": int("only changes after this seq"),
                "before": int("the newest changes before this seq"),
                "frame": int("the picture of this change, or of the newest one before it that has one"),
                "shown": int("the change whose picture the card shows; the newest is sent only if it differs"),
            },
        },
        "_meta": {"ui": {"visibility": ["app"]}},
    })
}

pub fn resource() -> Value {
    json!({"uri": URI, "name": "sumi card", "mimeType": MIME})
}

pub fn read(uri: &str) -> Option<Value> {
    (uri == URI).then(|| {
        json!({"contents": [{
            "uri": URI, "mimeType": MIME, "text": VIEW,
            "_meta": {"ui": {"prefersBorder": true}},
        }]})
    })
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The newest card of each session.
fn newest() -> &'static Mutex<HashMap<String, u64>> {
    static N: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    N.get_or_init(Default::default)
}

/// A new card for `session`; older ones stop when they learn of it.
pub fn identity(session: &str) -> Value {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let card = NEXT.fetch_add(1, Ordering::Relaxed);
    lock(newest()).insert(session.to_string(), card);
    json!({META_KEY: {"session": session, "card": card}})
}

/// When each watched session was last polled.
fn watched() -> &'static Mutex<HashMap<String, Arc<Mutex<Instant>>>> {
    static W: OnceLock<Mutex<HashMap<String, Arc<Mutex<Instant>>>>> = OnceLock::new();
    W.get_or_init(Default::default)
}

/// One `session.watch` per session shown, so that its pictures are drawn, until nobody polls.
fn keep_watching(rt: &RuntimeLayout, session: &str) {
    let mut w = lock(watched());
    if let Some(last) = w.get(session) {
        *lock(last) = Instant::now();
        return;
    }
    let last = Arc::new(Mutex::new(Instant::now()));
    w.insert(session.to_string(), last.clone());
    let (rt, name) = (rt.clone(), session.to_string());
    std::thread::spawn(move || {
        let mut out = |_: &Value| lock(&last).elapsed() < KEEP_WATCHING;
        let _ = sumi_daemon::watch::watch(&rt, Some(&name), &mut out);
        lock(watched()).remove(&name);
    });
}

/// What a session's history said when it was last read: the file's size and time, the newest change
/// and the newest picture.
type Seen = ((u64, std::time::SystemTime), Value, Option<u64>);

fn seen() -> &'static Mutex<HashMap<String, Seen>> {
    static S: OnceLock<Mutex<HashMap<String, Seen>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

fn stamp(rt: &RuntimeLayout, session: &str) -> Option<(u64, std::time::SystemTime)> {
    let m = std::fs::metadata(rt.history_dir(session).join("changes.jsonl")).ok()?;
    Some((m.len(), m.modified().ok()?))
}

/// What the card shows of a change: no paths, no document sizes.
fn brief(c: &Value) -> Value {
    let mut m = Map::new();
    for k in ["seq", "kind", "round", "at_ms", "same_as", "lost_rounds"] {
        if !c[k].is_null() {
            m.insert(k.into(), c[k].clone());
        }
    }
    m.insert("picture".into(), json!(c["frame"]["path"].is_string()));
    Value::Object(m)
}

/// The answer to the view's `session_card`.
pub fn answer(rt: &RuntimeLayout, args: &Value) -> SumiResult<Value> {
    let session = args["session"]
        .as_str()
        .ok_or_else(|| SumiError::validation("session_card needs `session`"))?;
    let n = |k: &str| args[k].as_u64();
    let newest_card = lock(newest()).get(session).copied();
    let superseded = matches!((n("card"), newest_card), (Some(c), Some(new)) if new > c);
    let (state, doc) = sumi_daemon::watch::state(rt, session);
    if state == "running" && !superseded {
        keep_watching(rt, session);
    }
    let summary = |seq: &Value, changes: Vec<Value>, more: &Value, sent: Value| {
        let text = format!("{session}: {state}, change {seq}");
        let s = json!({
            "session": session, "state": state, "document": doc, "seq": seq, "changes": changes,
            "more": more, "picture": sent, "superseded": superseded,
        });
        (text, s)
    };
    // Most polls find nothing new, and need not read the history for it.
    let now = stamp(rt, session);
    if let Some(now) = now
        && n("frame").is_none()
        && n("before").is_none()
        && let Some((was, seq, picture)) = lock(seen()).get(session).cloned()
        && was == now
        && n("after") == seq.as_u64()
        && n("shown") == picture
    {
        let (text, s) = summary(&seq, vec![], &json!(false), Value::Null);
        return Ok(json!({"content": [{"type": "text", "text": text}], "structuredContent": s}));
    }
    let history = |p: Value| sumi_daemon::watch::history(rt, session, &p);
    let mut page = json!({"limit": PAGE});
    if let Some(a) = n("after") {
        page["after"] = json!(a);
    } else if let Some(b) = n("before") {
        page["before"] = json!(b);
    }
    let story = history(page)?;
    let changes: Vec<Value> = story["changes"]
        .as_array()
        .map(|c| c.iter().map(brief).collect())
        .unwrap_or_default();

    // The picture: the one asked for, else the newest if the card shows another.
    let mut near = json!({"limit": NEAR});
    if let Some(f) = n("frame") {
        near["before"] = json!(f + 1);
    }
    // Never a picture of the document a `new` or `open` replaced.
    let framed = history(near)?["changes"].as_array().and_then(|c| {
        let doc = &c.last()?["doc"];
        c.iter()
            .rev()
            .take_while(|c| &c["doc"] == doc)
            .find(|c| c["frame"]["path"].is_string())
            .cloned()
    });
    let picture_seq = framed.as_ref().and_then(|c| c["seq"].as_u64());
    let mut content = vec![];
    let mut sent = Value::Null;
    if let Some(c) = &framed
        && (n("frame").is_some() || (n("before").is_none() && n("shown") != picture_seq))
        && let Some(p) = c["frame"]["path"].as_str()
    {
        content.push(picture(std::path::Path::new(p))?);
        sent = json!(picture_seq);
    }
    if let Some(now) = now {
        lock(seen()).insert(
            session.to_string(),
            (now, story["seq"].clone(), picture_seq),
        );
    }
    let (text, s) = summary(&story["seq"], changes, &story["more"], sent);
    content.insert(0, json!({"type": "text", "text": text}));
    Ok(json!({"content": content, "structuredContent": s}))
}

fn picture(path: &std::path::Path) -> SumiResult<Value> {
    let mut side = PICTURE_SIDE;
    loop {
        let (bytes, mime) = sumi_imaging::attachment(path, side, true)?;
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        if data.len() <= MAX_PICTURE || side <= 128 {
            return Ok(json!({"type": "image", "mimeType": mime, "data": data}));
        }
        side = side * 3 / 4;
    }
}

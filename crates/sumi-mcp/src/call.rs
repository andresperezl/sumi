//! tools/call: local tools, daemon forwarding, result shaping.

use crate::McpArgs;
use crate::images::{Attach, image_block};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use sumi_daemon::client::{self, stop_all, visible_sessions};
use sumi_protocol::messages::Labels;
use sumi_protocol::{SumiError, SumiResult};
use sumi_spec::{CommandSpec, Registry, Scope, describe, guide, search};

type RpcError = (i64, String);

pub fn call_tool(
    args: &McpArgs,
    name: &str,
    arguments: Value,
    origin: Option<Labels>,
) -> Result<Value, RpcError> {
    let reg = Registry::global();
    let outcome = match name {
        "sumi_describe" => describe_tool(&arguments),
        "sumi_exec" => exec_tool(args, reg, &arguments, origin),
        other => match reg.get_by_mcp_name(other) {
            Some(spec) => run_command(args, spec, arguments, None, origin),
            None => return Err((-32602, format!("unknown tool: {other}"))),
        },
    };
    Ok(match outcome {
        Ok(v) => v,
        Err(e) => error_result(&e),
    })
}

pub fn error_result(e: &SumiError) -> Value {
    let mut text = format!("{}: {}", e.code.as_str(), e.message);
    if let Some(h) = &e.fix_hint {
        text.push_str(&format!("\nfix: {h}"));
    }
    // No structuredContent: it would not match the tool's outputSchema, which validating
    // clients check. The full error (details included) is the second text block.
    let full = serde_json::to_string(&json!({"error": e})).unwrap_or_default();
    json!({
        "isError": true,
        "content": [{"type": "text", "text": text}, {"type": "text", "text": full}],
    })
}

fn ok_result(result: Value, mut images: Vec<Value>, notes: Vec<String>) -> Value {
    let text = serde_json::to_string(&result).unwrap_or_default();
    let mut content = vec![json!({"type": "text", "text": text})];
    content.append(&mut images);
    for n in notes {
        content.push(json!({"type": "text", "text": n}));
    }
    // structuredContent must be an object.
    let structured = if result.is_object() {
        result
    } else {
        json!({"result": result})
    };
    json!({"content": content, "structuredContent": structured})
}

fn describe_tool(a: &Value) -> SumiResult<Value> {
    let reg = Registry::global();
    let get = |k: &str| a.get(k).and_then(Value::as_str);
    for k in a.as_object().map(|m| m.keys()).into_iter().flatten() {
        if !["command", "full", "topic", "query"].contains(&k.as_str()) {
            return Err(SumiError::validation(format!(
                "unknown property '{k}' (known: command, full, topic, query)"
            )));
        }
    }
    let text = if let Some(cmd) = get("command") {
        let spec = lookup(reg, cmd)?;
        if a.get("full").and_then(Value::as_bool).unwrap_or(false) {
            return Ok(ok_result(describe::full_value(spec), vec![], vec![]));
        } else {
            describe::short_text(spec)
        }
    } else if let Some(topic) = get("topic") {
        guide::topic(topic).ok_or_else(|| {
            SumiError::not_found(format!("no guide topic '{topic}'"))
                .with_hint(format!("Topics: {}", guide::topics().join(", ")))
        })?
    } else if let Some(q) = get("query") {
        let hits = search::search(reg, q);
        if hits.is_empty() {
            format!("No commands match '{q}'. {}", search::ELSEWHERE)
        } else {
            hits.iter()
                .take(15)
                .map(|s| format!("{} - {}", s.name, s.summary))
                .collect::<Vec<_>>()
                .join("\n")
        }
    } else {
        index_text(reg)
    };
    Ok(ok_result(json!({"text": text}), vec![], vec![]))
}

fn index_text(reg: &Registry) -> String {
    let mut out = format!("Guide topics: {}\n", guide::topics().join(", "));
    let mut cats: Vec<(&str, Vec<&str>)> = vec![];
    for s in reg.all() {
        match cats.iter_mut().find(|(c, _)| *c == s.category) {
            Some((_, v)) => v.push(s.name),
            None => cats.push((s.category, vec![s.name])),
        }
    }
    for (c, names) in cats {
        out.push_str(&format!("{c}: {}\n", names.join(" ")));
    }
    out
}

fn lookup<'a>(reg: &'a Registry, cmd: &str) -> SumiResult<&'a CommandSpec> {
    let cmd = cmd.replace('_', ".");
    let cmd = if reg.get(&cmd).is_some() {
        cmd
    } else {
        // allow tool-style names whose real name has underscores (e.g. gimp.select.by_color)
        reg.get_by_mcp_name(&cmd.replace('.', "_"))
            .map(|s| s.name.to_string())
            .unwrap_or(cmd)
    };
    reg.get(&cmd).ok_or_else(|| {
        let near = search::nearest(reg, &cmd);
        let mut e = SumiError::unknown_command(&cmd);
        if !near.is_empty() {
            e = e.with_hint(format!("Did you mean: {}?", near.join(", ")));
        }
        e
    })
}

fn exec_tool(
    args: &McpArgs,
    reg: &Registry,
    a: &Value,
    origin: Option<Labels>,
) -> SumiResult<Value> {
    let cmd = a
        .get("command")
        .and_then(Value::as_str)
        .ok_or_else(|| SumiError::validation("sumi_exec needs a string `command`"))?;
    let params = match a.get("params") {
        None | Some(Value::Null) => json!({}),
        Some(p) if p.is_object() => p.clone(),
        Some(_) => return Err(SumiError::validation("`params` must be an object")),
    };
    for k in a.as_object().into_iter().flat_map(|m| m.keys()) {
        if !["session", "command", "params"].contains(&k.as_str()) {
            return Err(SumiError::validation(format!(
                "unknown property '{k}' (known: session, command, params)"
            )));
        }
    }
    let spec = lookup(reg, cmd)?;
    run_command(
        args,
        spec,
        params,
        a.get("session").and_then(Value::as_str),
        origin,
    )
}

fn local_command(spec: &CommandSpec) -> SumiResult<Value> {
    Err(
        SumiError::unsupported(format!("{} is not available over MCP", spec.name)).with_hint(
            "Use sumi_describe for guide/describe/search, or the CLI for doctor and session.watch.",
        ),
    )
}

/// `session_override`: from sumi_exec; for direct tools the session rides inside `arguments`.
fn run_command(
    args: &McpArgs,
    spec: &CommandSpec,
    arguments: Value,
    session_override: Option<&str>,
    origin: Option<Labels>,
) -> SumiResult<Value> {
    if spec.scope == Scope::Local {
        return match spec.name {
            "session.list" => {
                let all = arguments
                    .get("all")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let (sessions, hidden) = visible_sessions(&args.runtime, all);
                Ok(ok_result(
                    json!({"sessions": sessions, "hidden": hidden}),
                    vec![],
                    vec![],
                ))
            }
            "session.stop_all" => {
                let stopped = stop_all(&args.runtime)?;
                Ok(ok_result(json!({"stopped": stopped}), vec![], vec![]))
            }
            "session.history" => {
                sumi_spec::validator::check(spec, &arguments)?;
                let session = session_override
                    .or(args.default_session.as_deref())
                    .ok_or_else(|| SumiError::validation("missing `session`"))?;
                let v = sumi_daemon::watch::history(&args.runtime, session, &arguments)?;
                Ok(ok_result(v, vec![], vec![]))
            }
            _ => local_command(spec),
        };
    }
    let mut params: Map<String, Value> = match arguments {
        Value::Object(m) => m,
        _ => return Err(SumiError::validation("arguments must be an object")),
    };
    let session = match session_override {
        Some(s) => Some(s.to_string()),
        None => match params.remove("session") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s),
            Some(_) => return Err(SumiError::validation("`session` must be a string")),
        },
    }
    .or_else(|| args.default_session.clone())
    .or_else(|| sumi_spec::lookup_session(spec.name))
    .ok_or_else(|| {
        SumiError::validation(
            "missing `session`: name a session or start `sumi mcp --session NAME`",
        )
        .with_hint("Pass {\"session\": \"name\"} in the tool arguments.")
    })?;

    let attach = strip_attach(spec, &mut params);
    let cwd = std::env::current_dir()
        .map_err(|e| SumiError::io(format!("cannot read the working directory: {e}")))?;
    absolutize(spec, &mut params, &cwd);

    let params = Value::Object(params);
    let result = client::run(
        &args.runtime,
        &session,
        false,
        spec.name,
        params,
        origin,
        &mut |_| {},
    )?;

    let (images, notes) = collect_images(spec, &result, attach);
    Ok(ok_result(result, images, notes))
}

/// `attach` is MCP-only: remove it before the daemon sees it. For script.run it rides in
/// `post.preview`.
fn strip_attach(spec: &CommandSpec, params: &mut Map<String, Value>) -> Attach {
    if spec.name == "render.preview" {
        return Attach::parse(params.remove("attach").as_ref());
    }
    if spec.name == "script.run"
        && let Some(p) = params
            .get_mut("post")
            .and_then(|p| p.get_mut("preview"))
            .and_then(Value::as_object_mut)
    {
        return Attach::parse(p.remove("attach").as_ref());
    }
    Attach::Small
}

fn abs(s: &str, cwd: &Path) -> String {
    let p = Path::new(s);
    if p.is_absolute() {
        s.to_string()
    } else {
        let p: PathBuf = cwd.join(s);
        p.to_string_lossy().into_owned()
    }
}

fn abs_key(m: &mut Map<String, Value>, key: &str, cwd: &Path) {
    if let Some(Value::String(s)) = m.get_mut(key) {
        *s = abs(s, cwd);
    }
}

fn absolutize(spec: &CommandSpec, params: &mut Map<String, Value>, cwd: &Path) {
    for (name, _) in spec.path_params() {
        abs_key(params, name, cwd);
    }
    if let Some(props) = spec.params["properties"].as_object() {
        for (k, v) in props {
            if v["type"] == "array"
                && v["items"].get("x-sumi-path").is_some()
                && let Some(Value::Array(items)) = params.get_mut(k)
            {
                for it in items {
                    if let Value::String(s) = it {
                        *s = abs(s, cwd);
                    }
                }
            }
        }
    }
    if spec.name == "script.run" {
        abs_key(params, "root", cwd);
        abs_key(params, "path", cwd);
        if let Some(Value::Array(items)) = params.get_mut("module_paths") {
            for it in items {
                if let Value::String(s) = it {
                    *s = abs(s, cwd);
                }
            }
        }
        if let Some(Value::Object(post)) = params.get_mut("post") {
            for step in ["preview", "export"] {
                if let Some(Value::Object(p)) = post.get_mut(step) {
                    abs_key(p, "path", cwd);
                    abs_key(p, "reference", cwd);
                }
            }
        }
    }
}

fn collect_images(spec: &CommandSpec, result: &Value, attach: Attach) -> (Vec<Value>, Vec<String>) {
    let mut images = vec![];
    let mut notes = vec![];
    if attach == Attach::None {
        return (images, notes);
    }
    let mut paths: Vec<&str> = vec![];
    if spec.name == "script.run" {
        if let Some(last) = result["previews"]
            .as_array()
            .and_then(|a| a.last())
            .and_then(Value::as_str)
        {
            paths.push(last);
        }
        if attach == Attach::Full
            && let Some(c) = result["post"]["preview"]["reference"]["path"].as_str()
        {
            paths.push(c);
        }
    } else if spec.returns_image {
        if let Some(p) = result["path"].as_str() {
            paths.push(p);
        }
        if attach == Attach::Full
            && let Some(c) = result["reference"]["path"].as_str()
        {
            paths.push(c);
        }
    }
    for p in paths {
        match image_block(Path::new(p), attach) {
            Ok(b) => images.push(b),
            Err(e) => notes.push(format!("could not attach {p}: {}", e.message)),
        }
    }
    (images, notes)
}

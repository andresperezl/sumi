//! tools/list: the registry's MCP tools plus `sumi_exec` and `sumi_describe`.

use serde_json::{Value, json};
use sumi_spec::{CommandSpec, Registry, Scope, guide};

pub const SESSION_DESC: &str = "Session name (default: the server's --session)";

pub fn instructions(default_session: Option<&str>) -> String {
    let model = guide::topic("Model")
        .map(|t| t.trim_start_matches("## Model").trim().to_string())
        .unwrap_or_default();
    let mut s = String::from("sumi: warm headless GIMP and Inkscape sessions.\n");
    s.push_str(&model);
    s.push_str(
        "\nTools take an optional `session`; daemons start on demand. Use sumi_describe {query|command|topic} \
         to find commands and sumi_exec {command, params} for commands without their own tool.",
    );
    if let Some(d) = default_session {
        s.push_str(&format!("\nDefault session: {d}."));
    }
    if s.len() > 2000 {
        let mut end = 1997;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
        s.push_str("...");
    }
    s
}

fn is_local(spec: &CommandSpec) -> bool {
    spec.scope == Scope::Local
}

fn tool_for(spec: &CommandSpec, no_output_schema: bool) -> Value {
    let mut input = spec.params.clone();
    if !is_local(spec) {
        input["properties"]["session"] =
            json!({"type": "string", "description": super::tools::SESSION_DESC});
    }
    let mut desc = spec.summary.to_string();
    if spec.returns_image || spec.name == "script.run" {
        desc.push_str(". Attaches a preview image");
    }
    let mut tool = json!({
        "name": spec.mcp_tool_name(),
        "description": desc,
        "inputSchema": portable(input),
    });
    // MCP requires an object outputSchema; clients drop tools whose schema is anything else.
    if !no_output_schema && spec.result.get("type") == Some(&json!("object")) {
        tool["outputSchema"] = portable(spec.result.clone());
    }
    tool
}

/// Rewrite `"type": [T, "null"]` as `anyOf` with single types: legal JSON Schema either way, but
/// clients that map schemas onto single-type dialects reject the array form.
fn portable(mut v: Value) -> Value {
    match &mut v {
        Value::Object(m) => {
            if let Some(Value::Array(types)) = m.get("type").cloned() {
                m.remove("type");
                let branches: Vec<Value> = types.iter().map(|t| json!({"type": t})).collect();
                m.insert("anyOf".into(), Value::Array(branches));
            }
            for (_, child) in m.iter_mut() {
                *child = portable(child.take());
            }
        }
        Value::Array(items) => {
            for it in items.iter_mut() {
                *it = portable(it.take());
            }
        }
        _ => {}
    }
    v
}

pub fn list(no_output_schema: bool) -> Vec<Value> {
    let mut tools: Vec<Value> = Registry::global()
        .mcp_tools()
        .map(|s| tool_for(s, no_output_schema))
        .collect();
    tools.push(json!({
        "name": "sumi_exec",
        "description": "Run any sumi command that has no tool of its own (see sumi_describe). Params are validated by the daemon.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "session": {"type": "string", "description": SESSION_DESC},
                "command": {"type": "string", "description": "Command name, e.g. gimp.layer.new"},
                "params": {"type": "object", "description": "Command params"},
            },
            "required": ["command"],
            "additionalProperties": false,
        },
    }));
    tools.push(json!({
        "name": "sumi_describe",
        "description": "Look up commands: {command} short signature, {command, full:true} schemas and examples, {topic} guide section, {query} search. No arguments lists topics and commands.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "command": {"type": "string"},
                "full": {"type": "boolean"},
                "topic": {"type": "string"},
                "query": {"type": "string"},
            },
            "additionalProperties": false,
        },
    }));
    tools
}

//! MCP server. Public API: [`McpArgs`], [`run_stdio`], [`McpServer`].
//! Tool catalog and result shape: DESIGN.md §8.

mod call;
mod images;
mod tools;

use serde_json::{Value, json};
use std::io::{BufRead, Write};
use sumi_core::runtime::RuntimeLayout;
use sumi_protocol::{SumiError, SumiResult};

const LATEST_PROTOCOL: &str = "2025-06-18";
const SUPPORTED_PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

#[derive(Debug, Clone)]
pub struct McpArgs {
    pub runtime: RuntimeLayout,
    /// `sumi mcp --session NAME`: used when a tool call omits `session`. None = calls must name one.
    pub default_session: Option<String>,
    /// Drop outputSchema from tools/list to save tokens.
    pub no_output_schema: bool,
}

/// Transport-free server state: feed it parsed JSON-RPC messages, get replies.
pub struct McpServer {
    pub args: McpArgs,
    tools_cache: Option<Vec<Value>>,
}

fn rpc_error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message.into()}})
}

fn rpc_result(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

impl McpServer {
    pub fn new(args: McpArgs) -> Self {
        Self {
            args,
            tools_cache: None,
        }
    }

    /// Handle one JSON-RPC message; None for notifications.
    pub fn handle(&mut self, msg: Value) -> Option<Value> {
        if msg.is_array() {
            let replies: Vec<Value> = msg
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|m| self.handle(m.clone()))
                .collect();
            return if replies.is_empty() {
                None
            } else {
                Some(Value::Array(replies))
            };
        }
        let Some(obj) = msg.as_object() else {
            return Some(rpc_error(Value::Null, -32600, "request must be an object"));
        };
        let id = obj.get("id").cloned();
        let method = obj.get("method").and_then(Value::as_str);
        let Some(method) = method else {
            // A response from the client (we send no requests) or garbage.
            return if obj.contains_key("result") || obj.contains_key("error") {
                None
            } else {
                id.map(|id| rpc_error(id, -32600, "missing method"))
            };
        };
        let id = id?; // notifications get no reply
        let params = obj.get("params").cloned().unwrap_or(Value::Null);
        Some(match self.dispatch(method, &params) {
            Ok(r) => rpc_result(id, r),
            Err((code, m)) => rpc_error(id, code, m),
        })
    }

    fn dispatch(&mut self, method: &str, params: &Value) -> Result<Value, (i64, String)> {
        match method {
            "initialize" => Ok(self.initialize(params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": self.tools()})),
            "tools/call" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or((-32602, "tools/call needs a string `name`".to_string()))?;
                let args = match params.get("arguments") {
                    None | Some(Value::Null) => json!({}),
                    Some(a) if a.is_object() => a.clone(),
                    Some(_) => return Err((-32602, "`arguments` must be an object".into())),
                };
                // What the client says about the caller, for those who watch.
                let origin = params["_meta"].as_object().and_then(|m| {
                    let strings = m
                        .iter()
                        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.into())));
                    sumi_protocol::messages::labels(strings)
                });
                call::call_tool(&self.args, name, args, origin)
            }
            "resources/list" => Ok(json!({"resources": []})),
            "prompts/list" => Ok(json!({"prompts": []})),
            other => Err((-32601, format!("method not found: {other}"))),
        }
    }

    fn initialize(&self, params: &Value) -> Value {
        let version = params
            .get("protocolVersion")
            .and_then(Value::as_str)
            .filter(|v| SUPPORTED_PROTOCOLS.contains(v))
            .unwrap_or(LATEST_PROTOCOL);
        json!({
            "protocolVersion": version,
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": "sumi", "version": env!("CARGO_PKG_VERSION")},
            "instructions": tools::instructions(self.args.default_session.as_deref()),
        })
    }

    fn tools(&mut self) -> Vec<Value> {
        let no_schema = self.args.no_output_schema;
        self.tools_cache
            .get_or_insert_with(|| tools::list(no_schema))
            .clone()
    }
}

/// Serve newline-delimited JSON-RPC on stdin/stdout until stdin closes.
pub fn run_stdio(args: McpArgs) -> SumiResult<()> {
    // One connection is one client of the sessions it uses.
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    sumi_daemon::client::set_client_name(format!("mcp-{}-{started}", std::process::id()));
    let mut server = McpServer::new(args);
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().split(b'\n') {
        let line = line.map_err(|e| SumiError::io(format!("reading stdin: {e}")))?;
        if line.trim_ascii().is_empty() {
            continue;
        }
        let reply = match serde_json::from_slice::<Value>(&line) {
            Ok(msg) => server.handle(msg),
            Err(e) => Some(rpc_error(Value::Null, -32700, format!("parse error: {e}"))),
        };
        if let Some(r) = reply {
            writeln!(stdout, "{r}")
                .and_then(|_| stdout.flush())
                .map_err(|e| SumiError::io(format!("writing stdout: {e}")))?;
        }
    }
    Ok(())
}

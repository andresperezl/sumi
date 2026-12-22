//! MCP server. Public API: [`McpArgs`], [`run_stdio`], [`serve`], [`McpServer`].
//! Tool catalog and result shape: DESIGN.md §8.

mod call;
mod card;
mod images;
mod tools;

use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex};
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
    /// `sumi mcp --no-card`: offer no card, even to clients that draw MCP Apps.
    pub no_card: bool,
}

/// Transport-free server state: feed it parsed JSON-RPC messages, get replies.
pub struct McpServer {
    pub args: McpArgs,
    tools_cache: Option<Vec<Value>>,
    /// The client draws MCP Apps.
    card: bool,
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
            card: false,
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
                let session = args["session"]
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| self.args.default_session.clone());
                if self.card && name == card::TOOL {
                    return Ok(card::answer(&self.args.runtime, &args)
                        .unwrap_or_else(|e| call::error_result(&e)));
                }
                let mut r = call::call_tool(&self.args, name, args, origin)?;
                if self.card
                    && matches!(name, "session_new" | "session_open")
                    && r["isError"] != true
                    && let Some(s) = session
                {
                    r["_meta"] = card::identity(&s);
                }
                Ok(r)
            }
            "resources/list" if self.card => Ok(json!({"resources": [card::resource()]})),
            "resources/read" if self.card => params["uri"]
                .as_str()
                .and_then(card::read)
                .ok_or((-32002, "resource not found".to_string())),
            "resources/list" => Ok(json!({"resources": []})),
            "prompts/list" => Ok(json!({"prompts": []})),
            other => Err((-32601, format!("method not found: {other}"))),
        }
    }

    fn initialize(&mut self, params: &Value) -> Value {
        self.card = !self.args.no_card && card::declared(params);
        self.tools_cache = None;
        let version = params
            .get("protocolVersion")
            .and_then(Value::as_str)
            .filter(|v| SUPPORTED_PROTOCOLS.contains(v))
            .unwrap_or(LATEST_PROTOCOL);
        let mut capabilities = json!({"tools": {"listChanged": false}});
        if self.card {
            capabilities["resources"] = json!({});
            capabilities["extensions"] = json!({card::EXTENSION: {}});
        }
        json!({
            "protocolVersion": version,
            "capabilities": capabilities,
            "serverInfo": {"name": "sumi", "version": env!("CARGO_PKG_VERSION")},
            "instructions": tools::instructions(self.args.default_session.as_deref()),
        })
    }

    fn tools(&mut self) -> Vec<Value> {
        let no_schema = self.args.no_output_schema;
        let with_card = self.card;
        self.tools_cache
            .get_or_insert_with(|| {
                let mut t = tools::list(no_schema);
                if with_card {
                    for tool in &mut t {
                        if matches!(tool["name"].as_str(), Some("session_new" | "session_open")) {
                            tool["_meta"] = json!({"ui": {"resourceUri": card::URI}});
                        }
                    }
                    t.push(card::tool());
                }
                t
            })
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
    serve(args, std::io::stdin().lock(), std::io::stdout())
}

/// Serve newline-delimited JSON-RPC from `input` to `output` until `input` ends. Each answer is
/// written whole, as one line.
pub fn serve(
    args: McpArgs,
    input: impl BufRead,
    output: impl Write + Send + 'static,
) -> SumiResult<()> {
    let out = Arc::new(Mutex::new(output));
    let write = move |r: &Value| -> SumiResult<()> {
        let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
        writeln!(o, "{r}")
            .and_then(|_| o.flush())
            .map_err(|e| SumiError::io(format!("writing the answer: {e}")))
    };
    // The agent's messages are handled one at a time and in order, away from the reader, so that
    // the card waits for no round and no round for the card.
    let (rt, no_card) = (args.runtime.clone(), args.no_card);
    let (tx, rx) = std::sync::mpsc::channel::<Value>();
    let agent = {
        let write = write.clone();
        std::thread::spawn(move || -> SumiResult<()> {
            let mut server = McpServer::new(args);
            for msg in rx {
                if let Some(r) = server.handle(msg) {
                    write(&r)?;
                }
            }
            Ok(())
        })
    };
    let mut card = false;
    for line in input.split(b'\n') {
        let line = line.map_err(|e| SumiError::io(format!("reading a request: {e}")))?;
        if line.trim_ascii().is_empty() {
            continue;
        }
        let msg = match serde_json::from_slice::<Value>(&line) {
            Ok(msg) => msg,
            Err(e) => {
                write(&rpc_error(Value::Null, -32700, format!("parse error: {e}")))?;
                continue;
            }
        };
        if msg["method"] == "initialize" {
            card = !no_card && card::declared(&msg["params"]);
        }
        if card
            && msg["method"] == "tools/call"
            && msg["params"]["name"] == card::TOOL
            && !msg["id"].is_null()
        {
            let (rt, write) = (rt.clone(), write.clone());
            std::thread::spawn(move || {
                let a = &msg["params"]["arguments"];
                let r = card::answer(&rt, a).unwrap_or_else(|e| call::error_result(&e));
                let _ = write(&rpc_result(msg["id"].clone(), r));
            });
            continue;
        }
        if tx.send(msg).is_err() {
            break;
        }
    }
    drop(tx);
    agent
        .join()
        .unwrap_or_else(|_| Err(SumiError::internal("the MCP worker panicked")))
}

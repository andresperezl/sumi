//! Request/response envelopes on the client <-> daemon socket.
//!
//! One request per connection at a time. While the daemon works it writes `{"keepalive":true}`
//! every [`KEEPALIVE_INTERVAL`] and may write `{"progress":{...}}` frames; the last frame is the
//! [`Response`]. A client that hears nothing for [`SILENCE_LIMIT`] treats the daemon as dead.

use crate::error::SumiError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

pub const PROTOCOL_VERSION: u32 = 1;
pub const KEEPALIVE_INTERVAL: Duration = Duration::from_millis(250);
pub const SILENCE_LIMIT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Registry name, e.g. "script.run" or "gimp.layer.new".
    pub cmd: String,
    #[serde(default = "empty_object")]
    pub params: Value,
    /// The sender's PROTOCOL_VERSION; a daemon refuses any other value with PROTOCOL_MISMATCH.
    pub protocol: u32,
    /// Who sends it, when several clients share a session: each is told of the rounds it lost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
}

fn empty_object() -> Value {
    Value::Object(Default::default())
}

impl Request {
    pub fn new(cmd: impl Into<String>, params: Value) -> Self {
        Self {
            id: None,
            cmd: cmd.into(),
            params,
            protocol: PROTOCOL_VERSION,
            client: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub ok: bool,
    /// Wall time the daemon spent on the request.
    pub ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<SumiError>,
    /// Daemon build (crate version + git hash when known).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
}

impl Response {
    pub fn success(id: Option<String>, result: Value, ms: f64) -> Self {
        Self {
            id,
            ok: true,
            ms,
            result: Some(result),
            error: None,
            build: Some(build_id()),
        }
    }
    pub fn failure(id: Option<String>, error: SumiError, ms: f64) -> Self {
        Self {
            id,
            ok: false,
            ms,
            result: None,
            error: Some(error),
            build: Some(build_id()),
        }
    }
}

pub fn build_id() -> String {
    format!("sumi {}", env!("CARGO_PKG_VERSION"))
}

/// Any frame a client can read from a daemon.
#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    Keepalive,
    Progress(Value),
    Response(Response),
}

impl Frame {
    pub fn keepalive_value() -> Value {
        serde_json::json!({"keepalive": true})
    }
    pub fn progress_value(progress: Value) -> Value {
        serde_json::json!({"progress": progress})
    }
    pub fn classify(v: Value) -> Result<Frame, String> {
        if v.get("ok").is_some() {
            return serde_json::from_value(v)
                .map(Frame::Response)
                .map_err(|e| e.to_string());
        }
        if v.get("keepalive").is_some() {
            return Ok(Frame::Keepalive);
        }
        match v {
            Value::Object(mut m) if m.contains_key("progress") => {
                Ok(Frame::Progress(m.remove("progress").unwrap()))
            }
            other => Err(format!("unrecognised frame: {other}")),
        }
    }
}

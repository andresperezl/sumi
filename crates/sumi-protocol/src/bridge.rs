//! Daemon <-> GIMP bridge protocol (the Python program running inside gimp-console).
//!
//! Transport: the daemon listens on a Unix socket (on Windows a named pipe) and passes its address in `SUMI_BRIDGE_SOCK`;
//! the bridge connects. Framing: one JSON object per line (UTF-8, `\n`-terminated).
//! The bridge sends [`BridgeHello`] first, then answers each [`BridgeRequest`] with exactly one
//! [`BridgeResponse`] carrying the same id. One request is in flight at a time.
//! When the socket closes the bridge returns and GIMP quits.
//!
//! `op` is either a registry command name handled by the bridge (e.g. "gimp.layer.new") with the
//! command's validated params, or one of the internal ops in [`ops`].

use crate::error::ErrorCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const BRIDGE_PROTOCOL_VERSION: u32 = 1;
pub const BRIDGE_SOCK_ENV: &str = "SUMI_BRIDGE_SOCK";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BridgeHello {
    pub bridge: String,
    pub protocol: u32,
    pub gimp_version: String,
    pub python_version: String,
    /// Every op name the bridge has a handler for (internal and public).
    pub ops: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BridgeRequest {
    pub id: u64,
    pub op: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BridgeError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub details: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BridgeResponse {
    pub id: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<BridgeError>,
}

/// Internal bridge ops. Params and results are documented in DESIGN.md §5.3.
pub mod ops {
    /// {} -> {gimp_version}
    pub const PING: &str = "_ping";
    /// {width,height,background,resolution,mode} -> DocInfo fields
    pub const DOC_NEW: &str = "_doc.new";
    /// {path} -> DocInfo fields
    pub const DOC_OPEN: &str = "_doc.open";
    /// {} -> DocInfo fields
    pub const DOC_INFO: &str = "_doc.info";
    /// {path} (.xcf/.xcf.gz) -> {path,bytes}
    pub const DOC_SAVE: &str = "_doc.save";
    /// {path,format,options} -> {path,bytes,width,height}
    pub const DOC_EXPORT: &str = "_doc.export";
    /// {path,max_size,region?,background?} -> {path,width,height}
    pub const DOC_PREVIEW: &str = "_doc.preview";
    /// params of doc.inspect -> result of doc.inspect
    pub const DOC_INSPECT: &str = "_doc.inspect";
    /// {id} -> {}
    pub const SNAPSHOT_TAKE: &str = "_snapshot.take";
    /// {id} -> DocInfo fields
    pub const SNAPSHOT_RESTORE: &str = "_snapshot.restore";
    /// {id} -> {}
    pub const SNAPSHOT_DROP: &str = "_snapshot.drop";
    pub const SNAPSHOT_WRITE: &str = "_snapshot.write";
    pub const SNAPSHOT_LOAD: &str = "_snapshot.load";
    /// {} -> {bytes, document_bytes}: pixels changed since the newest snapshot (estimate).
    pub const WEIGHT: &str = "_doc.weight";
    /// {} -> {} then the bridge closes the socket and GIMP quits
    pub const SHUTDOWN: &str = "_shutdown";
}

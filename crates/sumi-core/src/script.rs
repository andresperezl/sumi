//! Interface between the daemon and the confined script engine (sumi-script).
//!
//! The daemon implements [`ScriptHost`]; the engine calls it for every `sumi.*` / `gimp.*` /
//! `inkscape.*` function a script invokes. The daemon validates params, confines path params
//! against the script root, refuses commands whose spec says `script: Refused`, and runs the
//! command exactly as if it came over the socket (minus round bookkeeping: the whole script is
//! one round).

use crate::backend::BackendKind;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use sumi_protocol::SumiResult;

pub trait ScriptHost {
    /// Backend of the open document, None when no document is open.
    fn backend(&self) -> Option<BackendKind>;
    /// Run a registry command from inside a script.
    fn call(&mut self, cmd: &str, params: Value) -> SumiResult<Value>;
    /// Files this call is about to replace, so that a failing run can put them back.
    fn writes(&mut self, _cmd: &str, _params: &Value) -> Vec<PathBuf> {
        Vec::new()
    }
    /// Inkscape sessions: the current generation and text of the document. None for GIMP.
    fn svg_generation(&mut self) -> Option<u64>;
    fn svg_text(&mut self) -> Option<Arc<str>>;
    /// Write the engine's serialized DOM back; returns the new generation.
    fn svg_replace(&mut self, text: String) -> SumiResult<u64>;
}

#[derive(Debug, Clone)]
pub struct ScriptRequest {
    /// JavaScript source. Wrapped in an async function: top-level `await` and `return` work.
    pub code: String,
    /// Name used in stack traces (the file path, or "<inline>").
    pub filename: String,
    /// Exposed to the script as the global `params`.
    pub params: Value,
    /// Directory the `fs` API and relative path params are confined to. None = no file access.
    pub root: Option<PathBuf>,
    /// Extra read-only directories for ES module imports (root is always searched first).
    pub module_paths: Vec<PathBuf>,
    pub timeout: Duration,
    pub max_heap_bytes: usize,
    /// The memory guard, which may ask a script to stop.
    pub guard: std::sync::Arc<crate::guard::GuardState>,
    /// Where changes to files are recorded.
    pub files: std::sync::Arc<crate::files::Journal>,
    /// Serialized result over this -> RESOURCE_LIMIT.
    pub max_result_bytes: usize,
    /// console.* output beyond this is dropped and `logs_truncated` set.
    pub max_log_bytes: usize,
    /// Probe mode: restore fs writes even on success (the daemon restores the document).
    pub rollback_probe: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogLine {
    /// "log" | "info" | "warn" | "error"
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptOutcome {
    /// The value the script returned (JSON-converted; undefined -> null).
    pub result: Value,
    pub logs: Vec<LogLine>,
    pub logs_truncated: bool,
    /// `{code, ids, message}`: results a helper returned that may not match what is drawn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<Value>,
    /// Files the script wrote (absolute), after any probe rollback these are restored.
    pub files_written: Vec<PathBuf>,
    pub host_calls: u64,
    pub elapsed_ms: f64,
}

/// Keys the engine puts in SumiError.details on SCRIPT_ERROR / TIMEOUT / RESOURCE_LIMIT.
pub mod error_details {
    /// string: JS stack trace
    pub const STACK: &str = "stack";
    /// number: 1-based line in the user's code (wrapper offset removed)
    pub const LINE: &str = "line";
    /// LogLine[]
    pub const LOGS: &str = "logs";
    /// string[]: files whose pre-run content was restored
    pub const FILES_RESTORED: &str = "files_restored";
    /// object: the SumiError of a failed host call that the script did not catch
    pub const CAUSE: &str = "cause";
}

//! Shared test host and request helpers.
#![allow(dead_code)]

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use sumi_core::BackendKind;
use sumi_core::script::{ScriptHost, ScriptOutcome, ScriptRequest};
use sumi_protocol::{ErrorCode, SumiError, SumiResult};
use sumi_script::ScriptEngine;

/// What the fake host does for a command: echo the params back unless told otherwise.
pub struct FakeHost {
    pub kind: Option<BackendKind>,
    pub calls: Vec<(String, Value)>,
    pub svg: Option<(u64, Arc<str>)>,
    pub replaces: usize,
    /// Command names that fail with the given error.
    pub fail: Vec<(String, SumiError)>,
    /// Command names that replace the SVG text (like a doc_access: write command).
    pub rewrite: Vec<(String, String)>,
}

impl FakeHost {
    pub fn gimp() -> Self {
        Self::new(Some(BackendKind::Gimp))
    }

    pub fn inkscape(svg: &str) -> Self {
        let mut h = Self::new(Some(BackendKind::Inkscape));
        h.svg = Some((1, Arc::from(svg)));
        h
    }

    pub fn new(kind: Option<BackendKind>) -> Self {
        Self {
            kind,
            calls: Vec::new(),
            svg: None,
            replaces: 0,
            fail: Vec::new(),
            rewrite: Vec::new(),
        }
    }

    pub fn text(&self) -> String {
        self.svg.as_ref().unwrap().1.to_string()
    }
}

impl ScriptHost for FakeHost {
    fn backend(&self) -> Option<BackendKind> {
        self.kind
    }

    fn call(&mut self, cmd: &str, params: Value) -> SumiResult<Value> {
        self.calls.push((cmd.to_string(), params.clone()));
        if let Some((_, e)) = self.fail.iter().find(|(n, _)| n == cmd) {
            return Err(e.clone());
        }
        if let Some((_, text)) = self.rewrite.iter().find(|(n, _)| n == cmd).cloned() {
            let g = self.svg.as_ref().map_or(0, |s| s.0) + 1;
            self.svg = Some((g, Arc::from(text.as_str())));
        }
        Ok(json!({"cmd": cmd, "params": params}))
    }

    fn svg_generation(&mut self) -> Option<u64> {
        self.svg.as_ref().map(|s| s.0)
    }

    fn svg_text(&mut self) -> Option<Arc<str>> {
        self.svg.as_ref().map(|s| s.1.clone())
    }

    fn svg_replace(&mut self, text: String) -> SumiResult<u64> {
        let s = self
            .svg
            .as_mut()
            .ok_or_else(|| SumiError::invalid_state("no svg"))?;
        s.0 += 1;
        s.1 = Arc::from(text.as_str());
        self.replaces += 1;
        Ok(s.0)
    }
}

pub fn req(code: &str) -> ScriptRequest {
    ScriptRequest {
        code: code.to_string(),
        filename: "<inline>".to_string(),
        params: json!({}),
        root: None,
        module_paths: vec![],
        timeout: Duration::from_secs(10),
        max_heap_bytes: 256 << 20,
        guard: Default::default(),
        files: Default::default(),
        max_result_bytes: 64 << 20,
        max_log_bytes: 1 << 20,
        rollback_probe: false,
    }
}

pub fn req_root(code: &str, root: &Path) -> ScriptRequest {
    let mut r = req(code);
    r.root = Some(root.to_path_buf());
    r
}

pub fn run(host: &mut FakeHost, code: &str) -> SumiResult<ScriptOutcome> {
    ScriptEngine::new().unwrap().run(host, &req(code))
}

pub fn result(code: &str) -> Value {
    run(&mut FakeHost::gimp(), code).unwrap().result
}

pub fn err_code(r: &SumiResult<ScriptOutcome>) -> ErrorCode {
    r.as_ref().unwrap_err().code
}

pub fn canon(p: &Path) -> PathBuf {
    sumi_core::paths::canonical(p).unwrap()
}

/// The code of the host-style failure behind a script error: `details.cause.code` when the
/// script let a command or fs error escape, else the error's own code.
pub fn cause_code(e: &SumiError) -> String {
    e.details["cause"]["code"]
        .as_str()
        .map_or_else(|| e.code.as_str().to_string(), str::to_string)
}

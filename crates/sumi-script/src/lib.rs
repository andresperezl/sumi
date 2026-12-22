//! Confined JavaScript engine for script.run.
//!
//! One `ScriptEngine` lives per session daemon and is reused across runs so an Inkscape
//! document's parsed DOM survives between rounds (keyed by the SvgDocument generation).
//! Contract details: DESIGN.md §6.

use sumi_core::script::{ScriptHost, ScriptOutcome, ScriptRequest};
use sumi_protocol::SumiResult;

/// linkedom bundled for QuickJS; defines `globalThis.__dom.DOMParser`.
pub const LINKEDOM_BUNDLE: &str = include_str!("../vendor/linkedom.bundle.js");
/// The `svg` helper object for Inkscape sessions (loaded by the engine).
pub const SVG_PRELUDE: &str = include_str!("../js/svg_prelude.js");

mod alloc;
mod engine;
mod fsapi;
mod hoist;
mod linebreak;
mod modules;
mod natives;
mod state;

pub struct ScriptEngine {
    inner: Option<engine::Inner>,
    /// Survives context rebuilds so tests can count parses over the engine's lifetime.
    dom_parses: u64,
}

// SAFETY: every QuickJS object, Rc and native closure the engine owns lives inside it and is only
// touched through `&mut self`; moving the whole engine to another thread is sound because each
// run refreshes QuickJS's recorded stack top first.
unsafe impl Send for ScriptEngine {}

impl ScriptEngine {
    pub fn new() -> SumiResult<Self> {
        Ok(Self {
            inner: Some(engine::Inner::new(0)?),
            dom_parses: 0,
        })
    }

    /// Run one program. On success returns the outcome; the engine has already written the DOM
    /// back via `host.svg_replace` if it changed. On failure returns SCRIPT_ERROR / TIMEOUT /
    /// RESOURCE_LIMIT with `sumi_core::script::error_details` keys, after restoring the files the
    /// script wrote. The engine never restores the document; the daemon does.
    pub fn run(
        &mut self,
        host: &mut dyn ScriptHost,
        req: &ScriptRequest,
    ) -> SumiResult<ScriptOutcome> {
        if self.inner.as_ref().is_none_or(engine::Inner::needs_rebuild) {
            self.rebuild()?;
        }
        let inner = self.inner.as_mut().expect("engine was just built");
        let r = inner.run(host, req);
        self.dom_parses = inner.dom_parses();
        r
    }

    /// Drop cached state (DOM, module cache). Called when a session opens a new document.
    pub fn reset(&mut self) {
        self.inner = None;
    }

    /// Number of times the SVG DOM was parsed since this engine was created (for tests).
    #[doc(hidden)]
    pub fn dom_parse_count(&self) -> u64 {
        self.dom_parses
    }

    /// Whether the SVG DOM bundle has been evaluated in the current context (for tests).
    #[doc(hidden)]
    pub fn dom_bundle_loaded(&self) -> bool {
        self.inner.as_ref().is_some_and(engine::Inner::dom_loaded)
    }

    fn rebuild(&mut self) -> SumiResult<()> {
        self.inner = None;
        self.inner = Some(engine::Inner::new(self.dom_parses)?);
        Ok(())
    }
}

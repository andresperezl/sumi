//! State shared between the engine, the native functions and the module loader.

use crate::fsapi::FsState;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use sumi_core::script::{LogLine, ScriptHost};
use sumi_protocol::{SumiError, SumiResult};

pub struct ModuleConfig {
    /// Canonical script root.
    pub root: Option<PathBuf>,
    /// Canonical read-only module directories.
    pub module_paths: Vec<PathBuf>,
    /// Makes module names unique per run so edited files are re-read.
    pub nonce: u64,
}

pub struct RunState {
    pub logs: Vec<LogLine>,
    /// `{code, ids, message}` from the helpers, each once.
    pub warnings: Vec<serde_json::Value>,
    pub log_bytes: usize,
    pub max_log_bytes: usize,
    pub logs_truncated: bool,
    pub fs: FsState,
    pub host_calls: u64,
    /// The host died in a call, even if the script caught that: the run cannot commit.
    pub crash: Option<SumiError>,
    pub modules: ModuleConfig,
}

pub struct Shared {
    host: Cell<Option<*mut (dyn ScriptHost + 'static)>>,
    pub run: RefCell<Option<RunState>>,
    /// The last module refusal, attached as `details.cause` if it ends the run.
    pub module_error: RefCell<Option<SumiError>>,
    /// Modules declared in this context; it is rebuilt when this grows large.
    pub modules_loaded: Cell<usize>,
    pub dom_parses: Cell<u64>,
}

impl Shared {
    pub fn new() -> Self {
        Self {
            host: Cell::new(None),
            run: RefCell::new(None),
            module_error: RefCell::new(None),
            modules_loaded: Cell::new(0),
            dom_parses: Cell::new(0),
        }
    }

    /// # Safety
    /// The pointer must be cleared with [`Shared::clear_host`] before `host` is used elsewhere
    /// or dropped. The engine does this in a guard around every run.
    pub unsafe fn set_host(&self, host: &mut dyn ScriptHost) {
        // Lifetime erasure: the pointer never outlives the run that set it.
        let p: *mut (dyn ScriptHost + '_) = host;
        let p: *mut (dyn ScriptHost + 'static) = unsafe { std::mem::transmute(p) };
        self.host.set(Some(p));
    }

    pub fn clear_host(&self) {
        self.host.set(None);
    }

    pub fn with_host<R>(&self, f: impl FnOnce(&mut dyn ScriptHost) -> R) -> SumiResult<R> {
        match self.host.get() {
            // SAFETY: set_host's contract; single-threaded and not re-entered while `f` runs.
            Some(p) => Ok(f(unsafe { &mut *p })),
            None => Err(SumiError::internal("script host is not available")),
        }
    }

    pub fn with_run<R>(&self, f: impl FnOnce(&mut RunState) -> R) -> SumiResult<R> {
        match self.run.borrow_mut().as_mut() {
            Some(r) => Ok(f(r)),
            None => Err(SumiError::internal("no script run is active")),
        }
    }
}

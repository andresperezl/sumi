//! The QuickJS runtime behind `ScriptEngine`: setup, one run, error classification.

use crate::alloc::{Heap, ScriptAlloc};
use crate::fsapi::FsState;
use crate::hoist::hoist_imports;
use crate::modules::{SumiLoader, SumiResolver, scrub};
use crate::natives;
use crate::state::{ModuleConfig, RunState, Shared};
use crate::{LINKEDOM_BUNDLE, SVG_PRELUDE};
use rquickjs::context::EvalOptions;
use rquickjs::{
    Context, Ctx, Error as JsError, Function, Module, Object, Persistent, Promise, Runtime, Value,
    promise::PromiseState,
};
use serde_json::{Value as Json, json};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use sumi_core::BackendKind;
use sumi_core::paths::Confine;
use sumi_core::script::{ScriptHost, ScriptOutcome, ScriptRequest, error_details as dk};
use sumi_protocol::{SumiError, SumiResult};
use sumi_spec::{DocAccess, Registry, Scope};

const CORE_JS: &str = include_str!("core.js");
/// Rebuild the context after this many declared modules (QuickJS never unloads them).
const MODULE_REBUILD_AT: usize = 1000;
const NO_DEADLINE: u64 = u64::MAX;
/// What QuickJS uses by default.
const STACK: u64 = 1 << 20;
const GRACE_NS: u64 = 250_000_000;

pub struct Inner {
    rt: Runtime,
    ctx: Context,
    shared: Rc<Shared>,
    core: Option<Persistent<Object<'static>>>,
    base: Instant,
    deadline: Arc<AtomicU64>,
    timed_out: Arc<AtomicBool>,
    memory_stop: MemoryStop,
    heap: Arc<Heap>,
    dom_loaded: bool,
    runs: u64,
    /// A script damaged built-ins in a way the core could not repair in place.
    poisoned: bool,
}

fn js_err(e: JsError) -> SumiError {
    SumiError::internal(format!("script engine setup failed: {e}"))
}

fn commands_json() -> String {
    let list: Vec<Json> = Registry::global()
        .all()
        .iter()
        .filter(|s| s.scope != Scope::Local)
        .map(|s| {
            let acc = match s.doc_access {
                DocAccess::None => 0,
                DocAccess::Read => 1,
                DocAccess::Write => 2,
            };
            json!([s.name, acc])
        })
        .collect();
    Json::Array(list).to_string()
}

type MemoryStop = Arc<std::sync::Mutex<Option<Arc<sumi_core::guard::GuardState>>>>;

fn lock_stop(
    m: &MemoryStop,
) -> std::sync::MutexGuard<'_, Option<Arc<sumi_core::guard::GuardState>>> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Inner {
    pub fn new(dom_parses: u64) -> SumiResult<Self> {
        let shared = Rc::new(Shared::new());
        shared.dom_parses.set(dom_parses);
        let base = Instant::now();
        let deadline = Arc::new(AtomicU64::new(NO_DEADLINE));
        let timed_out = Arc::new(AtomicBool::new(false));
        let memory_stop: MemoryStop = Default::default();
        let heap = Arc::new(Heap::default());
        let rt = {
            let (d, t) = (deadline.clone(), timed_out.clone());
            let stop = memory_stop.clone();
            // Later than the interrupt below, which a script cannot catch.
            let over = move || {
                let limit = d.load(Ordering::Relaxed);
                let late = limit != NO_DEADLINE
                    && base.elapsed().as_nanos() as u64 > limit.saturating_add(GRACE_NS);
                if late {
                    t.store(true, Ordering::Relaxed);
                }
                late || lock_stop(&stop)
                    .as_ref()
                    .is_some_and(|g| g.script_stopped())
            };
            Runtime::new_with_alloc(ScriptAlloc {
                heap: heap.clone(),
                over,
                ended: false,
            })
            .map_err(js_err)?
        };
        {
            let (d, t) = (deadline.clone(), timed_out.clone());
            let stop = memory_stop.clone();
            rt.set_interrupt_handler(Some(Box::new(move || {
                if lock_stop(&stop)
                    .as_ref()
                    .is_some_and(|g| g.script_stopped())
                {
                    return true;
                }
                let limit = d.load(Ordering::Relaxed);
                if limit != NO_DEADLINE && base.elapsed().as_nanos() as u64 > limit {
                    t.store(true, Ordering::Relaxed);
                    true
                } else {
                    false
                }
            })));
        }
        rt.set_loader(SumiResolver(shared.clone()), SumiLoader(shared.clone()));
        let ctx = Context::full(&rt).map_err(js_err)?;
        let cmds = commands_json();
        let core = ctx
            .with(|ctx| -> rquickjs::Result<Persistent<Object<'static>>> {
                let natives = natives::build(&ctx, &shared)?;
                let make: Function = ctx.eval(CORE_JS)?;
                let core: Object = make.call((natives, cmds, SVG_PRELUDE))?;
                core.get::<_, Function>("snapshot")?.call::<_, ()>(())?;
                Ok(Persistent::save(&ctx, core))
            })
            .map_err(js_err)?;
        Ok(Self {
            rt,
            ctx,
            shared,
            core: Some(core),
            base,
            deadline,
            timed_out,
            memory_stop,
            heap,
            dom_loaded: false,
            runs: 0,
            poisoned: false,
        })
    }

    /// Whether the SVG DOM bundle has been evaluated in this engine.
    pub fn dom_loaded(&self) -> bool {
        self.dom_loaded
    }

    pub fn dom_parses(&self) -> u64 {
        self.shared.dom_parses.get()
    }

    pub fn needs_rebuild(&self) -> bool {
        self.poisoned || self.shared.modules_loaded.get() >= MODULE_REBUILD_AT
    }

    fn set_deadline(&self, d: Option<Duration>) {
        let v = d.map_or(NO_DEADLINE, |d| {
            (self.base.elapsed() + d)
                .as_nanos()
                .min(u64::MAX as u128 - 1) as u64
        });
        self.timed_out.store(false, Ordering::Relaxed);
        self.deadline.store(v, Ordering::Relaxed);
    }

    /// Run `f` with the core object restored (and saved again afterwards).
    fn with_core<R>(
        &mut self,
        f: impl for<'js> FnOnce(&Ctx<'js>, &Object<'js>) -> R,
    ) -> SumiResult<R> {
        let saved = self
            .core
            .take()
            .ok_or_else(|| SumiError::internal("script core is gone"))?;
        let (r, saved) = self.ctx.with(|ctx| {
            // The engine may have moved to another thread since the last run; QuickJS measures
            // stack depth against the stack top recorded when it was created.
            // SAFETY: the pointer comes from a live context of this runtime.
            unsafe {
                rquickjs::qjs::JS_UpdateStackTop(rquickjs::qjs::JS_GetRuntime(
                    ctx.as_raw().as_ptr(),
                ))
            };
            let core = saved
                .restore(&ctx)
                .map_err(|e| SumiError::internal(format!("restoring script core: {e}")))?;
            let r = f(&ctx, &core);
            Ok::<_, SumiError>((r, Persistent::save(&ctx, core)))
        })?;
        self.core = Some(saved);
        Ok(r)
    }

    fn load_dom(&mut self) -> SumiResult<()> {
        if self.dom_loaded {
            return Ok(());
        }
        self.heap.limit(0);
        self.set_deadline(None);
        self.with_core(|ctx, core| -> rquickjs::Result<()> {
            let mut opts = EvalOptions::default();
            opts.filename = Some("<linkedom>".into());
            opts.strict = false;
            ctx.eval_with_options::<(), _>(LINKEDOM_BUNDLE, opts)?;
            core.get::<_, Function>("captureDom")?.call::<_, ()>(())
        })?
        .map_err(|e| SumiError::internal(format!("loading the SVG DOM bundle failed: {e}")))?;
        self.dom_loaded = true;
        Ok(())
    }

    pub fn run(
        &mut self,
        host: &mut dyn ScriptHost,
        req: &ScriptRequest,
    ) -> SumiResult<ScriptOutcome> {
        let started = Instant::now();
        self.runs += 1;
        let backend = host.backend();

        let confine = match &req.root {
            Some(r) => Confine::rooted(r, &req.module_paths)?,
            None => Confine::Denied,
        };
        let (root, module_paths) = match &confine {
            Confine::Rooted { root, read_only } => (Some(root.clone()), read_only.clone()),
            _ => {
                let mut mp = Vec::new();
                for p in &req.module_paths {
                    mp.push(sumi_core::paths::canonical(p).map_err(|e| {
                        SumiError::not_found(format!("module path {}: {e}", p.display()))
                    })?);
                }
                (None, mp)
            }
        };
        if backend == Some(BackendKind::Inkscape) {
            self.load_dom()?;
        }
        *self.shared.run.borrow_mut() = Some(RunState {
            logs: Vec::new(),
            warnings: Vec::new(),
            log_bytes: 0,
            max_log_bytes: req.max_log_bytes,
            logs_truncated: false,
            fs: FsState::new(confine, req.max_heap_bytes, req.files.clone()),
            host_calls: 0,
            crash: None,
            modules: ModuleConfig {
                root,
                module_paths,
                nonce: self.runs,
            },
        });
        *self.shared.module_error.borrow_mut() = None;
        // SAFETY: cleared by the guard below before `host` is used again.
        unsafe { self.shared.set_host(host) };
        let shared = self.shared.clone();
        let _guard = scopeguard(move || shared.clear_host());

        let params_json = serde_json::to_string(&req.params).unwrap_or_else(|_| "null".into());
        let backend_name = backend.map(BackendKind::as_str);

        // Phase A: install globals (no limits).
        self.heap.limit(0);
        self.set_deadline(None);
        let begun = self.with_core(|ctx, core| -> rquickjs::Result<()> {
            let params = ctx.json_parse(params_json)?;
            core.get::<_, Function>("begin")?
                .call::<_, ()>((backend_name, params))
        })?;
        if let Err(e) = begun {
            self.cleanup_after(true);
            return Err(SumiError::internal(format!("script setup failed: {e}")));
        }

        // Phase B: the user's code, under the heap limit and the deadline.
        *lock_stop(&self.memory_stop) = Some(req.guard.clone());
        self.heap.limit(req.max_heap_bytes);
        self.set_deadline(Some(req.timeout));
        let probe = req.rollback_probe;
        let shared = self.shared.clone();
        let watch = Watch::new(&self.ctx, &self.deadline, self.base, req);
        let outcome = self.with_core(|ctx, core| {
            let r = execute(ctx, &shared, req);
            match r {
                Ok(v) => {
                    let mode = if probe { 1 } else { 0 };
                    let fin = core
                        .get::<_, Function>("finish")
                        .and_then(|f| f.call::<_, ()>((mode,)));
                    match fin {
                        Ok(()) => Ok(v),
                        Err(e) => Err(Fail::from_js(ctx, e)),
                    }
                }
                Err(f) => Err(f),
            }
        });
        if watch.finish() {
            self.timed_out.store(true, Ordering::Relaxed);
        }
        let outcome = outcome?;
        // A run that only noticed its deadline after the last interrupt check (a slow host call
        // right before returning) still counts as a timeout.
        let past_deadline =
            self.base.elapsed().as_nanos() as u64 > self.deadline.load(Ordering::Relaxed);
        let (outcome, timed_out) = match outcome {
            Ok(_) if past_deadline => {
                (Err(Fail::Sumi(SumiError::timeout("deadline passed"))), true)
            }
            o => (o, self.timed_out.load(Ordering::Relaxed)),
        };

        let heap_full = self.heap.refused();

        // Phase C: no limits; clean up whatever state a failure left behind.
        self.heap.limit(0);
        self.set_deadline(None);
        let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;

        let crash = self.shared.with_run(|r| r.crash.take()).ok().flatten();
        let outcome = match crash {
            Some(e) if outcome.is_ok() => Err(Fail::Sumi(e)),
            _ => outcome,
        };
        match outcome {
            Ok(result) => {
                self.check_poison();
                let mut run = self.shared.run.borrow_mut().take().unwrap();
                let files_written = run.fs.written().to_vec();
                if probe {
                    run.fs.restore_all();
                } else {
                    run.fs.commit();
                }
                Ok(ScriptOutcome {
                    result,
                    logs: run.logs,
                    warnings: run.warnings,
                    logs_truncated: run.logs_truncated,
                    files_written,
                    host_calls: run.host_calls,
                    elapsed_ms: ms(started),
                })
            }
            Err(fail) => {
                self.cleanup_after(true);
                self.check_poison();
                let mut run = self.shared.run.borrow_mut().take().unwrap();
                let restored = run.fs.restore_all();
                let module_error = self.shared.module_error.borrow_mut().take();
                let logs = serde_json::to_value(&run.logs).unwrap_or(Json::Null);
                Err(fail.into_error(req, timed_out, heap_full, module_error, logs, restored))
            }
        }
    }

    fn check_poison(&mut self) {
        let bad = self
            .with_core(|_, core| {
                core.get::<_, Function>("isPoisoned")
                    .and_then(|f| f.call::<_, bool>(()))
                    .unwrap_or(true)
            })
            .unwrap_or(true);
        self.poisoned |= bad;
    }

    /// Drop stale DOM state and globals, collect garbage.
    fn cleanup_after(&mut self, failed: bool) {
        self.heap.limit(0);
        self.set_deadline(None);
        if failed {
            let _ = self.with_core(|_, core| {
                let _ = core
                    .get::<_, Function>("finish")
                    .and_then(|f| f.call::<_, ()>((2,)));
            });
        }
        self.rt.run_gc();
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        // Release the persistent handle while the runtime is still alive.
        if let Some(p) = self.core.take() {
            self.ctx.with(|ctx| {
                let _ = p.restore(&ctx);
            });
        }
    }
}

/// Ends built-ins that neither run an instruction nor allocate, such as `JSON.stringify` of a huge
/// shared tree: without any stack left, the next step into the structure fails.
struct Watch {
    quit: std::sync::mpsc::Sender<()>,
    thread: std::thread::JoinHandle<bool>,
    runtime: Raw,
}

#[derive(Clone, Copy)]
struct Raw(*mut rquickjs::qjs::JSRuntime);
// SAFETY: the thread that gets it only sets one word in the runtime and is joined before the
// runtime is used for anything else.
unsafe impl Send for Raw {}

impl Raw {
    fn stack(self, bytes: u64) {
        // SAFETY: a live runtime, see `Watch::finish`.
        unsafe { rquickjs::qjs::JS_SetMaxStackSize(self.0, bytes as _) };
    }
}

impl Watch {
    fn new(ctx: &Context, deadline: &AtomicU64, base: Instant, req: &ScriptRequest) -> Watch {
        let runtime = ctx.with(|ctx| {
            // SAFETY: the pointer comes from a live context.
            Raw(unsafe { rquickjs::qjs::JS_GetRuntime(ctx.as_raw().as_ptr()) })
        });
        let limit = deadline.load(Ordering::Relaxed).saturating_add(GRACE_NS);
        let guard = req.guard.clone();
        let (quit, stop) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let runtime = runtime;
            loop {
                let left = limit.saturating_sub(base.elapsed().as_nanos() as u64);
                let nap = Duration::from_nanos(left).min(Duration::from_millis(100));
                match stop.recv_timeout(nap) {
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    _ => return false,
                }
                let late = base.elapsed().as_nanos() as u64 >= limit;
                if late || guard.script_stopped() {
                    runtime.stack(1);
                    return late;
                }
            }
        });
        Watch {
            quit,
            thread,
            runtime,
        }
    }

    /// Whether it had to step in.
    fn finish(self) -> bool {
        let _ = self.quit.send(());
        let late = self.thread.join().unwrap_or(false);
        self.runtime.stack(STACK);
        late
    }
}

struct Guard<F: FnMut()>(F);
impl<F: FnMut()> Drop for Guard<F> {
    fn drop(&mut self) {
        (self.0)()
    }
}
fn scopeguard<F: FnMut()>(f: F) -> Guard<F> {
    Guard(f)
}

// ---- running user code ----

enum Fail {
    Js(JsFail),
    Sumi(SumiError),
}

struct JsFail {
    name: String,
    message: String,
    stack: Option<String>,
    cause: Option<Json>,
    oom: bool,
}

impl Fail {
    fn from_js<'js>(ctx: &Ctx<'js>, e: JsError) -> Fail {
        match e {
            JsError::Exception => Fail::from_value(ctx, ctx.catch()),
            JsError::Allocation => Fail::Js(JsFail {
                name: "InternalError".into(),
                message: "out of memory".into(),
                stack: None,
                cause: None,
                oom: true,
            }),
            other => Fail::Js(JsFail {
                name: "Error".into(),
                message: other.to_string(),
                stack: None,
                cause: None,
                oom: false,
            }),
        }
    }

    fn from_value<'js>(ctx: &Ctx<'js>, v: Value<'js>) -> Fail {
        if let Some(obj) = v.as_object()
            && obj
                .get::<_, Option<String>>("stack")
                .ok()
                .flatten()
                .is_some()
        {
            let get_s = |k: &str| obj.get::<_, Option<String>>(k).ok().flatten();
            let message = get_s("message").unwrap_or_default();
            let name = get_s("name").unwrap_or_else(|| "Error".into());
            let stack = get_s("stack");
            let cause = obj
                .get::<_, Value>("sumi")
                .ok()
                .filter(|c| c.is_object())
                .and_then(|c| ctx.json_stringify(c).ok().flatten())
                .and_then(|s| s.to_string().ok())
                .and_then(|s| serde_json::from_str(&s).ok());
            let oom = ["out of memory", "string too long", "allocation failed"]
                .iter()
                .any(|m| message.contains(m));
            return Fail::Js(JsFail {
                name,
                message,
                stack,
                cause,
                oom,
            });
        }
        let shown: String = ctx
            .json_stringify(v.clone())
            .ok()
            .flatten()
            .and_then(|s| s.to_string().ok())
            .unwrap_or_else(|| "undefined".into());
        Fail::Js(JsFail {
            name: "Uncaught".into(),
            message: shown.clone(),
            stack: None,
            cause: None,
            oom: false,
        })
    }

    fn into_error(
        self,
        req: &ScriptRequest,
        timed_out: bool,
        heap_full: bool,
        module_error: Option<SumiError>,
        logs: Json,
        restored: Vec<PathBuf>,
    ) -> SumiError {
        let restored: Vec<String> = restored.iter().map(|p| p.display().to_string()).collect();
        let mut e = match self {
            _ if req.guard.script_stopped() => SumiError::resource("the script was stopped")
                .with_hint("Hold less in memory: process data in pieces."),
            _ if timed_out => SumiError::timeout(format!(
                "script exceeded its {} ms timeout",
                req.timeout.as_millis()
            )),
            Fail::Sumi(e) => e,
            // QuickJS cannot always build the error object when it runs out of memory.
            Fail::Js(j) if j.oom || heap_full && j.name == "Uncaught" => {
                SumiError::resource(format!(
                    "script exceeded its heap limit of {} bytes",
                    req.max_heap_bytes
                ))
                .with_hint("Allocate less, process data in pieces, or raise max_heap_mb.")
            }
            Fail::Js(j) => {
                let mut cause = j.cause;
                // module_error is reset per run; QuickJS truncates its own message (long paths
                // lose the tail), so match on the module failure rather than the full text.
                if cause.is_none()
                    && let Some(m) = &module_error
                    && (j.message.contains(&m.message) || j.message.contains("module"))
                {
                    cause = Some(natives::sumi_error_json(m));
                }
                let message = match &cause {
                    Some(c) => format!(
                        "{}: {}",
                        c["code"].as_str().unwrap_or("ERROR"),
                        c["message"].as_str().unwrap_or("")
                    ),
                    None if j.name == "Uncaught" => format!("Uncaught {}", j.message),
                    None => format!("{}: {}", j.name, j.message),
                };
                let mut e = SumiError::script(scrub(&message));
                if let Some(stack) = &j.stack {
                    let stack = clean_stack(stack);
                    if let Some(line) = user_line(&stack, &req.filename) {
                        e = e.with_detail(dk::LINE, json!(line));
                    }
                    e = e.with_detail(dk::STACK, json!(stack));
                }
                for (name, other) in [
                    ("gimp", "GIMP"),
                    ("inkscape", "Inkscape"),
                    ("svg", "Inkscape"),
                ] {
                    if j.message == format!("{name} is not defined") {
                        e = e.with_hint(format!(
                            "{name}.* exists only in a session with a document of {other}, and this one has none: use another session, or start with session.new or session.open."
                        ));
                    }
                }
                if let Some(c) = cause {
                    if let Some(fix) = c["fix_hint"].as_str() {
                        e = e.with_hint(format!(
                            "{} Nothing of this run was kept; details.stack shows where it failed.",
                            fix.trim_end()
                        ));
                    }
                    e = e.with_detail(dk::CAUSE, c);
                }
                e
            }
        };
        e = e.with_detail(dk::LOGS, logs);
        e.with_detail(dk::FILES_RESTORED, json!(restored))
    }
}

/// Remove the `?r=N` module tags and frames that belong to sumi's own helper code.
fn clean_stack(stack: &str) -> String {
    let scrubbed = scrub(stack);
    let kept: Vec<&str> = scrubbed
        .lines()
        .filter(|l| !l.contains("<sumi-core>"))
        .collect();
    kept.join("\n")
}

/// 1-based line of the first stack frame inside the user's file.
fn user_line(stack: &str, filename: &str) -> Option<u64> {
    for l in stack.lines() {
        let l = l.trim();
        let loc = match (l.rfind('('), l.rfind(')')) {
            (Some(a), Some(b)) if a < b => &l[a + 1..b],
            _ => l.strip_prefix("at ").unwrap_or(l),
        };
        let mut parts = loc.rsplitn(3, ':');
        let last = parts.next()?;
        let (line, file) = match (parts.next(), parts.next()) {
            (Some(mid), Some(file)) => (mid, file),
            (None, _) => return None,
            (Some(line), None) => (last, line),
        };
        if file == filename
            && let Ok(n) = line.parse::<u64>()
        {
            return Some(n);
        }
    }
    None
}

fn drive<'js>(ctx: &Ctx<'js>, p: &Promise<'js>) -> Result<(), Fail> {
    loop {
        if p.state() != PromiseState::Pending {
            return Ok(());
        }
        match ctx.drain_jobs() {
            Ok(()) => {
                if p.state() == PromiseState::Pending {
                    return Err(Fail::Sumi(
                        SumiError::script(
                            "the script is waiting on a promise that can never settle (there are no timers or I/O to wait for)",
                        )
                        .with_hint("Command functions are synchronous; do not await timers or events."),
                    ));
                }
            }
            Err(je) => {
                return Err(match je.into_value(ctx) {
                    Ok(v) => Fail::from_value(ctx, v),
                    Err(e) => Fail::from_js(ctx, e),
                });
            }
        }
    }
}

fn settled<'js>(ctx: &Ctx<'js>, p: &Promise<'js>) -> Result<Value<'js>, Fail> {
    match p.result::<Value>() {
        Some(Ok(v)) => Ok(v),
        Some(Err(e)) => Err(Fail::from_js(ctx, e)),
        None => Err(Fail::Sumi(SumiError::internal("promise did not settle"))),
    }
}

fn execute<'js>(ctx: &Ctx<'js>, shared: &Rc<Shared>, req: &ScriptRequest) -> Result<Json, Fail> {
    let _ = shared;
    let promise: Promise<'js> = match hoist_imports(&req.code) {
        None => {
            let src = format!("(async () => {{ {}\n}})()", req.code);
            let mut opts = EvalOptions::default();
            opts.filename = Some(req.filename.clone());
            let v: Value = ctx
                .eval_with_options(src, opts)
                .map_err(|e| Fail::from_js(ctx, e))?;
            v.into_promise().ok_or_else(|| {
                Fail::Sumi(SumiError::internal("script did not produce a promise"))
            })?
        }
        Some(h) => {
            let src = format!(
                "{}export default (async () => {{ {}\n}})();",
                h.header, h.body
            );
            let m = Module::declare(ctx.clone(), req.filename.clone(), src)
                .map_err(|e| Fail::from_js(ctx, e))?;
            let (module, p) = m.eval().map_err(|e| Fail::from_js(ctx, e))?;
            drive(ctx, &p)?;
            settled(ctx, &p)?;
            let def: Value = module.get("default").map_err(|e| Fail::from_js(ctx, e))?;
            def.into_promise().ok_or_else(|| {
                Fail::Sumi(SumiError::internal("script did not produce a promise"))
            })?
        }
    };
    drive(ctx, &promise)?;
    let v = settled(ctx, &promise)?;
    let text = ctx
        .json_stringify(v)
        .map_err(|e| Fail::from_js(ctx, e))?
        .map(|s| s.to_string())
        .transpose()
        .map_err(|e| Fail::from_js(ctx, e))?;
    match text {
        None => Ok(Json::Null),
        Some(s) => {
            if s.len() > req.max_result_bytes {
                return Err(Fail::Sumi(
                    SumiError::resource(format!(
                        "script result is {} bytes, over the {} byte limit",
                        s.len(),
                        req.max_result_bytes
                    ))
                    .with_hint("Return a summary, or write the data to a file with fs.write."),
                ));
            }
            serde_json::from_str(&s).map_err(|e| {
                Fail::Sumi(SumiError::script(format!("result is not valid JSON: {e}")))
            })
        }
    }
}

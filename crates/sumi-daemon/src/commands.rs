//! Command dispatch (DESIGN.md §5.1, §6.3, §8) and the session-scope handlers. The same
//! `exec` serves top-level requests and calls made from inside `script.run`.

use crate::script::DEADLINE;
use crate::session::{Origin, Session, UndoStep};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use sumi_core::guard;
use sumi_core::paths::{Access, Confine};
use sumi_core::runtime::SavedFile;
use sumi_core::*;
use sumi_protocol::messages::build_id;
use sumi_protocol::{PROTOCOL_VERSION, Request};
use sumi_spec::{CommandSpec, Effect, Registry, Scope, search, validator};

/// Per-invocation state: confinement, script flags and what the call changed.
pub(crate) struct Cx {
    pub confine: Confine,
    pub in_script: bool,
    /// `rollback:true` run: persistent commands are refused.
    pub probe: bool,
    pub deadline: Option<Instant>,
    pub mutated: bool,
    /// A session.save ran after the last mutation of this run.
    pub saved_clean: bool,
    pub previews: Vec<String>,
    /// First HOST_CRASHED seen by a command in this run (even if the script caught it).
    pub crash: Option<SumiError>,
}

impl Cx {
    pub fn top() -> Self {
        Self {
            confine: Confine::Unrestricted,
            in_script: false,
            probe: false,
            deadline: None,
            mutated: false,
            saved_clean: false,
            previews: Vec::new(),
            crash: None,
        }
    }
}

pub(crate) fn unknown_command(name: &str) -> SumiError {
    let near = search::nearest(Registry::global(), name);
    let mut e = SumiError::unknown_command(name).with_detail("did_you_mean", json!(near));
    if !near.is_empty() {
        e = e.with_hint(format!(
            "Did you mean {}? `sumi search <words>` lists commands.",
            near.join(", ")
        ));
    }
    e
}

/// Catalogue commands the backend answers without its host.
const HOSTLESS: &[&str] = &["inkscape.font.list"];

fn is_catalog(spec: &CommandSpec) -> bool {
    sumi_spec::CATALOG.contains(&spec.name)
}

fn scope_kind(spec: &CommandSpec) -> Option<BackendKind> {
    match spec.scope {
        Scope::Gimp => Some(BackendKind::Gimp),
        Scope::Inkscape => Some(BackendKind::Inkscape),
        _ => None,
    }
}

fn needs_doc(spec: &CommandSpec) -> bool {
    match spec.scope {
        Scope::Gimp | Scope::Inkscape => true,
        Scope::Session => {
            spec.name.starts_with("snapshot.")
                || matches!(
                    spec.name,
                    "session.save" | "script.run" | "render.preview" | "doc.export" | "doc.inspect"
                )
        }
        Scope::Local => false,
    }
}

/// Resolve every `x-sumi-path` string (including inside arrays and nested objects).
pub(crate) fn confine_params(
    schema: &Value,
    params: &mut Value,
    confine: &Confine,
) -> SumiResult<()> {
    fn walk(schema: &Value, v: &mut Value, c: &Confine, at: &str) -> SumiResult<()> {
        if let Some(access) = schema
            .get("x-sumi-path")
            .and_then(Value::as_str)
            .and_then(Access::parse)
        {
            if let Some(s) = v.as_str() {
                let real = c.resolve(s, access).map_err(|mut e| {
                    e.message = format!("{at}: {}", e.message);
                    e
                })?;
                *v = Value::String(real.to_string_lossy().into_owned());
            }
            return Ok(());
        }
        if let (Some(props), Some(obj)) = (
            schema.get("properties").and_then(Value::as_object),
            v.as_object_mut(),
        ) {
            for (k, sub) in props {
                if let Some(child) = obj.get_mut(k) {
                    walk(sub, child, c, &format!("{at}.{k}"))?;
                }
            }
        }
        if let (Some(items), Some(arr)) = (schema.get("items"), v.as_array_mut()) {
            for (i, e) in arr.iter_mut().enumerate() {
                walk(items, e, c, &format!("{at}[{i}]"))?;
            }
        }
        Ok(())
    }
    walk(schema, params, confine, "params")
}

fn with_defaults(schema: &Value, params: &Value) -> Value {
    let mut out = params.as_object().cloned().unwrap_or_default();
    if let Some(props) = schema.get("properties").and_then(Value::as_object) {
        for (k, sub) in props {
            if let Some(d) = sub.get("default")
                && !out.contains_key(k)
            {
                out.insert(k.clone(), d.clone());
            }
        }
    }
    Value::Object(out)
}

fn str_param<'a>(p: &'a Value, key: &str) -> Option<&'a str> {
    p.get(key).and_then(Value::as_str)
}

fn bool_param(p: &Value, key: &str, default: bool) -> bool {
    p.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn to_json<T: serde::Serialize>(v: &T) -> SumiResult<Value> {
    serde_json::to_value(v).map_err(|e| SumiError::internal(format!("serializing result: {e}")))
}

fn valid_snapshot_name(name: &str) -> SumiResult<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if ok {
        Ok(())
    } else {
        Err(SumiError::validation(format!(
            "invalid snapshot name '{name}': use 1-64 characters from A-Z a-z 0-9 _ - ."
        )))
    }
}

fn native_format_ok(kind: BackendKind, path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match kind {
        BackendKind::Gimp => name.ends_with(".xcf") || name.ends_with(".xcf.gz"),
        BackendKind::Inkscape => name.ends_with(".svg"),
    }
}

fn export_format_from_ext(path: &Path) -> SumiResult<String> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    Ok(match ext.as_str() {
        "png" => "png",
        "jpg" | "jpeg" => "jpg",
        "webp" => "webp",
        "tif" | "tiff" => "tif",
        "bmp" => "bmp",
        "gif" => "gif",
        "pdf" => "pdf",
        "svg" | "svgz" => "svg",
        "eps" => "eps",
        "ps" => "ps",
        _ => {
            return Err(SumiError::validation(format!(
                "cannot tell the export format from '{}'",
                path.display()
            ))
            .with_hint(
                "Use a known extension (.png .jpg .webp .tif .bmp .gif .pdf .svg .svgz .eps .ps) or pass format.",
            ));
        }
    }
    .to_string())
}

fn export_option_applies(kind: BackendKind, format: &str, key: &str) -> bool {
    let ink = kind == BackendKind::Inkscape;
    match key {
        "quality" => kind == BackendKind::Gimp && matches!(format, "jpg" | "webp"),
        "layer" | "crop_to_layer" => kind == BackendKind::Gimp,
        "metadata" | "keep_location" | "copyright" | "creator" => {
            kind == BackendKind::Gimp && matches!(format, "jpg" | "png" | "webp" | "tif")
        }
        "srgb" => kind == BackendKind::Gimp,
        "animate" | "delay_ms" | "loop" => {
            kind == BackendKind::Gimp && matches!(format, "gif" | "webp")
        }
        "lossless" => kind == BackendKind::Gimp && format == "webp",
        "compression" => kind == BackendKind::Gimp && format == "png",
        "colors" | "dither" => kind == BackendKind::Gimp && matches!(format, "png" | "gif"),
        "width" | "height" if kind == BackendKind::Gimp => true,
        "width" | "height" | "background" => ink && format == "png",
        "dpi" => ink && matches!(format, "png" | "pdf" | "eps" | "ps"),
        "area" | "ids" | "id_only" | "page" => ink,
        "trim" | "bleed" | "date" => ink && format == "pdf",
        "clean" | "precision" | "keep_ids" | "embed_images" => {
            ink && matches!(format, "svg" | "plain-svg")
        }
        "text_to_path" => ink && matches!(format, "pdf" | "eps" | "ps" | "svg" | "plain-svg"),
        _ => false,
    }
}

/// The operation in a crash report is sumi's own step; the caller knows the command it sent.
fn name_the_command(mut e: SumiError, cmd: &str, gone_before: bool) -> SumiError {
    let Some(op) = e.details["op"].as_str().map(str::to_string) else {
        return e;
    };
    if e.code != ErrorCode::HostCrashed {
        return e;
    }
    let was = format!("while running {op}");
    if gone_before {
        e.message = e
            .message
            .replace(&was, &format!("before {cmd} began, so {cmd} did not run"));
        return e.with_detail("executed", json!(false));
    }
    if op.starts_with('_') {
        e.message = e.message.replace(&was, &format!("while running {cmd}"));
    }
    e
}

/// What was lost earlier, told before anything else happens.
fn not_run(n: SumiError, cmd: &str) -> SumiError {
    let mut e = n.clone();
    e.message = format!(
        "{cmd} did not run, because you need to know first: {}",
        n.message
    );
    e.retryable = false;
    e.with_detail("executed", json!(false)).with_hint(format!(
        "{} Look at what the document holds now, redo what is missing, then go on: this is said once.",
        n.fix_hint.unwrap_or_default()
    ))
}

fn done_then_lost(n: SumiError, cmd: &str) -> SumiError {
    let mut e = n.clone();
    e.message = format!("{cmd} was done, but then: {}", n.message);
    e.retryable = false;
    e.with_detail("executed", json!(true))
}

fn now_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

fn past_deadline(mut e: SumiError) -> SumiError {
    let Some(ms) = e.details[DEADLINE].as_u64() else {
        return e;
    };
    e.code = ErrorCode::Timeout;
    // The host's figure is what was left of the script's time when the step began.
    let left = e.details["timeout_ms"].take();
    let share = left
        .as_u64()
        .map(|l| format!(", which had the last {l} ms of it"))
        .unwrap_or_default();
    e.message = format!(
        "the script ran past its timeout_ms of {ms} inside {}{share}, so the host had to be stopped",
        e.details["op"].as_str().unwrap_or("a command")
    );
    e.details["timeout_ms"] = json!(ms);
    if !left.is_null() {
        e.details["left_for_step_ms"] = left;
    }
    let back = e.fix_hint.take().unwrap_or_default();
    e.with_hint(format!("Raise timeout_ms, or split the work. {back}"))
}

fn sibling_png(path: &Path, tag: &str) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "preview".into());
    let stem = stem.strip_suffix(".cmp").unwrap_or(&stem).to_string();
    path.with_file_name(format!("{stem}.{tag}.png"))
}

/// The caller knows the file it asked for, not the one beside it.
fn name_target(mut e: SumiError, part: &Path, target: &Path) -> SumiError {
    let (part, target) = (part.display().to_string(), target.display().to_string());
    e.message = e.message.replace(&part, &target);
    e.fix_hint = e.fix_hint.map(|h| h.replace(&part, &target));
    if let Some(m) = e.details["host_message"].as_str() {
        let m = m.replace(&part, &target);
        e.details["host_message"] = json!(m);
    }
    e
}

impl Session {
    /// Asks the host itself: a killed process counts as running until its last thread has ended.
    fn host_is_gone(&mut self) -> bool {
        let Some(b) = self.backend.as_mut() else {
            return false;
        };
        !b.is_alive()
            || !b.survives_crash()
                && b.doc_info()
                    .is_err_and(|e| e.code == ErrorCode::HostCrashed)
    }

    /// Entry point for one top-level request. A host crash anywhere inside is turned into
    /// recovery from the last checkpoint.
    pub fn handle(&mut self, req: &Request) -> SumiResult<Value> {
        let quiet = req.cmd == "session.ping";
        if !quiet {
            let id = req.id.clone().unwrap_or_default();
            self.request = format!("{id}@{}", now_nanos());
            self.files.start(&self.request);
            self.caller = req.client.clone();
        }
        // What a discarding command would throw away is looked at first.
        if matches!(
            req.cmd.as_str(),
            "session.new" | "session.open" | "session.close"
        ) && self.has_doc
            && self.host_is_gone()
        {
            let e = SumiError::host_crashed("the host had stopped since the last command")
                .with_detail("reason", json!("host"));
            let _ = self.handle_crash(e);
        }
        let had_notice = self.notice.is_some();
        let asks = matches!(req.cmd.as_str(), "session.ping" | "session.info");
        if let Some(n) = self.notice.clone()
            && !asks
        {
            self.telling = true;
            return Err(not_run(n, &req.cmd));
        }
        // Another client heard of it first; this one made rounds that were lost.
        if let Some(n) = self.owed_to_caller().filter(|_| !asks && !quiet) {
            self.told_caller();
            return Err(not_run(n, &req.cmd));
        }
        let rev_before = self.rev;
        let spec = Registry::global().get(&req.cmd).filter(|_| !quiet);
        self.running = spec.map(|s| s.name).into_iter().collect();
        if !quiet {
            self.env.memory.state.begin_work();
        }
        let r = self.attempt(req);
        if !quiet {
            self.env.memory.state.end_work();
        }
        if r.is_ok() && self.rev != rev_before && self.has_doc {
            self.record_round(self.rev);
        }
        let mut unrecorded = None;
        if !quiet && !self.done {
            if r.is_ok() {
                self.done_id = Some(self.request.clone());
            }
            unrecorded = self.sync_manifest().err();
            self.checkpoint_at_once();
        }
        if r.is_ok() {
            self.files.commit();
        } else {
            self.files.restore();
        }
        // What went missing while this was carried out is part of the answer, and is the answer
        // when it took this call's own work with it.
        self.telling = !had_notice && self.notice.is_some();
        let r = match (r, self.notice.clone()) {
            (Ok(_), Some(n)) if self.telling => Err(done_then_lost(n, &req.cmd)),
            (r, _) => r,
        };
        r.map(|mut v| {
            if let Some(p) = self.env.memory.problem.as_ref().filter(|_| {
                matches!(req.cmd.as_str(), "session.new" | "session.open") && v.is_object()
            }) {
                v["settings_warning"] = json!(format!("{p}; the default is used instead"));
            }
            if let Some(e) = unrecorded {
                v["record_warning"] = json!(format!(
                    "this is done, but sumi could not write it down ({}): should its daemon be killed now, the session comes back older than this without saying so. Free some space and session.save",
                    e.message
                ));
            }
            if let Some(n) = self
                .notice
                .clone()
                .or_else(|| self.owed_to_caller())
                .filter(|_| v.is_object())
            {
                v["notice"] = json!(n);
            }
            if spec.is_some_and(|s| s.effect == Effect::Mutate || s.name == "script.run") {
                self.report_memory(&mut v);
            }
            v
        })
    }

    fn attempt(&mut self, req: &Request) -> SumiResult<Value> {
        let gone_before = self.has_doc && self.backend.as_mut().is_some_and(|b| !b.is_alive());
        let r = self
            .settle_unrestored(&req.cmd)
            .and_then(|()| self.dispatch_top(req))
            .map_err(|e| name_the_command(e, &req.cmd, gone_before));
        let r = match self.set_aside.take() {
            Some(p) => r
                .map(|mut v| {
                    v["unrestored"] = json!(p);
                    v
                })
                .map_err(|e| e.with_detail("unrestored", json!(p))),
            None => r,
        };
        match r {
            // The guard stopped a script, or a helper process, rather than the host.
            Err(e) if e.code != ErrorCode::HostCrashed => {
                Err(match self.env.memory.state.take_stop() {
                    Some(k) => self.explain_memory(
                        SumiError::resource(format!("{}: {}", e.message, k.message))
                            .with_details(e.details)
                            .with_detail("reason", json!("memory"))
                            .with_detail("memory", k.details),
                    ),
                    None => self.explain_disk(e),
                })
            }
            Err(e) if e.code == ErrorCode::HostCrashed && self.backend.is_some() => {
                Err(past_deadline(self.handle_crash(e)))
            }
            r => r,
        }
    }

    /// Rounds tell what the session holds, so that growth shows before it is a problem.
    fn report_memory(&self, result: &mut Value) {
        let Some(out) = result.as_object_mut() else {
            return;
        };
        let warning = self
            .tight_memory()
            .or_else(|| self.named_note())
            .filter(|_| !out.contains_key("memory_warning"));
        if let Some(w) = warning {
            out.insert("memory_warning".into(), json!(w));
        }
        if self.running.first() == Some(&"script.run") {
            out.insert(
                "memory".into(),
                json!({
                    "session_bytes": guard::tree_use(std::process::id()),
                    "available_bytes": self.env.memory.tightest().available,
                    "document_bytes": self.weight.document_bytes,
                    "undo_bytes": self.undo_bytes(),
                    "snapshot_bytes": self.named_bytes(),
                }),
            );
        }
    }

    fn dispatch_top(&mut self, req: &Request) -> SumiResult<Value> {
        if req.protocol != PROTOCOL_VERSION {
            return Err(SumiError::new(
                ErrorCode::ProtocolMismatch,
                format!("this daemon speaks protocol {PROTOCOL_VERSION}"),
            ));
        }
        let spec = Registry::global()
            .get(&req.cmd)
            .ok_or_else(|| unknown_command(&req.cmd))?;
        if spec.scope == Scope::Local {
            return Err(SumiError::unsupported(format!(
                "{} is answered by the sumi CLI or MCP process, not by a session daemon",
                spec.name
            ))
            .with_hint("Run it with `sumi <command>`, or use the MCP sumi_describe tool."));
        }
        let mut cx = Cx::top();
        let params = self.prepare(spec, req.params.clone(), &cx)?;
        match spec.name {
            "script.run" => self.script_round(params),
            "snapshot.restore" => {
                let name = str_param(&params, "name").unwrap_or_default();
                if !self.named.contains_key(name) {
                    return Err(self.missing_snapshot(name));
                }
                self.round_cmd(spec, params)
            }
            _ if spec.effect == Effect::Mutate => self.round_cmd(spec, params),
            _ => self.exec(spec, params, &mut cx),
        }
    }

    /// Validate, confine and check session state for one call (the shared front of top-level
    /// and script dispatch).
    pub fn prepare(&mut self, spec: &CommandSpec, mut params: Value, cx: &Cx) -> SumiResult<Value> {
        // The wrong kind of session explains a call better than its missing parameters do.
        self.check_state(spec)?;
        validator::check(spec, &params)?;
        confine_params(&spec.params, &mut params, &cx.confine)?;
        Ok(params)
    }

    fn check_state(&self, spec: &CommandSpec) -> SumiResult<()> {
        if !needs_doc(spec) {
            return Ok(());
        }
        if !self.has_doc {
            if is_catalog(spec) {
                return Ok(());
            }
            return Err(match scope_kind(spec) {
                Some(k) => SumiError::invalid_state(format!(
                    "{} needs an open {} document and this session has none",
                    spec.name,
                    k.as_str()
                ))
                .with_hint(format!(
                    "Run session.new --backend {} --width W --height H, or session.open --path FILE, in this session first.",
                    k.as_str()
                )),
                None => SumiError::invalid_state("no document is open")
                    .with_hint("Open or create one first with session.open or session.new."),
            });
        }
        let (want, other) = match spec.scope {
            Scope::Gimp => (BackendKind::Gimp, BackendKind::Inkscape),
            Scope::Inkscape => (BackendKind::Inkscape, BackendKind::Gimp),
            _ => return Ok(()),
        };
        if self.kind != Some(want) {
            return Err(SumiError::unsupported(format!(
                "{} needs a {} session, this one is {}",
                spec.name,
                want.as_str(),
                self.kind.unwrap_or(other).as_str()
            )));
        }
        Ok(())
    }

    fn missing_snapshot(&self, name: &str) -> SumiError {
        SumiError::not_found(format!("no snapshot named '{name}'"))
            .with_detail("known", json!(self.named.keys().collect::<Vec<_>>()))
            .with_hint(
                self.history_note()
                    .filter(|_| self.named.is_empty())
                    .unwrap_or_else(|| "Run snapshot.list to see the named snapshots.".into()),
            )
    }

    /// One mutating backend command (or snapshot.restore) as its own round.
    fn round_cmd(&mut self, spec: &CommandSpec, params: Value) -> SumiResult<Value> {
        let pre = self.begin_round()?;
        let mut cx = Cx::top();
        let restores = str_param(&params, "name").map(str::to_string);
        match self.exec(spec, params, &mut cx) {
            Ok(mut v) => {
                let mutated = cx.mutated || self.generation_changed(&pre);
                self.commit_round(pre, mutated, true);
                if spec.name == "snapshot.restore" {
                    let of = restores.and_then(|n| self.named.get(&n)?.state);
                    self.history.was_restore(of);
                    v["round"] = json!(self.round);
                }
                Ok(v)
            }
            Err(e) => Err(self.abort_round(pre, e)),
        }
    }

    /// Run one already-prepared command. No round bookkeeping.
    pub fn exec(&mut self, spec: &CommandSpec, params: Value, cx: &mut Cx) -> SumiResult<Value> {
        let depth = self.running.len();
        if self.running.last() != Some(&spec.name) {
            self.running.push(spec.name);
        }
        let r = self.exec_command(spec, params, cx);
        // A script may not look at what a command returns; its result says it again.
        if cx.in_script
            && let Ok(v) = &r
            && let Some(found) = v["warnings"].as_array()
        {
            for w in found {
                if self.script_warnings.len() < 20 {
                    crate::script::add_warning(&mut self.script_warnings, w);
                }
            }
        }
        // Kept for the report when it killed the host.
        if !matches!(&r, Err(e) if e.code == ErrorCode::HostCrashed) {
            self.running.truncate(depth);
        }
        r
    }

    fn exec_command(
        &mut self,
        spec: &CommandSpec,
        params: Value,
        cx: &mut Cx,
    ) -> SumiResult<Value> {
        match spec.name {
            "session.new" => self.session_new(&params),
            "session.open" => self.session_open(&params),
            "session.info" => self.session_info(),
            "session.ping" => Ok(json!({
                "pong": true, "protocol": PROTOCOL_VERSION, "build": build_id()
            })),
            "session.save" => {
                let r = self.save_document(str_param(&params, "path"), &params)?;
                cx.saved_clean = true;
                Ok(r)
            }
            "session.close" => {
                let mut saved = Value::Null;
                if bool_param(&params, "save", false) && self.has_doc {
                    let r = self.save_document(None, &json!({}))?;
                    saved = r["path"].clone();
                }
                self.close();
                Ok(json!({"closed": true, "saved": saved}))
            }
            "script.run" => Err(SumiError::internal("script.run reached exec")),
            "snapshot.save" => self.snapshot_save(&params, cx.in_script),
            "snapshot.restore" => self.snapshot_restore(&params, cx),
            "snapshot.list" => Ok(self.snapshot_list()),
            "snapshot.delete" => self.snapshot_delete(&params),
            "snapshot.undo" => self.snapshot_undo(&params),
            "render.preview" => self.render_preview(&params, cx),
            "doc.export" => self.doc_export(&params),
            "doc.inspect" => {
                let q = with_defaults(&spec.params, &params);
                self.bk()?.inspect(&q)
            }
            "image.stats" => self.image_stats(&params),
            "image.compare" => self.image_compare(&params),
            _ => self.backend_command(spec, params, cx),
        }
    }

    fn backend_command(
        &mut self,
        spec: &CommandSpec,
        params: Value,
        cx: &mut Cx,
    ) -> SumiResult<Value> {
        if !matches!(spec.scope, Scope::Gimp | Scope::Inkscape) {
            return Err(SumiError::internal(format!(
                "no handler for session command {}",
                spec.name
            )));
        }
        let ctx = CallContext {
            session_dir: self.session_dir.clone(),
            scratch_dir: self.session_dir.join("scratch"),
            in_script: cx.in_script,
            deadline: cx.deadline,
        };
        if !self.has_doc
            && is_catalog(spec)
            && let Some(k) = scope_kind(spec)
        {
            if HOSTLESS.contains(&spec.name) {
                self.make_backend(k)?;
            } else {
                self.ensure_backend(k)?;
            }
        }
        // Inkscape state is its text: a command mutated iff the generation moved.
        let gen_before = self.bk()?.svg().map(|d| d.generation());
        let mut r = self.bk()?.call(spec.name, params, &ctx);
        // The bridge marks calls that only read, which then cost no undo step.
        let marker = match &mut r {
            Ok(Value::Object(o)) => o.remove("_mutated"),
            _ => None,
        };
        let read_only = marker == Some(Value::Bool(false));
        if spec.effect == Effect::Mutate && spec.scope == Scope::Gimp && !read_only {
            cx.mutated = true;
            cx.saved_clean = false;
        }
        if gen_before.is_some() && self.bk()?.svg().map(|d| d.generation()) != gen_before {
            cx.mutated = true;
            cx.saved_clean = false;
        }
        r
    }

    // ---- session.new / open / info / save

    fn session_new(&mut self, p: &Value) -> SumiResult<Value> {
        let kind = str_param(p, "backend")
            .and_then(BackendKind::parse)
            .ok_or_else(|| SumiError::validation("backend must be gimp or inkscape"))?;
        let req = NewDocument {
            width: p["width"].as_f64().unwrap_or(0.0),
            height: p["height"].as_f64().unwrap_or(0.0),
            background: str_param(p, "background").map(String::from),
            resolution: Some(p.get("resolution").and_then(Value::as_f64).unwrap_or(72.0)),
            mode: Some(str_param(p, "mode").unwrap_or("rgb").to_string()),
            units: Some(str_param(p, "units").unwrap_or("px").to_string()),
        };
        let released = self.set_reproducible(p, kind)?;
        self.ensure_backend(kind)?;
        let info = match self.bk()?.new_document(&req) {
            Err(e) if released && e.code != ErrorCode::HostCrashed => {
                return Err(self.reload_released(e));
            }
            r => r?,
        };
        self.adopt_document(&info);
        self.weigh();
        self.origin = Some(Origin::New(req, self.rev));
        to_json(&info)
    }

    /// Apply the `reproducible` option. GIMP reads it when it starts, so one that runs otherwise is
    /// restarted; true when that put the open document aside.
    fn set_reproducible(&mut self, p: &Value, kind: BackendKind) -> SumiResult<bool> {
        let want = bool_param(p, "reproducible", false);
        if want && kind != BackendKind::Gimp {
            return Err(SumiError::unsupported("reproducible is for GIMP")
                .with_hint("Inkscape exports of the same document are identical anyway."));
        }
        if self.env.reproducible.swap(want, Ordering::Relaxed) == want
            || kind != BackendKind::Gimp
            || self.backend.as_ref().map(|b| b.kind()) != Some(kind)
        {
            return Ok(false);
        }
        if self.release_large_document(true)? {
            return Ok(true);
        }
        self.bk()?.recover(None)?;
        Ok(false)
    }

    fn session_open(&mut self, p: &Value) -> SumiResult<Value> {
        let path = PathBuf::from(str_param(p, "path").unwrap_or_default());
        let kind = match str_param(p, "backend").and_then(BackendKind::parse) {
            Some(k) => k,
            None => BackendKind::for_path(&path).ok_or_else(|| {
                SumiError::validation(format!(
                    "cannot tell which backend opens '{}'",
                    path.display()
                ))
                .with_hint(format!(
                    "Use one of: gimp {}; inkscape {}; or pass backend.",
                    GIMP_OPEN_EXTENSIONS.join(" "),
                    INKSCAPE_OPEN_EXTENSIONS.join(" ")
                ))
            })?,
        };
        if !path.is_file() {
            return Err(SumiError::not_found(format!(
                "{} is not a file",
                path.display()
            )));
        }
        let released = self.set_reproducible(p, kind)?
            || kind == BackendKind::Gimp && self.release_large_document(false)?;
        let strict = bool_param(p, "strict", false);
        // Into the other program: the old document stays until the new one is loaded.
        let info = if self.has_doc && self.kind != Some(kind) {
            self.open_beside(kind, &path, strict)?
        } else {
            self.ensure_backend(kind)?;
            let bk = self.bk()?;
            let opened = if strict {
                bk.open_strict(&path)
            } else {
                bk.open_document(&path)
            };
            match opened {
                Err(e) if released && e.code != ErrorCode::HostCrashed => {
                    return Err(self.reload_released(e));
                }
                r => r?,
            }
        };
        self.adopt_document(&info);
        self.weigh();
        self.origin = Some(Origin::File(SavedFile::new(&path, 0, self.rev)));
        to_json(&info)
    }

    fn session_info(&mut self) -> SumiResult<Value> {
        let doc = if self.has_doc {
            let d = self.bk()?.doc_info()?;
            self.doc_path = d.path.clone();
            Some(d)
        } else {
            None
        };
        let info = SessionInfo {
            session: self.name.clone(),
            daemon_pid: std::process::id(),
            protocol: PROTOCOL_VERSION,
            build: build_id(),
            backend: self.kind.filter(|_| self.has_doc),
            host: self.backend.as_ref().map(|b| b.host_info()),
            doc,
            dirty: self.dirty,
            reproducible: self.env.reproducible.load(Ordering::Relaxed),
            round: self.round,
            snapshots: self.named.len() as u64,
            undo_depth: self.undo.len() as u64,
            memory: self.memory_info(),
            idle_timeout_secs: self.args.idle_timeout.as_secs(),
            session_dir: self.session_dir.clone(),
            log_path: self.rt.log_path(&self.name),
            recovery: self.recovery.clone(),
        };
        to_json(&info)
    }

    fn save_document(&mut self, path: Option<&str>, p: &Value) -> SumiResult<Value> {
        let overwrite = bool_param(p, "overwrite", false);
        let kind = self
            .kind
            .ok_or_else(|| SumiError::invalid_state("no document is open"))?;
        let current = self.bk()?.doc_info()?.path;
        let target = match path {
            Some(s) => PathBuf::from(s),
            None => current.clone().ok_or_else(|| {
                SumiError::validation("the document has no path yet")
                    .with_hint("Pass path, e.g. session.save {path:'/work/a.xcf'}.")
            })?,
        };
        if !native_format_ok(kind, &target) {
            return Err(SumiError::validation(format!(
                "{} is not a native {} file",
                target.display(),
                kind.as_str()
            ))
            .with_hint(match kind {
                BackendKind::Gimp => "Save as .xcf or .xcf.gz; use doc.export for PNG/JPEG.",
                BackendKind::Inkscape => "Save as .svg; use doc.export for PNG/PDF.",
            }));
        }
        let same = current.as_deref() == Some(target.as_path());
        if target.exists() && !same && !overwrite {
            return Err(SumiError::already_exists(format!(
                "{} already exists",
                target.display()
            )));
        }
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let files = self.files.clone();
        let out = files.output(&target)?;
        let part = out.part().to_path_buf();
        let was = self.doc_path.clone();
        let done = self
            .bk()?
            .save_document(&part)
            .map_err(|e| disk::explain(name_target(e, &part, &target), &[&target]))
            .and_then(|saved| Ok((saved, out.finish()?)));
        if done.is_err()
            && let Some(b) = self.backend.as_mut()
        {
            b.set_document_path(was);
        }
        let (mut saved, ()) = done?;
        saved.path = target.clone();
        self.bk()?.set_document_path(Some(target.clone()));
        self.doc_path = Some(target);
        self.dirty = false;
        self.ckpt_pending = true;
        if self.checkpoint.is_none() {
            // The file will do.
            self.unsaved_work = Duration::ZERO;
        }
        self.origin = Some(Origin::File(SavedFile::new(
            &saved.path,
            self.round,
            self.rev,
        )));
        let doc = self.bk()?.doc_info()?;
        Ok(json!({"path": saved.path, "bytes": saved.bytes, "doc": doc}))
    }

    // ---- snapshots

    pub fn snapshot_save(&mut self, p: &Value, in_round: bool) -> SumiResult<Value> {
        let name = str_param(p, "name").unwrap_or_default().to_string();
        valid_snapshot_name(&name)?;
        let overwrite = bool_param(p, "overwrite", false);
        if self.named.contains_key(&name) && !overwrite {
            return Err(SumiError::already_exists(format!(
                "snapshot '{name}' already exists"
            )));
        }
        self.name_snapshot(&name, in_round)?;
        let mut out = json!({"name": name, "round": self.round});
        if let Some(w) = self.named_note() {
            out["warning"] = json!(w);
        }
        Ok(out)
    }

    fn snapshot_restore(&mut self, p: &Value, cx: &mut Cx) -> SumiResult<Value> {
        let name = str_param(p, "name").unwrap_or_default();
        let id = self
            .named
            .get(name)
            .map(|n| n.id)
            .ok_or_else(|| self.missing_snapshot(name))?;
        let info = self.bk()?.snapshot_restore(id)?;
        self.doc_path = info.path.clone();
        self.reset_engine();
        cx.mutated = true;
        cx.saved_clean = false;
        Ok(json!({"name": name, "doc": info, "round": self.round}))
    }

    fn snapshot_list(&self) -> Value {
        let mut out = self.snapshot_list_base();
        let notes: Vec<String> = [self.undo_note(), self.named_note()]
            .into_iter()
            .flatten()
            .collect();
        if !notes.is_empty() {
            let n = notes.join("; ");
            out["note"] = json!(n);
        }
        out
    }

    fn snapshot_list_base(&self) -> Value {
        let sizes = self.sizes_of_named();
        let mut snaps: Vec<_> = self.named.iter().collect();
        snaps.sort_by_key(|(_, n)| n.id);
        json!({
            "snapshots": snaps.iter().map(|(name, n)| json!({
                "name": name, "round": n.round, "created_unix_ms": n.created_unix_ms,
                "bytes": sizes[&n.id]
            })).collect::<Vec<_>>(),
            "undo_depth": self.undo.len(),
            "undo_bytes": self.undo_bytes(),
        })
    }

    fn snapshot_delete(&mut self, p: &Value) -> SumiResult<Value> {
        let name = str_param(p, "name").unwrap_or_default();
        let snap = self
            .named
            .remove(name)
            .ok_or_else(|| self.missing_snapshot(name))?;
        self.forget_named(&snap);
        Ok(json!({"deleted": name}))
    }

    fn snapshot_undo(&mut self, p: &Value) -> SumiResult<Value> {
        let available = self.undo.len();
        if available == 0 {
            return Err(SumiError::invalid_state("nothing to undo").with_hint(
                self.history_note().unwrap_or_else(|| {
                    "History only holds committed rounds since the document was opened.".into()
                }),
            ));
        }
        let wanted = p.get("steps").and_then(Value::as_u64).unwrap_or(1) as usize;
        let steps = wanted.min(available);
        let UndoStep {
            id: target, state, ..
        } = self.undo[available - steps];
        let info = self.bk()?.snapshot_restore(target)?;
        for step in self.undo.split_off(available - steps) {
            self.forget_undone(step);
        }
        self.round = self.round.saturating_sub(steps as u64);
        self.rev += 1;
        let size = (info.width, info.height);
        self.history.undo(self.rev, self.round, size, state);
        self.dirty = true;
        self.ckpt_pending = true;
        self.unsaved_work += Duration::from_millis(1);
        self.doc_path = info.path.clone();
        self.reset_engine();
        let mut out = json!({"undone": steps, "round": self.round, "doc": info});
        if steps < wanted
            && let Some(n) = self.undo_note()
        {
            out["note"] = json!(n);
        }
        Ok(out)
    }

    // ---- previews, export, images

    fn alloc_preview_path(&mut self) -> PathBuf {
        loop {
            let n = self.next_preview;
            self.next_preview += 1;
            let p = self.rt.previews_dir(&self.name).join(format!("{n:04}.png"));
            if !p.exists() && !sibling_png(&p, "cmp").exists() {
                return p;
            }
        }
    }

    pub fn render_preview(&mut self, p: &Value, cx: &mut Cx) -> SumiResult<Value> {
        let max_size = p.get("max_size").and_then(Value::as_u64).unwrap_or(1024) as u32;
        let region = match p.get("region") {
            Some(r) => {
                let rect: Rect = serde_json::from_value(r.clone())
                    .map_err(|e| SumiError::validation(format!("region: {e}")))?;
                if rect.width <= 0.0 || rect.height <= 0.0 {
                    return Err(SumiError::validation("region must have a positive size"));
                }
                Some(rect)
            }
            None => None,
        };
        let page = match p.get("page") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_u64()
                    .filter(|n| (1..=u32::MAX as u64).contains(n))
                    .ok_or_else(|| SumiError::validation("page must be a whole number from 1"))?
                    as u32,
            ),
        };
        if page.is_some() && self.kind == Some(BackendKind::Gimp) {
            return Err(SumiError::validation(
                "page is for Inkscape documents with inkscape:page elements",
            )
            .with_hint("Use region for a part of a GIMP image."));
        }
        let path = match str_param(p, "path") {
            Some(s) => {
                let path = PathBuf::from(s);
                if path.exists() && !bool_param(p, "overwrite", false) {
                    return Err(SumiError::already_exists(format!(
                        "{} already exists",
                        path.display()
                    ))
                    .with_hint("Pass overwrite:true (--overwrite) to replace it, or omit path for a new file in the previews directory."));
                }
                path
            }
            None => self.alloc_preview_path(),
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let files = self.files.clone();
        let file = files.output(&path)?;
        let part = file.part().to_path_buf();
        let mut img = self
            .bk()?
            .preview(&PreviewRequest {
                path: part.clone(),
                max_size,
                region,
                page,
                background: str_param(p, "background").map(String::from),
                apart: false,
            })
            .map_err(|e| name_target(e, &part, &path))?;
        file.finish()?;
        img.path = path;
        let stats = sumi_imaging::stats(&img.path, None)?;
        let mut out = json!({
            "path": img.path, "width": img.width, "height": img.height, "stats": stats
        });
        if !img.warnings.is_empty() {
            out["warnings"] = json!(img.warnings);
        }
        if let Some(reference) = str_param(p, "reference") {
            self.room_for_images(&img.path, Some(Path::new(reference)))?;
            let cmp = sumi_imaging::compare(
                &img.path,
                Path::new(reference),
                &sibling_png(&img.path, "diff"),
                &sibling_png(&img.path, "cmp"),
                8,
            )?;
            out["reference"] = to_json(&cmp)?;
        }
        cx.previews.push(img.path.to_string_lossy().into_owned());
        let whole = region.is_none() && page.is_none() && p.get("background").is_none();
        let side = img.width.max(img.height);
        let size = self.weight.width.max(self.weight.height);
        if whole
            && !cx.in_script
            && (side >= 512 || self.kind == Some(BackendKind::Gimp) && f64::from(side) >= size)
        {
            self.history.offer(&img.path, img.width, img.height);
        }
        Ok(out)
    }

    fn doc_export(&mut self, p: &Value) -> SumiResult<Value> {
        let kind = self
            .kind
            .ok_or_else(|| SumiError::invalid_state("no document is open"))?;
        let path = PathBuf::from(str_param(p, "path").unwrap_or_default());
        let overwrite = bool_param(p, "overwrite", false);
        let format = match str_param(p, "format") {
            Some(f) => f.to_string(),
            None => export_format_from_ext(&path)?,
        };
        let allowed: &[&str] = match kind {
            BackendKind::Gimp => &["png", "jpg", "webp", "tif", "bmp", "gif"],
            BackendKind::Inkscape => &["png", "pdf", "svg", "plain-svg", "eps", "ps"],
        };
        if !allowed.contains(&format.as_str()) {
            return Err(SumiError::validation(format!(
                "{} sessions cannot export '{format}'",
                kind.as_str()
            ))
            .with_hint(format!(
                "Formats for {}: {}.",
                kind.as_str(),
                allowed.join(" ")
            )));
        }
        let mut options = Map::new();
        // Whatever the spec lets through is either used or refused, never dropped.
        for (key, v) in p.as_object().into_iter().flatten() {
            if matches!(key.as_str(), "path" | "format" | "overwrite") {
                continue;
            }
            if !export_option_applies(kind, &format, key) {
                return Err(SumiError::validation(format!(
                    "option '{key}' does not apply to {} {format} export",
                    kind.as_str()
                ))
                .with_hint("Run `sumi describe doc.export` for which options go with which backend and format."));
            }
            options.insert(key.clone(), v.clone());
        }
        if options.contains_key("keep_location") && options.get("metadata") != Some(&json!(true)) {
            return Err(
                SumiError::validation("'keep_location' needs metadata: true")
                    .with_hint("Without metadata nothing about the place is written."),
            );
        }
        for key in ["precision", "keep_ids"] {
            if options.contains_key(key) && options.get("clean") != Some(&json!(true)) {
                return Err(SumiError::validation(format!("'{key}' needs clean: true"))
                    .with_hint("Pass clean: true with it, or leave it out."));
            }
        }
        let defaults = [
            ("quality", json!(90)),
            ("area", json!("page")),
            ("text_to_path", json!(false)),
        ];
        for (key, d) in defaults {
            if export_option_applies(kind, &format, key) && !options.contains_key(key) {
                options.insert(key.to_string(), d);
            }
        }
        // Inkscape ignores these without a word.
        if kind == BackendKind::Inkscape && format != "png" {
            if options.get("area").is_some_and(|a| a != "page") {
                return Err(SumiError::validation(format!(
                    "{format} always holds the whole page: 'area' works for png"
                ))
                .with_hint(
                    "For a part of the drawing export svg or pdf with ids and id_only: true.",
                ));
            }
            if options.contains_key("ids") {
                if matches!(format.as_str(), "eps" | "ps") {
                    return Err(SumiError::validation(format!(
                        "{format} always holds the whole page: 'ids' works for png, svg and pdf"
                    ))
                    .with_hint("Export pdf with ids and id_only: true instead."));
                }
                if options.get("id_only") != Some(&json!(true)) {
                    return Err(SumiError::validation(format!(
                        "{format} crops to 'ids' only with id_only: true"
                    ))
                    .with_hint(
                        "Add id_only: true; everything else is then left out of the file.",
                    ));
                }
            }
        }
        if options.contains_key("ids") && !options.contains_key("id_only") {
            options.insert("id_only".into(), json!(false));
        }
        if path.exists() && !overwrite {
            return Err(SumiError::already_exists(format!(
                "{} already exists",
                path.display()
            )));
        }
        if let Some(dir) = path.parent() {
            disk::require(self.env.memory.disk_headroom(), dir)?;
            std::fs::create_dir_all(dir)?;
        }
        let files = self.files.clone();
        let file = files.output(&path)?;
        let part = file.part().to_path_buf();
        let mut r = self
            .bk()?
            .export(&ExportRequest {
                path: part.clone(),
                format: format.clone(),
                overwrite,
                options: Value::Object(options),
            })
            .map_err(|e| disk::explain(name_target(e, &part, &path), &[&path]))?;
        file.finish()?;
        r.path = path;
        let mut out = json!({"path": r.path, "bytes": r.bytes, "format": format});
        if let Some(before) = r.bytes_before {
            out["bytes_before"] = json!(before);
        }
        if let Some(l) = r.location {
            out["location"] = json!(l);
        }
        if let Some(w) = r.width {
            out["width"] = json!(w);
        }
        if let Some(h) = r.height {
            out["height"] = json!(h);
        }
        if !r.warnings.is_empty() {
            out["warnings"] = json!(r.warnings);
        }
        Ok(out)
    }

    fn image_stats(&mut self, p: &Value) -> SumiResult<Value> {
        let region = match p.get("region") {
            Some(r) => Some(
                serde_json::from_value::<Rect>(r.clone())
                    .map_err(|e| SumiError::validation(format!("region: {e}")))?,
            ),
            None => None,
        };
        self.room_for_images(Path::new(str_param(p, "path").unwrap_or_default()), None)?;
        let stats =
            sumi_imaging::stats(Path::new(str_param(p, "path").unwrap_or_default()), region)?;
        to_json(&stats)
    }

    /// Measuring an image, or comparing it, which holds it, the other, the difference and all
    /// three side by side.
    fn room_for_images(&self, a: &Path, other: Option<&Path>) -> SumiResult<()> {
        let (raw, rgba) = sumi_imaging::decoded_size(a)?;
        let mut need = raw + rgba;
        if let Some(b) = other {
            let (raw_b, rgba_b) = sumi_imaging::decoded_size(b)?;
            need = raw + raw_b + rgba_b + 6 * rgba;
        }
        self.env
            .memory
            .require(need, &format!("looking at {}", a.display()))
    }

    fn image_compare(&mut self, p: &Value) -> SumiResult<Value> {
        let threshold = p.get("threshold").and_then(Value::as_u64).unwrap_or(8);
        if threshold > 255 {
            return Err(SumiError::validation("threshold must be 0-255"));
        }
        let out = match str_param(p, "out") {
            Some(s) => PathBuf::from(s),
            None => {
                let n = self.next_preview;
                self.next_preview += 1;
                self.rt
                    .previews_dir(&self.name)
                    .join(format!("{n:04}.cmp.png"))
            }
        };
        if let Some(dir) = out.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let files = self.files.clone();
        let diff = sibling_png(&out, "diff");
        let (f1, f2) = (files.output(&diff)?, files.output(&out)?);
        let path = |k| Path::new(str_param(p, k).unwrap_or_default());
        self.room_for_images(path("a"), Some(path("b")))?;
        let mut r = sumi_imaging::compare(
            Path::new(str_param(p, "a").unwrap_or_default()),
            Path::new(str_param(p, "b").unwrap_or_default()),
            f1.part(),
            f2.part(),
            threshold as u8,
        )?;
        f1.finish()?;
        f2.finish()?;
        (r.diff_path, r.path) = (diff, out);
        to_json(&r)
    }
}

#[cfg(test)]
mod export_option_tests {
    use super::*;

    #[test]
    fn clean_options_are_for_inkscape_svg_only() {
        for key in ["clean", "precision", "keep_ids"] {
            for format in ["svg", "plain-svg"] {
                assert!(export_option_applies(BackendKind::Inkscape, format, key));
            }
            assert!(!export_option_applies(BackendKind::Inkscape, "png", key));
            assert!(!export_option_applies(BackendKind::Gimp, "png", key));
        }
    }

    #[test]
    fn png_size_options_are_gimp_only() {
        let g = BackendKind::Gimp;
        let i = BackendKind::Inkscape;
        assert!(export_option_applies(g, "png", "compression"));
        assert!(!export_option_applies(g, "jpg", "compression"));
        assert!(export_option_applies(g, "png", "colors"));
        assert!(export_option_applies(g, "gif", "dither"));
        assert!(!export_option_applies(g, "webp", "colors"));
        for key in ["compression", "colors", "dither"] {
            assert!(!export_option_applies(i, "png", key), "{key}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timeout_names_the_scripts_own_limit_and_the_steps_share() {
        let e = SumiError::host_crashed("GIMP did not answer")
            .with_detail("op", json!("gimp.filter.apply"))
            .with_detail("timeout_ms", json!(64932))
            .with_detail(DEADLINE, json!(150000));
        let e = past_deadline(e);
        assert_eq!(e.code, ErrorCode::Timeout);
        assert_eq!(e.details["timeout_ms"], 150000);
        assert_eq!(e.details["left_for_step_ms"], 64932);
        assert!(
            e.message.contains("150000") && e.message.contains("last 64932 ms"),
            "{}",
            e.message
        );
    }
}

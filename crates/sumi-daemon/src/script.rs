//! `script.run`: one round around the script engine, plus the [`ScriptHost`] the engine calls
//! back into (DESIGN.md §6.3, §7).

use crate::commands::{Cx, confine_params, unknown_command};
use crate::session::Session;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use sumi_core::paths::Confine;
use sumi_core::script::error_details::FILES_RESTORED;
use sumi_core::script::{ScriptHost, ScriptOutcome, ScriptRequest};
use sumi_core::*;
use sumi_script::ScriptEngine;
use sumi_spec::{Registry, Scope, ScriptAccess, validator};

/// Results larger than this go to a file in the session scratch directory.
const MAX_INLINE_RESULT: usize = 1024 * 1024;
const MAX_RESULT_BYTES: usize = 64 * 1024 * 1024;
/// Marks a host that was stopped because the script's own time was up.
pub(crate) const DEADLINE: &str = "script_timeout_ms";
const MAX_LOG_BYTES: usize = 1024 * 1024;

pub(crate) struct RunHost<'a> {
    pub s: &'a mut Session,
    pub cx: &'a mut Cx,
}

impl ScriptHost for RunHost<'_> {
    fn backend(&self) -> Option<BackendKind> {
        self.s.kind.filter(|_| self.s.has_doc)
    }

    fn call(&mut self, cmd: &str, params: Value) -> SumiResult<Value> {
        let spec = Registry::global()
            .get(cmd)
            .ok_or_else(|| unknown_command(cmd))?;
        if spec.scope == Scope::Local {
            return Err(SumiError::unsupported(format!(
                "{cmd} is not available inside script.run"
            )));
        }
        if spec.script == ScriptAccess::Refused {
            return Err(
                SumiError::unsupported(format!("{cmd} cannot be called from script.run"))
                    .with_hint("Make this call as its own request, before or after the script."),
            );
        }
        if self.cx.probe
            && matches!(
                spec.name,
                "session.save"
                    | "doc.export"
                    | "snapshot.save"
                    | "snapshot.restore"
                    | "snapshot.delete"
            )
        {
            return Err(SumiError::unsupported(format!(
                "{cmd} is not allowed in a rollback:true run (it would persist state)"
            ))
            .with_hint("Run again without rollback:true once the probe looks right."));
        }
        let params = self.s.prepare(spec, params, self.cx)?;
        let r = self.s.exec(spec, params, self.cx);
        if let Err(e) = &r
            && e.code == ErrorCode::HostCrashed
            && self.cx.crash.is_none()
        {
            self.cx.crash = Some(e.clone());
        }
        r
    }

    fn writes(&mut self, cmd: &str, params: &Value) -> Vec<PathBuf> {
        if !matches!(cmd, "doc.export" | "session.save") || self.cx.probe {
            return Vec::new();
        }
        let Some(spec) = Registry::global().get(cmd) else {
            return Vec::new();
        };
        // A call that is refused writes nothing, and reports that itself.
        match self.s.prepare(spec, params.clone(), self.cx) {
            Ok(p) => p["path"]
                .as_str()
                .map(PathBuf::from)
                .or_else(|| self.s.doc_path.clone().filter(|_| cmd == "session.save"))
                .filter(|p| !p.is_dir())
                .into_iter()
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    fn svg_generation(&mut self) -> Option<u64> {
        self.s.svg_generation()
    }

    fn svg_text(&mut self) -> Option<Arc<str>> {
        self.s.backend.as_mut()?.svg().map(|d| d.text())
    }

    fn svg_replace(&mut self, text: String) -> SumiResult<u64> {
        let svg = self
            .s
            .backend
            .as_mut()
            .and_then(|b| b.svg())
            .ok_or_else(|| SumiError::unsupported("this session has no SVG document"))?;
        let g = svg.replace_text(text)?;
        self.cx.mutated = true;
        self.cx.saved_clean = false;
        Ok(g)
    }
}

fn post_steps(params: &Value) -> SumiResult<Map<String, Value>> {
    match params.get("post") {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(Value::Object(m)) => Ok(m.clone()),
        Some(_) => Err(SumiError::validation("post must be an object")),
    }
}

impl Session {
    /// A `script.run` request: one round, with `post` steps after commit.
    pub fn script_round(&mut self, params: Value) -> SumiResult<Value> {
        if self.engine.is_none() {
            self.engine = Some(ScriptEngine::new()?);
        }
        self.script_round_with(params, &mut |host, req| {
            // The engine leaves the session for the run so the host can borrow it.
            let mut engine = host
                .s
                .engine
                .take()
                .ok_or_else(|| SumiError::internal("script engine missing"))?;
            let r = engine.run(host, req);
            host.s.engine = Some(engine);
            r
        })
    }

    /// `script_round` with the engine call injected (tests drive the host with a fake script).
    pub(crate) fn script_round_with(
        &mut self,
        params: Value,
        runner: &mut dyn FnMut(&mut RunHost, &ScriptRequest) -> SumiResult<ScriptOutcome>,
    ) -> SumiResult<Value> {
        let probe = params
            .get("rollback")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let post = post_steps(&params)?;
        let fail_on: Vec<String> = params
            .get("fail_on")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if probe && (post.contains_key("export") || post.contains_key("snapshot")) {
            return Err(SumiError::unsupported(
                "post.export and post.snapshot persist state and cannot be used with rollback:true",
            ));
        }
        let root: Option<PathBuf> = params
            .get("root")
            .and_then(Value::as_str)
            .map(PathBuf::from);
        let post_params = self.prepare_post(&post, root.as_deref())?;

        let (code, filename) = match (
            params.get("code").and_then(Value::as_str),
            params.get("path").and_then(Value::as_str),
        ) {
            (Some(_), Some(_)) => {
                return Err(SumiError::validation("pass code or path, not both"));
            }
            (None, None) => {
                return Err(SumiError::validation("pass code or path")
                    .with_hint("script.run {code:'...'} or script.run {path:'/work/a.js'}"));
            }
            (Some(c), None) => (c.to_string(), "<inline>".to_string()),
            (None, Some(p)) => {
                let text = std::fs::read_to_string(p).map_err(|e| match e.kind() {
                    std::io::ErrorKind::NotFound => {
                        SumiError::not_found(format!("script file {p}: {e}"))
                    }
                    _ => SumiError::io(format!("reading script file {p}: {e}")),
                })?;
                (text, p.to_string())
            }
        };
        let module_paths: Vec<PathBuf> = params
            .get("module_paths")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(PathBuf::from)
                    .collect()
            })
            .unwrap_or_default();
        let confine = match &root {
            Some(r) => Confine::rooted(r, &module_paths)?,
            None => Confine::Denied,
        };
        let timeout = Duration::from_millis(
            params
                .get("timeout_ms")
                .and_then(Value::as_u64)
                .unwrap_or(60_000),
        );
        let heap_mb = params
            .get("max_heap_mb")
            .and_then(Value::as_u64)
            .unwrap_or(512);
        // The engine notices a full heap at once, but a request to stop only between instructions.
        let wanted = heap_mb.saturating_mul(1024 * 1024);
        let room = self.env.memory.tightest().headroom() / 4 * 3;
        let heap = if self.env.memory.guarded() {
            wanted.min(room.max(16 << 20))
        } else {
            wanted
        };
        let req = ScriptRequest {
            code,
            filename,
            params: params.get("params").cloned().unwrap_or_else(|| json!({})),
            root: root.clone(),
            module_paths,
            timeout,
            max_heap_bytes: heap as usize,
            guard: self.env.memory.state.clone(),
            files: self.files.clone(),
            max_result_bytes: MAX_RESULT_BYTES,
            max_log_bytes: MAX_LOG_BYTES,
            rollback_probe: probe,
        };
        if let (Confine::Rooted { root, .. }, Some(b)) = (&confine, self.backend.as_mut()) {
            b.allow_reference_dir(root);
        }
        self.script_warnings.clear();
        let pre = self.begin_round()?;
        let started = Instant::now();
        let mut cx = Cx {
            confine,
            in_script: true,
            probe,
            deadline: Some(started + timeout),
            ..Cx::top()
        };
        let outcome = {
            let mut host = RunHost {
                s: self,
                cx: &mut cx,
            };
            runner(&mut host, &req)
        };

        if let Some(mut crash) = cx.crash.take() {
            if let Err(e) = &outcome
                && let Some(files) = e.details.get(FILES_RESTORED)
            {
                crash = crash.with_detail(FILES_RESTORED, files.clone());
            }
            if crash.details["reason"] == "timeout" && started.elapsed() >= timeout {
                crash = crash.with_detail(DEADLINE, json!(timeout.as_millis() as u64));
            }
            return Err(self.abort_round(pre, crash));
        }
        let out = match outcome {
            Ok(o) => o,
            Err(e) => {
                let e = if e.code == ErrorCode::ResourceLimit
                    && heap < wanted
                    && e.message.contains("heap limit")
                {
                    e.with_hint(format!(
                        "That is what there was room for in memory when the script started, less than max_heap_mb allows ({heap_mb} MiB): process data in pieces, or close other sessions."
                    ))
                } else {
                    e
                };
                return Err(self.abort_round(pre, e));
            }
        };
        let ScriptOutcome {
            result,
            logs,
            logs_truncated,
            mut warnings,
            files_written,
            host_calls,
            elapsed_ms,
        } = out;
        let (result, result_file) = match self.spill_result(result) {
            Ok(r) => r,
            Err(e) => return Err(self.abort_round(pre, e)),
        };
        let mutated = cx.mutated || self.generation_changed(&pre);
        if !fail_on.is_empty() {
            let mut found = Vec::new();
            for w in warnings.iter().chain(&self.script_warnings) {
                add_warning(&mut found, w);
            }
            let checked = match self.backend.as_mut() {
                Some(b) => b.check_warnings(),
                None => Ok(Vec::new()),
            };
            match checked {
                Ok(ws) => ws.iter().for_each(|w| add_warning(&mut found, w)),
                Err(e) => return Err(self.abort_round(pre, e)),
            }
            found.retain(|w| {
                fail_on
                    .iter()
                    .any(|c| c == "all" || w["code"] == c.as_str())
            });
            if !found.is_empty() {
                let mut codes: Vec<&str> = Vec::new();
                for c in found.iter().filter_map(|w| w["code"].as_str()) {
                    if !codes.contains(&c) {
                        codes.push(c);
                    }
                }
                let e = SumiError::validation(format!(
                    "the round gave warnings fail_on names ({}), so it was rolled back",
                    codes.join(", ")
                ))
                .with_detail("warnings", json!(found))
                .with_hint("Fix what details.warnings describes and run again, or leave the code out of fail_on.");
                return Err(self.abort_round(pre, e));
            }
        }

        let mut previews = std::mem::take(&mut cx.previews);
        let mut post_out = Map::new();
        if probe {
            // Show what the probe produced, then put everything back.
            if let Some(p) = post_params.get("preview") {
                match self.run_post_preview(p, &mut previews) {
                    Ok(v) => {
                        post_out.insert("preview".into(), v);
                    }
                    Err(e) if e.code == ErrorCode::HostCrashed => return Err(e),
                    Err(e) => {
                        post_out.insert("error".into(), json!(e));
                    }
                }
            }
            self.history.withdraw_offer();
            self.restore_and_drop(pre)?;
        } else {
            let dirty_after = !cx.saved_clean;
            self.commit_round(pre, mutated, if mutated { dirty_after } else { self.dirty });
            for step in ["preview", "export", "snapshot"] {
                let Some(p) = post_params.get(step) else {
                    continue;
                };
                let r = match step {
                    "preview" => self.run_post_preview(p, &mut previews),
                    "export" => self.run_post_export(p),
                    _ => self.run_post_snapshot(p),
                };
                match r {
                    Ok(v) => {
                        post_out.insert(step.into(), v);
                    }
                    Err(e) => {
                        let e = if e.code == ErrorCode::HostCrashed {
                            self.handle_crash(e)
                        } else {
                            e
                        };
                        post_out.insert("error".into(), json!(e));
                        break;
                    }
                }
            }
        }

        if mutated
            && !probe
            && let Some(b) = self.backend.as_mut()
        {
            for w in b.round_warnings() {
                add_warning(&mut warnings, &w);
            }
        }
        let from_post = ["preview", "export"]
            .iter()
            .filter_map(|s| post_out.get(*s)?["warnings"].as_array())
            .flatten();
        for w in self.script_warnings.iter().chain(from_post) {
            add_warning(&mut warnings, w);
        }
        self.script_warnings.clear();

        let mut res = json!({
            "result": result,
            "logs": logs,
            "logs_truncated": logs_truncated,
            "round": self.round,
            "mutated": mutated && !probe,
            "elapsed_ms": elapsed_ms,
            "files_written": files_written,
            "host_calls": host_calls,
            "previews": previews,
        });
        if !warnings.is_empty() {
            res["warnings"] = json!(warnings);
        }
        if let Some(f) = result_file {
            res["result_file"] = json!(f);
        }
        if probe {
            res["rolled_back"] = json!(true);
            res["would_mutate"] = json!(mutated);
        }
        if !post_out.is_empty() {
            res["post"] = Value::Object(post_out);
        }
        Ok(res)
    }

    fn spill_result(&mut self, result: Value) -> SumiResult<(Value, Option<PathBuf>)> {
        if result.is_null() {
            return Ok((result, None));
        }
        let bytes = serde_json::to_vec(&result)
            .map_err(|e| SumiError::script(format!("script result is not JSON: {e}")))?;
        if bytes.len() <= MAX_INLINE_RESULT {
            return Ok((result, None));
        }
        let dir = self.session_dir.join("scratch");
        std::fs::create_dir_all(&dir)?;
        let n = self.next_result;
        self.next_result += 1;
        let path = dir.join(format!("result-{n:04}.json"));
        std::fs::write(&path, &bytes)?;
        Ok((Value::Null, Some(path)))
    }

    /// Validate every post step before anything runs; relative paths resolve against `root`.
    fn prepare_post(
        &mut self,
        post: &Map<String, Value>,
        root: Option<&Path>,
    ) -> SumiResult<Map<String, Value>> {
        let reg = Registry::global();
        let mut out = Map::new();
        for (key, value) in post {
            match key.as_str() {
                "preview" | "export" => {
                    let name = if key == "preview" {
                        "render.preview"
                    } else {
                        "doc.export"
                    };
                    let spec = reg.get(name).expect("registered");
                    let mut p = if value.is_null() {
                        json!({})
                    } else {
                        value.clone()
                    };
                    if let Some(root) = root {
                        absolutize_against(&spec.params, &mut p, root);
                    }
                    validator::check(spec, &p).map_err(|mut e| {
                        e.message = format!("post.{key}: {}", e.message);
                        e
                    })?;
                    confine_params(&spec.params, &mut p, &Confine::Unrestricted)?;
                    out.insert(key.clone(), p);
                }
                "snapshot" => {
                    let name = value.as_str().ok_or_else(|| {
                        SumiError::validation("post.snapshot must be a snapshot name string")
                    })?;
                    out.insert(key.clone(), json!(name));
                }
                other => {
                    return Err(SumiError::validation(format!(
                        "post has no step '{other}' (known: preview, export, snapshot)"
                    )));
                }
            }
        }
        Ok(out)
    }

    fn run_post_preview(&mut self, p: &Value, previews: &mut Vec<String>) -> SumiResult<Value> {
        let mut cx = Cx::top();
        let v = self.render_preview(p, &mut cx)?;
        previews.append(&mut cx.previews);
        Ok(v)
    }

    fn run_post_export(&mut self, p: &Value) -> SumiResult<Value> {
        let spec = Registry::global().get("doc.export").expect("registered");
        self.exec(spec, p.clone(), &mut Cx::top())
    }

    fn run_post_snapshot(&mut self, name: &Value) -> SumiResult<Value> {
        let spec = Registry::global().get("snapshot.save").expect("registered");
        let p = json!({"name": name, "overwrite": true});
        self.exec(spec, p, &mut Cx::top())?;
        Ok(name.clone())
    }
}

/// Add `w` unless one with its code and ids (and message, when it names no ids) is there.
pub(crate) fn add_warning(list: &mut Vec<Value>, w: &Value) {
    if !w.is_object() {
        return;
    }
    let anonymous = w["ids"].as_array().is_none_or(Vec::is_empty);
    let same = |o: &Value| {
        o["code"] == w["code"]
            && o["ids"] == w["ids"]
            && (!anonymous || o["message"] == w["message"])
    };
    if !list.iter().any(same) {
        list.push(w.clone());
    }
}

/// Make relative `x-sumi-path` strings absolute by joining them to `root`.
fn absolutize_against(schema: &Value, v: &mut Value, root: &Path) {
    if schema.get("x-sumi-path").is_some() {
        if let Some(s) = v.as_str()
            && !Path::new(s).is_absolute()
        {
            *v = Value::String(root.join(s).to_string_lossy().into_owned());
        }
        return;
    }
    if let (Some(props), Some(obj)) = (
        schema.get("properties").and_then(Value::as_object),
        v.as_object_mut(),
    ) {
        for (k, sub) in props {
            if let Some(child) = obj.get_mut(k) {
                absolutize_against(sub, child, root);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DaemonArgs;
    use crate::util::Log;
    use std::sync::atomic::AtomicBool;
    use sumi_core::mock::MockFactory;
    use sumi_core::runtime::RuntimeLayout;
    use sumi_protocol::Request;

    fn session(dir: &Path) -> (Session, MockFactory) {
        let rt = RuntimeLayout::new(dir);
        let name = "u";
        for d in [
            rt.session_dir(name),
            rt.previews_dir(name),
            rt.scratch_dir(name),
        ] {
            std::fs::create_dir_all(d).unwrap();
        }
        let mut args = DaemonArgs::new(rt.clone(), name);
        args.idle_timeout = Duration::ZERO;
        let f = MockFactory::default();
        let mut s = Session::new(
            args,
            Arc::new(f.clone()),
            Arc::new(AtomicBool::new(false)),
            Log::new(rt.log_path(name)),
            Arc::new(crate::history::Feed::open(
                name,
                rt.history_dir(name),
                Log::new(rt.log_path(name)),
            )),
        );
        top(
            &mut s,
            "session.new",
            json!({"backend": "gimp", "width": 4, "height": 4}),
        )
        .unwrap();
        (s, f)
    }

    fn top(s: &mut Session, cmd: &str, params: Value) -> SumiResult<Value> {
        s.handle(&Request::new(cmd, params))
    }

    fn outcome(result: Value) -> ScriptOutcome {
        ScriptOutcome {
            result,
            logs: vec![],
            logs_truncated: false,
            warnings: vec![],
            files_written: vec![],
            host_calls: 0,
            elapsed_ms: 0.0,
        }
    }

    /// Run `script` as the body of a script.run round (the engine is replaced by a closure).
    fn run(
        s: &mut Session,
        params: Value,
        mut script: impl FnMut(&mut RunHost) -> SumiResult<Value>,
    ) -> SumiResult<Value> {
        let spec = Registry::global().get("script.run").unwrap();
        let params = s.prepare(spec, params, &Cx::top())?;
        s.script_round_with(params, &mut |host, _| script(host).map(outcome))
    }

    fn layer_names(s: &mut Session) -> Vec<String> {
        top(s, "doc.inspect", json!({})).unwrap()["layers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["name"].as_str().unwrap().into())
            .collect()
    }

    #[test]
    fn warnings_are_kept_once_per_code_and_ids() {
        let mut list = Vec::new();
        for w in [
            json!({"code": "a", "ids": ["x"], "message": "preview"}),
            json!({"code": "a", "ids": ["x"], "message": "export"}),
            json!({"code": "a", "ids": ["y"], "message": "preview"}),
            json!({"code": "b", "ids": [], "message": "one"}),
            json!({"code": "b", "ids": [], "message": "two"}),
            json!({"code": "b", "ids": [], "message": "two"}),
            json!("not a warning"),
        ] {
            add_warning(&mut list, &w);
        }
        let kept: Vec<String> = list
            .iter()
            .map(|w| format!("{} {}", w["ids"], w["message"]))
            .collect();
        assert_eq!(
            kept,
            [
                r#"["x"] "preview""#,
                r#"["y"] "preview""#,
                r#"[] "one""#,
                r#"[] "two""#
            ]
        );
    }

    #[test]
    fn fail_on_turns_named_warnings_into_a_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = session(dir.path());
        let spec = Registry::global().get("script.run").unwrap();
        let round = |s: &mut Session, fail_on: Value| {
            let params = s
                .prepare(spec, json!({"code": "x", "fail_on": fail_on}), &Cx::top())
                .unwrap();
            s.script_round_with(params, &mut |host, _| {
                host.call("gimp.layer.new", json!({"name": "a"}))?;
                let mut o = outcome(json!(1));
                o.warnings = vec![json!({"code": "wrap_overflow", "ids": [], "message": "wide"})];
                Ok(o)
            })
        };
        for codes in [json!(["wrap_overflow"]), json!(["all"])] {
            let e = round(&mut s, codes).unwrap_err();
            assert_eq!(e.code, ErrorCode::ValidationError);
            assert_eq!(e.details["rolled_back"], true);
            assert_eq!(e.details["warnings"][0]["code"], "wrap_overflow");
            assert_eq!(layer_names(&mut s), ["Background"]);
        }
        let r = round(&mut s, json!(["missing_image"])).unwrap();
        assert_eq!(r["warnings"][0]["code"], "wrap_overflow");
        assert_eq!(layer_names(&mut s), ["a", "Background"]);
    }

    #[test]
    fn failed_run_is_rolled_back() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = session(dir.path());
        let e = run(&mut s, json!({"code": "x"}), |h| {
            h.call("gimp.layer.new", json!({"name": "a"}))?;
            h.call("gimp.layer.new", json!({"name": "b"}))?;
            Err(SumiError::script("boom"))
        })
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::ScriptError);
        assert_eq!(e.details["rolled_back"], true);
        assert_eq!(layer_names(&mut s), ["Background"]);
        assert_eq!((s.round, s.undo.len()), (0, 0));
    }

    #[test]
    fn a_failing_command_aborts_the_whole_run() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = session(dir.path());
        let e = run(&mut s, json!({"code": "x"}), |h| {
            h.call("gimp.layer.new", json!({"name": "a"}))?;
            h.call("gimp.layer.new", json!({"name": "a"}))
        })
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::AlreadyExists);
        assert_eq!(e.details["rolled_back"], true);
        assert_eq!(layer_names(&mut s), ["Background"]);
    }

    #[test]
    fn committed_run_is_one_round() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = session(dir.path());
        let r = run(
            &mut s,
            json!({"code": "x", "post": {"snapshot": "after"}}),
            |h| {
                h.call("gimp.layer.new", json!({"name": "a"}))?;
                h.call("gimp.layer.new", json!({"name": "b"}))?;
                Ok(json!(7))
            },
        )
        .unwrap();
        assert_eq!(r["result"], 7);
        assert_eq!(r["round"], 1);
        assert_eq!(r["mutated"], true);
        assert_eq!(r["post"]["snapshot"], "after");
        assert_eq!(s.undo.len(), 1);
        assert!(s.dirty);
        assert!(s.named.contains_key("after"));
        // One undo reverts both layers.
        top(&mut s, "snapshot.undo", json!({})).unwrap();
        assert_eq!(layer_names(&mut s), ["Background"]);
    }

    #[test]
    fn read_only_run_records_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = session(dir.path());
        let r = run(&mut s, json!({"code": "x"}), |h| {
            h.call("doc.inspect", json!({}))?;
            h.call("gimp.layer.new", json!({"name": "a"}))?;
            h.call("gimp.layer.delete", json!({"layer": "a"}))?;
            Ok(Value::Null)
        })
        .unwrap();
        // Mutating commands ran, so a round is recorded even though the net change is empty.
        assert_eq!(r["mutated"], true);
        let r = run(&mut s, json!({"code": "x"}), |h| {
            h.call("doc.inspect", json!({}))
        })
        .unwrap();
        assert_eq!(r["mutated"], false);
        assert_eq!(r["round"], 1);
        assert_eq!(s.undo.len(), 1);
    }

    #[test]
    fn a_pdb_getter_costs_no_undo_step() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = session(dir.path());
        let get = json!({"procedure": "gimp-image-get-width"});
        let r = top(&mut s, "gimp.pdb.run", get.clone()).unwrap();
        assert_eq!(r["values"], json!([4]));
        assert!(r.get("_mutated").is_none());
        let r = run(&mut s, json!({"code": "x"}), |h| {
            h.call("gimp.pdb.run", get.clone())
        })
        .unwrap();
        assert_eq!(r["mutated"], false);
        assert_eq!((s.round, s.undo.len(), s.dirty), (0, 0, false));
        top(
            &mut s,
            "gimp.pdb.run",
            json!({"procedure": "gimp-drawable-invert"}),
        )
        .unwrap();
        assert_eq!((s.round, s.undo.len(), s.dirty), (1, 1, true));
    }

    #[test]
    fn probe_restores_and_refuses_persistent_commands() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = session(dir.path());
        let r = run(&mut s, json!({"code": "x", "rollback": true}), |h| {
            h.call("gimp.layer.new", json!({"name": "p"}))?;
            let n = h.call("doc.inspect", json!({}))?["layers"]
                .as_array()
                .unwrap()
                .len();
            Ok(json!(n))
        })
        .unwrap();
        assert_eq!(r["result"], 2);
        assert_eq!(r["mutated"], false);
        assert_eq!(r["would_mutate"], true);
        assert_eq!(layer_names(&mut s), ["Background"]);
        assert_eq!((s.round, s.undo.len(), s.dirty), (0, 0, false));

        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let params = json!({"code": "x", "rollback": true, "root": root});
        for (cmd, p) in [
            ("session.save", json!({"path": "a.xcf"})),
            ("doc.export", json!({"path": "a.png"})),
            ("snapshot.save", json!({"name": "n"})),
            ("snapshot.delete", json!({"name": "n"})),
            ("snapshot.restore", json!({"name": "n"})),
        ] {
            let e = run(&mut s, params.clone(), |h| h.call(cmd, p.clone())).unwrap_err();
            assert_eq!(e.code, ErrorCode::Unsupported, "{cmd}");
        }
        let e = run(
            &mut s,
            json!({"code": "x", "rollback": true, "post": {"snapshot": "n"}}),
            |_| Ok(Value::Null),
        )
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::Unsupported);
    }

    #[test]
    fn refused_and_local_commands_are_unsupported_in_scripts() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = session(dir.path());
        for cmd in [
            "session.new",
            "session.close",
            "snapshot.undo",
            "script.run",
            "guide",
            "doctor",
        ] {
            let e = run(&mut s, json!({"code": "x"}), |h| h.call(cmd, json!({}))).unwrap_err();
            assert_eq!(e.code, ErrorCode::Unsupported, "{cmd}");
        }
        let e = run(&mut s, json!({"code": "x"}), |h| {
            h.call("gimp.layer.nwe", json!({}))
        })
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::UnknownCommand);
    }

    #[test]
    fn script_paths_are_confined_to_root() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = session(dir.path());
        // No root: every path refused.
        let e = run(&mut s, json!({"code": "x"}), |h| {
            h.call("doc.export", json!({"path": dir.path().join("a.png")}))
        })
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::PermissionDenied);

        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let params = json!({"code": "x", "root": root});
        let r = run(&mut s, params.clone(), |h| {
            h.call("doc.export", json!({"path": "out/a.png"}))
        })
        .unwrap();
        let written = sumi_core::paths::canonical(&root)
            .unwrap()
            .join("out")
            .join("a.png");
        assert_eq!(r["result"]["path"], written.to_string_lossy().as_ref());
        assert!(written.is_file());
        for bad in ["../escape.png", "/tmp/escape-sumi.png"] {
            let e = run(&mut s, params.clone(), |h| {
                h.call("doc.export", json!({"path": bad}))
            })
            .unwrap_err();
            assert_eq!(e.code, ErrorCode::PermissionDenied, "{bad}");
        }
    }

    #[test]
    fn snapshot_commands_work_inside_a_run() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = session(dir.path());
        let r = run(&mut s, json!({"code": "x"}), |h| {
            h.call("snapshot.save", json!({"name": "clean"}))?;
            h.call("gimp.layer.new", json!({"name": "a"}))?;
            h.call("snapshot.restore", json!({"name": "clean"}))?;
            h.call("gimp.layer.new", json!({"name": "b"}))?;
            Ok(Value::Null)
        })
        .unwrap();
        assert_eq!(r["round"], 1);
        assert_eq!(layer_names(&mut s), ["b", "Background"]);
    }

    #[test]
    fn big_results_go_to_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = session(dir.path());
        let big = "x".repeat(2 * 1024 * 1024);
        let r = run(&mut s, json!({"code": "x"}), |_| Ok(json!(big))).unwrap();
        assert!(r["result"].is_null());
        let f = r["result_file"].as_str().unwrap();
        assert!(f.starts_with(s.session_dir.to_str().unwrap()));
        let back: Value = serde_json::from_slice(&std::fs::read(f).unwrap()).unwrap();
        assert_eq!(back.as_str().unwrap().len(), big.len());
        let r = run(&mut s, json!({"code": "x"}), |_| Ok(json!("small"))).unwrap();
        assert_eq!(r["result"], "small");
        assert!(r.get("result_file").is_none());
    }

    #[test]
    fn a_crash_the_script_swallowed_still_surfaces() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, f) = session(dir.path());
        f.control.lock().unwrap().crash_next_call = true;
        let e = run(&mut s, json!({"code": "x"}), |h| {
            let _ = h.call("gimp.layer.new", json!({"name": "a"}));
            Ok(json!("carried on"))
        })
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::HostCrashed);
    }

    #[test]
    fn code_xor_path_and_unknown_post_steps() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = session(dir.path());
        let nop = |_: &mut RunHost| Ok(Value::Null);
        assert_eq!(
            run(&mut s, json!({}), nop).unwrap_err().code,
            ErrorCode::ValidationError
        );
        assert_eq!(
            run(
                &mut s,
                json!({"code": "x", "path": if cfg!(windows) { r"C:\x.js" } else { "/x.js" }}),
                nop
            )
            .unwrap_err()
            .code,
            ErrorCode::ValidationError
        );
        assert_eq!(
            run(&mut s, json!({"code": "x", "post": {"bogus": 1}}), nop)
                .unwrap_err()
                .code,
            ErrorCode::ValidationError
        );
        assert_eq!(
            run(&mut s, json!({"code": "x", "post": {"export": {}}}), nop)
                .unwrap_err()
                .code,
            ErrorCode::ValidationError
        );
        assert_eq!(
            run(&mut s, json!({"path": dir.path().join("missing.js")}), nop)
                .unwrap_err()
                .code,
            ErrorCode::NotFound
        );
    }

    #[test]
    fn post_export_runs_after_commit_and_failures_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let (mut s, _) = session(dir.path());
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let params = json!({"code": "x", "root": root, "post": {"export": {"path": "o.png"}, "snapshot": "s"}});
        let r = run(&mut s, params.clone(), |h| {
            h.call("gimp.layer.new", json!({"name": "a"}))
        })
        .unwrap();
        assert!(r["post"]["export"]["bytes"].as_u64().unwrap() > 0);
        assert_eq!(r["post"]["snapshot"], "s");
        // The file now exists: the next export step fails, the round stays committed.
        let r = run(&mut s, params, |h| {
            h.call("gimp.layer.new", json!({"name": "b"}))
        })
        .unwrap();
        assert_eq!(r["round"], 2);
        assert_eq!(r["post"]["error"]["code"], "ALREADY_EXISTS");
        assert!(r["post"].get("snapshot").is_none());
    }
}

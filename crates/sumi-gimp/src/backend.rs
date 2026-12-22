//! GIMP backend: a supervised gimp-console process running the Python bridge.

mod gifopt;
mod host;
mod profile;

use host::{Host, LaunchSpec};
use serde_json::{Value, json};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use sumi_core::*;
use sumi_protocol::bridge::ops;
use sumi_spec::{Registry, Scope};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HostState {
    NotStarted,
    Running,
    Crashed,
    Stopped,
}

pub struct GimpBackend {
    env: BackendEnv,
    host: Option<Host>,
    state: HostState,
    /// Why the last host died, for whoever asks next when nobody was told.
    died: Option<SumiError>,
    version: Option<String>,
    pid: Option<u32>,
    /// The document path as sumi sees it. The bridge's own path also changes when a checkpoint is
    /// written or a checkpoint is reopened, so every DocInfo is rewritten with this one.
    doc_path: Option<PathBuf>,
}

impl GimpBackend {
    pub fn new(env: BackendEnv) -> Self {
        Self {
            env,
            host: None,
            state: HostState::NotStarted,
            died: None,
            version: None,
            pid: None,
            doc_path: None,
        }
    }

    fn daemon_log(&self, line: &str) {
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.env.session_dir.join("daemon.log"))
        {
            let _ = writeln!(f, "[sumi-gimp] {line}");
        }
    }

    fn drop_host(&mut self, state: HostState) {
        if let Some(mut h) = self.host.take() {
            h.shutdown_or_kill(state == HostState::Stopped);
        }
        self.pid = None;
        self.state = state;
        let _ = std::fs::remove_dir_all(&self.env.host_tmp);
    }

    fn host_mut(&mut self) -> SumiResult<&mut Host> {
        let usable = matches!(&self.host, Some(h) if !h.dead);
        if usable {
            return Ok(self.host.as_mut().expect("checked above"));
        }
        Err(match self.state {
            HostState::Crashed => self.died.clone().unwrap_or_else(|| {
                SumiError::host_crashed(
                    "GIMP is not running (it died earlier); the session must recover it",
                )
            }),
            _ => SumiError::host_unavailable("GIMP has not been started for this session"),
        })
    }

    fn request(&mut self, op: &str, params: Value, timeout: Duration) -> SumiResult<Value> {
        let host = self.host_mut()?;
        if !host.ops.contains(op) {
            return Err(SumiError::unsupported(format!(
                "bridge has no handler for {op}"
            )));
        }
        let result = host.request(op, params, timeout);
        if host.dead {
            self.host = None;
            self.pid = None;
            self.state = HostState::Crashed;
            self.died = result.as_ref().err().map(|e| SumiError {
                message: e.message.replace(
                    &format!("while running {op}"),
                    "after the last command had finished",
                ),
                ..e.clone()
            });
        }
        result
    }

    fn op_request(&mut self, op: &str, params: Value) -> SumiResult<Value> {
        let t = self.env.op_timeout;
        self.request(op, params, t)
    }

    fn doc_info_from(&self, v: Value) -> SumiResult<DocInfo> {
        let mut info: DocInfo = serde_json::from_value(v)
            .map_err(|e| SumiError::host(format!("bridge returned a malformed DocInfo: {e}")))?;
        info.format = format_of(self.doc_path.as_deref());
        info.path = self.doc_path.clone();
        Ok(info)
    }

    fn start_host(&mut self) -> SumiResult<()> {
        std::fs::create_dir_all(&self.env.session_dir)?;
        let bridge_dir = profile::materialize_bridge(&self.env)?;
        let (seed, _) = profile::ensure_seed(&self.env, &bridge_dir)?;
        let profile_dir = self.env.runtime.gimp_profile_dir(&self.env.session);
        profile::install_profile(&seed, &profile_dir, self.env.memory.tile_cache())?;
        let mut host = Host::launch(&LaunchSpec {
            reproducible: self.env.reproducible.load(Ordering::Relaxed),
            binary: &self.env.gimp_binary,
            bridge_dir: &bridge_dir,
            profile: &profile_dir,
            sock: &self.env.session_dir.join("bridge.sock"),
            log: &self.env.session_dir.join("gimp.log"),
            startup_timeout: self.env.startup_timeout,
            memory: &self.env.memory,
            host_tmp: &self.env.host_tmp,
            data_home: &self.env.runtime.host_data_home()?,
        })?;
        if let Some(errs) = host.load_errors.take() {
            host.shutdown_or_kill(false);
            return Err(SumiError::host_unavailable(
                "the GIMP bridge failed to import some of its modules",
            )
            .with_detail("load_errors", errs));
        }
        if !host.gimp_version.starts_with("3.2") {
            self.daemon_log(&format!(
                "warning: GIMP {} is not the tested 3.2 series",
                host.gimp_version
            ));
        }
        let missing: Vec<&str> = Registry::global()
            .by_scope(Scope::Gimp)
            .map(|s| s.name)
            .filter(|n| !host.ops.contains(*n))
            .collect();
        if !missing.is_empty() {
            self.daemon_log(&format!(
                "bridge has no handler for {} gimp command(s): {}",
                missing.len(),
                missing.join(", ")
            ));
        }
        self.version = Some(host.gimp_version.clone());
        self.pid = Some(host.pid());
        self.host = Some(host);
        self.state = HostState::Running;
        Ok(())
    }
}

fn format_of(path: Option<&Path>) -> Option<String> {
    let name = path?.file_name()?.to_str()?.to_ascii_lowercase();
    if name.ends_with(".xcf.gz") {
        return Some("xcf.gz".into());
    }
    let ext = name.rsplit_once('.')?.1;
    Some(if ext == "jpeg" {
        "jpg".into()
    } else {
        ext.into()
    })
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn strip_nulls(v: Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.into_iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k, strip_nulls(v)))
                .collect(),
        ),
        other => other,
    }
}

fn meta_path(checkpoint: &Path) -> PathBuf {
    let mut s = checkpoint.as_os_str().to_owned();
    s.push(".meta.json");
    PathBuf::from(s)
}

/// Sibling name for writing a checkpoint that keeps its .xcf / .xcf.gz suffix.
fn part_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let low = name.to_ascii_lowercase();
    let part = if low.ends_with(".xcf.gz") {
        format!(".{name}.part.xcf.gz")
    } else if low.ends_with(".xcf") {
        format!(".{name}.part.xcf")
    } else {
        return path.to_path_buf();
    };
    path.with_file_name(part)
}

impl GimpBackend {
    fn open(&mut self, path: &Path, strict: bool) -> SumiResult<DocInfo> {
        let params = json!({"path": path_str(path), "strict": strict});
        let v = self.op_request(ops::DOC_OPEN, params)?;
        self.doc_path = Some(path.to_path_buf());
        self.doc_info_from(v)
    }
}

impl Backend for GimpBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Gimp
    }

    fn host_info(&self) -> HostInfo {
        HostInfo {
            binary: self.env.gimp_binary.clone(),
            version: self.version.clone(),
            pid: self.pid,
        }
    }

    fn start(&mut self) -> SumiResult<()> {
        if self.is_alive() {
            return Ok(());
        }
        self.drop_host(HostState::NotStarted);
        self.doc_path = None;
        self.start_host()
    }

    fn shutdown(&mut self) -> SumiResult<()> {
        self.drop_host(HostState::Stopped);
        self.doc_path = None;
        Ok(())
    }

    fn is_alive(&mut self) -> bool {
        self.host.as_mut().is_some_and(Host::poll_alive)
    }

    fn recover(&mut self, checkpoint: Option<&Path>) -> SumiResult<Option<DocInfo>> {
        self.drop_host(HostState::NotStarted);
        self.doc_path = None;
        self.start_host()?;
        let Some(cp) = checkpoint.filter(|p| p.is_file()) else {
            return Ok(None);
        };
        let doc_path = std::fs::read(meta_path(cp))
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.get("doc_path").and_then(Value::as_str).map(PathBuf::from));
        let v = self.op_request(ops::DOC_OPEN, json!({"path": path_str(cp)}))?;
        self.doc_path = doc_path;
        Ok(Some(self.doc_info_from(v)?))
    }

    fn new_document(&mut self, req: &NewDocument) -> SumiResult<DocInfo> {
        let mut params = serde_json::to_value(req)
            .map_err(|e| SumiError::internal(format!("cannot encode NewDocument: {e}")))?;
        if let Some(m) = params.as_object_mut() {
            m.remove("units");
        }
        let v = self.op_request(ops::DOC_NEW, strip_nulls(params))?;
        self.doc_path = None;
        self.doc_info_from(v)
    }

    fn open_document(&mut self, path: &Path) -> SumiResult<DocInfo> {
        self.open(path, false)
    }

    fn open_strict(&mut self, path: &Path) -> SumiResult<DocInfo> {
        self.open(path, true)
    }

    fn doc_info(&mut self) -> SumiResult<DocInfo> {
        let v = self.op_request(ops::DOC_INFO, json!({}))?;
        self.doc_info_from(v)
    }

    fn save_document(&mut self, path: &Path) -> SumiResult<SaveResult> {
        let v = self.op_request(ops::DOC_SAVE, json!({"path": path_str(path)}))?;
        self.doc_path = Some(path.to_path_buf());
        Ok(SaveResult {
            path: path.to_path_buf(),
            bytes: v.get("bytes").and_then(Value::as_u64).unwrap_or(0),
        })
    }

    fn export(&mut self, req: &ExportRequest) -> SumiResult<ExportResult> {
        let options = if req.options.is_null() {
            json!({})
        } else {
            req.options.clone()
        };
        let v = self.op_request(
            ops::DOC_EXPORT,
            json!({"path": path_str(&req.path), "format": req.format, "options": options}),
        )?;
        let dim = |k: &str| v.get(k).and_then(Value::as_u64).map(|n| n as u32);
        let mut bytes = v.get("bytes").and_then(Value::as_u64).unwrap_or(0);
        if req.options["animate"] == true {
            gifopt::optimize(&req.path)?;
            bytes = std::fs::metadata(&req.path).map_or(bytes, |m| m.len());
        }
        Ok(ExportResult {
            path: req.path.clone(),
            bytes,
            bytes_before: None,
            width: dim("width"),
            height: dim("height"),
            location: v["location"].as_str().map(str::to_string),
            warnings: v["warnings"].as_array().cloned().unwrap_or_default(),
        })
    }

    fn preview(&mut self, req: &PreviewRequest) -> SumiResult<PreviewImage> {
        let params = strip_nulls(json!({
            "path": path_str(&req.path),
            "max_size": req.max_size,
            "region": req.region,
            "background": req.background,
            "apart": req.apart,
        }));
        let v = self.op_request(ops::DOC_PREVIEW, params)?;
        let dim = |k: &str| {
            v.get(k)
                .and_then(Value::as_u64)
                .map(|n| n as u32)
                .ok_or_else(|| SumiError::host(format!("preview result lacks '{k}'")))
        };
        Ok(PreviewImage {
            path: req.path.clone(),
            width: dim("width")?,
            height: dim("height")?,
            warnings: Vec::new(),
        })
    }

    fn inspect(&mut self, params: &Value) -> SumiResult<Value> {
        self.op_request(ops::DOC_INSPECT, params.clone())
    }

    fn snapshot_take(&mut self, id: SnapshotId) -> SumiResult<()> {
        self.op_request(ops::SNAPSHOT_TAKE, json!({"id": id.0}))
            .map(|_| ())
    }

    fn snapshot_restore(&mut self, id: SnapshotId) -> SumiResult<DocInfo> {
        let v = self.op_request(ops::SNAPSHOT_RESTORE, json!({"id": id.0}))?;
        self.doc_info_from(v)
    }

    fn snapshot_drop(&mut self, id: SnapshotId) -> SumiResult<()> {
        self.op_request(ops::SNAPSHOT_DROP, json!({"id": id.0}))
            .map(|_| ())
    }

    fn snapshot_write(&mut self, id: SnapshotId, path: &Path) -> SumiResult<()> {
        let part = part_path(path);
        let params = json!({"id": id.0, "path": path_str(&part)});
        self.op_request(ops::SNAPSHOT_WRITE, params)?;
        Ok(sumi_core::sys::replace(&part, path)?)
    }

    fn snapshot_load(&mut self, id: SnapshotId, path: &Path) -> SumiResult<()> {
        let params = json!({"id": id.0, "path": path_str(path)});
        self.op_request(ops::SNAPSHOT_LOAD, params).map(drop)
    }

    fn set_document_path(&mut self, path: Option<PathBuf>) {
        self.doc_path = path;
    }

    fn weight(&mut self) -> SumiResult<DocWeight> {
        let v = self.op_request(ops::WEIGHT, json!({}))?;
        serde_json::from_value(v).map_err(|e| SumiError::host(format!("bad document weight: {e}")))
    }

    fn checkpoint_write(&mut self, path: &Path) -> SumiResult<()> {
        let part = part_path(path);
        // Over an existing file GIMP writes to one of its own naming, which stays when it dies.
        let _ = std::fs::remove_file(&part);
        self.op_request(ops::DOC_SAVE, json!({"path": path_str(&part)}))?;
        if part != path {
            sumi_core::sys::replace(&part, path)?;
        }
        let meta = meta_path(path);
        let meta_tmp = {
            let mut s = meta.as_os_str().to_owned();
            s.push(".tmp");
            PathBuf::from(s)
        };
        std::fs::write(&meta_tmp, json!({"doc_path": self.doc_path}).to_string())?;
        sumi_core::sys::replace(&meta_tmp, &meta)?;
        Ok(())
    }

    fn call(&mut self, cmd: &str, params: Value, ctx: &CallContext) -> SumiResult<Value> {
        if !cmd.starts_with(BackendKind::Gimp.command_prefix()) && !cmd.starts_with("_debug.") {
            return Err(SumiError::unsupported(format!(
                "{cmd} is not a gimp command"
            )));
        }
        let timeout = match ctx.deadline {
            Some(deadline) => {
                let now = Instant::now();
                if deadline <= now {
                    return Err(SumiError::timeout(format!(
                        "the script deadline passed before {cmd} could run"
                    )));
                }
                deadline - now
            }
            None => self.env.op_timeout,
        };
        let mut v = self.request(cmd, params, timeout)?;
        // Results that describe the document, such as gimp.image.scale.
        if v["backend"] == "gimp" && v.get("path").is_some() && v.get("format").is_some() {
            v["path"] = json!(self.doc_path);
            v["format"] = json!(format_of(self.doc_path.as_deref()));
        }
        Ok(v)
    }
}

impl Drop for GimpBackend {
    fn drop(&mut self) {
        self.drop_host(HostState::Stopped);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(
            format_of(Some(Path::new("/a/B.XCF.GZ"))).as_deref(),
            Some("xcf.gz")
        );
        assert_eq!(
            format_of(Some(Path::new("/a/b.jpeg"))).as_deref(),
            Some("jpg")
        );
        assert_eq!(format_of(Some(Path::new("/a/noext"))), None);
        assert_eq!(format_of(None), None);
    }

    #[test]
    fn part_and_meta_paths() {
        assert_eq!(
            part_path(Path::new("/s/checkpoint.xcf")),
            Path::new("/s/.checkpoint.xcf.part.xcf")
        );
        assert_eq!(
            part_path(Path::new("/s/c.xcf.gz")),
            Path::new("/s/.c.xcf.gz.part.xcf.gz")
        );
        assert_eq!(
            meta_path(Path::new("/s/checkpoint.xcf")),
            Path::new("/s/checkpoint.xcf.meta.json")
        );
    }

    #[test]
    fn bridge_build_id_is_stable_hex() {
        let id = profile::bridge_build_id();
        assert_eq!(id.len(), 16);
        assert_eq!(id, profile::bridge_build_id());
    }
}

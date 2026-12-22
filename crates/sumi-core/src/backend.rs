//! The Backend trait both host integrations implement, and the value types it exchanges.
//!
//! A session daemon owns at most one Backend at a time and calls it from a single thread.
//! Every path a Backend receives is already absolute and confined by the daemon; backends never
//! resolve user paths themselves. Coordinates are document units: pixels for GIMP, SVG user
//! units of the root viewBox for Inkscape.

use crate::memory::MemoryPolicy;
use crate::runtime::RuntimeLayout;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use sumi_protocol::SumiResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackendKind {
    Gimp,
    Inkscape,
}

pub const GIMP_OPEN_EXTENSIONS: &[&str] = &[
    "xcf", "xcf.gz", "png", "jpg", "jpeg", "webp", "tif", "tiff", "bmp", "gif", "psd", "ora", "exr",
];
pub const INKSCAPE_OPEN_EXTENSIONS: &[&str] = &["svg", "svgz"];

impl BackendKind {
    pub fn as_str(self) -> &'static str {
        match self {
            BackendKind::Gimp => "gimp",
            BackendKind::Inkscape => "inkscape",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "gimp" => Some(BackendKind::Gimp),
            "inkscape" => Some(BackendKind::Inkscape),
            _ => None,
        }
    }

    /// Backend that opens a file, by (case-insensitive) extension.
    pub fn for_path(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?.to_ascii_lowercase();
        let ext_matches = |e: &&str| name.ends_with(&format!(".{e}"));
        if INKSCAPE_OPEN_EXTENSIONS.iter().any(ext_matches) {
            Some(BackendKind::Inkscape)
        } else if GIMP_OPEN_EXTENSIONS.iter().any(ext_matches) {
            Some(BackendKind::Gimp)
        } else {
            None
        }
    }

    /// Namespace prefix of this backend's own commands ("gimp." / "inkscape.").
    pub fn command_prefix(self) -> &'static str {
        match self {
            BackendKind::Gimp => "gimp.",
            BackendKind::Inkscape => "inkscape.",
        }
    }
}

/// 1600, not 1600.0: pixel sizes are whole numbers.
pub fn whole<S: serde::Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
    if v.fract() == 0.0 && v.abs() < 9e15 {
        s.serialize_i64(*v as i64)
    } else {
        s.serialize_f64(*v)
    }
}

/// Facts about the open document as the backend sees them. The daemon adds dirty/round state
/// in [`SessionInfo`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocInfo {
    pub backend: BackendKind,
    /// The file the document was opened from or last saved to (None for an unsaved new one).
    pub path: Option<PathBuf>,
    /// Lower-case format of `path` ("xcf", "png", "svg", ...).
    pub format: Option<String>,
    #[serde(serialize_with = "whole")]
    pub width: f64,
    #[serde(serialize_with = "whole")]
    pub height: f64,
    /// "px" for GIMP; for Inkscape the user unit of the viewBox, always "px" (user units).
    pub units: String,
    /// GIMP: image resolution in dpi. Inkscape: None.
    pub resolution: Option<f64>,
    /// GIMP: total layer count including nested. Inkscape: element count under the root.
    pub items: u64,
    /// Backend-specific extras (GIMP base_type/precision, Inkscape physical width/height).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub extra: Value,
    /// `{code, ids, message}`: damage found while opening the file (session.open only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewDocument {
    pub width: f64,
    pub height: f64,
    /// CSS colour, or "transparent". Default white for GIMP, none (transparent) for Inkscape.
    pub background: Option<String>,
    /// GIMP dpi (default 72). Ignored by Inkscape.
    pub resolution: Option<f64>,
    /// GIMP: "rgb" (default) or "gray". Ignored by Inkscape.
    pub mode: Option<String>,
    /// Inkscape: physical unit for the root width/height ("px" default, "mm", "in", "pt", "cm").
    pub units: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SaveResult {
    pub path: PathBuf,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportRequest {
    /// Absolute, confined. The daemon has already refused an existing path without overwrite.
    pub path: PathBuf,
    /// Lower-case format: gimp png|jpg|webp|tif|bmp|gif; inkscape png|pdf|svg|plain-svg|eps|ps.
    pub format: String,
    pub overwrite: bool,
    /// Backend-specific options exactly as validated by the doc.export schema.
    pub options: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportResult {
    pub path: PathBuf,
    pub bytes: u64,
    /// Size before `clean`, when it was asked for.
    pub bytes_before: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Where the picture was taken: `removed`, `kept` or `none`, when metadata was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreviewRequest {
    /// Absolute PNG path the backend must write (the daemon picks it).
    pub path: PathBuf,
    /// Longest side in pixels of the written PNG, 16..=4096. GIMP never upscales (the PNG is at
    /// most the image's or region's pixel size); Inkscape renders the longest side at exactly
    /// max_size (vectors scale).
    pub max_size: u32,
    /// Area of the document to show, in document units. None = whole canvas/page.
    pub region: Option<Rect>,
    /// Inkscape: show only this page (1-based); None = the document's own area.
    #[serde(default)]
    pub page: Option<u32>,
    /// CSS colour composited under transparent areas; None keeps alpha. Backends must apply it.
    pub background: Option<String>,
    /// Nobody in the session asked for it: leave no trace that costs later commands time.
    #[serde(default)]
    pub apart: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreviewImage {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    /// `{code, ids, message}`: content the image does not show as written.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SnapshotId(pub u64);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostInfo {
    /// "gimp" or "inkscape" binary path in use.
    pub binary: PathBuf,
    pub version: Option<String>,
    /// Host process pid while running.
    pub pid: Option<u32>,
}

/// Per-call context the daemon passes to [`Backend::call`].
#[derive(Debug, Clone)]
pub struct CallContext {
    pub session_dir: PathBuf,
    /// Writable scratch directory for temporary files of this call.
    pub scratch_dir: PathBuf,
    pub in_script: bool,
    /// Wall-clock deadline when called from a script; backends should fail with TIMEOUT
    /// rather than block past it where they can.
    pub deadline: Option<Instant>,
}

/// Everything a backend needs to start its host process.
#[derive(Debug, Clone)]
pub struct BackendEnv {
    pub runtime: RuntimeLayout,
    pub session: String,
    pub session_dir: PathBuf,
    /// Defaults: see [`default_binary`]; overridable with SUMI_GIMP_BINARY and
    /// SUMI_INKSCAPE_BINARY.
    pub gimp_binary: PathBuf,
    pub inkscape_binary: PathBuf,
    /// SUMI_POTRACE_BINARY overrides the default. Used only by `inkscape.trace`.
    pub potrace_binary: PathBuf,
    /// SUMI_FC_LIST_BINARY overrides the default. Font listing and text checks.
    pub fc_list_binary: PathBuf,
    /// Host startup budget (default 60 s, 150 s on macOS and Windows); exceeded -> HOST_UNAVAILABLE and the process is killed.
    pub startup_timeout: Duration,
    /// Per-operation budget for a single host call outside scripts (default 300 s).
    pub op_timeout: Duration,
    /// Memory limits, and what the guard that enforces them saw.
    pub memory: MemoryPolicy,
    /// Swap and temporary files of the host; on disk even when the runtime root is not.
    pub host_tmp: PathBuf,
    /// `reproducible` of session.new and session.open: GIMP starts with `BABL_TOLERANCE=-1`.
    pub reproducible: Arc<AtomicBool>,
}

/// Where the program named by an environment variable is looked for when the variable is not set.
pub fn default_binary(var: &str) -> PathBuf {
    if let Some(path) = std::env::var_os(var) {
        return PathBuf::from(path);
    }
    if cfg!(windows) {
        return windows_binary(var);
    }
    let (gimp, inkscape, potrace, fc_list) = if cfg!(target_os = "macos") {
        (
            "/Applications/GIMP.app/Contents/MacOS/gimp-console",
            "/Applications/Inkscape.app/Contents/MacOS/inkscape",
            "/opt/homebrew/bin/potrace",
            "/opt/homebrew/bin/fc-list",
        )
    } else {
        (
            "/usr/bin/gimp-console",
            "/usr/bin/inkscape",
            "/usr/bin/potrace",
            "/usr/bin/fc-list",
        )
    };
    PathBuf::from(match var {
        "SUMI_GIMP_BINARY" => gimp,
        "SUMI_INKSCAPE_BINARY" => inkscape,
        "SUMI_POTRACE_BINARY" => potrace,
        "SUMI_FC_LIST_BINARY" => fc_list,
        _ => "",
    })
}

/// The installers' places, for all users and for one; potrace is looked for on PATH, fc-list beside sumi.exe and then on PATH. The
/// first that exists, else the first, so that a message names a place that makes sense.
fn windows_binary(var: &str) -> PathBuf {
    let dir = |name: &str, fallback: &str| {
        std::env::var_os(name).map_or_else(|| PathBuf::from(fallback), PathBuf::from)
    };
    let all = dir("ProgramFiles", r"C:\Program Files");
    let user = dir("LOCALAPPDATA", r"C:\Users\Default\AppData\Local").join("Programs");
    let candidates: Vec<PathBuf> = match var {
        "SUMI_GIMP_BINARY" => [&all, &user]
            .iter()
            .flat_map(|d| {
                ["gimp-console-3.2.exe", "gimp-console.exe"]
                    .map(|exe| d.join("GIMP 3").join("bin").join(exe))
            })
            .collect(),
        "SUMI_INKSCAPE_BINARY" => [&all, &user]
            .iter()
            .map(|d| d.join("Inkscape").join("bin").join("inkscape.com"))
            .collect(),
        "SUMI_POTRACE_BINARY" => on_path("potrace.exe")
            .into_iter()
            .chain([&all, &user].map(|d| d.join("potrace").join("potrace.exe")))
            .collect(),
        // sumi-fc-list (fontconfig on Inkscape's fonts) is installed beside sumi.
        "SUMI_FC_LIST_BINARY" => std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|d| d.join("sumi-fc-list.exe")))
            .into_iter()
            .chain(on_path("fc-list.exe"))
            .collect(),
        _ => Vec::new(),
    };
    candidates
        .iter()
        .find(|p| p.is_file())
        .or(candidates.first())
        .cloned()
        .unwrap_or_default()
}

fn on_path(exe: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(exe))
        .find(|p| p.is_absolute() && p.is_file())
}

impl BackendEnv {
    pub fn new(runtime: RuntimeLayout, session: &str) -> Self {
        let session_dir = runtime.session_dir(session);
        Self {
            session: session.to_string(),
            session_dir,
            gimp_binary: default_binary("SUMI_GIMP_BINARY"),
            inkscape_binary: default_binary("SUMI_INKSCAPE_BINARY"),
            potrace_binary: default_binary("SUMI_POTRACE_BINARY"),
            fc_list_binary: default_binary("SUMI_FC_LIST_BINARY"),
            // The first GIMP session of a profile takes up to a minute on macOS and Windows; the seed is made once.
            startup_timeout: Duration::from_secs(if cfg!(any(windows, target_os = "macos")) {
                150
            } else {
                60
            }),
            op_timeout: Duration::from_secs(300),
            memory: MemoryPolicy::from_env(),
            host_tmp: crate::memory::host_tmp_dir(&runtime, session),
            reproducible: Arc::default(),
            runtime,
        }
    }
}

/// Text access to an Inkscape session's document. The SVG text held here is the single source
/// of truth for an Inkscape session; the script engine's DOM is a cache keyed by generation.
pub trait SvgDocument {
    /// Increments on every change to the text.
    fn generation(&self) -> u64;
    fn text(&self) -> Arc<str>;
    /// Replace the document text (after a script edited the DOM). Must be well-formed XML with an
    /// <svg> root; returns the new generation. Does not touch the Inkscape process.
    fn replace_text(&mut self, text: String) -> SumiResult<u64>;
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DocWeight {
    /// What the newest snapshot holds that the document no longer shares: what the rounds since it
    /// cost in history. An estimate, never far below the truth.
    pub undo_bytes: u64,
    /// Uncompressed pixels, or SVG text.
    pub document_bytes: u64,
    pub width: f64,
    pub height: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<u64>,
}

/// One host integration. Methods are called from one thread, one at a time.
///
/// Error contract: host-reported failures -> HOST_ERROR with details.host_message; a dead host
/// process -> HOST_CRASHED (the daemon then calls [`Backend::recover`]); a missing document ->
/// INVALID_STATE; unknown layer/element/snapshot -> NOT_FOUND.
pub trait Backend: Send {
    fn kind(&self) -> BackendKind;
    fn host_info(&self) -> HostInfo;

    /// Start the host process if it is not running. Idempotent.
    fn start(&mut self) -> SumiResult<()>;
    /// Stop the host process, discarding the document. Idempotent; must not hang (kill after 5 s).
    fn shutdown(&mut self) -> SumiResult<()>;
    /// Whether the document and its snapshots live in sumi, so that a dead host loses nothing.
    fn survives_crash(&self) -> bool {
        false
    }
    /// Whether the host process is running.
    fn is_alive(&mut self) -> bool;
    /// Restart a dead host and, if given, reload the document from a checkpoint written by
    /// [`Backend::checkpoint_write`], restoring the document path recorded with it (not the
    /// checkpoint's own path). Snapshots are lost. Inkscape keeps its text in sumi and ignores
    /// the checkpoint when it still has a document. Returns the restored document, if any.
    /// Snapshots are kept when [`Backend::survives_crash`].
    fn recover(&mut self, checkpoint: Option<&Path>) -> SumiResult<Option<DocInfo>>;

    /// Replace any open document with a new empty one.
    fn new_document(&mut self, req: &NewDocument) -> SumiResult<DocInfo>;
    /// Replace any open document with the file at `path`.
    fn open_document(&mut self, path: &Path) -> SumiResult<DocInfo>;
    /// `open_document`, but a file that would load only in part is an error.
    fn open_strict(&mut self, path: &Path) -> SumiResult<DocInfo> {
        self.open_document(path)
    }
    fn doc_info(&mut self) -> SumiResult<DocInfo>;
    /// Write the document in its native format (GIMP .xcf/.xcf.gz, Inkscape .svg) and make `path`
    /// the document's path. Overwrites.
    fn save_document(&mut self, path: &Path) -> SumiResult<SaveResult>;
    /// Write a derived file without changing the document or its path.
    fn export(&mut self, req: &ExportRequest) -> SumiResult<ExportResult>;
    /// Render a PNG preview to req.path.
    fn preview(&mut self, req: &PreviewRequest) -> SumiResult<PreviewImage>;
    /// Result of doc.inspect (schema in the registry).
    fn inspect(&mut self, params: &Value) -> SumiResult<Value>;
    /// Warnings cheap enough to check after every script round (a parse of the document), only
    /// when they differ from those returned last.
    fn round_warnings(&mut self) -> Vec<Value> {
        Vec::new()
    }
    /// Every warning a whole-document preview would give now, without changing what
    /// `round_warnings` reports next.
    fn check_warnings(&mut self) -> SumiResult<Vec<Value>> {
        Ok(Vec::new())
    }

    /// Capture the full document state under `id` (GIMP: in-memory image duplicate; Inkscape:
    /// the text). Must be exact: restoring yields an identical document.
    fn snapshot_take(&mut self, id: SnapshotId) -> SumiResult<()>;
    /// Make the snapshot's state the current document. The snapshot stays available.
    fn snapshot_restore(&mut self, id: SnapshotId) -> SumiResult<DocInfo>;
    fn snapshot_drop(&mut self, id: SnapshotId) -> SumiResult<()>;
    /// Keep a snapshot in a file in native format, and get it back as `id` from such a file.
    fn snapshot_write(&mut self, id: SnapshotId, path: &Path) -> SumiResult<()>;
    fn snapshot_load(&mut self, id: SnapshotId, path: &Path) -> SumiResult<()>;
    /// A save was undone: the document belongs to `path` again, or to no file.
    fn set_document_path(&mut self, path: Option<PathBuf>);
    /// Size of the document and of the history step just recorded.
    fn weight(&mut self) -> SumiResult<DocWeight> {
        Ok(DocWeight::default())
    }
    /// Write the current state in native format to `path` for crash recovery and parking,
    /// without changing the document's path. Also writes `<path>.meta.json` =
    /// `{"doc_path": <current path or null>}` so [`Backend::recover`] can restore it.
    fn checkpoint_write(&mut self, path: &Path) -> SumiResult<()>;

    /// Run a backend command (name starts with [`BackendKind::command_prefix`]) with params
    /// already validated against its schema and path params already confined.
    fn call(&mut self, cmd: &str, params: Value, ctx: &CallContext) -> SumiResult<Value>;

    /// Also accept file references (SVG `<image href>` etc.) under `dir` for the rest of the
    /// session. The daemon calls it with each script.run root, which the trusted caller chose.
    /// Default: no-op (GIMP never follows references).
    fn allow_reference_dir(&mut self, _dir: &Path) {}

    /// Inkscape returns its document; GIMP returns None.
    fn svg(&mut self) -> Option<&mut dyn SvgDocument> {
        None
    }
}

/// How the daemon obtains backends; tests inject [`crate::mock::MockFactory`].
pub trait BackendFactory: Send + Sync {
    fn create(&self, kind: BackendKind, env: &BackendEnv) -> SumiResult<Box<dyn Backend>>;
}

/// Result of session.info. The daemon fills it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub session: String,
    pub daemon_pid: u32,
    pub protocol: u32,
    pub build: String,
    pub backend: Option<BackendKind>,
    pub host: Option<HostInfo>,
    pub doc: Option<DocInfo>,
    /// Unsaved changes since the last session.save (doc.export does not clear it).
    pub dirty: bool,
    /// GIMP was started for byte-identical rebuilds.
    #[serde(default)]
    pub reproducible: bool,
    /// Committed mutating rounds since the document was opened.
    pub round: u64,
    pub snapshots: u64,
    pub undo_depth: u64,
    pub memory: Value,
    pub idle_timeout_secs: u64,
    pub session_dir: PathBuf,
    pub log_path: PathBuf,
    /// Present when the session restored a parked or crashed document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<Value>,
}

#[cfg(test)]
mod whole_sizes {
    use super::*;

    #[test]
    fn whole_sizes_are_integers_and_others_keep_their_fraction() {
        let mut d: DocInfo = serde_json::from_value(serde_json::json!({
            "backend": "gimp", "path": null, "format": null, "width": 1600, "height": 900.5,
            "units": "px", "resolution": 72.0, "items": 1, "extra": {}
        }))
        .unwrap();
        let v = serde_json::to_value(&d).unwrap();
        assert_eq!(v["width"].to_string(), "1600");
        assert_eq!(v["height"].to_string(), "900.5");
        d.width = 210.0;
        assert_eq!(
            serde_json::to_value(&d).unwrap()["width"].to_string(),
            "210"
        );
    }
}

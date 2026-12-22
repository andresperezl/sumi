//! `InkscapeBackend`: the SVG text lives here; a warm `inkscape --shell` is synced to it (close +
//! open of a scratch copy) only when a geometry command or a render needs Inkscape.

mod actions;
mod clean;
mod fontcheck;
mod fonts;
mod history;
mod images;
mod measure;
mod ops;
mod outline;
mod pages;
mod pdfbox;
mod redrawn;
mod sanitize;
mod sheet;
mod shell;
mod svgdoc;
mod textcheck;
mod trace;
mod vectorfix;

use history::{Pieces, State};
use serde_json::{Value, json};
use shell::{Shell, ShellFail, ShellOutput};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use sumi_core::memory::MemoryPolicy;
use sumi_core::*;

const MAX_SVG_BYTES: usize = 256 * 1024 * 1024;

pub(crate) struct Doc {
    pub text: Arc<str>,
    pub gen_id: u64,
    pub path: Option<PathBuf>,
}

pub struct InkscapeBackend {
    pub(crate) env: BackendEnv,
    shell: Option<Shell>,
    version: Option<String>,
    headless_actions: Vec<(String, String)>,
    pub(crate) doc: Option<Doc>,
    gen_counter: u64,
    /// Generation of the text Inkscape currently has open (None = nothing loaded).
    loaded_gen: Option<u64>,
    /// Whether the shell has had a document opened (so `file-close` is meaningful).
    opened_once: bool,
    snapshots: HashMap<SnapshotId, State>,
    pieces: Pieces,
    /// The current text in pieces, and the generation it belongs to.
    current: Option<(u64, State)>,
    scratch_counter: u64,
    meta_cache: Option<(u64, svgdoc::Meta)>,
    extra_allowed: Vec<PathBuf>,
    fonts: Option<Arc<Vec<fonts::Face>>>,
    text_findings: Option<(u64, textcheck::Findings)>,
    /// What `fc-match` draws for a stack with a family that is not installed.
    font_matches: HashMap<Vec<String>, Option<String>>,
    /// Families fontconfig would try for a stack, weight and style, in order.
    font_orders: HashMap<fontcheck::OrderKey, Option<Vec<String>>>,
    /// The parse-only warnings the last script round was told about.
    reported: Vec<Value>,
    /// What the document said for each file the sync copies named.
    originals: sanitize::Originals,
    /// Image files Inkscape failed to decode when it last loaded the document.
    undecodable: std::collections::HashSet<PathBuf>,
}

impl InkscapeBackend {
    pub fn new(env: BackendEnv) -> Self {
        let extra_allowed = std::env::var_os("SUMI_SVG_ALLOWED_DIRS")
            .map(|v| std::env::split_paths(&v).collect())
            .unwrap_or_default();
        Self {
            env,
            shell: None,
            version: None,
            headless_actions: Vec::new(),
            doc: None,
            gen_counter: 0,
            loaded_gen: None,
            opened_once: false,
            snapshots: HashMap::new(),
            pieces: Pieces::default(),
            current: None,
            scratch_counter: 0,
            meta_cache: None,
            extra_allowed,
            fonts: None,
            text_findings: None,
            font_matches: HashMap::new(),
            font_orders: HashMap::new(),
            reported: Vec::new(),
            originals: Default::default(),
            undecodable: Default::default(),
        }
    }

    // ------------------------------------------------------------------ process

    fn alive(&mut self) -> bool {
        self.shell.as_mut().is_some_and(Shell::is_alive)
    }

    fn drop_shell(&mut self) {
        if let Some(mut s) = self.shell.take() {
            s.kill();
        }
        self.loaded_gen = None;
        self.opened_once = false;
    }

    fn spawn_shell(&mut self) -> SumiResult<()> {
        let bin = self.env.inkscape_binary.clone();
        let first = self.version.is_none();
        self.scratch_dir()?;
        let profile = self.env.session_dir.join("inkscape-profile");
        std::fs::create_dir_all(&profile)
            .map_err(|e| SumiError::io(format!("{}: {e}", profile.display())))?;
        let data = self
            .env
            .runtime
            .host_data_home()
            .map_err(|e| SumiError::io(format!("{}: {e}", self.env.runtime.root.display())))?;
        // Version and action list come from short-lived processes; run them while the shell boots.
        let probe = first.then(|| {
            let (bin, profile, data) = (bin.clone(), profile.clone(), data.clone());
            std::thread::spawn(move || {
                let v = run_capture(&bin, &profile, &data, &["--version"]);
                let a = run_capture(&bin, &profile, &data, &["--action-list"]);
                (v, a)
            })
        });
        let sh = Shell::spawn(
            &bin,
            &profile,
            &data,
            self.env.startup_timeout,
            &self.env.memory,
        )
        .map_err(SumiError::host_unavailable)?;
        if let Some(h) = probe
            && let Ok((v, a)) = h.join()
        {
            self.version = v.and_then(|v| parse_version(&v));
            if let Some(a) = a {
                self.headless_actions = parse_action_list(&a);
            }
        }
        self.shell = Some(sh);
        self.loaded_gen = None;
        Ok(())
    }

    pub(crate) fn ensure_shell(&mut self) -> SumiResult<()> {
        if self.alive() {
            return Ok(());
        }
        self.drop_shell();
        self.spawn_shell()
    }

    /// Run one shell line. A dead or stuck host is torn down (the text is safe in sumi, so the
    /// next call restarts it) and reported as HOST_CRASHED.
    pub(crate) fn run_line(
        &mut self,
        line: &str,
        deadline: Option<Instant>,
    ) -> SumiResult<ShellOutput> {
        self.ensure_shell()?;
        let mut timeout = self.env.op_timeout;
        let mut script_bound = false;
        if let Some(d) = deadline {
            let left = d.saturating_duration_since(Instant::now());
            if left < timeout {
                timeout = left.max(Duration::from_millis(50));
                script_bound = true;
            }
        }
        let sh = self.shell.as_mut().expect("shell started");
        match sh.run(line, timeout) {
            Ok(o) => Ok(o),
            Err(ShellFail::Timeout) => {
                self.drop_shell();
                if script_bound {
                    Err(
                        SumiError::timeout("the script's time budget ran out inside Inkscape")
                            .with_detail("reason", json!("deadline")),
                    )
                } else {
                    Err(SumiError::host_crashed(format!(
                        "inkscape did not answer within {timeout:?} and was killed"
                    ))
                    .with_detail("reason", json!("timeout")))
                }
            }
            Err(ShellFail::Died(_, Some(k))) => {
                self.drop_shell();
                Err(
                    SumiError::host_crashed(format!("Inkscape was killed: {}", k.message))
                        .with_detail("reason", json!("memory"))
                        .with_detail("memory", k.details),
                )
            }
            Err(ShellFail::Died(m, None)) => {
                self.drop_shell();
                Err(SumiError::host_crashed(format!("inkscape died: {m}"))
                    .with_detail("reason", json!("exited")))
            }
        }
    }

    // ------------------------------------------------------------------ files

    pub(crate) fn scratch_dir(&self) -> SumiResult<PathBuf> {
        let d = self.env.runtime.scratch_dir(&self.env.session);
        std::fs::create_dir_all(&d).map_err(|e| SumiError::io(format!("{}: {e}", d.display())))?;
        let s = d.to_string_lossy();
        if s.contains(';') || s.contains('\n') {
            return Err(SumiError::host_unavailable(format!(
                "the session scratch path '{s}' contains ';', which Inkscape's shell cannot take"
            )));
        }
        Ok(d)
    }

    pub(crate) fn scratch_file(&mut self, ext: &str) -> SumiResult<PathBuf> {
        self.scratch_counter += 1;
        Ok(self
            .scratch_dir()?
            .join(format!("ink-{}.{ext}", self.scratch_counter)))
    }

    // ------------------------------------------------------------------ document

    pub(crate) fn doc(&self) -> SumiResult<&Doc> {
        self.doc
            .as_ref()
            .ok_or_else(|| SumiError::invalid_state("no document is open"))
    }

    fn state(&mut self) -> SumiResult<State> {
        let doc = self.doc()?;
        let (gen_id, text) = (doc.gen_id, doc.text.clone());
        if let Some((g, s)) = &self.current
            && *g == gen_id
        {
            return Ok(s.clone());
        }
        let s = self.pieces.store(&text);
        self.current = Some((gen_id, s.clone()));
        Ok(s)
    }

    fn set_doc(&mut self, text: Arc<str>, path: Option<PathBuf>) -> u64 {
        self.gen_counter += 1;
        self.doc = Some(Doc {
            text,
            gen_id: self.gen_counter,
            path,
        });
        self.meta_cache = None;
        self.gen_counter
    }

    /// Replace the text of the open document, bumping the generation when it changed.
    pub(crate) fn commit_text(&mut self, text: String, inkscape_has_it: bool) -> SumiResult<u64> {
        svgdoc::parse(&text)?;
        let doc = self
            .doc
            .as_mut()
            .ok_or_else(|| SumiError::invalid_state("no document is open"))?;
        if *doc.text == *text {
            return Ok(doc.gen_id);
        }
        self.gen_counter += 1;
        doc.gen_id = self.gen_counter;
        doc.text = text.into();
        self.meta_cache = None;
        if inkscape_has_it {
            self.loaded_gen = Some(self.gen_counter);
        }
        Ok(self.gen_counter)
    }

    pub(crate) fn meta(&mut self) -> SumiResult<svgdoc::Meta> {
        let doc = self.doc()?;
        if let Some((g, m)) = &self.meta_cache
            && *g == doc.gen_id
        {
            return Ok(m.clone());
        }
        let text = doc.text.clone();
        let gen_id = doc.gen_id;
        let parsed = svgdoc::parse(&text)?;
        let m = svgdoc::meta(&parsed);
        self.meta_cache = Some((gen_id, m.clone()));
        Ok(m)
    }

    fn info(&mut self) -> SumiResult<DocInfo> {
        let m = self.meta()?;
        let doc = self.doc()?;
        let (w, h) = m.user_size();
        let format = doc.path.as_ref().and_then(|p| {
            let n = p.file_name()?.to_string_lossy().to_ascii_lowercase();
            n.ends_with(".svgz")
                .then(|| "svgz".to_string())
                .or_else(|| {
                    p.extension()
                        .map(|e| e.to_string_lossy().to_ascii_lowercase())
                })
        });
        Ok(DocInfo {
            backend: BackendKind::Inkscape,
            path: doc.path.clone(),
            format,
            width: w,
            height: h,
            units: page_unit(&m.width_attr, w).into(),
            resolution: None,
            items: m.items,
            extra: json!({
                "physical_width": m.width_attr,
                "physical_height": m.height_attr,
                "width_px": m.width_px,
                "height_px": m.height_px,
                "view_box": m.view_box,
            }),
            warnings: Vec::new(),
        })
    }

    /// Missing fonts and linked images.
    fn parse_warnings(&mut self) -> SumiResult<Vec<Value>> {
        let doc = self.doc()?;
        let (text, path) = (doc.text.clone(), doc.path.clone());
        let parsed = svgdoc::parse(&text)?;
        let mut out: Vec<Value> = fontcheck::missing(self, &parsed)
            .iter()
            .map(|m| m.warning(true))
            .collect();
        let base = path.as_deref().and_then(Path::parent);
        out.extend(images::warnings(&text, base, &self.undecodable, &[])?);
        Ok(out)
    }

    /// Sanitize the text and make Inkscape's open document equal to it.
    pub(crate) fn ensure_synced(&mut self) -> SumiResult<()> {
        let (text, gen_id) = {
            let d = self.doc()?;
            (d.text.clone(), d.gen_id)
        };
        self.ensure_shell()?;
        if self.loaded_gen == Some(gen_id) {
            return Ok(());
        }
        let err = self.load_scratch(&text)?;
        self.undecodable = images::decode_failures(&err);
        self.loaded_gen = Some(gen_id);
        Ok(())
    }

    /// Sanitize `text` and open it in Inkscape; it need not be the document.
    pub(crate) fn load_scratch(&mut self, text: &str) -> SumiResult<Vec<String>> {
        let base = self
            .doc()?
            .path
            .as_ref()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        self.ensure_shell()?;
        let shielded = svgdoc::shield_ids(text)?;
        let text = shielded.as_deref().unwrap_or(text);
        let ctx = sanitize::Ctx::new(base.as_deref(), &self.extra_allowed);
        let scan = sanitize::scan(text, &ctx, sanitize::Mode::Scratch);
        if !scan.offences.is_empty() {
            return Err(refused(scan.offences));
        }
        self.originals = scan.originals.clone();
        let body = if scan.changed() {
            scan.apply(text)
        } else {
            text.to_string()
        };
        let file = self.scratch_dir()?.join("sync.svg");
        std::fs::write(&file, body.as_bytes())
            .map_err(|e| SumiError::io(format!("{}: {e}", file.display())))?;
        let had_open = self.opened_once;
        let line = if had_open {
            format!("file-close; file-open:{}", file.display())
        } else {
            format!("file-open:{}", file.display())
        };
        self.loaded_gen = None;
        let out = self.run_line(&line, None)?;
        if let Some(e) = out
            .err
            .iter()
            .find(|l| l.contains("Failed to load") || l.contains("Cannot open"))
        {
            return Err(
                SumiError::host(format!("Inkscape could not load the document: {e}"))
                    .with_detail("host_message", json!(out.err)),
            );
        }
        self.opened_once = true;
        Ok(out.err)
    }

    /// The document's `text` as it has to read in a file at `dest`: relative references still reach
    /// their files from there, or with `embed` images are part of it.
    pub(crate) fn relocated<'a>(
        &self,
        text: &'a str,
        dest: &Path,
        embed: bool,
    ) -> SumiResult<std::borrow::Cow<'a, str>> {
        let dir = |p: &Path| p.parent().map(Path::to_path_buf);
        let (from, to) = (self.doc()?.path.as_deref().and_then(dir), dir(dest));
        if !embed && (from.is_none() || from == to) {
            return Ok(text.into());
        }
        let mut ctx = sanitize::Ctx::new(from.as_deref(), &self.extra_allowed);
        ctx.rel_to = to.as_deref();
        let mode = if embed {
            sanitize::Mode::Embed
        } else {
            sanitize::Mode::Relative
        };
        let scan = sanitize::scan(text, &ctx, mode);
        Ok(if scan.changed() {
            scan.apply(text).into()
        } else {
            text.into()
        })
    }

    /// Text Inkscape wrote (relative references are relative to the scratch dir) mapped back to
    /// the document's frame of reference, verified once more.
    pub(crate) fn accept_output(&mut self, produced: &str) -> SumiResult<String> {
        let base = self
            .doc()?
            .path
            .as_ref()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let scratch = self.scratch_dir()?;
        let mut ctx = sanitize::Ctx::new(Some(&scratch), &self.extra_allowed);
        if let Some(b) = &base
            && let Ok(c) = b.canonicalize()
        {
            ctx.allowed.push(c);
        }
        ctx.rel_to = base.as_deref();
        ctx.originals = Some(&self.originals);
        let scan = sanitize::scan(produced, &ctx, sanitize::Mode::FromInkscape);
        if !scan.offences.is_empty() {
            return Err(refused(scan.offences));
        }
        let text = if scan.changed() {
            scan.apply(produced)
        } else {
            produced.to_string()
        };
        let name = self
            .doc()?
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        Ok(ops::fix_docname(&text, name.as_deref()))
    }
}

/// Ids duplicated in `new` that were not already duplicated in `old` (a document opened from disk
/// may carry duplicates; only new ones are refused).
fn introduced_duplicates(old: &str, new: &str) -> SumiResult<Vec<String>> {
    let new_doc = svgdoc::parse(new)?;
    let now = svgdoc::duplicate_ids(&new_doc);
    if now.is_empty() {
        return Ok(Vec::new());
    }
    let before: Vec<String> = match svgdoc::parse(old) {
        Ok(d) => svgdoc::duplicate_ids(&d)
            .into_iter()
            .map(|(id, _)| id)
            .collect(),
        Err(_) => Vec::new(),
    };
    Ok(now
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| !before.contains(id))
        .collect())
}

pub(crate) fn refused(offences: Vec<String>) -> SumiError {
    SumiError::permission(format!(
        "the document references files or URLs Inkscape must not load: {}",
        offences
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join("; ")
    ))
    .with_hint("Remove or embed them (data: URI), or keep images under the document's directory or a script.run root (absolute paths when the document is unsaved).")
    .with_detail("references", json!(offences))
}

pub(crate) fn action_allowed(name: &str) -> bool {
    actions::name_allowed(name)
}

pub(crate) fn sanitize_references(
    svg: &str,
    base_dir: Option<&Path>,
    allowed: &[PathBuf],
) -> Vec<String> {
    let ctx = sanitize::Ctx::new(base_dir, allowed);
    sanitize::scan(svg, &ctx, sanitize::Mode::Check).offences
}

// ---------------------------------------------------------------------- helpers

fn run_capture(bin: &Path, profile: &Path, data: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new(bin)
        .args(args)
        .env("INKSCAPE_PROFILE_DIR", profile)
        .env("XDG_DATA_HOME", data)
        .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The unit a user unit stands for: "mm" for `width="297mm"` with a viewBox 297 wide, else "px".
fn page_unit(width_attr: &Option<String>, user_width: f64) -> &'static str {
    let attr = width_attr.as_deref().unwrap_or("").trim();
    ["mm", "cm", "in", "pt", "pc"]
        .into_iter()
        .find(|u| {
            attr.strip_suffix(u)
                .and_then(|n| n.trim().parse::<f64>().ok())
                .is_some_and(|n| (n - user_width).abs() < 1e-6 * n.abs().max(1.0))
        })
        .unwrap_or("px")
}

fn parse_version(s: &str) -> Option<String> {
    let line = s.lines().find(|l| l.trim_start().starts_with("Inkscape"))?;
    line.split_whitespace().nth(1).map(str::to_string)
}

fn parse_action_list(s: &str) -> Vec<(String, String)> {
    s.lines()
        .filter_map(|l| {
            let (n, d) = l.split_once(':')?;
            let n = n.trim();
            (!n.is_empty() && !n.contains(' ')).then(|| (n.to_string(), d.trim().to_string()))
        })
        .collect()
}

pub(crate) fn gunzip_file(path: &Path, max: usize) -> Result<Vec<u8>, String> {
    let mut child = Command::new("gzip")
        .args(["-dc", "--"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run gzip: {e}"))?;
    let mut out = Vec::new();
    let mut stdout = child.stdout.take().ok_or("no gzip output")?;
    let n = (&mut stdout)
        .take(max as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| e.to_string())?;
    if n > max {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("decompressed data exceeds {max} bytes"));
    }
    let st = child.wait().map_err(|e| e.to_string())?;
    if !st.success() {
        return Err("not a valid gzip file".into());
    }
    Ok(out)
}

pub(crate) fn gzip_bytes(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut child = Command::new("gzip")
        .arg("-c")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run gzip: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("no gzip input")?;
    let input = data.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = writer.join();
    if !out.status.success() {
        return Err("gzip failed".into());
    }
    Ok(out.stdout)
}

fn read_svg_file(path: &Path, memory: &MemoryPolicy) -> SumiResult<String> {
    let meta = std::fs::metadata(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            SumiError::not_found(format!("{}: not found", path.display()))
        }
        _ => SumiError::io(format!("{}: {e}", path.display())),
    })?;
    if !meta.is_file() {
        return Err(SumiError::validation(format!(
            "{} is not a file",
            path.display()
        )));
    }
    if meta.len() as usize > MAX_SVG_BYTES {
        return Err(SumiError::resource(format!(
            "{} is larger than {} MiB",
            path.display(),
            MAX_SVG_BYTES >> 20
        )));
    }
    let what = format!("opening {}", path.display());
    memory.require(meta.len() * 2, &what)?;
    let name = path.to_string_lossy().to_ascii_lowercase();
    let bytes = if name.ends_with(".svgz") {
        gunzip_file(path, MAX_SVG_BYTES)
            .map_err(|e| SumiError::host(format!("{}: {e}", path.display())))?
    } else {
        std::fs::read(path).map_err(|e| SumiError::io(format!("{}: {e}", path.display())))?
    };
    memory.require(parse_cost(&bytes), &what)?;
    let text = String::from_utf8(bytes)
        .map_err(|_| SumiError::host(format!("{} is not UTF-8 text", path.display())))?;
    Ok(text
        .strip_prefix('\u{feff}')
        .map(str::to_string)
        .unwrap_or(text))
}

pub(crate) fn write_atomic(path: &Path, data: &[u8]) -> SumiResult<()> {
    let tmp = path.with_file_name(format!(
        ".{}.sumi-tmp",
        path.file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default()
    ));
    std::fs::write(&tmp, data)
        .and_then(|_| std::fs::rename(&tmp, path))
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            SumiError::io(format!("{}: {e}", path.display()))
        })
}

/// Move a scratch file to its destination (rename, or copy across file systems).
pub(crate) fn place_file(src: &Path, dst: &Path) -> SumiResult<u64> {
    if std::fs::rename(src, dst).is_err() {
        std::fs::copy(src, dst).map_err(|e| SumiError::io(format!("{}: {e}", dst.display())))?;
        let _ = std::fs::remove_file(src);
    }
    std::fs::metadata(dst)
        .map(|m| m.len())
        .map_err(|e| SumiError::io(format!("{}: {e}", dst.display())))
}

pub(crate) fn png_size(path: &Path) -> Option<(u32, u32)> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = [0u8; 24];
    f.read_exact(&mut h).ok()?;
    (&h[0..8] == b"\x89PNG\r\n\x1a\n").then(|| {
        (
            u32::from_be_bytes([h[16], h[17], h[18], h[19]]),
            u32::from_be_bytes([h[20], h[21], h[22], h[23]]),
        )
    })
}

// ---------------------------------------------------------------------- Backend

impl Backend for InkscapeBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Inkscape
    }

    fn host_info(&self) -> HostInfo {
        HostInfo {
            binary: self.env.inkscape_binary.clone(),
            version: self.version.clone(),
            pid: self.shell.as_ref().map(Shell::pid),
        }
    }

    fn start(&mut self) -> SumiResult<()> {
        if self.alive() {
            return Ok(());
        }
        self.drop_shell();
        self.spawn_shell()
    }

    fn shutdown(&mut self) -> SumiResult<()> {
        if let Some(mut s) = self.shell.take() {
            s.quit(Duration::from_secs(2));
        }
        self.loaded_gen = None;
        self.opened_once = false;
        self.doc = None;
        self.meta_cache = None;
        self.snapshots.clear();
        Ok(())
    }

    fn is_alive(&mut self) -> bool {
        self.alive()
    }

    fn survives_crash(&self) -> bool {
        self.doc.is_some()
    }

    fn recover(&mut self, checkpoint: Option<&Path>) -> SumiResult<Option<DocInfo>> {
        self.drop_shell();
        self.opened_once = false;
        if self.doc.is_none()
            && let Some(cp) = checkpoint
        {
            let text = read_svg_file(cp, &self.env.memory)?;
            svgdoc::parse(&text)?;
            let meta_path = PathBuf::from(format!("{}.meta.json", cp.display()));
            let doc_path = std::fs::read_to_string(&meta_path)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v.get("doc_path").and_then(Value::as_str).map(PathBuf::from));
            self.set_doc(text.into(), doc_path);
        }
        self.spawn_shell()?;
        if self.doc.is_some() {
            Ok(Some(self.info()?))
        } else {
            Ok(None)
        }
    }

    fn new_document(&mut self, req: &NewDocument) -> SumiResult<DocInfo> {
        let text = ops::blank_document(req)?;
        self.reported.clear();
        self.snapshots.clear();
        self.set_doc(text.into(), None);
        self.info()
    }

    fn open_document(&mut self, path: &Path) -> SumiResult<DocInfo> {
        let text = read_svg_file(path, &self.env.memory)?;
        self.reported.clear();
        svgdoc::parse(&text)?;
        self.snapshots.clear();
        self.set_doc(text.into(), Some(path.to_path_buf()));
        self.info()
    }

    fn doc_info(&mut self) -> SumiResult<DocInfo> {
        self.info()
    }

    fn save_document(&mut self, path: &Path) -> SumiResult<SaveResult> {
        let text = self.doc()?.text.clone();
        let moved = self.relocated(&text, path, false)?;
        let text: Arc<str> = if *moved == *text {
            text.clone()
        } else {
            let (old, new) = (self.doc()?.path.clone(), Arc::<str>::from(&*moved));
            // The images stay where they were, and this document may read them.
            if let Some(dir) = old.as_deref().and_then(Path::parent) {
                self.allow_reference_dir(dir);
            }
            self.set_doc(new.clone(), old);
            new
        };
        let data = if path
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with(".svgz")
        {
            gzip_bytes(text.as_bytes()).map_err(SumiError::io)?
        } else {
            text.as_bytes().to_vec()
        };
        write_atomic(path, &data)?;
        if let Some(d) = self.doc.as_mut() {
            d.path = Some(path.to_path_buf());
        }
        Ok(SaveResult {
            path: path.to_path_buf(),
            bytes: data.len() as u64,
        })
    }

    fn round_warnings(&mut self) -> Vec<Value> {
        let found = self.parse_warnings().unwrap_or_default();
        if found == self.reported {
            return Vec::new();
        }
        self.reported = found.clone();
        found
    }

    fn check_warnings(&mut self) -> SumiResult<Vec<Value>> {
        let mut out = textcheck::findings(self, None)?.warnings(textcheck::Purpose::Render, None);
        out.extend(self.parse_warnings()?);
        Ok(out)
    }

    fn export(&mut self, req: &ExportRequest) -> SumiResult<ExportResult> {
        if let Some(n) = pages::wanted(&req.options)? {
            return pages::export(self, req, n);
        }
        let mut out = ops::export(self, req)?;
        let o = &req.options;
        if o.get("clean").and_then(Value::as_bool) == Some(true) {
            let only = if o.get("id_only").and_then(Value::as_bool) == Some(true) {
                ops::str_list(o, "ids")
            } else {
                Vec::new()
            };
            out.warnings.extend(redrawn::warnings(self, &only)?);
        }
        Ok(out)
    }

    fn preview(&mut self, req: &PreviewRequest) -> SumiResult<PreviewImage> {
        ops::preview(self, req)
    }

    fn inspect(&mut self, params: &Value) -> SumiResult<Value> {
        ops::inspect(self, params)
    }

    fn snapshot_take(&mut self, id: SnapshotId) -> SumiResult<()> {
        let state = self.state()?;
        self.snapshots.insert(id, state);
        Ok(())
    }

    fn snapshot_restore(&mut self, id: SnapshotId) -> SumiResult<DocInfo> {
        let text = self
            .snapshots
            .get(&id)
            .map(history::text_of)
            .ok_or_else(|| SumiError::not_found(format!("snapshot {}", id.0)))?;
        let path = self.doc()?.path.clone();
        self.set_doc(text.into(), path);
        self.info()
    }

    fn snapshot_drop(&mut self, id: SnapshotId) -> SumiResult<()> {
        self.snapshots.remove(&id);
        Ok(())
    }

    fn snapshot_write(&mut self, id: SnapshotId, path: &Path) -> SumiResult<()> {
        let text = self
            .snapshots
            .get(&id)
            .map(history::text_of)
            .ok_or_else(|| SumiError::not_found(format!("snapshot {}", id.0)))?;
        write_atomic(path, text.as_bytes())
    }

    fn snapshot_load(&mut self, id: SnapshotId, path: &Path) -> SumiResult<()> {
        let text: Arc<str> = read_svg_file(path, &self.env.memory)?.into();
        svgdoc::parse(&text)?;
        let state = self.pieces.store(&text);
        self.snapshots.insert(id, state);
        Ok(())
    }

    fn set_document_path(&mut self, path: Option<PathBuf>) {
        if let Some(d) = self.doc.as_mut() {
            d.path = path;
        }
    }

    fn weight(&mut self) -> SumiResult<DocWeight> {
        let info = self.info()?;
        let now = self.state()?;
        let newest = self.snapshots.iter().max_by_key(|(id, _)| **id);
        Ok(DocWeight {
            undo_bytes: newest.map_or(0, |(_, s)| history::only_in(s, &now)),
            document_bytes: self.doc()?.text.len() as u64,
            width: info.width,
            height: info.height,
            layers: None,
        })
    }

    fn checkpoint_write(&mut self, path: &Path) -> SumiResult<()> {
        let doc = self.doc()?;
        write_atomic(path, doc.text.as_bytes())?;
        let meta = json!({"doc_path": doc.path});
        let meta_path = PathBuf::from(format!("{}.meta.json", path.display()));
        write_atomic(&meta_path, meta.to_string().as_bytes())
    }

    fn call(&mut self, cmd: &str, params: Value, ctx: &CallContext) -> SumiResult<Value> {
        ops::call(self, cmd, params, ctx)
    }

    fn allow_reference_dir(&mut self, dir: &Path) {
        if let Ok(d) = dir.canonicalize()
            && !self.extra_allowed.contains(&d)
        {
            self.extra_allowed.push(d);
        }
    }

    fn svg(&mut self) -> Option<&mut dyn SvgDocument> {
        self.doc.is_some().then_some(self as &mut dyn SvgDocument)
    }
}

impl SvgDocument for InkscapeBackend {
    fn generation(&self) -> u64 {
        self.doc.as_ref().map(|d| d.gen_id).unwrap_or(0)
    }
    fn text(&self) -> Arc<str> {
        self.doc
            .as_ref()
            .map(|d| d.text.clone())
            .unwrap_or_else(|| "".into())
    }
    /// Refuses text the sanitizer would refuse at render time, so a script round that adds a
    /// forbidden reference fails (and rolls back) in the round that added it.
    fn replace_text(&mut self, text: String) -> SumiResult<u64> {
        self.env
            .memory
            .require(parse_cost(text.as_bytes()), "a document of this size")?;
        let base = self
            .doc()?
            .path
            .as_ref()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let offences = sanitize_references(&text, base.as_deref(), &self.extra_allowed);
        if !offences.is_empty() {
            return Err(refused(offences));
        }
        let new_dups = introduced_duplicates(&self.doc()?.text, &text)?;
        if !new_dups.is_empty() {
            return Err(SumiError::validation(format!(
                "duplicate id{} {}: a second element took an id that is already in use, so url(#id) and href=\"#id\" references resolve to the wrong element",
                if new_dups.len() > 1 { "s" } else { "" },
                new_dups.iter().map(|d| format!("'{d}'")).collect::<Vec<_>>().join(", ")
            ))
            .with_hint("Give each element its own id (svg.uid(prefix) returns a free one).")
            .with_detail("duplicate_ids", json!(new_dups)));
        }
        self.commit_text(text, false)
    }
}

/// What parsing an SVG takes at its peak, besides the text: measured per byte, element and
/// attribute.
fn parse_cost(bytes: &[u8]) -> u64 {
    let (mut tags, mut attrs) = (0u64, 0u64);
    for b in bytes {
        tags += u64::from(*b == b'<');
        attrs += u64::from(*b == b'=');
    }
    bytes.len() as u64 * 6 / 5 + tags * 130 + attrs * 56
}

impl Drop for InkscapeBackend {
    fn drop(&mut self) {
        if let Some(mut s) = self.shell.take() {
            s.kill();
        }
    }
}

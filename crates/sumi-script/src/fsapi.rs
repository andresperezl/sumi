//! The `fs` API behind scripts: confined paths, a journal that restores prior state on failure.

use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;
use sumi_core::files::{Journal, is_internal};
use sumi_core::paths::{Access, Confine};
use sumi_protocol::{SumiError, SumiResult};

pub const MAX_READ_BYTES: u64 = 256 << 20;
pub struct FsState {
    confine: Confine,
    journal: Arc<Journal>,
    journaled: HashSet<PathBuf>,
    written: Vec<PathBuf>,
    max_read: u64,
}

fn io_err(path: &Path, e: std::io::Error) -> SumiError {
    let msg = format!("{}: {e}", path.display());
    match e.kind() {
        ErrorKind::NotFound => SumiError::not_found(msg),
        ErrorKind::PermissionDenied => SumiError::permission(msg),
        ErrorKind::AlreadyExists => SumiError::already_exists(msg),
        _ => SumiError::io(msg),
    }
}

fn kind_of(ft: &fs::FileType) -> &'static str {
    if ft.is_symlink() {
        "symlink"
    } else if ft.is_dir() {
        "dir"
    } else if ft.is_file() {
        "file"
    } else {
        "other"
    }
}

impl FsState {
    pub fn new(confine: Confine, max_heap_bytes: usize, journal: Arc<Journal>) -> Self {
        let max_read = if max_heap_bytes == 0 {
            MAX_READ_BYTES
        } else {
            MAX_READ_BYTES.min(max_heap_bytes as u64 / 2)
        };
        Self {
            confine,
            journal,
            journaled: HashSet::new(),
            written: Vec::new(),
            max_read,
        }
    }

    pub fn written(&self) -> &[PathBuf] {
        &self.written
    }

    fn root(&self) -> Option<&Path> {
        match &self.confine {
            Confine::Rooted { root, .. } => Some(root),
            _ => None,
        }
    }

    fn resolve_read(&self, raw: &str) -> SumiResult<PathBuf> {
        self.confine.resolve(raw, Access::Read)
    }

    /// Resolve for mutation: also refuse any symlink (dangling ones slip past canonicalization).
    fn resolve_write(&self, raw: &str) -> SumiResult<PathBuf> {
        let p = self.confine.resolve(raw, Access::Write)?;
        if let Some(root) = self.root() {
            for a in p.ancestors() {
                if !a.starts_with(root) {
                    break;
                }
                if let Ok(m) = fs::symlink_metadata(a)
                    && m.file_type().is_symlink()
                {
                    return Err(SumiError::permission(format!(
                        "path '{raw}' goes through the symlink {}; writes never follow symlinks",
                        a.display()
                    )));
                }
            }
        }
        Ok(p)
    }

    pub fn read(&self, raw: &str) -> SumiResult<String> {
        let bytes = self.read_range(raw, 0, None)?;
        String::from_utf8(bytes).map_err(|_| {
            SumiError::io(format!("'{raw}' is not valid UTF-8"))
                .with_hint("Use fs.read_bytes for binary files.")
        })
    }

    pub fn read_range(&self, raw: &str, offset: u64, length: Option<u64>) -> SumiResult<Vec<u8>> {
        let p = self.resolve_read(raw)?;
        let meta = fs::metadata(&p).map_err(|e| io_err(&p, e))?;
        if !meta.is_file() {
            return Err(SumiError::io(format!("{} is not a file", p.display())));
        }
        let avail = meta.len().saturating_sub(offset);
        let want = length.map_or(avail, |l| l.min(avail));
        if want > self.max_read {
            return Err(SumiError::resource(format!(
                "reading {want} bytes of {} exceeds the read limit of {} bytes",
                p.display(),
                self.max_read
            ))
            .with_hint("Read it in pieces with fs.read_bytes(path, {offset, length})."));
        }
        let mut f = fs::File::open(&p).map_err(|e| io_err(&p, e))?;
        f.seek(SeekFrom::Start(offset)).map_err(|e| io_err(&p, e))?;
        let mut buf = Vec::with_capacity(want as usize);
        f.take(want)
            .read_to_end(&mut buf)
            .map_err(|e| io_err(&p, e))?;
        Ok(buf)
    }

    pub fn exists(&self, raw: &str) -> SumiResult<bool> {
        let p = self.resolve_read(raw)?;
        Ok(fs::metadata(&p).is_ok())
    }

    pub fn stat(&self, raw: &str) -> SumiResult<Value> {
        let p = self.resolve_read(raw)?;
        let m = fs::metadata(&p).map_err(|e| io_err(&p, e))?;
        let mtime = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
        Ok(json!({"kind": kind_of(&m.file_type()), "bytes": m.len(), "mtime_ms": mtime}))
    }

    pub fn list(&self, raw: &str) -> SumiResult<Value> {
        let p = self.resolve_read(raw)?;
        let rd = fs::read_dir(&p).map_err(|e| io_err(&p, e))?;
        let mut out = Vec::new();
        for ent in rd {
            let ent = ent.map_err(|e| io_err(&p, e))?;
            if is_internal(&ent.file_name().to_string_lossy()) {
                continue;
            }
            let m = ent.metadata().map_err(|e| io_err(&p, e))?;
            let ft = m.file_type();
            out.push((
                ent.file_name().to_string_lossy().into_owned(),
                kind_of(&ft),
                if ft.is_file() { m.len() } else { 0 },
            ));
        }
        out.sort();
        Ok(Value::Array(
            out.into_iter()
                .map(|(name, kind, bytes)| json!({"name": name, "kind": kind, "bytes": bytes}))
                .collect(),
        ))
    }

    /// Keep the pre-run state of `p` the first time the run touches it.
    fn journal_file(&mut self, p: &Path) -> SumiResult<()> {
        if self.journaled.contains(p) {
            return Ok(());
        }
        if fs::symlink_metadata(p).is_ok_and(|m| !m.is_file()) {
            return Err(SumiError::io(format!("{} is not a file", p.display())));
        }
        self.journal
            .keep(p, self.root())
            .map_err(|e| io_err(p, e))?;
        self.journaled.insert(p.to_path_buf());
        Ok(())
    }

    /// A command is about to write `p`: a failing run puts back what was there.
    pub fn protect(&mut self, p: &Path) -> SumiResult<()> {
        let missing: Vec<PathBuf> = p
            .ancestors()
            .skip(1)
            .take_while(|a| !a.as_os_str().is_empty() && !a.exists())
            .map(Path::to_path_buf)
            .collect();
        for d in missing.iter().rev() {
            self.journal.dir_created(d).map_err(|e| io_err(d, e))?;
        }
        self.journal_file(p)
    }

    fn make_dirs(&mut self, dir: &Path) -> SumiResult<()> {
        let mut missing = Vec::new();
        for a in dir.ancestors() {
            if a.as_os_str().is_empty() || a.exists() {
                break;
            }
            missing.push(a.to_path_buf());
        }
        for d in missing.into_iter().rev() {
            self.journal.dir_created(&d).map_err(|e| io_err(&d, e))?;
            match fs::create_dir(&d) {
                Ok(()) => {}
                Err(e) if e.kind() == ErrorKind::AlreadyExists && d.is_dir() => {}
                Err(e) => return Err(io_err(&d, e)),
            }
        }
        Ok(())
    }

    pub fn write(&mut self, raw: &str, data: &[u8]) -> SumiResult<()> {
        let p = self.resolve_write(raw)?;
        if p.is_dir() {
            return Err(SumiError::io(format!("{} is a directory", p.display())));
        }
        if let Some(parent) = p.parent() {
            self.make_dirs(parent)?;
        }
        self.journal.room_for(&p)?;
        self.journal_file(&p)?;
        self.journal.write(&p, data).map_err(|e| io_err(&p, e))?;
        if !self.written.contains(&p) {
            self.written.push(p);
        }
        Ok(())
    }

    pub fn mkdir(&mut self, raw: &str) -> SumiResult<()> {
        let p = self.resolve_write(raw)?;
        if p.exists() && !p.is_dir() {
            return Err(SumiError::already_exists(format!(
                "{} exists and is not a directory",
                p.display()
            )));
        }
        self.make_dirs(&p)
    }

    pub fn remove(&mut self, raw: &str) -> SumiResult<()> {
        let p = self.resolve_write(raw)?;
        if self.root() == Some(p.as_path()) {
            return Err(SumiError::permission(
                "the script root itself cannot be removed",
            ));
        }
        let m = fs::symlink_metadata(&p).map_err(|e| io_err(&p, e))?;
        if m.is_dir() {
            let mode = m.permissions().mode();
            fs::remove_dir(&p).map_err(|e| {
                if e.kind() == ErrorKind::DirectoryNotEmpty {
                    SumiError::io(format!("{} is not empty", p.display()))
                        .with_hint("Remove its files first; fs.remove never deletes recursively.")
                } else {
                    io_err(&p, e)
                }
            })?;
            self.journal
                .dir_removed(&p, mode)
                .map_err(|e| io_err(&p, e))?;
        } else {
            self.journal_file(&p)?;
            fs::remove_file(&p).map_err(|e| io_err(&p, e))?;
        }
        Ok(())
    }

    /// Undo every change in reverse order; returns the files whose prior content was restored.
    pub fn restore_all(&mut self) -> Vec<PathBuf> {
        self.journaled.clear();
        self.journal.restore()
    }

    /// The run succeeded. With a session, the round is final only once that is recorded.
    pub fn commit(&mut self) {
        self.journaled.clear();
        if !self.journal.durable() {
            self.journal.commit();
        }
    }
}

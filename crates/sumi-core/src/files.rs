//! Files written for the user: complete or not at all, and put back when the round that wrote them
//! did not commit, also when the daemon died in between (DESIGN.md §7).

use crate::disk;
use crate::memory::MemoryPolicy;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{ErrorKind, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use sumi_protocol::SumiResult;

/// Names that scripts do not get to see.
const PART: &str = ".sumi-part-";
const KEPT: &str = ".sumi-undo-";

pub fn is_internal(name: &str) -> bool {
    name.starts_with(PART) || name.starts_with(KEPT)
}

fn unique() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

/// The end of a name, which holds the extensions, short enough to get a prefix.
fn tail(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut from = name.len().saturating_sub(180);
    while !name.is_char_boundary(from) {
        from += 1;
    }
    name[from..].to_string()
}

fn writable(p: &Path) -> std::io::Result<()> {
    let c = std::ffi::CString::new(p.as_os_str().as_bytes())?;
    // SAFETY: plain syscall on a string we own.
    match unsafe { libc::access(c.as_ptr(), libc::W_OK) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// A file being written beside its target. Dropping it unfinished leaves the target as it was.
pub struct Output {
    target: PathBuf,
    part: PathBuf,
    mode: Option<u32>,
}

impl Output {
    /// Where to write to.
    pub fn part(&self) -> &Path {
        &self.part
    }

    pub fn finish(self) -> std::io::Result<()> {
        if self.part == self.target {
            return Ok(());
        }
        if let Some(m) = self.mode {
            fs::set_permissions(&self.part, fs::Permissions::from_mode(m))?;
        }
        fs::rename(&self.part, &self.target)
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        if self.part != self.target {
            let _ = fs::remove_file(&self.part);
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Entry {
    /// The request the changes belong to.
    Request(String),
    Part(PathBuf),
    New(PathBuf),
    Old {
        path: PathBuf,
        kept: PathBuf,
    },
    DirNew(PathBuf),
    DirGone(PathBuf, u32),
}

#[derive(Debug, Default)]
struct State {
    entries: Vec<Entry>,
    log: Option<fs::File>,
}

/// What the running round did to files, kept on disk as well.
#[derive(Debug, Default)]
pub struct Journal {
    path: Option<PathBuf>,
    request: Mutex<String>,
    /// What has to be free where scripts write.
    headroom: u64,
    state: Mutex<State>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn journal_path(session_dir: &Path) -> PathBuf {
    session_dir.join("files.journal")
}

impl Journal {
    pub fn new(session_dir: &Path, policy: &MemoryPolicy) -> Journal {
        Journal {
            path: Some(journal_path(session_dir)),
            headroom: policy.disk_headroom(),
            ..Default::default()
        }
    }

    /// A command begins; `request` names it and no other.
    pub fn start(&self, request: &str) {
        *lock(&self.request) = request.to_string();
    }

    /// Whether a session keeps it: then it also decides when a round is final.
    pub fn durable(&self) -> bool {
        self.path.is_some()
    }

    /// Refuse to write `target` on a disk that is nearly full.
    pub fn room_for(&self, target: &Path) -> SumiResult<()> {
        disk::require(self.headroom, target)
    }

    fn add(&self, e: Entry) -> std::io::Result<()> {
        let mut s = lock(&self.state);
        if let Some(path) = &self.path {
            if s.log.is_none() {
                let mut f = fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)?;
                let request = Entry::Request(lock(&self.request).clone());
                writeln!(f, "{}", serde_json::to_string(&request)?)?;
                s.log = Some(f);
            }
            if let Some(f) = &mut s.log {
                writeln!(f, "{}", serde_json::to_string(&e)?)?;
            }
        }
        s.entries.push(e);
        Ok(())
    }

    /// Write `target` through the part file of the result.
    pub fn output(&self, target: &Path) -> std::io::Result<Output> {
        // Through a symlink to the file itself, as writing in place would.
        let target = fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
        let old = fs::metadata(&target).ok();
        let direct = old.as_ref().is_some_and(|m| !m.is_file());
        if old.is_some() && !direct {
            writable(&target)?;
        }
        let part = if direct {
            target.clone()
        } else {
            target.with_file_name(format!("{PART}{}-{}", unique(), tail(&target)))
        };
        if !direct {
            self.add(Entry::Part(part.clone()))?;
        }
        Ok(Output {
            part,
            target,
            mode: old.map(|m| m.permissions().mode()),
        })
    }

    pub fn write(&self, target: &Path, data: &[u8]) -> std::io::Result<()> {
        let out = self.output(target)?;
        fs::write(out.part(), data)?;
        out.finish()
    }

    /// `path` is about to be replaced or removed: keep it until the round commits. `home` is a
    /// directory of the same run that stays.
    pub fn keep(&self, path: &Path, home: Option<&Path>) -> std::io::Result<()> {
        match fs::symlink_metadata(path) {
            Ok(m) if m.is_file() => {}
            Ok(_) => return Err(std::io::Error::other("not a file")),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return self.add(Entry::New(path.to_path_buf()));
            }
            Err(e) => return Err(e),
        }
        let mut last = std::io::Error::other("no place to keep it");
        for dir in home.into_iter().chain(path.parent()) {
            let dir = dir.join(format!("{KEPT}{}", std::process::id()));
            if let Err(e) = fs::create_dir_all(&dir) {
                last = e;
                continue;
            }
            let kept = dir.join(unique());
            // Recorded first: a stray record is harmless, a stray file would stay for good.
            self.add(Entry::Old {
                path: path.to_path_buf(),
                kept: kept.clone(),
            })?;
            // Everything here replaces files by renaming, so a second name is as good as a copy.
            match fs::hard_link(path, &kept).or_else(|_| copy(path, &kept)) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    last = e;
                    let _ = fs::remove_file(&kept);
                    let _ = fs::remove_dir(&dir);
                }
            }
        }
        Err(last)
    }

    pub fn dir_created(&self, dir: &Path) -> std::io::Result<()> {
        self.add(Entry::DirNew(dir.to_path_buf()))
    }

    pub fn dir_removed(&self, dir: &Path, mode: u32) -> std::io::Result<()> {
        self.add(Entry::DirGone(dir.to_path_buf(), mode))
    }

    /// Put everything back; returns the files concerned.
    pub fn restore(&self) -> Vec<PathBuf> {
        let mut s = lock(&self.state);
        let entries = std::mem::take(&mut s.entries);
        s.log = None;
        let back = undo(&entries);
        if let Some(p) = &self.path {
            let _ = fs::remove_file(p);
        }
        back
    }

    /// The round is final.
    pub fn commit(&self) {
        let mut s = lock(&self.state);
        let entries = std::mem::take(&mut s.entries);
        s.log = None;
        if entries.is_empty() {
            return;
        }
        match &self.path {
            Some(p) => settle(p, &entries),
            None => discard(&entries),
        }
    }

    /// A journal a dead daemon left in `session_dir`.
    pub fn pending(session_dir: &Path) -> bool {
        let path = journal_path(session_dir);
        path.is_file() || done_path(&path).is_file()
    }

    /// After the death of the daemon that kept the journal in `session_dir`: finish what it began.
    /// `done` is the last request it recorded as carried out. Returns the files that were put back.
    pub fn recover(session_dir: &Path, done: Option<&str>) -> Vec<PathBuf> {
        let path = journal_path(session_dir);
        if let Ok(left) = read(&done_path(&path)) {
            discard(&left);
            let _ = fs::remove_file(done_path(&path));
        }
        let Ok(entries) = read(&path) else {
            return Vec::new();
        };
        let finished = |e: &Entry| matches!(e, Entry::Request(r) if Some(r.as_str()) == done);
        if entries.iter().any(finished) {
            settle(&path, &entries);
            return Vec::new();
        }
        let back = undo(&entries);
        let _ = fs::remove_file(path);
        back
    }
}

fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::copy(from, to).map(drop)
}

fn done_path(journal: &Path) -> PathBuf {
    journal.with_extension("journal-done")
}

fn read(p: &Path) -> std::io::Result<Vec<Entry>> {
    // The last line may be cut off; what it announced had not begun.
    Ok(fs::read_to_string(p)?
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect())
}

/// From here on nothing is put back any more, whatever happens.
fn settle(journal: &Path, entries: &[Entry]) {
    let done = done_path(journal);
    let _ = fs::rename(journal, &done);
    discard(entries);
    let _ = fs::remove_file(done);
}

fn discard(entries: &[Entry]) {
    for e in entries {
        match e {
            Entry::Part(p) | Entry::Old { kept: p, .. } => {
                let _ = fs::remove_file(p);
            }
            _ => {}
        }
    }
    drop_homes(entries);
}

fn drop_homes(entries: &[Entry]) {
    for e in entries {
        if let Entry::Old { kept, .. } = e
            && let Some(d) = kept.parent()
        {
            let _ = fs::remove_dir(d);
        }
    }
}

fn undo(entries: &[Entry]) -> Vec<PathBuf> {
    let mut restored: Vec<PathBuf> = Vec::new();
    for e in entries.iter().rev() {
        let file = match e {
            Entry::New(path) => fs::remove_file(path).is_ok().then_some(path),
            Entry::Old { path, kept } => fs::rename(kept, path).is_ok().then(|| {
                // Renaming one name of a file onto another of the same file does nothing.
                let _ = fs::remove_file(kept);
                path
            }),
            Entry::Part(p) => {
                let _ = fs::remove_file(p);
                None
            }
            Entry::DirNew(d) => {
                let _ = fs::remove_dir(d);
                None
            }
            Entry::DirGone(d, mode) => {
                if fs::create_dir(d).is_ok() {
                    let _ = fs::set_permissions(d, fs::Permissions::from_mode(*mode));
                }
                None
            }
            Entry::Request(_) => None,
        };
        if let Some(p) = file.filter(|p| !restored.contains(p)) {
            restored.push(p.clone());
        }
    }
    drop_homes(entries);
    restored.reverse();
    restored
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(d: &Path) -> Vec<String> {
        let mut n: Vec<String> = fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        n.sort();
        n
    }

    #[test]
    fn an_unfinished_output_leaves_the_target_alone() {
        let d = tempfile::tempdir().unwrap();
        let (t, j) = (d.path().join("a.png"), Journal::default());
        fs::write(&t, "good").unwrap();
        fs::set_permissions(&t, fs::Permissions::from_mode(0o640)).unwrap();
        let o = j.output(&t).unwrap();
        fs::write(o.part(), "ha").unwrap();
        drop(o);
        assert_eq!(fs::read(&t).unwrap(), b"good");
        assert_eq!(names(d.path()), ["a.png"]);
        j.write(&t, b"new").unwrap();
        assert_eq!(fs::read(&t).unwrap(), b"new");
        assert_eq!(
            fs::metadata(&t).unwrap().permissions().mode() & 0o777,
            0o640
        );

        // Through links, and not at all where writing in place would be refused.
        std::os::unix::fs::symlink(&t, d.path().join("l.png")).unwrap();
        j.write(&d.path().join("l.png"), b"linked").unwrap();
        assert_eq!(fs::read(&t).unwrap(), b"linked");
        assert!(
            fs::symlink_metadata(d.path().join("l.png"))
                .unwrap()
                .is_symlink()
        );
        fs::set_permissions(&t, fs::Permissions::from_mode(0o440)).unwrap();
        assert!(j.write(&t, b"x").is_err() || unsafe { libc::geteuid() } == 0);
        j.write(Path::new("/dev/null"), b"x").unwrap();
    }

    fn round(j: &Journal, d: &Path) {
        j.start("r5");
        j.keep(&d.join("old"), Some(d)).unwrap();
        j.write(&d.join("old"), b"changed").unwrap();
        j.keep(&d.join("new"), Some(d)).unwrap();
        j.write(&d.join("new"), b"made").unwrap();
        j.dir_created(&d.join("sub")).unwrap();
        fs::create_dir(d.join("sub")).unwrap();
        let half = j.output(&d.join("half")).unwrap();
        fs::write(half.part(), "ha").unwrap();
        std::mem::forget(half);
    }

    #[test]
    fn a_round_is_undone_by_whoever_comes_next() {
        for (done, undone) in [("r4", true), ("r5", false)] {
            let (d, s) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            fs::write(d.path().join("old"), "original").unwrap();
            let j = Journal::new(s.path(), &MemoryPolicy::off());
            round(&j, d.path());
            std::mem::forget(j);
            let back = Journal::recover(s.path(), Some(done));
            if undone {
                assert_eq!(back, [d.path().join("old"), d.path().join("new")]);
                assert_eq!(names(d.path()), ["old"]);
                assert_eq!(fs::read(d.path().join("old")).unwrap(), b"original");
            } else {
                assert!(back.is_empty());
                assert_eq!(names(d.path()), ["new", "old", "sub"]);
                assert_eq!(fs::read(d.path().join("old")).unwrap(), b"changed");
            }
            assert!(names(s.path()).is_empty());
        }
    }

    #[test]
    fn commit_and_restore_leave_nothing_behind() {
        let (d, s) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::write(d.path().join("old"), "original").unwrap();
        let j = Journal::new(s.path(), &MemoryPolicy::off());
        round(&j, d.path());
        assert_eq!(j.restore().len(), 2);
        assert_eq!(names(d.path()), ["old"]);
        round(&j, d.path());
        j.commit();
        assert_eq!(names(d.path()), ["new", "old", "sub"]);
        assert!(names(s.path()).is_empty());
    }
}

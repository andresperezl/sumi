//! On-disk layout of a sumi runtime root (default `~/.sumi`, or `SUMI_RUNTIME_DIR`).
//!
//! ```text
//! <root>/
//!   gimp-profile-seed/            GIMP3_DIRECTORY warmed once, copied per session
//!   bridge/<build>/sumi_bridge/   Python bridge files written by the daemon at startup
//!   sessions/<name>/
//!     daemon.sock  daemon.pid  daemon.lock  daemon.log  manifest.json
//!     gimp-profile/  previews/  history/  scratch/  checkpoint.xcf | checkpoint.svg
//! ```

use crate::backend::{BackendKind, NewDocument};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use sumi_protocol::{SumiError, SumiResult};

pub const RUNTIME_DIR_ENV: &str = "SUMI_RUNTIME_DIR";
pub const SESSION_ENV: &str = "SUMI_SESSION";
pub const DEFAULT_SESSION: &str = "default";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeLayout {
    pub root: PathBuf,
}

impl RuntimeLayout {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// `SUMI_RUNTIME_DIR`, else `$HOME/.sumi`.
    pub fn from_env() -> Self {
        if let Some(dir) = std::env::var_os(RUNTIME_DIR_ENV) {
            return Self::new(dir);
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        Self::new(home.join(".sumi"))
    }

    pub fn sessions_dir(&self) -> PathBuf {
        self.root.join("sessions")
    }

    /// The data directory (`XDG_DATA_HOME`) GIMP and Inkscape are given: sumi's own, so that what
    /// they record there, such as GTK's list of recently used files, stays off the user's desktop.
    /// The user's own fonts stay visible through a link. One per runtime directory, so that
    /// fontconfig caches it once.
    pub fn host_data_home(&self) -> std::io::Result<PathBuf> {
        let own = std::env::var_os("XDG_DATA_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
        self.host_data_home_beside(own.as_deref())
    }

    fn host_data_home_beside(&self, own: Option<&Path>) -> std::io::Result<PathBuf> {
        let dir = self.root.join("host-data");
        std::fs::create_dir_all(&dir)?;
        let link = dir.join("fonts");
        if let Some(fonts) = own.map(|d| d.join("fonts"))
            && fonts.is_dir()
            && link.symlink_metadata().is_err()
        {
            std::os::unix::fs::symlink(&fonts, &link)?;
        }
        Ok(dir)
    }
    pub fn session_dir(&self, name: &str) -> PathBuf {
        self.sessions_dir().join(name)
    }
    pub fn socket_path(&self, name: &str) -> PathBuf {
        self.session_dir(name).join("daemon.sock")
    }
    pub fn pid_path(&self, name: &str) -> PathBuf {
        self.session_dir(name).join("daemon.pid")
    }
    pub fn lock_path(&self, name: &str) -> PathBuf {
        self.session_dir(name).join("daemon.lock")
    }
    pub fn log_path(&self, name: &str) -> PathBuf {
        self.session_dir(name).join("daemon.log")
    }
    pub fn manifest_path(&self, name: &str) -> PathBuf {
        self.session_dir(name).join("manifest.json")
    }
    pub fn previews_dir(&self, name: &str) -> PathBuf {
        self.session_dir(name).join("previews")
    }
    pub fn history_dir(&self, name: &str) -> PathBuf {
        self.session_dir(name).join("history")
    }
    pub fn scratch_dir(&self, name: &str) -> PathBuf {
        self.session_dir(name).join("scratch")
    }
    /// The next free place for a checkpoint that did not load. Nothing deletes these.
    pub fn unrestored_path(&self, name: &str, ckpt: &Path) -> PathBuf {
        let ext = ckpt.extension().unwrap_or_default().to_string_lossy();
        (1..)
            .map(|n| self.session_dir(name).join(format!("unrestored-{n}.{ext}")))
            .find(|p| !p.exists())
            .expect("some number is free")
    }
    pub fn set_aside(&self, name: &str, ckpt: &Path) -> std::io::Result<PathBuf> {
        let to = self.unrestored_path(name, ckpt);
        std::fs::rename(ckpt, &to)?;
        Ok(to)
    }
    pub fn gimp_profile_dir(&self, name: &str) -> PathBuf {
        self.session_dir(name).join("gimp-profile")
    }
    pub fn checkpoint_path(&self, name: &str, kind: BackendKind) -> PathBuf {
        let ext = match kind {
            BackendKind::Gimp => "xcf",
            BackendKind::Inkscape => "svg",
        };
        self.session_dir(name).join(format!("checkpoint.{ext}"))
    }
    pub fn gimp_profile_seed(&self) -> PathBuf {
        self.root.join("gimp-profile-seed")
    }
    pub fn bridge_dir(&self, build: &str) -> PathBuf {
        self.root.join("bridge").join(build)
    }

    /// Names of every session directory with a manifest.
    pub fn list_sessions(&self) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(self.sessions_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().join("manifest.json").is_file())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        out.sort();
        out
    }
}

/// Longest socket path we bind or connect directly (`sockaddr_un.sun_path` holds 108 bytes
/// including the terminating NUL).
pub const MAX_SOCKET_PATH: usize = 100;

/// The path to bind or connect for a Unix socket meant to live at `path`.
///
/// Short paths are returned unchanged. Longer ones (deep runtime dirs, e.g. an agent's scratch
/// directory) go through a private alias directory: `<base>/<hash of the parent dir>` is a
/// symlink to the socket's real directory, so the socket file still lives where `path` says and
/// every process computing the alias for the same `path` reaches it. `<base>` is
/// `$XDG_RUNTIME_DIR/sumi-sock` or `/tmp/sumi-sock-<uid>`, created 0700 and refused if another
/// user owns it or it is group/world-accessible.
pub fn socket_address(path: &Path) -> SumiResult<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    if path.as_os_str().as_bytes().len() <= MAX_SOCKET_PATH {
        return Ok(path.to_path_buf());
    }
    let (Some(dir), Some(file)) = (path.parent(), path.file_name()) else {
        return Err(SumiError::validation(format!(
            "bad socket path {}",
            path.display()
        )));
    };
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let base = alias_base()?;
    let link = base.join(format!("{:016x}", fnv1a(dir.as_os_str().as_bytes())));
    match std::fs::read_link(&link) {
        Ok(target) if target == dir => {}
        _ => {
            prune_dangling(&base);
            // Replace atomically: concurrent processes may race to create the same alias.
            let tmp = base.join(format!(
                ".{:016x}.{}",
                fnv1a(dir.as_os_str().as_bytes()),
                std::process::id()
            ));
            let _ = std::fs::remove_file(&tmp);
            std::os::unix::fs::symlink(&dir, &tmp)
                .and_then(|()| std::fs::rename(&tmp, &link))
                .map_err(|e| SumiError::io(format!("socket alias {}: {e}", link.display())))?;
        }
    }
    let short = link.join(file);
    if short.as_os_str().as_bytes().len() > MAX_SOCKET_PATH {
        return Err(SumiError::io(format!(
            "socket path {} is too long for a Unix socket ({} bytes, limit {MAX_SOCKET_PATH}) and the alias {} is too",
            path.display(),
            path.as_os_str().as_bytes().len(),
            short.display()
        ))
        .with_hint("Use a shorter runtime directory: --runtime-dir DIR or SUMI_RUNTIME_DIR."));
    }
    Ok(short)
}

/// Drop aliases whose directory is gone (a daemon killed before it could remove its own).
fn prune_dangling(base: &Path) {
    for e in std::fs::read_dir(base).into_iter().flatten().flatten() {
        let p = e.path();
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) && !p.exists() {
            let _ = std::fs::remove_file(&p);
        }
    }
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}

fn alias_base() -> SumiResult<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let uid = unsafe { libc::getuid() };
    let base = match std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) {
        Some(x) if x.is_dir() && x.as_os_str().len() < 60 => x.join("sumi-sock"),
        _ => PathBuf::from(format!("/tmp/sumi-sock-{uid}")),
    };
    let _ = std::fs::DirBuilder::new().mode(0o700).create(&base);
    let m = std::fs::symlink_metadata(&base)
        .map_err(|e| SumiError::io(format!("socket alias dir {}: {e}", base.display())))?;
    if !m.is_dir() || m.uid() != uid || m.permissions().mode() & 0o077 != 0 {
        return Err(SumiError::permission(format!(
            "socket alias dir {} is not a private directory owned by uid {uid}",
            base.display()
        ))
        .with_hint(
            "Remove it, or use a shorter runtime directory (--runtime-dir) so no alias is needed.",
        ));
    }
    Ok(base)
}

/// 1-64 chars of [A-Za-z0-9_.-], not starting with '.' or '-'.
pub fn validate_session_name(name: &str) -> SumiResult<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if ok {
        Ok(())
    } else {
        Err(SumiError::validation(format!(
            "invalid session name '{name}': use 1-64 characters from A-Z a-z 0-9 _ - . (not starting with . or -)"
        )))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionState {
    /// A daemon is (or should be) running.
    Running,
    /// The daemon exited on idle after writing `checkpoint`; the next request restores it.
    Parked,
    /// The daemon exited without parking (crash, kill); `checkpoint` may hold the last round.
    Stopped,
}

/// `manifest.json`, rewritten atomically (write tmp + rename) by the daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionManifest {
    pub name: String,
    pub state: SessionState,
    pub pid: Option<u32>,
    pub protocol: u32,
    pub build: String,
    pub backend: Option<BackendKind>,
    pub doc_path: Option<PathBuf>,
    pub dirty: bool,
    pub round: u64,
    /// Native-format checkpoint of the latest committed state, if one was written.
    pub checkpoint: Option<PathBuf>,
    /// The round the checkpoint holds; `round` may be ahead of it.
    #[serde(default)]
    pub checkpoint_round: Option<u64>,
    #[serde(default)]
    pub checkpoint_dirty: Option<bool>,
    /// The file the document was last opened from or saved to, and the round it holds.
    #[serde(default)]
    pub saved: Option<SavedFile>,
    /// How to make the document again while nothing was done to it.
    #[serde(default)]
    pub created_as: Option<(NewDocument, u64)>,
    /// Whether a document was open, and which state of it the last answered command left: counted
    /// up by every round and undo, never reused for another state.
    #[serde(default)]
    pub document: bool,
    #[serde(default)]
    pub rev: u64,
    #[serde(default)]
    pub checkpoint_rev: u64,
    /// A checkpoint about to take the place of `checkpoint`.
    #[serde(default)]
    pub next: Option<NextCheckpoint>,
    #[serde(default)]
    pub named: Vec<KeptSnapshot>,
    /// What the caller has not been told yet.
    #[serde(default)]
    pub notice: Option<SumiError>,
    /// Which client made each round (by rev) since the last checkpoint.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub round_clients: BTreeMap<u64, String>,
    /// A loss the clients named here made rounds of and have not been told yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owed: Option<(SumiError, BTreeSet<String>)>,
    /// The last request that was carried out.
    #[serde(default)]
    pub done: Option<String>,
    /// The checkpoint could not be loaded: closing the session must not delete it.
    #[serde(default)]
    pub unrestored: bool,
    #[serde(default)]
    pub reproducible: bool,
    pub created_unix_ms: u64,
    pub last_used_unix_ms: u64,
}

/// The file a document was opened from or saved to, and the state of the document it holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedFile {
    pub path: PathBuf,
    pub round: u64,
    #[serde(default)]
    pub rev: u64,
    #[serde(default)]
    stamp: Option<(u64, u64)>,
}

impl SavedFile {
    pub fn new(path: &Path, round: u64, rev: u64) -> Self {
        Self {
            path: path.to_path_buf(),
            round,
            rev,
            stamp: stamp(path),
        }
    }

    /// Nobody has written to it since.
    pub fn unchanged(&self) -> bool {
        self.stamp.is_some() && self.stamp == stamp(&self.path)
    }
}

/// Inode and modification time in nanoseconds.
fn stamp(p: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = p.metadata().ok().filter(|m| m.is_file())?;
    Some((
        m.ino(),
        (m.mtime() as u64)
            .wrapping_mul(1_000_000_000)
            .wrapping_add(m.mtime_nsec() as u64),
    ))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NextCheckpoint {
    stamp: Option<(u64, u64)>,
    pub round: u64,
    pub rev: u64,
    pub dirty: bool,
}

impl NextCheckpoint {
    pub fn new(written: &Path, round: u64, rev: u64, dirty: bool) -> Self {
        Self {
            stamp: stamp(written),
            round,
            rev,
            dirty,
        }
    }
}

/// A named snapshot. `file` holds it while the session is parked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeptSnapshot {
    pub name: String,
    pub round: u64,
    pub created_unix_ms: u64,
    pub bytes: u64,
    pub file: Option<PathBuf>,
    /// The change it was taken after, unless it was taken in the middle of a round.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<u64>,
}

/// A checkpoint on disk and what it holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Checkpoint {
    pub path: PathBuf,
    pub round: u64,
    pub rev: u64,
    pub dirty: bool,
}

impl SessionManifest {
    /// Whether a new daemon has something to bring back.
    pub fn recoverable(&self) -> bool {
        self.checkpoint_now().is_some() || self.saved_file().is_some()
    }

    /// Whether a new daemon has something to bring back or to tell.
    pub fn concerns(&self) -> bool {
        self.document || self.notice.is_some() || self.recoverable()
    }

    /// Rounds that nothing on disk holds, when a daemon died without having been able to say so.
    pub fn untold_loss(&self) -> u64 {
        if !self.document || self.state != SessionState::Running {
            return 0;
        }
        let best = [
            self.checkpoint_now().map(|c| c.rev),
            self.saved_file().map(|f| f.rev),
            self.created_as.as_ref().map(|(_, rev)| *rev),
        ];
        match best.into_iter().flatten().max() {
            Some(rev) => self.rev.saturating_sub(rev),
            None => self.round.max(1),
        }
    }

    /// The checkpoint that is there, also when its writer died right after putting it in place.
    pub fn checkpoint_now(&self) -> Option<Checkpoint> {
        let path = self.checkpoint.clone().filter(|c| c.is_file())?;
        let at = stamp(&path);
        Some(match self.next.as_ref().filter(|n| n.stamp == at) {
            Some(n) => Checkpoint {
                path,
                round: n.round,
                rev: n.rev,
                dirty: n.dirty,
            },
            None => Checkpoint {
                path,
                round: self.checkpoint_round.unwrap_or(self.round),
                rev: self.checkpoint_rev,
                dirty: self.checkpoint_dirty.unwrap_or(self.dirty),
            },
        })
    }

    /// The file that holds a state of the document, unless somebody changed it.
    pub fn saved_file(&self) -> Option<&SavedFile> {
        self.saved
            .as_ref()
            .filter(|s| self.document && s.unchanged())
    }

    pub fn read(path: &Path) -> SumiResult<Self> {
        let bytes = std::fs::read(path)?;
        let mut m: Self = serde_json::from_slice(&bytes)
            .map_err(|e| SumiError::io(format!("{}: {e}", path.display())))?;
        if m.rev == 0 && m.checkpoint.is_some() {
            // Written before states were counted: rounds are the next best thing.
            (m.rev, m.document) = (m.round, true);
            m.checkpoint_rev = m.checkpoint_round.unwrap_or(m.round);
        }
        Ok(m)
    }

    pub fn write_atomic(&self, path: &Path) -> SumiResult<()> {
        let tmp = path.with_extension("json.tmp");
        std::fs::write(
            &tmp,
            serde_json::to_vec_pretty(self).expect("manifest serializes"),
        )?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hosts_data_directory_is_sumis_own_and_shows_the_users_fonts() {
        let t = tempfile::tempdir().unwrap();
        let rt = RuntimeLayout::new(t.path().join("rt"));
        let own = t.path().join("share");
        let none = rt.host_data_home_beside(Some(&own)).unwrap();
        assert_eq!(none, rt.root.join("host-data"));
        assert!(
            none.join("fonts").symlink_metadata().is_err(),
            "no fonts of the user's, no link"
        );
        std::fs::create_dir_all(own.join("fonts")).unwrap();
        std::fs::write(own.join("fonts/mine.ttf"), b"x").unwrap();
        let dir = rt.host_data_home_beside(Some(&own)).unwrap();
        assert_eq!(std::fs::read(dir.join("fonts/mine.ttf")).unwrap(), b"x");
        assert_eq!(
            rt.host_data_home_beside(None).unwrap(),
            dir,
            "the same one every time"
        );
    }

    #[test]
    fn session_names() {
        for ok in ["default", "a", "film7-shot04", "x.y_z"] {
            validate_session_name(ok).unwrap();
        }
        for bad in ["", ".hidden", "-x", "a/b", "a b", &"x".repeat(65)] {
            assert!(validate_session_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn long_socket_paths_go_through_a_working_alias() {
        let dir = tempfile::tempdir().unwrap();
        let deep = dir.path().join("x".repeat(60)).join("y".repeat(60));
        std::fs::create_dir_all(&deep).unwrap();
        let sock = deep.join("daemon.sock");
        assert!(
            std::os::unix::net::UnixListener::bind(&sock).is_err(),
            "test path must be too long"
        );
        let addr = socket_address(&sock).unwrap();
        assert!(
            addr.as_os_str().len() <= MAX_SOCKET_PATH,
            "{}",
            addr.display()
        );
        let l = std::os::unix::net::UnixListener::bind(&addr).unwrap();
        assert!(sock.exists(), "the socket file lives in the real directory");
        // A second computation (another process) reaches the same socket.
        std::os::unix::net::UnixStream::connect(socket_address(&sock).unwrap()).unwrap();
        drop(l);
        std::fs::remove_file(addr.parent().unwrap()).unwrap();
        let short = dir.path().join("s.sock");
        assert_eq!(socket_address(&short).unwrap(), short);
    }

    #[test]
    fn manifest_roundtrip_and_listing() {
        let dir = tempfile::tempdir().unwrap();
        let rt = RuntimeLayout::new(dir.path());
        std::fs::create_dir_all(rt.session_dir("s1")).unwrap();
        let m = SessionManifest {
            name: "s1".into(),
            state: SessionState::Parked,
            pid: None,
            protocol: 1,
            build: "t".into(),
            backend: Some(BackendKind::Inkscape),
            doc_path: Some("/x/a.svg".into()),
            dirty: true,
            round: 3,
            checkpoint: Some(rt.checkpoint_path("s1", BackendKind::Inkscape)),
            checkpoint_round: None,
            checkpoint_dirty: None,
            saved: None,
            created_as: None,
            document: true,
            rev: 3,
            checkpoint_rev: 3,
            next: None,
            named: Vec::new(),
            notice: None,
            round_clients: BTreeMap::from([(3, "a".into())]),
            owed: None,
            done: None,
            unrestored: false,
            reproducible: false,
            created_unix_ms: 1,
            last_used_unix_ms: 2,
        };
        m.write_atomic(&rt.manifest_path("s1")).unwrap();
        assert_eq!(SessionManifest::read(&rt.manifest_path("s1")).unwrap(), m);
        assert_eq!(rt.list_sessions(), vec!["s1".to_string()]);
        assert!(rt.socket_path("s1").as_os_str().len() < 108);
    }
}

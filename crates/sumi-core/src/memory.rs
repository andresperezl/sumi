//! Memory of a session (DESIGN.md §10.2): how much room there is, what enforces it, where bulky host
//! files go, and telling a memory stop from any other death. Nothing here is a fixed size: figures
//! come from the machine (or the memory limit sumi was started under) and the moment.
//!
//! - `SUMI_MEMORY_RESERVE` (e.g. `2G`, `off`): what [`crate::guard`] keeps free for everything else.
//! - `SUMI_MEMORY` (e.g. `6G`): a limit for one session. Default: none.
//! - `SUMI_UNDO_LIMIT` (e.g. `20G`, `off`): what the undo history may hold. Default: half of the memory.
//! - `SUMI_DISK_RESERVE` (e.g. `5G`, `off`): what has to be free before sumi starts to write ([`crate::disk`]).
//! - `SUMI_SCRATCH_DIR`: where hosts put swap and temporary files.

use crate::disk;
use crate::guard::{GuardState, Sample};
use crate::runtime::RuntimeLayout;
use crate::sys;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use sumi_protocol::{SumiError, SumiResult};

pub const MEMORY_ENV: &str = "SUMI_MEMORY";
pub const RESERVE_ENV: &str = "SUMI_MEMORY_RESERVE";
pub const DISK_RESERVE_ENV: &str = "SUMI_DISK_RESERVE";
pub const UNDO_ENV: &str = "SUMI_UNDO_LIMIT";
pub const SCRATCH_ENV: &str = "SUMI_SCRATCH_DIR";

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// A cgroup above us with a memory limit.
#[derive(Debug, Clone, PartialEq)]
pub struct Cap {
    pub(crate) dir: String,
    pub(crate) limit: u64,
    /// Below the user manager: a scope of our own would escape it.
    pub(crate) private: bool,
}

#[derive(Debug, Clone)]
pub struct MemoryPolicy {
    /// Limit of one session, when the user set one.
    pub session_limit: Option<u64>,
    /// None = derived per [`Room`]; `Some(None)` = the guard is off.
    reserve: Option<Option<u64>>,
    disk_reserve: Option<Option<u64>>,
    undo: Option<Option<u64>>,
    caps: Vec<Cap>,
    pub state: Arc<GuardState>,
    /// A variable that could not be understood (the default is used instead).
    pub problem: Option<String>,
}

/// Memory that can run out: the machine's, or that of a limit we live under.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Room {
    pub limit: u64,
    pub available: u64,
    /// sumi stops a step of its own before less than this is left.
    pub reserve: u64,
    /// A limit on us, not the machine itself.
    pub capped: bool,
}

impl Room {
    pub fn headroom(&self) -> u64 {
        self.available.saturating_sub(self.reserve)
    }
}

/// Enough for the desktop to stay responsive and for a stop to take effect in time, which is mostly
/// a fixed amount: 8 GiB keeps 0.8, 16 keeps 1.3, 128 keeps 8.3; tiny limits keep a fifth.
fn default_reserve(limit: u64) -> u64 {
    (limit / 16 + 256 * MIB).min(limit / 5)
}

/// The settings that are not sizes.
fn other_settings() -> Option<String> {
    let set = |var: &str| std::env::var(var).ok().filter(|v| !v.is_empty());
    for var in ["SUMI_UNDO_DEPTH", "SUMI_IDLE_TIMEOUT_SECS"] {
        if let Some(v) = set(var).filter(|v| v.parse::<u64>().is_err()) {
            return Some(format!("{var}: '{v}' is not a whole number"));
        }
    }
    set(SCRATCH_ENV)
        .filter(|v| !sys::private_dir(Path::new(v)))
        .map(|v| {
            format!("{SCRATCH_ENV}: {v} is not a directory of yours that only you can write to")
        })
}

/// `512M`, `3G`, `3GiB`, `1.5g`, plain bytes; `off`, `none` or `0` -> None.
pub fn parse_size(s: &str) -> Result<Option<u64>, String> {
    let t = s.trim().to_ascii_lowercase();
    if matches!(t.as_str(), "off" | "none" | "0") {
        return Ok(None);
    }
    let digits = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(t.len());
    let bad = || format!("'{s}' is not a size: use e.g. 3G, 800M or off");
    let n: f64 = t[..digits].parse().map_err(|_| bad())?;
    let unit = match t[digits..].trim_end_matches("ib").trim_end_matches('b') {
        "" => 1.0,
        "k" => 1024.0,
        "m" => MIB as f64,
        "g" => GIB as f64,
        "t" => 1024.0 * GIB as f64,
        _ => return Err(bad()),
    };
    let bytes = n * unit;
    Ok(Some(bytes as u64))
}

pub fn human(bytes: u64) -> String {
    if bytes >= GIB {
        format!("{:.1} GiB", bytes as f64 / GIB as f64)
    } else {
        format!("{} MiB", bytes.div_ceil(MIB))
    }
}

pub fn physical_memory() -> u64 {
    sys::machine_memory().0
}

impl MemoryPolicy {
    pub fn from_env() -> Self {
        let mut problem = None;
        let mut read = |var: &str| match std::env::var(var).ok().filter(|v| !v.is_empty()) {
            None => None,
            Some(v) => match parse_size(&v) {
                Ok(size) => Some(size),
                Err(e) => {
                    problem = Some(format!("{var}: {e}"));
                    None
                }
            },
        };
        let (limit, reserve, undo) = (read(MEMORY_ENV), read(RESERVE_ENV), read(UNDO_ENV));
        let disk_reserve = read(DISK_RESERVE_ENV);
        Self {
            session_limit: limit.flatten(),
            reserve,
            disk_reserve,
            undo,
            caps: sys::caps(),
            state: Arc::default(),
            problem: problem.or_else(other_settings),
        }
    }

    /// No limits and no guard.
    pub fn off() -> Self {
        Self {
            session_limit: None,
            reserve: Some(None),
            disk_reserve: Some(None),
            undo: Some(None),
            caps: Vec::new(),
            state: Arc::default(),
            problem: None,
        }
    }

    pub fn guarded(&self) -> bool {
        self.reserve != Some(None)
    }

    /// What has to be free on a disk before sumi starts to write there.
    pub fn disk_headroom(&self) -> u64 {
        self.disk_reserve.map_or(disk::HEADROOM, |r| r.unwrap_or(0))
    }

    fn room(&self, limit: u64, available: u64, capped: bool) -> Room {
        let reserve = match self.reserve {
            Some(r) => r.unwrap_or(0).min(limit / 2),
            None => default_reserve(limit),
        };
        Room {
            limit,
            available,
            reserve,
            capped,
        }
    }

    /// The machine first, then every limit above us.
    pub fn rooms(&self) -> Vec<Room> {
        let (total, available) = sys::machine_memory();
        std::iter::once(self.room(total, available, false))
            .chain(
                self.caps
                    .iter()
                    .map(|c| self.room(c.limit, sys::cap_available(c), true)),
            )
            .collect()
    }

    /// Where memory will run out first.
    pub fn tightest(&self) -> Room {
        self.rooms()
            .into_iter()
            .min_by_key(Room::headroom)
            .unwrap_or_default()
    }

    /// Refuse work of sumi itself that would not fit. Hosts can be stopped halfway, sumi cannot: it
    /// holds the session.
    pub fn require(&self, bytes: u64, what: &str) -> SumiResult<()> {
        if !self.guarded() {
            return Ok(());
        }
        let used = crate::guard::tree_use(std::process::id());
        let left = self.tightest().headroom().min(
            self.session_limit
                .map_or(u64::MAX, |l| l.saturating_sub(used)),
        );
        if bytes <= left {
            return Ok(());
        }
        Err(SumiError::resource(format!(
            "{what} needs about {} of memory and sumi may take {} more before the rest of the machine goes short",
            human(bytes),
            human(left)
        ))
        .with_detail("reason", json!("memory"))
        .with_detail("needed_bytes", json!(bytes))
        .with_detail("available_bytes", json!(left))
        .with_hint("Nothing was changed. Close sessions you do not need or free memory and try again, or use a smaller file."))
    }

    /// The private limit we share with other sessions started under it, if any.
    pub(crate) fn cap_id(&self) -> &str {
        self.caps
            .iter()
            .find(|c| c.private)
            .map_or("", |c| c.dir.as_str())
    }

    /// Own scopes work, and would not escape a limit somebody put us under.
    fn scoped(&self) -> bool {
        self.guarded() && self.cap_id().is_empty() && sys::scopes_work()
    }

    /// What stands behind the guard.
    pub fn backstop(&self) -> &'static str {
        match () {
            _ if !self.guarded() => "off",
            _ if self.scoped() => "cgroup",
            _ => "oom_score",
        }
    }

    /// Pixels a new GIMP keeps in memory before it uses its swap file: an equal share, for every
    /// session that is open, of half of what is free. GIMP cannot change it later, so a session
    /// that ran out of memory gets half of what it had.
    pub fn tile_cache(&self) -> Option<u64> {
        if !self.guarded() {
            return None;
        }
        let share = self.tightest().headroom() / 2 / self.state.sessions().max(1);
        let limit = self.session_limit.map_or(u64::MAX, |b| b / 5 * 2);
        let c = share.min(limit).min(self.state.cache_cap()).max(128 * MIB);
        self.state.set_cache(c);
        Some(c)
    }

    /// Uncompressed pixels that can exist here at all, in memory or in GIMP's swap file. Not a
    /// preference: GIMP would fail, or fill the disk, half-way.
    pub fn document_limit(&self, swap_dir: &Path) -> Option<u64> {
        let ram = self.tightest().limit / 2;
        let disk = || match memory_backed(swap_dir) {
            true => 0,
            false => disk::Volume::of(swap_dir).map_or(0, |v| v.free + dir_usage(swap_dir)),
        };
        self.guarded().then(|| ram + disk())
    }

    /// What the undo history may hold: half of the memory there is for GIMP, which swaps it out to
    /// `swap_dir`; an eighth where it stays in memory.
    pub fn undo_limit(&self, swap_dir: Option<&Path>) -> Option<u64> {
        self.undo.unwrap_or_else(|| {
            let on_disk = swap_dir.is_some_and(|d| !memory_backed(d));
            Some(self.tightest().limit / if on_disk { 2 } else { 8 })
        })
    }

    /// What [`Self::undo_limit`] was derived from.
    pub fn undo_limit_is(&self) -> &'static str {
        match self.undo {
            Some(None) => "none",
            Some(Some(_)) => "setting",
            None if self.tightest().capped => "cgroup",
            None => "machine",
        }
    }

    /// Build the command that starts a host under this policy. `env` goes to the host only, not to
    /// the wrapper that sets up its scope.
    pub fn launch(&self, binary: &Path, label: &str, env: &[(&str, &OsStr)]) -> HostLaunch {
        let mut unit = None;
        // A missing binary must fail at spawn, not inside the wrapper.
        let cmd = if binary.is_file() && self.scoped() {
            let (c, name) = sys::scoped_command(binary, label, env, self.session_limit);
            unit = Some(name);
            c
        } else {
            let mut c = Command::new(binary);
            c.envs(env.iter().copied());
            c
        };
        HostLaunch {
            cmd,
            watch: KillWatch {
                unit,
                state: self.state.clone(),
                oom_kills: sys::own_oom_kills(),
            },
        }
    }
}

pub struct HostLaunch {
    pub cmd: Command,
    pub watch: KillWatch,
}

/// Why a host died for lack of memory.
#[derive(Debug, Clone, PartialEq)]
pub struct MemoryKill {
    pub message: String,
    pub details: Value,
}

/// What to look at when a host has died.
#[derive(Debug, Clone, Default)]
pub struct KillWatch {
    unit: Option<String>,
    state: Arc<GuardState>,
    oom_kills: Option<u64>,
}

impl KillWatch {
    /// Call after the host died on its own (never after a timeout killed it). `signal` is what
    /// ended it, `output` the end of what it printed.
    pub fn memory_kill(&self, signal: Option<i32>, output: &str) -> Option<MemoryKill> {
        if let Some(stop) = self.state.take_stop() {
            return Some(stop);
        }
        let last = self.state.last();
        if signal == Some(sys::SIGKILL) {
            let by_kernel = self.unit.as_deref().is_some_and(sys::scope_oom)
                || matches!((self.oom_kills, sys::own_oom_kills()), (Some(a), Some(b)) if b > a);
            if by_kernel {
                return Some(describe(&last, "kernel"));
            }
        }
        let said_so = ["failed to allocate", "bad_alloc", "Out of memory"]
            .iter()
            .any(|m| output.contains(m));
        said_so.then(|| describe(&last, "allocation"))
    }
}

pub(crate) fn describe(s: &Sample, cause: &str) -> MemoryKill {
    let r = &s.room;
    if r.limit == 0 {
        // The guard is off and looked at nothing: no figures are better than zeros.
        return MemoryKill {
            message: format!(
                "{}. sumi's memory guard is off ({RESERVE_ENV}), so nothing stopped it earlier",
                match cause {
                    "kernel" => "the system killed it because memory ran out",
                    _ => "it asked for more memory than there is",
                }
            ),
            details: json!({"cause": cause, "guard": "off"}),
        };
    }
    let whose = if r.capped {
        "the memory limit sumi runs under"
    } else {
        "this machine's memory"
    };
    let figures = format!(
        "the session used {} and {} of {whose} ({}) was left",
        human(s.used),
        human(r.available),
        human(r.limit)
    );
    let allowed = s.session_limit.map_or(String::new(), |l| {
        format!(" ({MEMORY_ENV} allows it {})", human(l))
    });
    let message = match cause {
        "session_limit" => format!(
            "sumi stopped it because the session used {}, more than {MEMORY_ENV} allows ({})",
            human(s.used),
            human(s.session_limit.unwrap_or(0))
        ),
        "kernel" => format!(
            "it ran into a memory limit faster than sumi could react; just before, {figures}{allowed}"
        ),
        "allocation" => format!("it asked for more memory than there is; just before, {figures}"),
        _ => format!(
            "sumi stopped it because memory was running out: {figures}, and sumi keeps {} free so that the machine stays usable",
            human(r.reserve)
        ),
    };
    MemoryKill {
        message,
        details: json!({
            "cause": cause,
            "session_bytes": s.used,
            "command_bytes": s.grown,
            "while_idle": !s.busy,
            "available_bytes": r.available,
            "limit_bytes": r.limit,
            "limit_is": if r.capped { "cgroup" } else { "machine" },
            "reserve_bytes": r.reserve,
            "session_limit_bytes": s.session_limit,
            "other_sessions": s.others.iter().map(|(n, b)| json!({"name": n, "bytes": b})).collect::<Vec<_>>(),
            "other_runtimes": {"sessions": s.elsewhere.0, "bytes": s.elsewhere.1},
        }),
    }
}

// ---- files

/// Whether files under `path` (or its nearest existing parent) occupy memory instead of disk.
pub fn memory_backed(path: &Path) -> bool {
    path.ancestors()
        .find(|p| p.exists())
        .is_some_and(sys::memory_backed)
}

/// Where a session's host puts swap and temporary files: in the session directory when that is on
/// a disk, else in a private directory under /var/tmp, so that "swapping out" never means RAM.
pub fn host_tmp_dir(rt: &RuntimeLayout, session: &str) -> PathBuf {
    let here = rt.session_dir(session).join("host-tmp");
    let base = match std::env::var_os(SCRATCH_ENV).filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => {
            let disk = sys::disk_tmp();
            if !memory_backed(&rt.root) || memory_backed(&disk) {
                return here;
            }
            disk.join(format!("sumi-{}", sys::uid()))
        }
    };
    if !sys::private_dir(&base) {
        return here;
    }
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in rt.root.as_os_str().as_encoded_bytes() {
        h = (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3);
    }
    base.join(format!("{h:016x}-{session}"))
}

/// Disk space used by the files directly in `dir`.
pub fn dir_usage(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some(if m.is_dir() {
                dir_usage(&e.path())
            } else {
                sys::disk_use(&m)
            })
        })
        .sum()
}

/// What a person should know about this setup; shown by `doctor` and `session.info`.
pub fn warnings(policy: &MemoryPolicy, rt: &RuntimeLayout, host_tmp: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(p) = &policy.problem {
        out.push(format!("{p}; using the default"));
    }
    if !policy.guarded() {
        out.push(format!(
            "{RESERVE_ENV}=off: nothing stops GIMP or Inkscape from using up this machine's memory"
        ));
    }
    if memory_backed(&rt.root) {
        out.push(format!(
            "the runtime directory {} is in memory (tmpfs): checkpoints and previews use RAM; prefer a directory on disk",
            rt.root.display()
        ));
    }
    if memory_backed(host_tmp) {
        out.push(format!(
            "GIMP's swap directory {} is in memory (tmpfs): set {SCRATCH_ENV} to a directory on disk",
            host_tmp.display()
        ));
    }
    if let Err(e) = disk::require(policy.disk_headroom(), host_tmp) {
        out.push(e.message);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(parse_size("3G"), Ok(Some(3 * GIB)));
        assert_eq!(parse_size(" 1.5gib "), Ok(Some(GIB * 3 / 2)));
        assert_eq!(parse_size("800MB"), Ok(Some(800 * MIB)));
        assert_eq!(parse_size("1073741824"), Ok(Some(GIB)));
        for off in ["off", "OFF", "none", "0"] {
            assert_eq!(parse_size(off), Ok(None));
        }
        for bad in ["", "big", "3X", "-1G", "3 4G"] {
            assert!(parse_size(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_reserve_follows_the_machine() {
        let ratio = |gib: u64| default_reserve(gib * GIB) as f64 / (gib * GIB) as f64;
        assert!(ratio(1) <= 0.2 && ratio(8) < 0.1 && ratio(16) < 0.08 && ratio(128) < 0.065);
        assert!(default_reserve(8 * GIB) > 700 * MIB);
    }

    #[test]
    fn nothing_is_capped_by_a_fixed_size() {
        let mut p = MemoryPolicy::off();
        p.reserve = None;
        for gib in [4u64, 16, 128, 2048] {
            let r = p.room(gib * GIB, gib * GIB, false);
            assert!(r.headroom() > r.limit / 4 * 3, "{gib}");
        }
        p.undo = Some(Some(GIB));
        assert_eq!(p.undo_limit(None), Some(GIB));
    }

    #[test]
    fn an_allocation_failure_is_a_memory_kill() {
        let w = KillWatch::default();
        let k = w
            .memory_kill(Some(6), "GLib-ERROR: failed to allocate 262176 bytes")
            .unwrap();
        assert_eq!(k.details["cause"], "allocation");
        assert!(w.memory_kill(Some(11), "oops").is_none());
    }

    #[test]
    #[cfg_attr(
        not(sumi_tmpfs_layout),
        ignore = "needs /dev/shm in memory and /var/tmp on disk"
    )]
    fn a_tmpfs_runtime_moves_host_files_to_disk() {
        assert!(memory_backed(Path::new("/dev/shm")) && !memory_backed(Path::new("/var/tmp")));
        let rt = RuntimeLayout::new("/dev/shm/sumi-test-nowhere");
        let d = host_tmp_dir(&rt, "s");
        assert!(d.starts_with("/var/tmp"), "{}", d.display());
        assert_ne!(d, host_tmp_dir(&rt, "t"));
        let w = warnings(&MemoryPolicy::off(), &rt, &d);
        assert!(w.iter().any(|m| m.contains("tmpfs")), "{w:?}");
        let disk = RuntimeLayout::new("/var/tmp/sumi-test-nowhere");
        assert!(host_tmp_dir(&disk, "s").starts_with("/var/tmp/sumi-test-nowhere"));
    }
}

//! Memory limits and scopes of systemd and cgroup v2.

use crate::memory::Cap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const SLICE: &str = "sumi.slice";
const CGROUP_ROOT: &str = "/sys/fs/cgroup";

/// Every memory limit above us.
pub fn caps() -> Vec<Cap> {
    cgroup_caps(&own_cgroup().unwrap_or_default(), read_limit)
}

/// Path of our cgroup (v2), e.g. `/user.slice/.../foo.scope`. v1 lines may be listed next to it.
fn own_cgroup() -> Option<String> {
    let t = std::fs::read_to_string("/proc/self/cgroup").ok()?;
    t.lines()
        .find_map(|l| l.strip_prefix("0::"))
        .map(str::to_string)
}

/// The directories from `path` up to the root.
fn ancestors(path: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut p = path.trim_end_matches('/');
    while !p.is_empty() {
        out.push(p);
        p = &p[..p.rfind('/').unwrap_or(0)];
    }
    out
}

/// Every `memory.max` on the way up.
fn cgroup_caps(path: &str, read: impl Fn(&str) -> Option<u64>) -> Vec<Cap> {
    let manager = path
        .split('/')
        .position(|c| c.starts_with("user@") && c.ends_with(".service"));
    ancestors(path)
        .into_iter()
        .filter_map(|dir| {
            let depth = dir.split('/').count() - 1;
            Some(Cap {
                dir: dir.to_string(),
                limit: read(dir)?,
                private: manager.is_none_or(|m| depth > m),
            })
        })
        .collect()
}

fn read_limit(dir: &str) -> Option<u64> {
    cgroup_file(dir, "memory.max")?.trim().parse().ok()
}

fn cgroup_file(dir: &str, name: &str) -> Option<String> {
    std::fs::read_to_string(format!("{CGROUP_ROOT}{dir}/{name}")).ok()
}

fn stat_sum(dir: &str, keys: &[&str]) -> u64 {
    let t = cgroup_file(dir, "memory.stat").unwrap_or_default();
    t.lines()
        .filter_map(|l| l.split_once(' '))
        .filter(|(k, _)| keys.contains(k))
        .filter_map(|(_, v)| v.parse::<u64>().ok())
        .sum()
}

/// What is left below a limit.
pub fn cap_available(cap: &Cap) -> u64 {
    let used: u64 = cgroup_file(&cap.dir, "memory.current")
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(0);
    // File cache goes when memory is needed, as in MemAvailable.
    let cache = stat_sum(
        &cap.dir,
        &["inactive_file", "active_file", "slab_reclaimable"],
    );
    left(cap.limit, used, cache, || held(&cap.dir))
}

/// What a limit leaves. `memory.stat` can lag behind `memory.current` by hundreds of MiB while files
/// are written, and cache it does not list yet looks like use: `held` is asked when it seems tight.
fn left(limit: u64, used: u64, cache: u64, held: impl FnOnce() -> Option<u64>) -> u64 {
    let by_stat = limit.saturating_sub(used.saturating_sub(cache));
    if by_stat > limit / 4 {
        return by_stat;
    }
    held().map_or(by_stat, |h| by_stat.max(limit.saturating_sub(h)))
}

/// What cannot be given back in a cgroup, counted from its processes. None if they cannot be read.
fn held(dir: &str) -> Option<u64> {
    let mut sum = stat_sum(dir, &["kernel", "shmem"]);
    let mut dirs = vec![PathBuf::from(format!("{CGROUP_ROOT}{dir}"))];
    while let Some(d) = dirs.pop() {
        // Gone since it was listed: so are its processes.
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        dirs.extend(
            entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.path()),
        );
        let procs = match std::fs::read_to_string(d.join("cgroup.procs")) {
            Ok(p) => p,
            Err(_) if !d.exists() => continue,
            Err(_) => return None,
        };
        sum += procs
            .split_whitespace()
            .filter_map(|p| p.parse().ok())
            .map(super::process_use)
            .sum::<u64>();
    }
    Some(sum)
}

/// Whether the systemd user manager can make scopes for us. Asked once per process.
pub fn scopes_work() -> bool {
    static WORKS: OnceLock<bool> = OnceLock::new();
    *WORKS.get_or_init(|| {
        let mut c = Command::new("systemd-run");
        c.args(["--user", "--scope", "-q", "-p", "MemoryMax=1G", "true"]);
        run_quiet(&mut c, Duration::from_secs(3)).is_some_and(|(ok, _)| ok)
    })
}

/// Run a helper with no input, at most `limit` long. Returns (success, stdout).
fn run_quiet(cmd: &mut Command, limit: Duration) -> Option<(bool, String)> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let until = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                let mut out = String::new();
                if let Some(mut s) = child.stdout.take() {
                    let _ = std::io::Read::read_to_string(&mut s, &mut out);
                }
                return Some((st.success(), out));
            }
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// `/…/user@UID.service/sumi.slice`, which holds the hosts of all our sessions.
fn slice_dir() -> String {
    let own = own_cgroup().unwrap_or_default();
    let manager = own
        .split_inclusive('/')
        .scan(String::new(), |acc, part| {
            acc.push_str(part);
            Some(acc.clone())
        })
        .find(|p| p.ends_with(".service/") && p.contains("/user@"))
        .unwrap_or_else(|| {
            let uid = super::uid();
            format!("/user.slice/user-{uid}.slice/user@{uid}.service/")
        });
    format!("{manager}{SLICE}")
}

/// Let the kernel stop the hosts' slice, and nothing else, should memory vanish faster than the guard
/// looks: what the hosts hold now plus `headroom`.
pub fn set_slice_limit(headroom: u64) {
    static DIR: OnceLock<String> = OnceLock::new();
    let dir = DIR.get_or_init(slice_dir);
    let used = stat_sum(dir, &["anon", "shmem"]);
    if used > 0 {
        let _ = std::fs::write(
            format!("{CGROUP_ROOT}{dir}/memory.max"),
            (used + headroom).to_string(),
        );
    }
}

/// The command that starts `binary` in a scope of its own, and the scope's name.
pub fn scoped_command(
    binary: &Path,
    label: &str,
    env: &[(&str, &OsStr)],
    session_limit: Option<u64>,
) -> (Command, String) {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let name = format!(
        "sumi-{label}-{}-{}.scope",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let mut c = Command::new("systemd-run");
    c.args(["--user", "--scope", "-q", "--slice", SLICE, "--unit", &name]);
    // Swapping out a runaway host would only make the desktop unusable first; GIMP has a
    // swap file of its own. Kill takes the plug-ins along and leaves a verdict to read.
    c.args(["-p", "MemorySwapMax=0", "-p", "OOMPolicy=kill"]);
    // The guard enforces the limit; this is for what is faster than it.
    if let Some(limit) = session_limit {
        c.arg("-p").arg(format!("MemoryMax={}", limit / 4 * 5));
    }
    c.args(["--", "/usr/bin/env"]);
    for (k, v) in env {
        let mut kv = std::ffi::OsString::from(k);
        kv.push("=");
        kv.push(v);
        c.arg(kv);
    }
    c.arg(binary);
    (c, name)
}

/// How often the kernel has killed something in our cgroup.
pub fn own_oom_kills() -> Option<u64> {
    let t =
        std::fs::read_to_string(format!("{CGROUP_ROOT}{}/memory.events", own_cgroup()?)).ok()?;
    t.lines()
        .find_map(|l| l.strip_prefix("oom_kill "))?
        .trim()
        .parse()
        .ok()
}

/// Whether systemd recorded an OOM kill in the scope. Clears the failed unit.
pub fn scope_oom(unit: &str) -> bool {
    let until = Instant::now() + Duration::from_secs(1);
    loop {
        let mut c = Command::new("systemctl");
        c.args(["--user", "show", unit, "-p", "Result,ActiveState"]);
        let Some((_, out)) = run_quiet(&mut c, Duration::from_secs(2)) else {
            return false;
        };
        let get = |k: &str| {
            out.lines()
                .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
                .unwrap_or("")
        };
        if get("Result") == "oom-kill" {
            run_quiet(
                Command::new("systemctl").args(["--user", "reset-failed", unit]),
                Duration::from_secs(2),
            );
            return true;
        }
        // The kill reaches us before systemd has processed it.
        if get("ActiveState") != "active" || Instant::now() > until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    #[test]
    fn limits_below_the_user_manager_are_private() {
        let path = "/user.slice/user-1000.slice/user@1000.service/app.slice/run-1.scope";
        let caps = |path: &str, want: &'static [(&'static str, u64)]| -> Vec<(u64, bool)> {
            cgroup_caps(path, |d| {
                want.iter().find(|(p, _)| d.ends_with(p)).map(|(_, v)| *v)
            })
            .iter()
            .map(|c| (c.limit, c.private))
            .collect()
        };
        assert!(caps(path, &[]).is_empty());
        assert_eq!(
            caps(path, &[("run-1.scope", 3), ("app.slice", 9)]),
            [(3, true), (9, true)]
        );
        assert_eq!(
            caps(path, &[("user-1000.slice", 5), ("user@1000.service", 7)]),
            [(7, false), (5, false)]
        );
        // In a container nothing of the user manager is visible: every limit is one to respect.
        assert_eq!(caps("/box", &[("/box", 4)]), [(4, true)]);
    }

    #[test]
    fn cache_the_kernel_has_not_listed_yet_is_not_use() {
        let at = |held| left(1024 * MIB, 1023 * MIB, 200 * MIB, || held);
        assert_eq!(at(None), 201 * MIB);
        assert_eq!(at(Some(200 * MIB)), 824 * MIB);
        assert_eq!(at(Some(1000 * MIB)), 201 * MIB, "never less than before");
        let easy = left(1024 * MIB, 100 * MIB, 0, || panic!("asked for nothing"));
        assert_eq!(easy, 924 * MIB);
    }
}

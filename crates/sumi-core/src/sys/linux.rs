//! Linux only.

use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

/// Total and available memory of the machine.
pub fn machine_memory() -> (u64, u64) {
    let t = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let get = |k: &str| {
        t.lines()
            .find_map(|l| l.strip_prefix(k)?.split_whitespace().next()?.parse().ok())
            .map(|kb: u64| kb * 1024)
    };
    let total = get("MemTotal:").unwrap_or(u64::MAX);
    (total, get("MemAvailable:").unwrap_or(total))
}

/// Whether the file system of `dir` lives in memory.
pub fn memory_backed(dir: &Path) -> bool {
    const TMPFS: i64 = 0x0102_1994;
    const RAMFS: i64 = 0x8584_58f6;
    let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: statfs writes into a zeroed struct we own.
    unsafe {
        let mut s: libc::statfs = std::mem::zeroed();
        libc::statfs(c.as_ptr(), &mut s) == 0 && matches!(s.f_type as i64, TMPFS | RAMFS)
    }
}

/// Everything `root` started, directly or not.
pub fn descendants(root: u32) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    let mut next = vec![root];
    while let Some(pid) = next.pop() {
        let Ok(tasks) = std::fs::read_dir(format!("/proc/{pid}/task")) else {
            continue;
        };
        for t in tasks.flatten() {
            let kids = std::fs::read_to_string(t.path().join("children")).unwrap_or_default();
            for kid in kids.split_whitespace().filter_map(|k| k.parse().ok()) {
                out.push(kid);
                next.push(kid);
            }
        }
    }
    out
}

/// Sum of some `Vm*`/`Rss*` fields of /proc/PID/status, in bytes.
fn status_bytes(pid: u32, keys: &[&str]) -> u64 {
    let t = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    t.lines()
        .filter_map(|l| l.split_once(':'))
        .filter(|(k, _)| keys.contains(k))
        .filter_map(|(_, v)| v.split_whitespace().next()?.parse::<u64>().ok())
        .sum::<u64>()
        * 1024
}

/// Memory that only ending the process would free.
pub fn process_use(pid: u32) -> u64 {
    status_bytes(pid, &["RssAnon", "RssShmem"])
}

/// Should the kernel ever have to choose, it takes sumi's hosts and not the user's programs.
pub fn volunteer(pid: u32) {
    let _ = std::fs::write(format!("/proc/{pid}/oom_score_adj"), "900");
}

/// The process `cmd` starts is killed when we die, however that happens.
pub(super) fn die_with_us(cmd: &mut Command) {
    let us = std::process::id() as libc::pid_t;
    // SAFETY: only async-signal-safe libc calls between fork and exec.
    unsafe {
        cmd.pre_exec(move || {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong);
            // We died between fork and prctl: never run as an orphan.
            if libc::getppid() != us {
                libc::_exit(1);
            }
            Ok(())
        });
    }
}

/// Limits for a small helper that works through pipes: seconds of processor time and bytes of memory.
pub(super) fn limit(cmd: &mut Command, cpu: u64, memory: u64) {
    // SAFETY: only async-signal-safe libc calls between fork and exec.
    unsafe {
        cmd.pre_exec(move || {
            let lim = |res: libc::__rlimit_resource_t, v: u64| {
                let l = libc::rlimit {
                    rlim_cur: v,
                    rlim_max: v,
                };
                libc::setrlimit(res, &l);
            };
            lim(libc::RLIMIT_CORE, 0);
            lim(libc::RLIMIT_CPU, cpu);
            lim(libc::RLIMIT_AS, memory);
            lim(libc::RLIMIT_NOFILE, 32);
            lim(libc::RLIMIT_FSIZE, 1 << 20);
            Ok(())
        });
    }
}

/// How large a block of malloc really is.
///
/// # Safety
/// `p` is null or a live block of malloc.
pub unsafe fn usable_size(p: *mut u8) -> usize {
    // SAFETY: as promised by the caller.
    unsafe { libc::malloc_usable_size(p.cast()) }
}

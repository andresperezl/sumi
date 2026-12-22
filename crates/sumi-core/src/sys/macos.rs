//! macOS: what `linux` does with `/proc`, and what macOS cannot do.
//!
//! What is promised less here than on Linux:
//! - No parent-death signal exists, so [`die_with_us`] starts a small watcher that ends a host
//!   within about 100 ms of the daemon's death. If the watcher is killed too, the host ends when
//!   its socket or stdin closes, which a GIMP busy in one operation does only after that operation.
//! - No cgroups and no `oom_score_adj`: memory is guarded by sampling alone ([`volunteer`] does
//!   nothing), so a very fast jump can get past the guard.
//! - [`limit`] holds processor time, open files and file size of the tracer; macOS does not
//!   enforce address space, so its memory is not limited.
//!
//! Memory is read from libproc and Mach.

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

/// Total and available memory of the machine. Available is free plus inactive pages: the cache
/// macOS keeps in inactive pages is counted as free, memory it compressed is not counted at all.
pub fn machine_memory() -> (u64, u64) {
    let total = sysctl_u64(c"hw.memsize").unwrap_or(u64::MAX);
    (total, available().unwrap_or(total).min(total))
}

fn sysctl_u64(name: &std::ffi::CStr) -> Option<u64> {
    let mut v: u64 = 0;
    let mut len = size_of::<u64>();
    // SAFETY: sysctlbyname writes at most `len` bytes into `v`.
    let rc = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            (&raw mut v).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    (rc == 0 && len == size_of::<u64>()).then_some(v)
}

#[allow(deprecated)] // the replacement is a crate we do not depend on
fn available() -> Option<u64> {
    // SAFETY: host_statistics64 fills the zeroed struct we own, `count` is its size in words.
    unsafe {
        let mut s: libc::vm_statistics64 = std::mem::zeroed();
        let mut count = libc::HOST_VM_INFO64_COUNT;
        let rc = libc::host_statistics64(
            libc::mach_host_self(),
            libc::HOST_VM_INFO64,
            (&raw mut s).cast(),
            &mut count,
        );
        let page = u64::try_from(libc::sysconf(libc::_SC_PAGESIZE)).ok()?;
        (rc == 0).then(|| (u64::from(s.free_count) + u64::from(s.inactive_count)) * page)
    }
}

/// Whether the file system of `dir` lives in memory. macOS keeps its temporary files on disk.
pub fn memory_backed(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: statfs writes into a zeroed struct we own; the type name is NUL-terminated.
    unsafe {
        let mut s: libc::statfs = std::mem::zeroed();
        libc::statfs(c.as_ptr(), &mut s) == 0
            && std::ffi::CStr::from_ptr(s.f_fstypename.as_ptr()).to_bytes() == b"tmpfs"
    }
}

/// Direct children of `pid`.
fn children(pid: u32) -> Vec<u32> {
    let mut room = 64;
    loop {
        let mut buf = vec![0 as libc::pid_t; room];
        // SAFETY: the buffer holds `room` pids and its size in bytes is passed.
        let n = unsafe {
            libc::proc_listchildpids(
                pid as libc::pid_t,
                buf.as_mut_ptr().cast(),
                (room * size_of::<libc::pid_t>()) as libc::c_int,
            )
        };
        let Ok(n) = usize::try_from(n) else {
            return Vec::new();
        };
        if n < room {
            buf.truncate(n);
            return buf
                .into_iter()
                .filter_map(|p| u32::try_from(p).ok())
                .collect();
        }
        room *= 4;
    }
}

/// Everything `root` started, directly or not.
pub fn descendants(root: u32) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    let mut next = vec![root];
    while let Some(pid) = next.pop() {
        for kid in children(pid) {
            if !out.contains(&kid) {
                out.push(kid);
                next.push(kid);
            }
        }
    }
    out
}

/// Memory that only ending the process would free: its physical footprint, which counts what the
/// system compressed and not what is shared.
pub fn process_use(pid: u32) -> u64 {
    // SAFETY: proc_pid_rusage fills the zeroed struct we own, whose flavor is passed.
    unsafe {
        let mut ri: libc::rusage_info_v2 = std::mem::zeroed();
        let rc = libc::proc_pid_rusage(
            pid as libc::c_int,
            libc::RUSAGE_INFO_V2,
            (&raw mut ri).cast(),
        );
        if rc == 0 { ri.ri_phys_footprint } else { 0 }
    }
}

/// macOS has no way to make the system choose a victim; the guard that samples is all there is.
pub fn volunteer(_pid: u32) {}

/// The process `cmd` starts is killed soon after we die, however that happens: macOS has no
/// parent-death signal, so a watcher left behind by the fork checks every 100 ms whether we are
/// still there and ends the process, and its group when it has one of its own.
pub(super) fn die_with_us(cmd: &mut Command) {
    let us = std::process::id() as libc::pid_t;
    // SAFETY: only async-signal-safe libc calls between fork and exec.
    unsafe {
        cmd.pre_exec(move || {
            let host = libc::getpid();
            if libc::getppid() != us {
                libc::_exit(1);
            }
            match libc::fork() {
                0 => watch(us, host),
                -1 => Err(std::io::Error::last_os_error()),
                _ => Ok(()),
            }
        });
    }
}

/// Never returns. Holds nothing of the host's: not its pipes, not our sockets.
///
/// # Safety
/// Runs in a forked child: async-signal-safe calls only.
unsafe fn watch(us: libc::pid_t, host: libc::pid_t) -> ! {
    // SAFETY: as promised by the caller.
    unsafe {
        let fds = libc::getdtablesize().min(4096);
        for fd in 0..fds {
            libc::close(fd);
        }
        let nap = libc::timespec {
            tv_sec: 0,
            tv_nsec: 100_000_000,
        };
        loop {
            libc::nanosleep(&nap, std::ptr::null_mut());
            // Gone, and not merely unreaped: a zombie answers kill with 0.
            if libc::kill(host, 0) != 0 {
                libc::_exit(0);
            }
            if libc::kill(us, 0) != 0 {
                // A group of its own, led by the host: the watcher is in it and ends with it.
                if libc::getpgid(host) == host {
                    libc::kill(-host, libc::SIGKILL);
                }
                libc::kill(host, libc::SIGKILL);
                libc::_exit(0);
            }
        }
    }
}

/// Limits for a small helper that works through pipes: seconds of processor time. macOS does not
/// enforce a limit on address space, so `memory` is not applied.
pub(super) fn limit(cmd: &mut Command, cpu: u64, _memory: u64) {
    // SAFETY: only async-signal-safe libc calls between fork and exec.
    unsafe {
        cmd.pre_exec(move || {
            let lim = |res: libc::c_int, v: u64| {
                let l = libc::rlimit {
                    rlim_cur: v,
                    rlim_max: v,
                };
                libc::setrlimit(res, &l);
            };
            lim(libc::RLIMIT_CORE, 0);
            lim(libc::RLIMIT_CPU, cpu);
            lim(libc::RLIMIT_NOFILE, 64);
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
    if p.is_null() {
        return 0;
    }
    // SAFETY: as promised by the caller.
    unsafe { libc::malloc_size(p.cast()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::{self, Spawn};
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    #[test]
    fn the_machine_has_memory_and_some_of_it_is_free() {
        let (total, free) = machine_memory();
        assert!(total > 1 << 28 && total < u64::MAX, "{total}");
        assert!(free > 0 && free <= total, "{free} of {total}");
    }

    #[test]
    fn a_process_sees_its_own_footprint_and_its_children() {
        let before = process_use(std::process::id());
        let mut block = vec![0u8; 64 << 20];
        block.iter_mut().step_by(4096).for_each(|b| *b = 1);
        let after = process_use(std::process::id());
        assert!(
            after >= before + (32 << 20),
            "64 MB written, footprint {before} then {after}"
        );
        drop(std::hint::black_box(block));
        let mut sleeper = Command::new("sleep").arg("60").spawn().unwrap();
        let mut shell = Command::new("sh")
            .args(["-c", "sleep 60 & wait"])
            .spawn()
            .unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        let all = loop {
            let all = descendants(std::process::id());
            if all.len() >= 3 || Instant::now() > end {
                break all;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        assert!(
            all.contains(&sleeper.id()) && all.contains(&shell.id()),
            "{all:?}"
        );
        assert!(
            all.len() >= 3,
            "the shell's own child is found too: {all:?}"
        );
        for p in all {
            sys::kill(p);
        }
        let _ = (sleeper.wait(), shell.wait());
    }

    #[test]
    fn malloc_size_is_at_least_what_was_asked() {
        // SAFETY: a block of malloc, freed once.
        unsafe {
            let p = libc::malloc(100).cast::<u8>();
            assert!(usable_size(p) >= 100);
            libc::free(p.cast());
            assert_eq!(usable_size(std::ptr::null_mut()), 0);
        }
    }

    #[test]
    fn a_helper_gets_its_limits() {
        let mut cmd = Command::new("sh");
        cmd.args([
            "-c",
            "echo $(ulimit -t) $(ulimit -c) $(ulimit -f) $(ulimit -n)",
        ])
        .stdout(Stdio::piped());
        let child = sys::spawn(
            &mut cmd,
            Spawn {
                limits: Some(sys::Limits {
                    cpu: 17,
                    memory: 1 << 30,
                }),
                ..Spawn::default()
            },
        )
        .unwrap();
        let out = child.wait_with_output().unwrap();
        // Seconds; blocks of 1024 bytes in macOS's sh for core and file size; open files.
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "17 0 1024 64");
    }

    /// The test runs twice: as itself, and as the daemon it kills.
    #[test]
    fn hosts_end_when_the_daemon_is_killed() {
        const ROLE: &str = "SUMI_TEST_AS_DAEMON";
        const NAME: &str = "sys::macos::tests::hosts_end_when_the_daemon_is_killed";
        let spawn = |group| {
            let mut cmd = Command::new("sleep");
            cmd.arg("120").stdout(Stdio::null()).stderr(Stdio::null());
            sys::spawn(
                &mut cmd,
                Spawn {
                    group,
                    die_with_us: true,
                    ..Spawn::default()
                },
            )
            .unwrap()
        };
        if std::env::var_os(ROLE).is_some() {
            let (a, b) = (spawn(true), spawn(false));
            println!("hosts {} {}", a.id(), b.id());
            std::thread::sleep(Duration::from_secs(120));
            return;
        }
        let mut daemon = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", NAME, "--nocapture", "--test-threads=1"])
            .env(ROLE, "1")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(daemon.stdout.take().unwrap()).lines();
        let hosts: Vec<u32> = loop {
            let line = lines.next().expect("the daemon said nothing").unwrap();
            // The harness has printed "test NAME ... " on the same line.
            if let Some((_, ids)) = line.rsplit_once("hosts ") {
                break ids.split(' ').map(|i| i.parse().unwrap()).collect();
            }
        };
        let alive = |pid: u32| {
            // SAFETY: signal 0 only checks.
            unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
        };
        assert!(hosts.iter().all(|h| alive(*h)));
        let killed = Instant::now();
        sys::kill(daemon.id());
        daemon.wait().unwrap();
        let end = killed + Duration::from_secs(3);
        while hosts.iter().any(|h| alive(*h)) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        let left: Vec<u32> = hosts.iter().copied().filter(|h| alive(*h)).collect();
        for h in &left {
            sys::kill(*h);
        }
        assert!(
            left.is_empty(),
            "still there 3 s after the daemon: {left:?}"
        );
    }

    /// A real GIMP, busy for 40 s, whose daemon is killed: with its watcher, and without it.
    fn busy_gimp(kill_watcher: bool) {
        crate::testing::require_private_home();
        use std::os::unix::net::UnixListener;
        const ROLE: &str = "SUMI_TEST_AS_DAEMON";
        const OP: u64 = 40;
        let dir = std::path::PathBuf::from(format!("/tmp/sk{}", std::process::id()));
        if let Some(sock) = std::env::var_os(ROLE) {
            let _ = std::fs::remove_file(&sock);
            let listener = UnixListener::bind(&sock).unwrap();
            let code = format!(
                "import socket,time,os; s=socket.socket(socket.AF_UNIX); s.connect(os.environ['T_SOCK']); \
                 s.sendall(b'hi\\n'); time.sleep({OP}); s.recv(10)"
            );
            let mut cmd = Command::new(crate::default_binary("SUMI_GIMP_BINARY"));
            cmd.args([
                "-i",
                "-n",
                "--no-splash",
                "-c",
                "--batch-interpreter=python-fu-eval",
                "-b",
            ])
            .arg(code)
            .arg("--quit")
            .env("GIMP3_DIRECTORY", dir.join("profile"))
            .env("T_SOCK", &sock)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .stdin(Stdio::null());
            let host = sys::spawn(
                &mut cmd,
                Spawn {
                    group: true,
                    die_with_us: true,
                    ..Spawn::default()
                },
            )
            .unwrap();
            let _conn = listener.accept().unwrap();
            println!("hosts {}", host.id());
            std::thread::sleep(Duration::from_secs(300));
            return;
        }
        std::fs::create_dir_all(&dir).unwrap();
        let name = if kill_watcher {
            "sys::macos::tests::a_busy_gimp_without_its_watcher"
        } else {
            "sys::macos::tests::a_busy_gimp_ends_with_the_daemon"
        };
        let mut daemon = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                name,
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(ROLE, dir.join("b.sock"))
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let started = Instant::now();
        let mut lines = BufReader::new(daemon.stdout.take().unwrap()).lines();
        let host: u32 = loop {
            let line = lines.next().expect("the daemon said nothing").unwrap();
            if let Some((_, id)) = line.rsplit_once("hosts ") {
                break id.trim().parse().unwrap();
            }
        };
        println!(
            "GIMP connected after {:.1} s",
            started.elapsed().as_secs_f64()
        );
        let alive = |pid: u32| unsafe { libc::kill(pid as libc::pid_t, 0) == 0 };
        let mine = std::env::current_exe().unwrap().display().to_string();
        let ps = Command::new("ps")
            .args(["-axww", "-o", "pid=,ppid=,command="])
            .output()
            .unwrap();
        let watchers: Vec<u32> = String::from_utf8_lossy(&ps.stdout)
            .lines()
            .filter_map(|l| {
                let mut it = l.split_whitespace();
                let (pid, ppid): (u32, u32) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?);
                (ppid == host && l.contains(&mine)).then_some(pid)
            })
            .collect();
        println!("host {host}, watchers {watchers:?}");
        assert_eq!(watchers.len(), 1, "one watcher stands beside the host");
        let t = Instant::now();
        sys::kill(daemon.id());
        if kill_watcher {
            sys::kill(watchers[0]);
        }
        daemon.wait().unwrap();
        while alive(host) && t.elapsed() < Duration::from_secs(120) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let gone = t.elapsed().as_secs_f64();
        let still = alive(host);
        sys::kill(host);
        sys::kill_group(host);
        println!(
            "host {} {gone:.2} s after the daemon died (the operation had {OP} s, watcher killed: {kill_watcher})",
            if still { "STILL THERE" } else { "gone" }
        );
        let _ = std::fs::remove_dir_all(&dir);
        if kill_watcher {
            assert!(!still, "a busy GIMP outlived its operation by minutes");
        } else {
            assert!(gone < 3.0, "the watcher took {gone:.2} s");
        }
    }

    #[test]
    #[ignore = "starts GIMP: run with --ignored on a machine that has it"]
    fn a_busy_gimp_ends_with_the_daemon() {
        busy_gimp(false);
    }

    #[test]
    #[ignore = "starts GIMP: run with --ignored on a machine that has it"]
    fn a_busy_gimp_without_its_watcher() {
        busy_gimp(true);
    }
}

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::time::Duration;
use sumi_core::runtime::RuntimeLayout;
use sumi_core::*;

pub fn env_for(root: &Path, session: &str, binary: &Path) -> BackendEnv {
    let mut env = BackendEnv::new(RuntimeLayout::new(root), session);
    env.gimp_binary = binary.to_path_buf();
    env.startup_timeout = env.startup_timeout.max(Duration::from_secs(60));
    env
}

pub fn ctx(env: &BackendEnv) -> CallContext {
    CallContext {
        session_dir: env.session_dir.clone(),
        scratch_dir: env.runtime.scratch_dir(&env.session),
        in_script: false,
        deadline: None,
    }
}

pub fn new_doc(w: f64, h: f64) -> NewDocument {
    NewDocument {
        width: w,
        height: h,
        background: Some("#ff0000".into()),
        resolution: None,
        mode: None,
        units: None,
    }
}

/// Whether the process exists and is not a zombie.
#[cfg(not(target_os = "macos"))]
pub fn pid_alive(pid: u32) -> bool {
    sumi_fake::running(pid)
}

/// Whether the process exists and is not a zombie.
#[cfg(target_os = "macos")]
pub fn pid_alive(pid: u32) -> bool {
    let out = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let state = String::from_utf8_lossy(&out.stdout);
    !state.trim().is_empty() && !state.trim().starts_with('Z')
}

/// Pids of every process (gimp, its plug-ins, fake bridges) started with this GIMP3_DIRECTORY;
/// `ps -E` shows each one's environment after its command.
#[cfg(target_os = "macos")]
pub fn procs_with_profile(profile: &Path) -> Vec<u32> {
    let needle = format!("GIMP3_DIRECTORY={}", profile.display());
    let out = std::process::Command::new("ps")
        .args(["-axww", "-E", "-o", "pid=,command="])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains(&needle))
        .filter_map(|l| l.split_whitespace().next()?.parse().ok())
        .filter(|pid| pid_alive(*pid))
        .collect()
}

/// Pids of every process (gimp, its plug-ins, fake bridges) started with this GIMP3_DIRECTORY.
#[cfg(target_os = "linux")]
pub fn procs_with_profile(profile: &Path) -> Vec<u32> {
    let needle = format!("GIMP3_DIRECTORY={}", profile.display());
    let mut out = Vec::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(env) = std::fs::read(entry.path().join("environ")) else {
            continue;
        };
        if env.split(|&b| b == 0).any(|kv| kv == needle.as_bytes()) && pid_alive(pid) {
            out.push(pid);
        }
    }
    out
}

/// Windows cannot be asked what environment a process has: the fake GIMP lists itself and what it started in
/// `fake.pids` of its profile; for the real GIMP, every process running from its installation counts.
#[cfg(windows)]
pub fn procs_with_profile(profile: &Path) -> Vec<u32> {
    if let Ok(list) = std::fs::read_to_string(profile.join("fake.pids")) {
        return list
            .split_whitespace()
            .filter_map(|w| w.parse::<u32>().ok())
            .filter(|&p| pid_alive(p))
            .collect();
    }
    let bin = sumi_core::default_binary("SUMI_GIMP_BINARY");
    let Some(prefix) = bin.parent().and_then(Path::parent) else {
        return Vec::new();
    };
    let script = format!(
        "Get-CimInstance Win32_Process | Where-Object {{ $_.ExecutablePath -like '{}\\*' }} | ForEach-Object {{ $_.ProcessId }}",
        prefix.display()
    );
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .expect("powershell lists the processes");
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .filter_map(|w| w.parse().ok())
        .collect()
}

pub fn wait_until(timeout: Duration, mut f: impl FnMut() -> bool) -> bool {
    let end = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    f()
}

pub fn profile_of(env: &BackendEnv) -> PathBuf {
    env.runtime.gimp_profile_dir(&env.session)
}

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::time::Duration;
use sumi_core::runtime::RuntimeLayout;
use sumi_core::*;

pub fn env_for(root: &Path, session: &str, binary: &Path) -> BackendEnv {
    let mut env = BackendEnv::new(RuntimeLayout::new(root), session);
    env.gimp_binary = binary.to_path_buf();
    env.startup_timeout = Duration::from_secs(60);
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
pub fn pid_alive(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(s) => s
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.trim_start().chars().next())
            .is_some_and(|state| state != 'Z'),
        Err(_) => false,
    }
}

/// Pids of every process (gimp, its plug-ins, fake bridges) started with this GIMP3_DIRECTORY.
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

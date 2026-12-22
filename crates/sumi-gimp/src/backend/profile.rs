//! Bridge file materialization and the GIMP profile seed/copy.

use super::host::{Host, LaunchSpec};
use std::fs;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use sumi_core::{BackendEnv, SumiError, SumiResult};

/// FNV-1a over every bridge file's name and contents.
pub fn bridge_build_id() -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x100000001b3);
    };
    for (name, body) in crate::BRIDGE_FILES {
        feed(name.as_bytes());
        feed(body.as_bytes());
    }
    format!("{h:016x}")
}

/// Writes the bridge files to `<runtime>/bridge/<build>/` once and returns that directory.
pub fn materialize_bridge(env: &BackendEnv) -> SumiResult<PathBuf> {
    let dir = env.runtime.bridge_dir(&bridge_build_id());
    let marker = dir.join(".complete");
    if marker.is_file() {
        return Ok(dir);
    }
    let parent = dir.parent().expect("bridge dir has a parent");
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(
        ".tmp-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let write_all = || -> SumiResult<()> {
        for (rel, body) in crate::BRIDGE_FILES {
            let p = tmp.join(rel);
            fs::create_dir_all(p.parent().expect("file has a parent"))?;
            fs::write(&p, body)?;
        }
        fs::write(tmp.join(".complete"), b"")?;
        Ok(())
    };
    if let Err(e) = write_all() {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e);
    }
    if fs::rename(&tmp, &dir).is_err() {
        // lost a race with another session, or a stale partial dir is in the way
        let _ = fs::remove_dir_all(&tmp);
        if !marker.is_file() {
            let _ = fs::remove_dir_all(&dir);
            return Err(SumiError::io(format!(
                "cannot install the GIMP bridge files into {}",
                dir.display()
            )));
        }
    }
    Ok(dir)
}

struct FileLock(fs::File);

impl FileLock {
    fn acquire(path: &Path, timeout: Duration) -> SumiResult<FileLock> {
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .map_err(|e| SumiError::io(format!("{}: {e}", path.display())))?;
        let deadline = Instant::now() + timeout;
        loop {
            // SAFETY: plain syscall on an fd we own.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                return Ok(FileLock(file));
            }
            if Instant::now() >= deadline {
                return Err(SumiError::host_unavailable(format!(
                    "timed out waiting for the GIMP profile seed lock {}",
                    path.display()
                )));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        // SAFETY: plain syscall on an fd we own.
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

fn skipped(name: &str) -> bool {
    name == "tmp" || name == "CrashLog" || name.ends_with(".lock")
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if skipped(&name.to_string_lossy()) {
            continue;
        }
        let dest = to.join(&name);
        let ty = entry.file_type()?;
        if ty.is_dir() {
            copy_tree(&entry.path(), &dest)?;
        } else if ty.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(entry.path())?, &dest)?;
        } else {
            fs::copy(entry.path(), &dest)?;
        }
    }
    Ok(())
}

/// Warms a GIMP profile once under a lock (starting the bridge and shutting it down) so every
/// session can copy it. Returns the seed directory and whether this call created it.
pub fn ensure_seed(env: &BackendEnv, bridge_dir: &Path) -> SumiResult<(PathBuf, bool)> {
    let seed = env.runtime.gimp_profile_seed();
    if seed.is_dir() {
        return Ok((seed, false));
    }
    let root = &env.runtime.root;
    fs::create_dir_all(root)?;
    let _lock = FileLock::acquire(&root.join("gimp-profile-seed.lock"), env.startup_timeout)?;
    if seed.is_dir() {
        return Ok((seed, false));
    }
    let tmp = root.join("gimp-profile-seed.tmp");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp)?;
    let mut host = Host::launch(&LaunchSpec {
        reproducible: false,
        binary: &env.gimp_binary,
        bridge_dir,
        profile: &tmp,
        sock: &root.join("gimp-seed.sock"),
        log: &root.join("gimp-seed.log"),
        startup_timeout: env.startup_timeout,
        memory: &env.memory,
        host_tmp: &root.join("gimp-seed-tmp"),
        data_home: &env.runtime.host_data_home()?,
    })
    .inspect_err(|_| {
        let _ = fs::remove_dir_all(&tmp);
    })?;
    host.shutdown(Duration::from_secs(5));
    drop(host);
    let _ = fs::remove_dir_all(root.join("gimp-seed-tmp"));
    for entry in fs::read_dir(&tmp)?.flatten() {
        if skipped(&entry.file_name().to_string_lossy()) {
            let p = entry.path();
            let _ = fs::remove_dir_all(&p).or_else(|_| fs::remove_file(&p));
        }
    }
    fs::rename(&tmp, &seed)?;
    Ok((seed, true))
}

/// Replaces `dest` with a fresh copy of the seed profile. `tile_cache` bounds the pixels GIMP keeps
/// in memory before it uses its swap file; its own default is half of the machine's RAM.
pub fn install_profile(seed: &Path, dest: &Path, tile_cache: Option<u64>) -> SumiResult<()> {
    if dest.exists() {
        fs::remove_dir_all(dest)?;
    }
    copy_tree(seed, dest).map_err(|e| {
        SumiError::io(format!(
            "cannot copy the GIMP profile {} to {}: {e}",
            seed.display(),
            dest.display()
        ))
    })?;
    if let Some(bytes) = tile_cache {
        use std::io::Write;
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dest.join("gimprc"))
            .and_then(|mut f| writeln!(f, "\n(tile-cache-size {}k)", bytes / 1024))
            .map_err(|e| SumiError::io(format!("{}: {e}", dest.display())))?;
    }
    Ok(())
}

//! Room on a disk: asked before a round or a file is started, and to tell why one failed
//! (DESIGN.md §10.2). What GIMP swaps in between is GIMP's business.

use crate::memory::{DISK_RESERVE_ENV, human};
use serde_json::{Value, json};
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use sumi_protocol::{SumiError, SumiResult};

const MIB: u64 = 1 << 20;

/// What has to be free before sumi starts to write: `SUMI_DISK_RESERVE` changes it.
pub(crate) const HEADROOM: u64 = 1024 * MIB;

#[derive(Debug, Clone, PartialEq)]
pub struct Volume {
    pub dir: PathBuf,
    pub total: u64,
    pub free: u64,
}

impl Volume {
    /// The volume `dir` is, or will be, on.
    pub fn of(dir: &Path) -> Option<Volume> {
        let there = dir.ancestors().find(|p| p.exists())?;
        let c = CString::new(there.as_os_str().as_bytes()).ok()?;
        // SAFETY: statvfs writes into a zeroed struct we own.
        unsafe {
            let mut s: libc::statvfs = std::mem::zeroed();
            (libc::statvfs(c.as_ptr(), &mut s) == 0).then(|| {
                let unit = s.f_frsize as u64;
                Volume {
                    dir: dir.to_path_buf(),
                    total: s.f_blocks as u64 * unit,
                    free: s.f_bavail as u64 * unit,
                }
            })
        }
    }

    /// Too little left for a write that just failed to have had another reason.
    fn full(&self) -> bool {
        self.free < 8 * MIB
    }

    pub fn info(&self) -> Value {
        json!({"dir": self.dir, "free_bytes": self.free, "total_bytes": self.total})
    }
}

/// Refuse to start writing to `dir` when its disk is nearly full.
/// `need` comes from `MemoryPolicy::disk_headroom`.
pub fn require(need: u64, dir: &Path) -> SumiResult<()> {
    let Some(v) = Volume::of(dir).filter(|v| v.free < need) else {
        return Ok(());
    };
    Err(SumiError::resource(format!(
        "the disk is nearly full: {} are free where {} is, and sumi starts nothing that writes there with less than {}",
        human(v.free),
        dir.display(),
        human(need)
    ))
    .with_detail("reason", json!("disk"))
    .with_detail("disk", v.info())
    .with_detail("executed", json!(false))
    .with_hint(format!(
        "Nothing was changed. Free some space or write to another disk; session.save still works. {DISK_RESERVE_ENV} changes the limit (e.g. 200M, off)."
    )))
}

/// A failure next to a full disk is about the disk: say so.
pub fn explain(mut e: SumiError, dirs: &[&Path]) -> SumiError {
    if e.details.get("reason").is_some_and(|r| r != "exited") {
        return e;
    }
    let Some(v) = dirs.iter().filter_map(|d| Volume::of(d)).find(Volume::full) else {
        return e;
    };
    e.message = format!(
        "{}: the disk with {} is full ({} free)",
        e.message,
        v.dir.display(),
        human(v.free)
    );
    e.with_detail("reason", json!("disk"))
        .with_detail("disk", v.info())
        .with_hint("Free some space on it, then try again.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disk_without_room_is_refused() {
        let dir = Path::new("/var/tmp/not/there/yet");
        assert!(require(0, dir).is_ok());
        let e = require(u64::MAX, dir).unwrap_err();
        assert_eq!(e.details["reason"], "disk");
        assert!(e.details["disk"]["free_bytes"].as_u64() > Some(0));
    }
}

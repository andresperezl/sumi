//! Stands in for `cgroup` where it does not exist.

use crate::memory::Cap;
use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

pub fn caps() -> Vec<Cap> {
    Vec::new()
}
pub fn cap_available(cap: &Cap) -> u64 {
    cap.limit
}
pub fn scopes_work() -> bool {
    false
}
pub fn set_slice_limit(_headroom: u64) {}
/// Never asked for: [`scopes_work`] says no.
pub fn scoped_command(
    binary: &Path,
    _label: &str,
    env: &[(&str, &OsStr)],
    _session_limit: Option<u64>,
) -> (Command, String) {
    let mut c = Command::new(binary);
    c.envs(env.iter().copied());
    (c, String::new())
}
pub fn own_oom_kills() -> Option<u64> {
    None
}
pub fn scope_oom(_unit: &str) -> bool {
    false
}

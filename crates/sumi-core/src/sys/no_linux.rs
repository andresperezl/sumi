//! Stands in for `linux` on systems sumi does not run on.

use std::path::Path;
use std::process::Command;

pub fn machine_memory() -> (u64, u64) {
    (u64::MAX, u64::MAX)
}
pub fn memory_backed(_dir: &Path) -> bool {
    false
}
pub fn descendants(_root: u32) -> Vec<u32> {
    Vec::new()
}
pub fn process_use(_pid: u32) -> u64 {
    0
}
pub fn volunteer(_pid: u32) {}
pub(super) fn die_with_us(_cmd: &mut Command) {}
pub(super) fn limit(_cmd: &mut Command, _cpu: u64, _memory: u64) {}

/// # Safety
/// None needed: the block is not looked at.
pub unsafe fn usable_size(_p: *mut u8) -> usize {
    0
}

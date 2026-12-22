//! A test that needs a certain machine is shown as ignored, with the reason, unless it is that machine:
//! `/dev/shm` in memory and `/var/tmp` on disk.

fn memory_backed(path: &str, mounts: &str) -> bool {
    mounts
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let at = f.next().and(f.next())?;
            Some((at, f.next()?))
        })
        .filter(|(at, _)| {
            path == *at || path.starts_with(&format!("{}/", at.trim_end_matches('/')))
        })
        .max_by_key(|(at, _)| at.len())
        .is_some_and(|(_, kind)| matches!(kind, "tmpfs" | "ramfs"))
}

fn main() {
    println!("cargo::rustc-check-cfg=cfg(sumi_tmpfs_layout)");
    let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    if memory_backed("/dev/shm", &mounts) && !memory_backed("/var/tmp", &mounts) {
        println!("cargo::rustc-cfg=sumi_tmpfs_layout");
    }
}

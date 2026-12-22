//! What differs between operating systems. Nothing outside this module names one.
//!
//! `unix` is what Linux and macOS share, `linux` and `cgroup` are Linux alone, `macos` is macOS
//! alone, `windows` is Windows. Where a system has none of its own, `no_linux` and `no_cgroup` have
//! the same names and do nothing, so that everything compiles on other systems; [`ported`] keeps
//! sumi from running there. macOS has no cgroups and says so
//! with `no_cgroup`.

#[cfg(target_os = "linux")]
mod cgroup;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(target_os = "linux"))]
mod no_cgroup;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod no_linux;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
mod windows_pipe;

#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(not(target_os = "linux"))]
pub use no_cgroup::*;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub use no_linux::*;
#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
pub use windows::*;
#[cfg(windows)]
pub use windows_pipe::*;
#[cfg(target_os = "linux")]
pub use {cgroup::*, linux::*};

/// Whether sumi can run here.
pub fn ported() -> bool {
    cfg!(any(target_os = "linux", target_os = "macos", windows))
}

/// The font folders under `~` that the Inkscape bundle's fontconfig names.
const HOME_FONT_DIRS: [&str; 1] = ["Library/Fonts"];

/// The home directory an Inkscape is started with, where it would otherwise write into the user's own.
/// Inkscape in a macOS app bundle replaces `XDG_DATA_HOME`, `XDG_CONFIG_HOME` and `XDG_CACHE_HOME` with
/// directories under `$HOME/Library`, so `HOME` is the one thing that keeps what it records (recent
/// files, preferences, caches) off the user's. `dir` is that home; the user's fonts stay visible
/// through links to the font folders of `real_home`. `None` where `HOME` need not change.
pub fn host_home(
    dir: &std::path::Path,
    real_home: Option<&std::path::Path>,
) -> std::io::Result<Option<std::path::PathBuf>> {
    if !cfg!(target_os = "macos") {
        return Ok(None);
    }
    for sub in HOME_FONT_DIRS {
        let Some(fonts) = real_home.map(|h| h.join(sub)).filter(|f| f.is_dir()) else {
            continue;
        };
        let link = dir.join(sub);
        if link.symlink_metadata().is_ok() {
            continue;
        }
        if let Some(parent) = link.parent() {
            std::fs::create_dir_all(parent)?;
        }
        symlink(&fonts, &link)?;
    }
    std::fs::create_dir_all(dir)?;
    Ok(Some(dir.to_path_buf()))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Lock {
    Exclusive,
    Shared,
}

/// What a child needs besides its command.
#[derive(Debug, Clone, Copy, Default)]
pub struct Spawn {
    /// It and everything it starts can be ended at once, by [`kill_group`].
    pub group: bool,
    /// It ends when we do, however that happens.
    pub die_with_us: bool,
    /// It outlives us and our terminal.
    pub detach: bool,
    pub limits: Option<Limits>,
}

/// Run `cmd` to its end and collect what it printed. `cmd` sets its own pipes; spawning goes
/// through [`spawn`], so that it cannot overlap another spawn.
pub fn output(cmd: &mut std::process::Command) -> std::io::Result<std::process::Output> {
    spawn(cmd, Spawn::default())?.wait_with_output()
}

/// For a small helper that works through pipes.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Seconds of processor time.
    pub cpu: u64,
    pub memory: u64,
}

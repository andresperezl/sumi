//! Path confinement. Used by the daemon for every path param (schemas mark them with
//! `"x-sumi-path": "read" | "write"`) and by the script engine's `fs` API.
//!
//! Symlinks are resolved before the containment check, so a link inside root that points
//! outside it is refused. Time-of-check/time-of-use races with concurrent local processes are
//! out of scope (DESIGN.md §6).

use std::path::{Component, Path, PathBuf};
use sumi_protocol::{SumiError, SumiResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}

impl Access {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "read" => Some(Access::Read),
            "write" => Some(Access::Write),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Confine {
    /// Top-level requests: paths must be absolute; anything the user can reach is allowed.
    Unrestricted,
    /// Inside script.run: relative paths resolve against `root`; results must stay under `root`
    /// (read/write) or one of `read_only` (read).
    Rooted {
        root: PathBuf,
        read_only: Vec<PathBuf>,
    },
    /// script.run without root: every path is refused.
    Denied,
}

impl Confine {
    pub fn rooted(root: &Path, read_only: &[PathBuf]) -> SumiResult<Self> {
        let root = root
            .canonicalize()
            .map(crate::sys::plain)
            .map_err(|e| SumiError::not_found(format!("script root {}: {e}", root.display())))?;
        if !root.is_dir() {
            return Err(SumiError::validation(format!(
                "script root {} is not a directory",
                root.display()
            )));
        }
        let mut ro = Vec::new();
        for p in read_only {
            ro.push(
                p.canonicalize().map(crate::sys::plain).map_err(|e| {
                    SumiError::not_found(format!("module path {}: {e}", p.display()))
                })?,
            );
        }
        Ok(Confine::Rooted {
            root,
            read_only: ro,
        })
    }

    pub fn resolve(&self, raw: &str, access: Access) -> SumiResult<PathBuf> {
        if raw.is_empty() || raw.contains('\0') {
            return Err(SumiError::validation("path is empty or contains NUL"));
        }
        if !matches!(self, Confine::Unrestricted) {
            refuse(raw, Path::new(raw))?;
        }
        match self {
            Confine::Denied => Err(SumiError::permission(format!(
                "path '{raw}' refused: this script.run has no root"
            ))
            .with_hint("Pass root (an absolute directory) to script.run to allow file access.")),
            Confine::Unrestricted => {
                let p = Path::new(raw);
                if !p.is_absolute() {
                    return Err(SumiError::validation(format!("path '{raw}' must be absolute"))
                        .with_hint("The CLI and MCP server absolutize paths; raw socket clients must send absolute paths."));
                }
                refuse(raw, p)?;
                Ok(crate::sys::plain(normalize(p)))
            }
            Confine::Rooted { root, read_only } => {
                let joined = if Path::new(raw).is_absolute() {
                    PathBuf::from(raw)
                } else {
                    root.join(raw)
                };
                let real = resolve_existing_prefix(&normalize(&joined))?;
                // A link or a mapped drive can lead to what the spelling did not show.
                refuse(raw, &real)?;
                let real = crate::sys::plain(real);
                if inside(&real, root) {
                    return Ok(real);
                }
                if access == Access::Read && read_only.iter().any(|r| inside(&real, r)) {
                    return Ok(real);
                }
                Err(SumiError::permission(format!(
                    "path '{raw}' resolves to {} which is outside the script root {}",
                    real.display(),
                    root.display()
                )))
            }
        }
    }
}

/// Refuse what the operating system would read as something other than the file it names.
pub fn refuse(raw: &str, p: &Path) -> SumiResult<()> {
    match crate::sys::path_offence(p) {
        Some(why) => Err(
            SumiError::permission(format!("path '{raw}' refused: {why}"))
                .with_hint("Use a local path with a drive letter, such as C:\\work\\a.png."),
        ),
        None => Ok(()),
    }
}

/// The resolved path, in its usual spelling (`C:\\x` rather than `\\\\?\\C:\\x` on Windows).
pub fn canonical(p: &Path) -> std::io::Result<PathBuf> {
    p.canonicalize().map(crate::sys::plain)
}

/// Whether `p` is `dir` or under it, both resolved, whichever of the two spellings Windows gave.
pub fn inside(p: &Path, dir: &Path) -> bool {
    p.starts_with(dir) || p.starts_with(crate::sys::long(dir))
}

/// Lexically remove `.` and `..` (never above the filesystem root).
pub fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Canonicalize the longest existing ancestor (following symlinks) and append the rest.
fn resolve_existing_prefix(p: &Path) -> SumiResult<PathBuf> {
    let mut existing = p.to_path_buf();
    let mut rest = Vec::new();
    loop {
        match existing.canonicalize() {
            Ok(real) => {
                let mut out = real;
                for r in rest.iter().rev() {
                    out.push(r);
                }
                return Ok(out);
            }
            Err(_) => {
                let name = existing.file_name().map(|n| n.to_os_string());
                if !existing.pop() {
                    return Err(SumiError::io(format!("cannot resolve {}", p.display())));
                }
                if let Some(n) = name {
                    rest.push(n);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rooted_allows_inside_and_refuses_escape() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("a.png"), b"x").unwrap();
        let c = Confine::rooted(&root, &[]).unwrap();
        let real_root = canonical(&root).unwrap();
        assert_eq!(
            c.resolve("a.png", Access::Read).unwrap(),
            real_root.join("a.png")
        );
        assert_eq!(
            c.resolve("new/dir/b.png", Access::Write).unwrap(),
            real_root.join("new/dir/b.png")
        );
        assert_eq!(
            c.resolve("x/../a.png", Access::Read).unwrap(),
            real_root.join("a.png")
        );
        assert!(c.resolve("../outside.png", Access::Write).is_err());
        assert!(c.resolve("/etc/passwd", Access::Read).is_err());
    }

    #[test]
    fn symlink_escape_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        crate::sys::symlink(dir.path(), root.join("link")).unwrap();
        let c = Confine::rooted(&root, &[]).unwrap();
        let e = c.resolve("link/secret.txt", Access::Write).unwrap_err();
        assert_eq!(e.code, sumi_protocol::ErrorCode::PermissionDenied);
    }

    #[test]
    fn read_only_paths_are_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let lib = dir.path().join("lib");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&lib).unwrap();
        std::fs::write(lib.join("h.js"), b"").unwrap();
        let c = Confine::rooted(&root, std::slice::from_ref(&lib)).unwrap();
        let p = lib.join("h.js");
        assert!(c.resolve(p.to_str().unwrap(), Access::Read).is_ok());
        assert!(c.resolve(p.to_str().unwrap(), Access::Write).is_err());
    }

    #[test]
    fn unrestricted_requires_absolute_and_denied_refuses() {
        let (raw, want) = match cfg!(windows) {
            true => (r"C:\a\.\b\..\c", r"C:\a\c"),
            false => ("/a/./b/../c", "/a/c"),
        };
        assert!(
            Confine::Unrestricted
                .resolve("rel.png", Access::Read)
                .is_err()
        );
        assert_eq!(
            Confine::Unrestricted.resolve(raw, Access::Read).unwrap(),
            PathBuf::from(want)
        );
        assert!(Confine::Denied.resolve(want, Access::Read).is_err());
    }

    /// Spellings Windows reads as something other than a file under the root, and the network.
    const WINDOWS_ESCAPES: &[&str] = &[
        r"\\server\share\a.png",
        "//server/share/a.png",
        r"\\?\UNC\server\share\a.png",
        r"\\.\PhysicalDrive0",
        r"\\?\GLOBALROOT\Device\HarddiskVolume1\a",
        r"\\.\pipe\x",
        r"C:a.png",
        r"\a.png",
        "/a.png",
        "a.png:secret",
        "a.png::$DATA",
        "NUL",
        "con.txt",
        r"sub\AUX\a.png",
        "COM1",
        "lpt\u{b9}.log",
        "CONOUT$",
        "a.png.",
        "a.png ",
        "a<b.png",
        "a?.png",
    ];

    #[test]
    #[cfg_attr(
        not(windows),
        ignore = "Windows spellings; on Unix these are plain names"
    )]
    fn windows_spellings_never_reach_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        let c = Confine::rooted(&root, &[]).unwrap();
        for raw in WINDOWS_ESCAPES {
            for access in [Access::Read, Access::Write] {
                let e = c.resolve(raw, access).unwrap_err();
                assert_eq!(
                    e.code,
                    sumi_protocol::ErrorCode::PermissionDenied,
                    "{raw}: {e:?}"
                );
            }
            let e = Confine::Unrestricted
                .resolve(raw, Access::Read)
                .unwrap_err();
            assert!(
                matches!(
                    e.code,
                    sumi_protocol::ErrorCode::PermissionDenied
                        | sumi_protocol::ErrorCode::ValidationError
                ),
                "{raw}: {e:?}"
            );
        }
        let abs = root.canonicalize().unwrap();
        for under in [r"sub\NUL", r"sub\a.png:s", r"sub\a.png."] {
            let raw = format!("{}\\{under}", crate::sys::plain(abs.clone()).display());
            assert!(
                Confine::Unrestricted.resolve(&raw, Access::Write).is_err(),
                "{raw}"
            );
            assert!(c.resolve(&raw, Access::Write).is_err(), "{raw}");
        }
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "Windows spellings of the same place")]
    fn windows_paths_come_back_in_their_usual_spelling() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Root");
        std::fs::create_dir_all(root.join("Sub")).unwrap();
        std::fs::write(root.join("Sub").join("a.png"), b"x").unwrap();
        let c = Confine::rooted(&root, &[]).unwrap();
        let Confine::Rooted { root: real, .. } = &c else {
            unreachable!()
        };
        assert!(
            !real.as_os_str().to_string_lossy().starts_with(r"\\"),
            "{real:?}"
        );
        // Another case and the other slash name the same file, given back as it is on disk.
        let got = c.resolve("sub/A.PNG", Access::Read).unwrap();
        assert_eq!(got, real.join("Sub").join("a.png"));
        let verbatim = format!(r"\\?\{}", real.join("Sub").display());
        assert_eq!(
            c.resolve(&verbatim, Access::Read).unwrap(),
            real.join("Sub")
        );
        // Past 260 characters the long spelling stays, and is still inside.
        let deep = "d".repeat(120);
        let long = c
            .resolve(&format!("{deep}/{deep}/x.png"), Access::Write)
            .unwrap();
        assert!(long.as_os_str().len() > 260);
        assert!(inside(&long, real));
        assert!(
            c.resolve(&format!("{deep}/../../.."), Access::Write)
                .is_err()
        );
    }
}

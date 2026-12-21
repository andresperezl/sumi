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
                p.canonicalize().map_err(|e| {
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
                Ok(normalize(p))
            }
            Confine::Rooted { root, read_only } => {
                let joined = if Path::new(raw).is_absolute() {
                    PathBuf::from(raw)
                } else {
                    root.join(raw)
                };
                let real = resolve_existing_prefix(&normalize(&joined))?;
                if real.starts_with(root) {
                    return Ok(real);
                }
                if access == Access::Read && read_only.iter().any(|r| real.starts_with(r)) {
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
        let real_root = root.canonicalize().unwrap();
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
        std::os::unix::fs::symlink(dir.path(), root.join("link")).unwrap();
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
        assert!(
            Confine::Unrestricted
                .resolve("rel.png", Access::Read)
                .is_err()
        );
        assert_eq!(
            Confine::Unrestricted
                .resolve("/a/./b/../c", Access::Read)
                .unwrap(),
            PathBuf::from("/a/c")
        );
        assert!(Confine::Denied.resolve("/a", Access::Read).is_err());
    }
}

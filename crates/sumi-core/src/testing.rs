//! What every test that starts GIMP, Inkscape or potrace checks first: the directories those programs
//! write to (preferences, recent files, caches) must not be the real home's. The same rule, in Python,
//! is `scripts/privhome.py`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

const VARS: [&str; 4] = [
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_STATE_HOME",
];

/// Panics unless `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME` and `XDG_STATE_HOME` are set to
/// directories outside the real home's own (`~/.config`, `~/.local`, `~/.cache`, and on macOS
/// `~/Library`, on Windows `%APPDATA%` and `%LOCALAPPDATA%`).
pub fn require_private_home() {
    if let Err(why) = check(&|k| std::env::var_os(k)) {
        panic!("{why}");
    }
}

/// [`require_private_home`] against the environment `env` describes.
pub fn check(env: &dyn Fn(&str) -> Option<OsString>) -> Result<(), String> {
    let home = env("HOME")
        .or_else(|| env("USERPROFILE"))
        .map(PathBuf::from);
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(h) = &home {
        roots.extend([".config", ".local", ".cache"].map(|d| h.join(d)));
        if cfg!(target_os = "macos") {
            roots.push(h.join("Library"));
        }
    }
    if cfg!(windows) {
        roots.extend(
            ["APPDATA", "LOCALAPPDATA"]
                .iter()
                .filter_map(|v| env(v).map(PathBuf::from)),
        );
    }
    let roots: Vec<PathBuf> = roots.iter().map(|r| resolved(r)).collect();
    for var in VARS {
        let Some(value) = env(var).filter(|v| !v.is_empty()) else {
            return Err(refusal(
                var,
                "is not set, so the programs would use their default under the real home",
            ));
        };
        let dir = PathBuf::from(&value);
        let real = std::fs::create_dir_all(&dir)
            .and_then(|()| dir.canonicalize())
            .map_err(|e| refusal(var, &format!("({}) cannot be used: {e}", dir.display())))?;
        if let Some(root) = roots.iter().find(|r| real.starts_with(r)) {
            return Err(refusal(
                var,
                &format!("resolves to {}, inside {}", real.display(), root.display()),
            ));
        }
    }
    Ok(())
}

/// `path` with its links followed as far as it exists: a home that has no `.config` yet still sits
/// behind the same links as the directories made under it.
fn resolved(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        if let Ok(real) = at.canonicalize() {
            return rest.iter().rev().fold(real, |p, name| p.join(name));
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name);
                at = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

fn refusal(var: &str, why: &str) -> String {
    format!(
        "{var} {why}. A test that starts GIMP, Inkscape or potrace must not write into your home: run it \
         through cargo (`.cargo/config.toml` sets these), or set XDG_CONFIG_HOME, XDG_DATA_HOME, \
         XDG_CACHE_HOME and XDG_STATE_HOME to directories under target/test-home."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env_of(vars: &[(&str, String)]) -> impl Fn(&str) -> Option<OsString> {
        let map: HashMap<String, OsString> = vars
            .iter()
            .map(|(k, v)| ((*k).to_string(), OsString::from(v)))
            .collect();
        move |k| map.get(k).cloned()
    }

    fn all_under(home: &str, base: &str) -> Vec<(&'static str, String)> {
        let mut v = vec![("HOME", home.to_string())];
        v.extend(VARS.map(|k| (k, format!("{base}/{}", k.to_lowercase()))));
        v
    }

    #[test]
    fn directories_beside_the_home_dotfiles_are_allowed() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        std::fs::create_dir_all(home.join(".config")).unwrap();
        let ok = all_under(
            home.to_str().unwrap(),
            home.join("work/target/test-home").to_str().unwrap(),
        );
        assert_eq!(check(&env_of(&ok)), Ok(()));
    }

    #[test]
    fn an_unset_variable_counts_as_the_default_and_is_refused() {
        let t = tempfile::tempdir().unwrap();
        let mut v = all_under(
            t.path().to_str().unwrap(),
            t.path().join("x").to_str().unwrap(),
        );
        v.retain(|(k, _)| *k != "XDG_STATE_HOME");
        let e = check(&env_of(&v)).unwrap_err();
        assert!(e.starts_with("XDG_STATE_HOME is not set"), "{e}");
    }

    #[test]
    fn the_real_homes_own_directories_are_refused() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().to_str().unwrap().to_string();
        for inside in [".local/share", ".config", ".cache/sub/dir", ".local"] {
            let mut v = all_under(&home, t.path().join("ok").to_str().unwrap());
            for e in &mut v {
                if e.0 == "XDG_DATA_HOME" {
                    e.1 = format!("{home}/{inside}");
                }
            }
            let e = check(&env_of(&v)).unwrap_err();
            assert!(e.starts_with("XDG_DATA_HOME resolves to"), "{inside}: {e}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_home_behind_a_link_is_still_the_home() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(t.path().join("real/home")).unwrap();
        std::os::unix::fs::symlink(t.path().join("real"), t.path().join("link")).unwrap();
        let home = t.path().join("link/home");
        let mut v = all_under(
            home.to_str().unwrap(),
            t.path().join("ok").to_str().unwrap(),
        );
        for e in &mut v {
            if e.0 == "XDG_DATA_HOME" {
                e.1 = t
                    .path()
                    .join("real/home/.local/share")
                    .to_str()
                    .unwrap()
                    .to_string();
            }
        }
        assert!(
            check(&env_of(&v))
                .unwrap_err()
                .starts_with("XDG_DATA_HOME resolves to")
        );
    }

    #[test]
    fn a_link_into_the_real_home_is_followed() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        std::fs::create_dir_all(home.join(".local/share")).unwrap();
        #[cfg(unix)]
        {
            let link = t.path().join("looks-private");
            std::os::unix::fs::symlink(home.join(".local/share"), &link).unwrap();
            let mut v = all_under(
                home.to_str().unwrap(),
                t.path().join("ok").to_str().unwrap(),
            );
            for e in &mut v {
                if e.0 == "XDG_DATA_HOME" {
                    e.1 = link.to_str().unwrap().to_string();
                }
            }
            assert!(
                check(&env_of(&v))
                    .unwrap_err()
                    .starts_with("XDG_DATA_HOME resolves to")
            );
        }
    }
}

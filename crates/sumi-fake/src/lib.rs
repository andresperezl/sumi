//! Pretended hosts for tests. `sumi-fake` acts as `inkscape --shell` or as potrace according to the
//! name it is started under (`fake-inkscape-hang`, `fake-potrace-tree`, ...), so that tests running in
//! parallel each get their own behaviour without shebangs or process-wide settings.

use std::env::consts::EXE_SUFFIX;
use std::path::{Path, PathBuf};

/// The built `sumi-fake`, in the first directory above the test executable that has it (`target/debug`).
pub fn binary() -> PathBuf {
    let exe = std::env::current_exe().expect("current_exe");
    let name = format!("sumi-fake{EXE_SUFFIX}");
    exe.ancestors()
        .skip(1)
        .map(|d| d.join(&name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| {
            panic!(
                "{name} is not built next to {}: run `cargo build -p sumi-fake` (cargo test --workspace builds it)",
                exe.display()
            )
        })
}

/// A private directory holding `sumi-fake` under the name that picks its behaviour, and the files it reads
/// and writes. It is made next to the binary so that it can be hard-linked: copying one would leave a
/// window in which running it fails with "text file busy" while other tests start programs.
pub struct Fake {
    dir: tempfile::TempDir,
    pub bin: PathBuf,
}

impl Fake {
    pub fn new(name: &str) -> Fake {
        let src = binary();
        let dir = tempfile::Builder::new()
            .prefix("fake-")
            .tempdir_in(src.parent().unwrap())
            .unwrap();
        let bin = dir.path().join(format!("{name}{EXE_SUFFIX}"));
        if std::fs::hard_link(&src, &bin).is_err() {
            std::fs::copy(&src, &bin).unwrap();
        }
        Fake { dir, bin }
    }

    pub fn dir(&self) -> &Path {
        self.dir.path()
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    pub fn write(&self, name: &str, data: impl AsRef<[u8]>) {
        std::fs::write(self.file(name), data).unwrap();
    }
}

/// Whether the process exists and is not a zombie.
#[cfg(target_os = "linux")]
pub fn running(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| {
        s.rsplit_once(')')
            .and_then(|(_, rest)| rest.trim_start().chars().next())
            .is_some_and(|state| state != 'Z')
    })
}

#[cfg(all(unix, not(target_os = "linux")))]
pub fn running(pid: u32) -> bool {
    std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .is_ok_and(|o| {
            let s = String::from_utf8_lossy(&o.stdout);
            !s.trim().is_empty() && !s.trim().starts_with('Z')
        })
}

#[cfg(windows)]
pub fn running(pid: u32) -> bool {
    std::process::Command::new("tasklist")
        .args(["/NH", "/FO", "CSV", "/FI", &format!("PID eq {pid}")])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")))
}

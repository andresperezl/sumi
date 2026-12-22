//! Every way a test or script can start GIMP, Inkscape or potrace goes through the private-home check
//! (`sumi_core::testing::require_private_home`, `scripts/privhome.py`). This runs with the quick tests: a
//! new door that skips the check fails here instead of reaching a desktop.

use std::path::{Path, PathBuf};

/// What a file may call to have passed the check. The first is the check itself; the others are helpers
/// that call it, which `the_helpers_call_the_check` verifies.
const CHECK: &str = "require_private_home";
const HELPERS: [&str; 6] = [
    "require_hosts(",
    "require_e2e!",
    "Rig::new",
    "Rig::with_env",
    "Env::new(",
    "Rt::new",
];
/// Files that define those helpers.
const HELPER_FILES: [&str; 3] = [
    "crates/sumi-inkscape/tests/common/mod.rs",
    "crates/sumi-gimp/tests/gimp_host.rs",
    "crates/sumi-e2e/src/lib.rs",
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn files(dir: &Path, ext: &[&str], out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            if p.file_name()
                .is_some_and(|n| n != "target" && n != "node_modules")
            {
                files(&p, ext, out);
            }
        } else if p.extension().is_some_and(|x| ext.iter().any(|w| x == *w)) {
            out.push(p);
        }
    }
}

fn rel(p: &Path) -> String {
    p.strip_prefix(root())
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}

/// The test code of the Rust files under crates/: everything in tests/, and what follows `#[cfg(test)]`
/// in src/. This file and the check itself are not scanned.
fn rust_tests() -> Vec<(String, String)> {
    let mut all = Vec::new();
    files(&root().join("crates"), &["rs"], &mut all);
    all.sort();
    all.into_iter()
        .filter_map(|p| {
            let name = rel(&p);
            if name.ends_with("tests/guarded_doors.rs")
                || name == "crates/sumi-core/src/testing.rs"
                || name.ends_with("/build.rs")
            {
                return None;
            }
            let text = std::fs::read_to_string(&p).ok()?;
            if name.contains("/tests/") {
                Some((name, text))
            } else {
                let at = text.find("#[cfg(test)]")?;
                Some((name, text[at..].to_string()))
            }
        })
        .collect()
}

fn mentions_a_host_gate(text: &str) -> bool {
    ["SUMI_HOST_TESTS", "SUMI_E2E", "sumi_hosts"]
        .iter()
        .any(|t| text.contains(t))
}

fn names_a_host_binary(text: &str) -> bool {
    [
        "SUMI_GIMP_BINARY",
        "SUMI_INKSCAPE_BINARY",
        "SUMI_POTRACE_BINARY",
    ]
    .iter()
    .any(|t| text.contains(t))
}

/// `Command::new(` whose program is, or is called, inkscape, gimp or potrace, or comes from a
/// `*_BINARY` setting or `default_binary`.
fn starts_a_host_directly(text: &str) -> Option<String> {
    let mut at = 0;
    while let Some(i) = text[at..].find("Command::new(") {
        let start = at + i + "Command::new(".len();
        let arg: String = text[start..]
            .chars()
            .take_while(|&c| c != ')')
            .take(80)
            .collect::<String>()
            .to_lowercase();
        if ["inkscape", "gimp", "potrace", "default_binary", "_binary"]
            .iter()
            .any(|w| arg.contains(w))
        {
            return Some(arg);
        }
        at = start;
    }
    None
}

fn passed_the_check(text: &str) -> bool {
    text.contains(CHECK) || HELPERS.iter().any(|h| text.contains(h))
}

#[test]
fn the_helpers_call_the_check() {
    for f in HELPER_FILES {
        let text = std::fs::read_to_string(root().join(f)).unwrap_or_else(|e| panic!("{f}: {e}"));
        assert!(
            text.contains(CHECK),
            "{f} defines the helpers that start hosts and must call {CHECK}"
        );
    }
    // The helpers named above are the ones those files define; a new one must be added to both lists.
    let e2e = std::fs::read_to_string(root().join("crates/sumi-e2e/src/lib.rs")).unwrap();
    assert!(e2e.contains(
        "pub fn command(&self) -> Command {\n        sumi_core::testing::require_private_home();"
    ));
}

#[test]
fn rust_tests_that_start_hosts_pass_the_check() {
    let mut bad = Vec::new();
    for (name, text) in rust_tests() {
        if let Some(arg) = starts_a_host_directly(&text)
            && !text.contains(CHECK)
        {
            bad.push(format!("{name}: starts `{arg}` without {CHECK}"));
        }
        if (mentions_a_host_gate(&text) || names_a_host_binary(&text)) && !passed_the_check(&text) {
            bad.push(format!(
                "{name}: runs host tests but calls neither {CHECK} nor a helper that does"
            ));
        }
    }
    assert!(bad.is_empty(), "\n{}\n", bad.join("\n"));
}

#[test]
fn python_tests_that_start_programs_pass_the_check() {
    let mut all = Vec::new();
    files(&root().join("crates"), &["py"], &mut all);
    let mut bad = Vec::new();
    for p in all {
        let name = rel(&p);
        if !name.contains("/tests/") {
            continue;
        }
        let text = std::fs::read_to_string(&p).unwrap();
        // harness.py starts GIMP, and checks first; a test that imports it starts nothing of its own.
        let guarded = text.contains("privhome") || text.contains("from harness import");
        if (text.contains("subprocess") || text.contains("Popen")) && !guarded {
            bad.push(format!("{name}: starts programs without privhome"));
        }
    }
    assert!(bad.is_empty(), "\n{}\n", bad.join("\n"));
}

#[test]
fn scripts_that_start_programs_pass_the_check() {
    let mut all = Vec::new();
    files(&root().join("scripts"), &["sh", "py"], &mut all);
    let mut bad = Vec::new();
    for p in all {
        let name = rel(&p);
        if name == "scripts/privhome.py" {
            continue;
        }
        let text = std::fs::read_to_string(&p).unwrap();
        let starts = [
            "target/debug/sumi",
            "cargo test",
            "cargo run",
            "test-each",
            "$sumi",
            "SUMI_BIN",
        ]
        .iter()
        .any(|t| text.contains(t));
        if starts && !text.contains("privhome") && !text.contains("private-home:") {
            bad.push(format!("{name}: starts programs without privhome"));
        }
    }
    assert!(bad.is_empty(), "\n{}\n", bad.join("\n"));
}

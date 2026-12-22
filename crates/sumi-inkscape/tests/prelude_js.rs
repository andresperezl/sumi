//! Runs the `svg` prelude against the vendored linkedom in node, without QuickJS
//! (`prelude.rs` uses the real engine). Listed as ignored where neither node nor bun is found.
use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
#[cfg_attr(not(sumi_js), ignore = "needs node or bun")]
fn prelude_helpers_work_on_linkedom() {
    let node = ["node", "bun"]
        .iter()
        .find(|n| Command::new(n).arg("--version").output().is_ok())
        .expect("node or bun");
    let harness = root().join("tests/prelude/harness.mjs");
    let bundle = root().join("../sumi-script/vendor/linkedom.bundle.js");
    let prelude = root().join("../sumi-script/js/svg_prelude.js");
    let out = Command::new(node)
        .arg(&harness)
        .arg(&bundle)
        .arg(&prelude)
        .output()
        .expect("run node");
    let text =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "prelude harness failed:\n{}",
        text.chars().take(3000).collect::<String>()
    );
    println!("{}", text.trim());
}

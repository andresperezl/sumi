//! The card's own script is tested in node where node is found; elsewhere that test shows as ignored.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(sumi_node)");
    println!("cargo::rerun-if-env-changed=PATH");
    let node = std::process::Command::new("node").arg("--version").output();
    if node.is_ok_and(|o| o.status.success()) {
        println!("cargo::rustc-cfg=sumi_node");
    }
}

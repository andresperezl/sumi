//! Tests that start the programs show as ignored, with the reason, unless they are asked for.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(sumi_hosts)");
    println!("cargo::rerun-if-env-changed=SUMI_HOST_TESTS");
    println!("cargo::rerun-if-env-changed=SUMI_E2E");
    if std::env::var("SUMI_HOST_TESTS").as_deref() == Ok("1") {
        println!("cargo::rustc-cfg=sumi_hosts");
    }
}

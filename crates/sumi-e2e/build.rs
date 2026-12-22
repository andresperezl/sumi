//! Tests that need something are shown as ignored, with the reason, unless it is there: the programs
//! (SUMI_E2E / SUMI_HOST_TESTS), a systemd user session, user namespaces, potrace.

use std::process::{Command, Stdio};

fn quiet(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn main() {
    for cfg in [
        "sumi_hosts",
        "sumi_small_machine",
        "sumi_small_disk",
        "sumi_potrace",
    ] {
        println!("cargo::rustc-check-cfg=cfg({cfg})");
    }
    println!("cargo::rerun-if-env-changed=SUMI_HOST_TESTS");
    println!("cargo::rerun-if-env-changed=SUMI_E2E");
    let on = |k: &str| std::env::var(k).as_deref() == Ok("1");
    if !(on("SUMI_E2E") || on("SUMI_HOST_TESTS")) {
        return;
    }
    println!("cargo::rustc-cfg=sumi_hosts");
    // The same things `Env::small_machine` and `Env::small_disk` do.
    let slice = "sumie2eprobe.slice";
    if quiet(
        "systemctl",
        &[
            "--user",
            "set-property",
            "--runtime",
            slice,
            "MemoryMax=64M",
        ],
    ) {
        println!("cargo::rustc-cfg=sumi_small_machine");
        quiet("systemctl", &["--user", "stop", slice]);
    }
    if quiet(
        "unshare",
        &["--map-current-user", "--keep-caps", "--mount", "true"],
    ) {
        println!("cargo::rustc-cfg=sumi_small_disk");
    }
    let potrace = if cfg!(target_os = "macos") {
        "/opt/homebrew/bin/potrace"
    } else {
        "/usr/bin/potrace"
    };
    if std::path::Path::new(potrace).exists() {
        println!("cargo::rustc-cfg=sumi_potrace");
    }
}

//! Tests that need something are shown as ignored, with the reason, unless it is there: Inkscape
//! (SUMI_HOST_TESTS), potrace, poppler's PDF tools, fontconfig and certain fonts, a JavaScript runtime.

use std::path::PathBuf;
use std::process::{Command, Stdio};

fn quiet(program: &str, args: &[&str]) -> Option<Vec<u8>> {
    let o = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    o.status.success().then_some(o.stdout)
}

fn potrace_installed() -> bool {
    if let Some(path) = std::env::var_os("SUMI_POTRACE_BINARY") {
        return PathBuf::from(path).is_file();
    }
    let exe = if cfg!(windows) {
        "potrace.exe"
    } else {
        "potrace"
    };
    let on_path = std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(exe).is_file()));
    on_path || !cfg!(windows) && PathBuf::from("/usr/bin/potrace").is_file()
}

fn main() {
    let found = |cfg: &str, yes: bool| {
        println!("cargo::rustc-check-cfg=cfg({cfg})");
        if yes {
            println!("cargo::rustc-cfg={cfg}");
        }
    };
    println!("cargo::rerun-if-env-changed=SUMI_HOST_TESTS");
    println!("cargo::rerun-if-env-changed=SUMI_E2E");
    println!("cargo::rerun-if-env-changed=PATH");
    found("sumi_hosts", std::env::var_os("SUMI_HOST_TESTS").is_some());
    println!("cargo::rerun-if-env-changed=SUMI_POTRACE_BINARY");
    found("sumi_potrace", potrace_installed());
    found(
        "sumi_poppler",
        ["pdftoppm", "pdfinfo", "pdfimages"]
            .iter()
            .all(|p| quiet(p, &["-v"]).is_some()),
    );
    found(
        "sumi_fontconfig",
        quiet("fc-match", &["--version"]).is_some(),
    );
    found(
        "sumi_colour_emoji",
        quiet("fc-match", &["-f", "%{color}", ":charset=1f319"])
            .is_some_and(|o| o.starts_with(b"True")),
    );
    for (cfg, family) in [
        ("sumi_font_liberation_serif", "Liberation Serif"),
        ("sumi_font_noto_naskh_arabic", "Noto Naskh Arabic"),
        ("sumi_font_noto_color_emoji", "Noto Color Emoji"),
    ] {
        found(
            cfg,
            quiet("fc-list", &[&format!(":family={family}"), "family"])
                .is_some_and(|o| !o.is_empty()),
        );
    }
    found(
        "sumi_js",
        ["node", "bun"]
            .iter()
            .any(|p| quiet(p, &["--version"]).is_some()),
    );
}

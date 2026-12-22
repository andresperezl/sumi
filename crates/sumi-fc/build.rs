//! Tests that need Inkscape's fontconfig library show as ignored, with the reason, where it is absent.

use std::path::PathBuf;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(inkscape_fontconfig)");
    println!("cargo::rerun-if-env-changed=SUMI_INKSCAPE_BINARY");
    println!("cargo::rerun-if-env-changed=ProgramFiles");
    let from_setting = std::env::var_os("SUMI_INKSCAPE_BINARY")
        .map(PathBuf::from)
        .and_then(|p| p.parent().map(PathBuf::from));
    let program_files =
        std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join("Inkscape").join("bin"));
    if [from_setting, program_files]
        .into_iter()
        .flatten()
        .any(|d| d.join("libfontconfig-1.dll").is_file())
    {
        println!("cargo::rustc-cfg=inkscape_fontconfig");
    }
}

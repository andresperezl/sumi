//! Needs a real Inkscape: ignored unless SUMI_HOST_TESTS=1.
mod common;
use common::*;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use sumi_script::ScriptEngine;

fn inkscape() -> PathBuf {
    sumi_core::default_binary("SUMI_INKSCAPE_BINARY")
}

/// Where the installation keeps its examples: `<prefix>/share/inkscape/examples` on Windows, `Contents/Resources/...` in
/// the macOS app bundle, `/usr/share/...` elsewhere.
fn examples_dir() -> PathBuf {
    let bin = inkscape();
    let prefix = bin.parent().and_then(Path::parent);
    match prefix {
        Some(p) if cfg!(windows) => p.join("share/inkscape/examples"),
        Some(p) if cfg!(target_os = "macos") => p.join("Resources/share/inkscape/examples"),
        _ => PathBuf::from("/usr/share/inkscape/examples"),
    }
}

fn render(svg: &Path, png: &Path, profile: &Path) -> bool {
    sumi_core::testing::require_private_home();
    let mut child = Command::new(inkscape())
        .args(["--export-type=png", "--export-width=400"])
        .arg(format!("--export-filename={}", png.display()))
        .arg(svg)
        .env("INKSCAPE_PROFILE_DIR", profile)
        .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn inkscape");
    let deadline = Instant::now() + Duration::from_secs(if cfg!(windows) { 180 } else { 90 });
    loop {
        match child.try_wait().unwrap() {
            Some(st) => return st.success() && png.exists(),
            None if Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn read_example(p: &Path) -> Option<String> {
    if p.extension().is_some_and(|e| e == "svgz") {
        let mut text = String::new();
        flate2::read::GzDecoder::new(std::fs::File::open(p).ok()?)
            .read_to_string(&mut text)
            .ok()?;
        return Some(text);
    }
    std::fs::read_to_string(p).ok()
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn inkscape_examples_roundtrip_through_the_engine_pixel_identically() {
    let dir = examples_dir();
    assert!(dir.is_dir(), "{} not found", dir.display());
    let work = tempfile::tempdir().unwrap();
    let profile = work.path().join("profile");
    std::fs::create_dir(&profile).unwrap();
    // Copy the examples so relative references resolve next to the round-tripped files.
    for ent in std::fs::read_dir(&dir).unwrap().flatten() {
        let p = ent.path();
        if p.is_file() {
            std::fs::copy(&p, work.path().join(ent.file_name())).unwrap();
        }
    }
    let mut engine = ScriptEngine::new().unwrap();
    let mut checked = 0;
    let mut failures = Vec::new();
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    names.sort();
    for p in names {
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
        if ext != "svg" && ext != "svgz" {
            continue;
        }
        let name = p.file_stem().unwrap().to_string_lossy().into_owned();
        let Some(text) = read_example(&p) else {
            continue;
        };
        // The daemon calls reset() when a document is opened; a fresh host starts at gen 1.
        engine.reset();
        let mut host = FakeHost::inkscape(&text);
        let mut r = req("return doc.toString()");
        r.timeout = Duration::from_secs(120);
        r.max_heap_bytes = 1 << 30;
        let out = match engine.run(&mut host, &r) {
            Ok(o) => o,
            Err(e) => {
                failures.push(format!("{name}: engine error {e}"));
                continue;
            }
        };
        assert_eq!(
            host.replaces, 0,
            "{name}: a read-only run must not replace the document"
        );
        let round = out.result.as_str().expect("serialized text").to_string();
        let orig_svg = work.path().join(format!("{name}.orig.svg"));
        let round_svg = work.path().join(format!("{name}.round.svg"));
        std::fs::write(&orig_svg, &text).unwrap();
        std::fs::write(&round_svg, &round).unwrap();
        let (a, b) = (
            work.path().join(format!("{name}.a.png")),
            work.path().join(format!("{name}.b.png")),
        );
        if !render(&orig_svg, &a, &profile) || !render(&round_svg, &b, &profile) {
            failures.push(format!("{name}: inkscape could not render"));
            continue;
        }
        let ia = image::open(&a).unwrap().to_rgba8();
        let ib = image::open(&b).unwrap().to_rgba8();
        if ia.dimensions() != ib.dimensions() || ia.as_raw() != ib.as_raw() {
            let diff = ia
                .as_raw()
                .iter()
                .zip(ib.as_raw())
                .filter(|(x, y)| x != y)
                .count();
            failures.push(format!(
                "{name}: pixels differ ({diff} bytes, {:?} vs {:?})",
                ia.dimensions(),
                ib.dimensions()
            ));
        }
        checked += 1;
        println!("{name}: ok");
    }
    println!("{checked} examples compared");
    assert!(failures.is_empty(), "{failures:#?}");
    assert!(checked >= 20, "only {checked} examples were compared");
}

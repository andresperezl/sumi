//! Needs a real Inkscape: runs only with SUMI_HOST_TESTS=1.
mod common;
use common::*;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;
use sumi_script::ScriptEngine;

fn render(svg: &Path, png: &Path, profile: &Path) -> bool {
    let st = Command::new("timeout")
        .args([
            "-k",
            "5",
            "90",
            "inkscape",
            "--export-type=png",
            "--export-width=400",
        ])
        .arg(format!("--export-filename={}", png.display()))
        .arg(svg)
        .env("INKSCAPE_PROFILE_DIR", profile)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("spawn inkscape");
    st.success() && png.exists()
}

fn read_example(p: &Path) -> Option<String> {
    if p.extension().is_some_and(|e| e == "svgz") {
        let out = Command::new("gzip").arg("-dc").arg(p).output().ok()?;
        return out
            .status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned());
    }
    std::fs::read_to_string(p).ok()
}

#[test]
fn inkscape_examples_roundtrip_through_the_engine_pixel_identically() {
    if std::env::var("SUMI_HOST_TESTS").as_deref() != Ok("1") {
        eprintln!("skipping: set SUMI_HOST_TESTS=1 to run the Inkscape round-trip");
        return;
    }
    let dir = Path::new("/usr/share/inkscape/examples");
    if !dir.is_dir() {
        eprintln!("skipping: {} not found", dir.display());
        return;
    }
    let work = tempfile::tempdir().unwrap();
    let profile = work.path().join("profile");
    std::fs::create_dir(&profile).unwrap();
    // Copy the examples so relative references resolve next to the round-tripped files.
    for ent in std::fs::read_dir(dir).unwrap().flatten() {
        let p = ent.path();
        if p.is_file() {
            std::fs::copy(&p, work.path().join(ent.file_name())).unwrap();
        }
    }
    let mut engine = ScriptEngine::new().unwrap();
    let mut checked = 0;
    let mut failures = Vec::new();
    let mut names: Vec<_> = std::fs::read_dir(dir)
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

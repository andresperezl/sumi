//! Needs Inkscape: its fontconfig library is what fc-list and fc-match ask.

#![cfg(windows)]

use std::process::Command;

/// The format sumi's font list reads.
const FORMAT: &str = "%{family}\\t%{familylang}\\t%{weight}\\t%{slant}\\t%{width}\\t%{color}\\t%{outline}\\t%{charset}\\n";

fn out(exe: &str, args: &[&str]) -> String {
    let o = Command::new(exe).args(args).output().unwrap();
    assert!(
        o.status.success(),
        "{exe} {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap()
}

fn list() -> String {
    out(env!("CARGO_BIN_EXE_sumi-fc-list"), &["--format", FORMAT])
}

fn matched(pattern: &str) -> String {
    out(
        env!("CARGO_BIN_EXE_sumi-fc-match"),
        &["--format", "%{family[0]}\\n", "--", pattern],
    )
    .trim()
    .to_string()
}

#[test]
#[cfg_attr(
    not(inkscape_fontconfig),
    ignore = "needs Inkscape's libfontconfig-1.dll (Program Files or SUMI_INKSCAPE_BINARY at build time)"
)]
fn the_list_has_the_fields_sumi_reads_and_the_fonts_windows_has() {
    let text = list();
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.len() > 100, "{} faces", lines.len());
    assert!(
        lines.iter().all(|l| l.split('\t').count() == 8),
        "{:?}",
        lines[0]
    );
    let arial = lines
        .iter()
        .find(|l| l.starts_with("Arial\t") || l.starts_with("Arial,"))
        .expect("Arial is listed");
    let charset = arial.rsplit('\t').next().unwrap();
    assert!(
        charset.contains("20-7e"),
        "the charset says what Arial draws: {charset}"
    );
}

#[test]
#[cfg_attr(
    not(inkscape_fontconfig),
    ignore = "needs Inkscape's libfontconfig-1.dll (Program Files or SUMI_INKSCAPE_BINARY at build time)"
)]
fn a_listed_family_matches_itself_and_an_unknown_one_falls_back() {
    assert_eq!(matched("Arial"), "Arial");
    assert_eq!(matched("Segoe UI"), "Segoe UI");
    let fallback = matched("NoSuchFontXyz");
    assert_ne!(fallback, "NoSuchFontXyz");
    assert!(
        list().contains(&format!("{fallback}\t")),
        "the fallback is an installed family"
    );
    let sorted = out(
        env!("CARGO_BIN_EXE_sumi-fc-match"),
        &[
            "--format",
            "%{family[0]}\\n",
            "-s",
            "--",
            "Arial,Calibri:weight=200",
        ],
    );
    assert!(
        sorted.lines().count() > 20 && sorted.lines().next() == Some("Arial"),
        "{sorted}"
    );
}

/// What Inkscape draws for a family name is what fc-match says it will.
#[test]
#[cfg_attr(
    not(inkscape_fontconfig),
    ignore = "needs Inkscape's libfontconfig-1.dll (Program Files or SUMI_INKSCAPE_BINARY at build time)"
)]
fn inkscape_draws_what_fc_match_says() {
    sumi_core::testing::require_private_home();
    let inkscape = std::env::var_os("SUMI_INKSCAPE_BINARY")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| r"C:\Program Files\Inkscape\bin\inkscape.com".into());
    let dir = std::env::temp_dir().join(format!("sumi-fc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let flat = |s: &str| {
        s.chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_lowercase()
    };
    for family in [
        "Arial",
        "Calibri",
        "Consolas",
        "Helvetica",
        "NoSuchFontXyz",
        "sans-serif",
        "monospace",
    ] {
        let svg = dir.join("t.svg");
        let pdf = dir.join("t.pdf");
        let _ = std::fs::remove_file(&pdf);
        std::fs::write(
            &svg,
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="60"><text x="5" y="40" font-size="30" font-family="{family}">Rag fox 123</text></svg>"#
            ),
        )
        .unwrap();
        let o = Command::new(&inkscape)
            .arg(&svg)
            .arg(format!("--export-filename={}", pdf.display()))
            .env("INKSCAPE_PROFILE_DIR", dir.join("profile"))
            .output()
            .unwrap();
        assert!(
            o.status.success() && pdf.exists(),
            "{family}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        let bytes = std::fs::read(&pdf).unwrap();
        let text = String::from_utf8_lossy(&bytes).to_string();
        let expected = flat(&matched(family));
        // PostScript names drop spaces and vary (ArialMT, TimesNewRomanPSMT): compare the flat family.
        assert!(
            flat(&text).contains(&expected),
            "{family}: fc-match says {expected}, the PDF names its fonts as {:?}",
            text.match_indices("/BaseFont")
                .map(|(i, _)| &text[i..(i + 40).min(text.len())])
                .collect::<Vec<_>>()
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

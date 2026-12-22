//! Installed fonts as fontconfig's `fc-list` reports them. The command line is fixed: nothing from
//! the agent or the document reaches it, filtering happens here.

use super::*;
use std::collections::BTreeMap;
use std::sync::mpsc;
use sumi_core::sys;

const FORMAT: &str =
    "%{family}\t%{familylang}\t%{weight}\t%{slant}\t%{width}\t%{color}\t%{outline}\t%{charset}\n";
const MAX_OUT: usize = 64 << 20;
const TIMEOUT: Duration = Duration::from_secs(20);
/// Without these fontconfig would not see the fonts Inkscape sees.
const ENV: &[&str] = &[
    "HOME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_DATA_DIRS",
    "XDG_CACHE_HOME",
    "FONTCONFIG_FILE",
    "FONTCONFIG_PATH",
    "FONTCONFIG_SYSROOT",
    // Windows: the library loads from beside Inkscape and looks for fonts in the user's profile.
    "SUMI_INKSCAPE_BINARY",
    "SystemRoot",
    "windir",
    "ProgramFiles",
    "USERPROFILE",
    "LOCALAPPDATA",
    "APPDATA",
];

pub(crate) struct Face {
    /// English family name first, then any other names.
    pub families: Vec<String>,
    /// CSS weight range (min == max for a static face).
    pub weight: (u32, u32),
    pub style: &'static str,
    pub stretch: &'static str,
    pub color: bool,
    pub outline: bool,
    charset: Vec<(u32, u32)>,
}

impl Face {
    pub fn has(&self, c: char) -> bool {
        let c = c as u32;
        let i = self.charset.partition_point(|r| r.1 < c);
        self.charset.get(i).is_some_and(|r| r.0 <= c)
    }
}

/// fontconfig's weight scale mapped to CSS (FcWeightToOpenType).
fn css_weight(w: f64) -> u32 {
    const MAP: &[(f64, f64)] = &[
        (0.0, 100.0),
        (40.0, 200.0),
        (50.0, 300.0),
        (55.0, 350.0),
        (75.0, 380.0),
        (80.0, 400.0),
        (100.0, 500.0),
        (180.0, 600.0),
        (200.0, 700.0),
        (205.0, 800.0),
        (210.0, 900.0),
        (215.0, 1000.0),
    ];
    let i = MAP.partition_point(|p| p.0 < w);
    let v = match (i.checked_sub(1).map(|j| MAP[j]), MAP.get(i)) {
        (Some((a, x)), Some(&(b, y))) => x + (w - a) * (y - x) / (b - a),
        (Some((_, x)), None) => x,
        (None, Some(&(_, y))) => y,
        (None, None) => 400.0,
    };
    v.round() as u32
}

/// CSS weight back to fontconfig's scale.
pub(super) fn fc_weight(css: u32) -> u32 {
    const MAP: &[(u32, u32)] = &[
        (100, 0),
        (200, 40),
        (300, 50),
        (400, 80),
        (500, 100),
        (600, 180),
        (700, 200),
        (800, 205),
        (900, 210),
    ];
    MAP.iter()
        .min_by_key(|m| m.0.abs_diff(css))
        .map_or(80, |m| m.1)
}

/// The face of `family` closest to a weight and style.
pub(super) fn pick<'a>(
    faces: &'a [Face],
    family: &str,
    weight: u32,
    style: &str,
) -> Option<&'a Face> {
    faces
        .iter()
        .filter(|f| f.families.iter().any(|n| n.eq_ignore_ascii_case(family)))
        .min_by_key(|f| {
            let far = weight
                .saturating_sub(f.weight.1)
                .max(f.weight.0.saturating_sub(weight));
            (f.style != style, far)
        })
}

/// `200` or `[0 210]`.
fn range(s: &str) -> Option<(f64, f64)> {
    let mut it = s
        .trim_matches(['[', ']'])
        .split_whitespace()
        .map(str::parse);
    let a: f64 = it.next()?.ok()?;
    let b = it.next().and_then(Result::ok).unwrap_or(a);
    Some((a, b))
}

fn stretch(w: f64) -> &'static str {
    match w.round() as i64 {
        ..=56 => "ultra-condensed",
        57..=69 => "extra-condensed",
        70..=81 => "condensed",
        82..=93 => "semi-condensed",
        94..=106 => "normal",
        107..=118 => "semi-expanded",
        119..=137 => "expanded",
        138..=175 => "extra-expanded",
        _ => "ultra-expanded",
    }
}

fn parse_line(line: &str) -> Option<Face> {
    let f: Vec<&str> = line.split('\t').collect();
    let [
        families,
        langs,
        weight,
        slant,
        width,
        color,
        outline,
        charset,
    ] = f[..]
    else {
        return None;
    };
    let mut families: Vec<String> = families
        .split(',')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    if let Some(i) = langs.split(',').position(|l| l == "en")
        && i < families.len()
    {
        families.swap(0, i);
    }
    if families.is_empty() {
        return None;
    }
    let (lo, hi) = range(weight).unwrap_or((80.0, 80.0));
    let mut charset: Vec<(u32, u32)> = charset
        .split_whitespace()
        .filter_map(|r| {
            let (a, b) = r.split_once('-').unwrap_or((r, r));
            Some((
                u32::from_str_radix(a, 16).ok()?,
                u32::from_str_radix(b, 16).ok()?,
            ))
        })
        .collect();
    charset.sort_unstable();
    Some(Face {
        families,
        weight: (css_weight(lo), css_weight(hi)),
        style: match range(slant).map_or(0.0, |r| r.0) as i64 {
            100 => "italic",
            110 => "oblique",
            _ => "normal",
        },
        stretch: stretch(range(width).map_or(100.0, |r| r.0)),
        color: color == "True",
        outline: outline != "False",
        charset,
    })
}

fn unavailable(binary: &Path, why: String) -> SumiError {
    SumiError::host_unavailable(format!("fontconfig's fc-list is not usable: {why}"))
        .with_hint("Install fontconfig or point SUMI_FC_LIST_BINARY at its fc-list; `sumi doctor` reports the state.")
        .with_detail("binary", json!(binary))
}

fn run(binary: &Path) -> SumiResult<String> {
    if !binary.is_absolute() {
        return Err(unavailable(
            binary,
            format!("{} is not an absolute path", binary.display()),
        ));
    }
    let mut cmd = Command::new(binary);
    cmd.args(["--format", FORMAT])
        .env_clear()
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for k in ENV {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    let how = sys::Spawn {
        group: true,
        ..Default::default()
    };
    let mut child = sys::spawn(&mut cmd, how)
        .map_err(|e| unavailable(binary, format!("{}: {e}", binary.display())))?;
    let stdout = child.stdout.take().expect("piped");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let ok = stdout.take(MAX_OUT as u64 + 1).read_to_end(&mut out);
        let _ = tx.send(ok.map(|_| out));
    });
    let out = rx.recv_timeout(TIMEOUT);
    sys::kill_group(child.id());
    let status = child.wait();
    let out = match out {
        Ok(Ok(o)) if o.len() <= MAX_OUT => o,
        Ok(Ok(_)) => return Err(unavailable(binary, "it printed too much".into())),
        Ok(Err(e)) => return Err(unavailable(binary, e.to_string())),
        Err(_) => return Err(unavailable(binary, "it did not finish in time".into())),
    };
    // A kill after its output closed can race the exit; only a real exit code counts as failure.
    if let Ok(s) = status
        && s.code().is_some_and(|c| c != 0)
    {
        return Err(unavailable(binary, format!("it failed ({s})")));
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

pub(crate) fn installed(b: &mut InkscapeBackend) -> SumiResult<Arc<Vec<Face>>> {
    if let Some(f) = &b.fonts {
        return Ok(f.clone());
    }
    let faces: Vec<Face> = run(&b.env.fc_list_binary)?
        .lines()
        .filter_map(parse_line)
        .collect();
    if faces.is_empty() {
        return Err(unavailable(
            &b.env.fc_list_binary,
            "it listed no fonts".into(),
        ));
    }
    let faces = Arc::new(faces);
    b.fonts = Some(faces.clone());
    Ok(faces)
}

/// Characters a font need not have for text to render.
pub(super) fn ignorable(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c as u32, 0x200b..=0x200f | 0xfe00..=0xfe0f | 0xe0000..=0xe007f)
}

/// Families (by first name) matching `query`, with every face; `text` keeps the families that
/// have one face with all its characters.
fn families(faces: &[Face], query: Option<&str>, text: Option<&str>) -> Vec<Value> {
    let mut by_name: BTreeMap<&str, Vec<&Face>> = BTreeMap::new();
    for f in faces {
        by_name.entry(&f.families[0]).or_default().push(f);
    }
    let query = query.map(str::to_lowercase);
    by_name
        .into_iter()
        .filter(|(_, faces)| {
            query.as_ref().is_none_or(|q| {
                faces
                    .iter()
                    .flat_map(|f| &f.families)
                    .any(|n| n.to_lowercase().contains(q))
            })
        })
        .filter(|(_, faces)| {
            text.is_none_or(|t| {
                faces
                    .iter()
                    .any(|f| t.chars().all(|c| ignorable(c) || f.has(c)))
            })
        })
        .map(|(name, faces)| {
            let mut styles: Vec<(u32, &str, &str)> = faces
                .iter()
                .filter(|f| f.weight.0 == f.weight.1)
                .map(|f| (f.weight.0, f.style, f.stretch))
                .collect();
            styles.sort_unstable();
            styles.dedup();
            let styles: Vec<Value> = styles
                .into_iter()
                .map(|(weight, style, stretch)| {
                    let mut v = json!({"weight": weight, "style": style});
                    if stretch != "normal" {
                        v["stretch"] = json!(stretch);
                    }
                    v
                })
                .collect();
            let mut v = json!({"family": name, "styles": styles});
            let variable = faces.iter().filter(|f| f.weight.0 != f.weight.1);
            if let (Some(lo), Some(hi)) = (
                variable.clone().map(|f| f.weight.0).min(),
                variable.map(|f| f.weight.1).max(),
            ) {
                v["variable_weight"] = json!([lo, hi]);
            }
            if faces.iter().all(|f| f.color && !f.outline) {
                v["color_bitmap"] = json!(true);
            }
            v
        })
        .collect()
}

pub(crate) fn list(b: &mut InkscapeBackend, params: &Value) -> SumiResult<Value> {
    let str_of = |k| {
        params
            .get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(40) as usize;
    let faces = installed(b)?;
    let mut fonts = families(&faces, str_of("query"), str_of("text"));
    let total = fonts.len();
    fonts.truncate(limit);
    Ok(json!({"fonts": fonts, "total": total, "truncated": total > limit}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With sumi-fc's fc-list and Inkscape's fontconfig, the real list parses and answers.
    #[test]
    #[cfg_attr(
        not(windows),
        ignore = "Windows only: sumi-fc's sumi-fc-list.exe reads Inkscape's fontconfig"
    )]
    #[cfg_attr(
        all(windows, not(sumi_hosts)),
        ignore = "needs SUMI_HOST_TESTS=1, Inkscape, and SUMI_FC_LIST_BINARY set to sumi-fc-list.exe"
    )]
    fn windows_fonts_come_through_sumi_fc() {
        sumi_core::testing::require_private_home();
        let bin = std::path::PathBuf::from(
            std::env::var_os("SUMI_FC_LIST_BINARY").expect("SUMI_FC_LIST_BINARY"),
        );
        assert!(bin.is_file(), "{} is not there", bin.display());
        let faces: Vec<Face> = run(&bin).unwrap().lines().filter_map(parse_line).collect();
        assert!(faces.len() > 100, "{} faces", faces.len());
        let arial = pick(&faces, "Arial", 400, "normal").expect("Arial is installed");
        assert!(arial.has('A') && !arial.has('\u{1F319}'));
        assert!(pick(&faces, "NoSuchFontXyz", 400, "normal").is_none());
        let found = families(&faces, Some("segoe"), None);
        assert!(!found.is_empty(), "{found:?}");
    }

    #[test]
    fn parses_static_and_variable_faces() {
        let f =
            parse_line("Noto Serif,Noto Serif Black\ten,en\t210\t0\t100\tFalse\tTrue\t20-7e a9")
                .unwrap();
        assert_eq!(f.families[0], "Noto Serif");
        assert_eq!(
            (f.weight, f.style, f.stretch),
            ((900, 900), "normal", "normal")
        );
        assert!(f.has('a') && f.has('©') && !f.has('é'));
        let v = parse_line("Cantarell\ten\t[0 205]\t100\t75\tTrue\tFalse\t1f319").unwrap();
        assert_eq!(
            (v.weight, v.style, v.stretch),
            ((100, 800), "italic", "condensed")
        );
        assert!(v.color && !v.outline && v.has('🌙'));
        assert_eq!(css_weight(200.0), 700);
        assert_eq!(css_weight(80.0), 400);
    }

    #[test]
    fn lists_families_filtered_by_name_and_coverage() {
        let faces: Vec<Face> = [
            "B Mono\ten\t80\t0\t100\tFalse\tTrue\t20-7e",
            "A Serif,A Serif Black\ten,en\t210\t0\t100\tFalse\tTrue\t20-7e e9",
            "A Serif\ten\t80\t100\t100\tFalse\tTrue\t20-7e",
            "A Serif\ten\t[0 210]\t0\t100\tFalse\tTrue\t20-7e",
            "Emoji\ten\t80\t0\t100\tTrue\tFalse\t1f319",
        ]
        .iter()
        .filter_map(|l| parse_line(l))
        .collect();
        let all = families(&faces, None, None);
        assert_eq!(
            all[0],
            json!({"family": "A Serif", "variable_weight": [100, 900], "styles": [
                {"weight": 400, "style": "italic"}, {"weight": 900, "style": "normal"}]})
        );
        assert_eq!(all[2]["color_bitmap"], true);
        let names = |v: Vec<Value>| -> Vec<String> {
            v.iter()
                .map(|f| f["family"].as_str().unwrap().into())
                .collect()
        };
        assert_eq!(names(families(&faces, Some("BLACK"), None)), ["A Serif"]);
        assert_eq!(names(families(&faces, None, Some("é a\n"))), ["A Serif"]);
        assert_eq!(names(families(&faces, None, Some("🌙\u{fe0f}"))), ["Emoji"]);
        assert!(families(&faces, Some("mono"), Some("é")).is_empty());
    }
}

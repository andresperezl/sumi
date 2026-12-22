//! Linked images Inkscape draws as a red cross without saying so.

use super::*;
use std::collections::HashSet;

const MAX_WARNINGS: usize = 20;

/// Files Inkscape reported it could not decode, from the lines it prints while loading.
pub(crate) fn decode_failures(err: &[String]) -> HashSet<PathBuf> {
    err.windows(2)
        .filter(|w| w[0].contains("Pixbuf::create_from_file"))
        .filter_map(|w| w[1].strip_prefix('(')?.strip_suffix(')'))
        .map(PathBuf::from)
        .collect()
}

/// Why `href` cannot be drawn, and the file it points at.
fn fault(
    href: &str,
    base: Option<&Path>,
    failed: &HashSet<PathBuf>,
) -> Option<(String, Option<PathBuf>)> {
    let href = href.trim();
    if href.is_empty() {
        return Some(("has no href".into(), None));
    }
    if href.starts_with('#') {
        return None;
    }
    if let Some(data) = href.strip_prefix("data:") {
        return (!data_looks_like_image(data))
            .then(|| ("has a data: URI that is not an image".into(), None));
    }
    let path = sanitize::image_path(base, href)?;
    let why = match std::fs::metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "does not exist",
        Err(_) => "cannot be read",
        Ok(m) if !m.is_file() => "is not a file",
        Ok(_) if std::fs::File::open(&path).is_err() => "cannot be read",
        Ok(_) => {
            let canon = sumi_core::paths::canonical(&path).ok();
            let bad = failed
                .iter()
                .any(|f| *f == path || sumi_core::paths::canonical(f).ok() == canon);
            if !bad {
                return None;
            }
            "cannot be decoded as an image"
        }
    };
    let mut why = why.to_string();
    if href.contains(['#', '?', '%']) {
        why.push_str(" (href is a URL: write # as %23, ? as %3F, % as %25)");
    }
    Some((why, Some(path)))
}

fn data_looks_like_image(data: &str) -> bool {
    let Some((meta, payload)) = data.split_once(',') else {
        return false;
    };
    if !meta.split(';').any(|p| p.trim() == "base64") {
        return meta.contains("svg") || payload.contains('%');
    }
    let head: String = payload
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .take(16)
        .collect();
    // The first base64 characters of each format's magic bytes.
    [
        "iVBORw0KGgo", // PNG
        "/9j/",        // JPEG
        "R0lGOD",      // GIF
        "UklGR",       // WebP
        "Qk",          // BMP
        "SUkq",        // TIFF
        "TU0A",        // TIFF
        "PHN2Zy",      // <svg
        "PD94bWw",     // <?xml
        "AAAA",        // AVIF, ICO
        "H4sI",        // svgz
        "UD",          // PNM
    ]
    .iter()
    .any(|m| head.starts_with(m))
}

/// `missing_image` warnings for the images of `text`, limited to the subtrees of `only`.
pub(crate) fn warnings(
    text: &str,
    base: Option<&Path>,
    failed: &HashSet<PathBuf>,
    only: &[String],
) -> SumiResult<Vec<Value>> {
    if !text.contains("image") && !text.contains("feImage") {
        return Ok(Vec::new());
    }
    let doc = svgdoc::parse(text)?;
    let mut out = Vec::new();
    for n in doc.descendants().filter(|n| n.is_element()) {
        let name = n.tag_name().name();
        if !matches!(name, "image" | "feImage") || textcheck::hidden(&n) {
            continue;
        }
        if !only.is_empty()
            && !n
                .ancestors()
                .filter_map(|a| a.attribute("id"))
                .any(|i| only.iter().any(|o| o == i))
        {
            continue;
        }
        let href = n
            .attributes()
            .find(|a| a.name() == "href")
            .map_or("", |a| a.value());
        let Some((why, path)) = fault(href, base, failed) else {
            continue;
        };
        // Inkscape falls back to sodipodi:absref, a plain path.
        let fallback = n
            .attributes()
            .find(|a| a.name() == "absref")
            .is_some_and(|a| {
                !a.value().is_empty() && base.unwrap_or(Path::new("")).join(a.value()).is_file()
            });
        if !href.is_empty() && fallback {
            continue;
        }
        let id = n.attribute("id");
        let who = id.map_or_else(|| format!("<{name}>"), |i| format!("<{name}> '{i}'"));
        let shown = match &path {
            Some(p) => format!(" {}", p.display()),
            None => String::new(),
        };
        let mut w = json!({
            "code": "missing_image",
            "ids": id.into_iter().collect::<Vec<_>>(),
            "message": format!("{who}: the linked image{shown} {why}; Inkscape draws a red cross in its place."),
        });
        if let Some(p) = path {
            w["path"] = json!(p.to_string_lossy());
        }
        out.push(w);
        if out.len() == MAX_WARNINGS {
            break;
        }
    }
    Ok(out)
}

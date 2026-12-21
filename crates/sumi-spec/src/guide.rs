//! `sumi guide`: the text is `guide.md`.

pub const GUIDE_MD: &str = include_str!("guide.md");

pub fn guide() -> &'static str {
    GUIDE_MD
}

/// The `## ` headings of the guide.
pub fn topics() -> Vec<String> {
    GUIDE_MD
        .lines()
        .filter_map(|l| l.strip_prefix("## "))
        .map(str::to_string)
        .collect()
}

/// One `## ` section (heading included): an exact case-insensitive heading match wins, else the
/// first heading starting with the name.
pub fn topic(name: &str) -> Option<String> {
    let want = name.trim().to_lowercase();
    if want.is_empty() {
        return None;
    }
    let exact = section(|h| h.to_lowercase() == want);
    exact.or_else(|| section(|h| h.to_lowercase().starts_with(&want)))
}

fn section(matches: impl Fn(&str) -> bool) -> Option<String> {
    let mut out: Option<String> = None;
    for line in GUIDE_MD.lines() {
        if let Some(h) = line.strip_prefix("## ") {
            if out.is_some() {
                break;
            }
            if matches(h) {
                out = Some(String::new());
            }
        }
        if let Some(o) = out.as_mut() {
            o.push_str(line);
            o.push('\n');
        }
    }
    out
}

//! A `font-family` that is not installed is replaced without a word. Found by parsing alone,
//! with a small cascade: style attribute, simple stylesheet selectors, presentation attribute.

use super::textcheck::hidden;
use super::*;
use roxmltree::{Document, Node};
use std::collections::HashSet;

const MAX_IDS: usize = 20;
const MAX_STACKS: usize = 10;
const MAX_RULES: usize = 2000;
const MATCH_TIMEOUT: Duration = Duration::from_secs(5);

const GENERIC: &[&str] = &[
    "serif",
    "sans-serif",
    "sans",
    "monospace",
    "mono",
    "cursive",
    "fantasy",
    "system-ui",
    "ui-serif",
    "ui-sans-serif",
    "ui-monospace",
    "ui-rounded",
    "math",
    "emoji",
    "fangsong",
    "inherit",
    "initial",
    "unset",
];

/// One requested stack that is not drawn as asked.
#[derive(Clone)]
pub(crate) struct Missing {
    stack: String,
    family: String,
    drawn: Option<String>,
    /// Ids naming where it was declared.
    ids: Vec<String>,
    /// Ids of the texts using it, their ancestors and descendants.
    related: HashSet<String>,
    /// For `glyph_fallback`: the characters and what draws each (None: not known).
    glyphs: Option<Glyphs>,
}

#[derive(Clone)]
struct Glyphs {
    weight: u32,
    style: &'static str,
    drawn: Vec<(char, Option<String>)>,
}

const MAX_GLYPHS: usize = 12;

/// Stack, weight and style.
pub(crate) type OrderKey = (Vec<String>, u32, &'static str);

impl Missing {
    pub(crate) fn hit(&self, only: Option<&[String]>) -> bool {
        only.is_none_or(|ids| ids.iter().any(|i| self.related.contains(i)))
    }

    pub(crate) fn warning(&self, named: bool) -> Value {
        if let Some(g) = &self.glyphs {
            return self.fallback_warning(g, named);
        }
        let drawn = match &self.drawn {
            Some(d) => format!("drawn with '{d}'"),
            None => {
                "which font is drawn instead could not be found out; it is asked again next time"
                    .into()
            }
        };
        let stack = if self.stack == self.family {
            String::new()
        } else {
            format!(" (in '{}')", self.stack)
        };
        json!({
            "code": "missing_font",
            "ids": if named { self.ids.clone() } else { Vec::new() },
            "message": format!("font-family '{}'{stack} is not installed: {drawn}. inkscape.font.list shows what is.", self.family),
        })
    }
}

impl Missing {
    fn fallback_warning(&self, g: &Glyphs, named: bool) -> Value {
        let mut by: Vec<(Option<String>, Vec<char>)> = Vec::new();
        for (c, family) in &g.drawn {
            match by.iter_mut().find(|b| b.0 == *family) {
                Some(b) => b.1.push(*c),
                None => by.push((family.clone(), vec![*c])),
            }
        }
        let list: Vec<String> = by
            .iter()
            .map(|(family, chars)| {
                let shown: String = chars.iter().collect();
                let codes: Vec<String> = chars
                    .iter()
                    .map(|c| format!("U+{:04X}", *c as u32))
                    .collect();
                let by = family.as_ref().map_or_else(
                    || "a font not found out this time, asked again next time".into(),
                    |f| format!("'{f}'"),
                );
                format!("'{shown}' ({}) by {by}", codes.join(" "))
            })
            .collect();
        let more = if self
            .glyphs
            .as_ref()
            .is_some_and(|g| g.drawn.len() >= MAX_GLYPHS)
        {
            ", and maybe more"
        } else {
            ""
        };
        json!({
            "code": "glyph_fallback",
            "ids": if named { self.ids.clone() } else { Vec::new() },
            "message": format!(
                "'{}' (weight {}, {}) has no glyph for some characters, so fontconfig draws them with other fonts: {}{more}. Pick a family that has them, or list one after it in font-family.",
                self.family, g.weight, g.style, list.join("; ")),
        })
    }
}

#[derive(Default)]
struct Compound<'a> {
    tag: Option<&'a str>,
    ids: Vec<&'a str>,
    classes: Vec<&'a str>,
    /// Reached from the compound before it with `>`.
    child: bool,
}

struct Rule<'a> {
    selector: Vec<Compound<'a>>,
    body: &'a str,
}

fn compound(s: &str) -> Option<Compound<'_>> {
    if s.contains(['[', ':', '+', '~', '\\', '(']) {
        return None;
    }
    let mut c = Compound::default();
    let mut rest = s;
    let end = |s: &str| s.find(['.', '#']).unwrap_or(s.len());
    let at = end(rest);
    if at > 0 && &rest[..at] != "*" {
        c.tag = Some(&rest[..at]);
    }
    rest = &rest[at..];
    while let Some(kind) = rest.chars().next() {
        let at = end(&rest[1..]) + 1;
        match kind {
            '.' => c.classes.push(&rest[1..at]),
            _ => c.ids.push(&rest[1..at]),
        }
        rest = &rest[at..];
    }
    Some(c)
}

/// Style rules outside at-rules; `css` has no comments.
fn rules<'a>(css: &'a str, out: &mut Vec<Rule<'a>>) {
    let mut rest = css;
    while let Some(open) = rest.find('{') {
        let mut depth = 0usize;
        let Some(close) = rest[open..].find(|c| {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
            depth == 0
        }) else {
            return;
        };
        let prelude = rest[..open].rsplit(';').next().unwrap_or("").trim();
        let body = &rest[open + 1..open + close];
        rest = &rest[open + close + 1..];
        if prelude.starts_with('@') || !body.contains("font") && !body.contains("fill") {
            continue;
        }
        for selector in prelude.split(',') {
            let spaced = selector.replace('>', " > ");
            let mut parts: Vec<Compound> = Vec::new();
            let mut child = false;
            let mut ok = true;
            for token in spaced.split_whitespace() {
                if token == ">" {
                    child = true;
                    continue;
                }
                // the token borrows from `spaced`, the compound must borrow from the sheet
                let Some(at) = selector.find(token) else {
                    ok = false;
                    break;
                };
                match compound(&selector[at..at + token.len()]) {
                    Some(mut c) => {
                        c.child = std::mem::take(&mut child);
                        parts.push(c);
                    }
                    None => ok = false,
                }
            }
            if ok && !parts.is_empty() && out.len() < MAX_RULES {
                out.push(Rule {
                    selector: parts,
                    body,
                });
            }
        }
    }
}

fn is(n: Node, c: &Compound) -> bool {
    c.tag.is_none_or(|t| n.tag_name().name() == t)
        && c.ids.iter().all(|i| n.attribute("id") == Some(*i))
        && c.classes.iter().all(|k| {
            n.attribute("class")
                .is_some_and(|v| v.split_whitespace().any(|x| x == *k))
        })
}

fn matches(n: Node, selector: &[Compound]) -> bool {
    let Some((last, before)) = selector.split_last() else {
        return true;
    };
    if !is(n, last) {
        return false;
    }
    if before.is_empty() {
        return true;
    }
    let mut up = n.ancestors().skip(1).filter(Node::is_element);
    if last.child {
        up.next().is_some_and(|p| matches(p, before))
    } else {
        up.any(|p| matches(p, before))
    }
}

/// The last value `declarations` give `property`; `font` sets the family too.
fn declared(declarations: &str, property: &str) -> Option<String> {
    declarations
        .split(';')
        .filter_map(|d| {
            let (k, v) = d.split_once(':')?;
            let k = k.trim().to_ascii_lowercase();
            let v = v.trim().trim_end_matches("!important").trim();
            if k == property {
                Some(v.to_string())
            } else if matches!(property, "font-weight" | "font-style") && k == "font" {
                // keywords and numbers before the size
                let before = v.split_whitespace().take_while(|w| {
                    !w.starts_with(|c: char| c.is_ascii_digit() || c == '.')
                        || w.len() == 3 && w.bytes().all(|b| b.is_ascii_digit())
                });
                before
                    .filter(|w| {
                        if property == "font-style" {
                            matches!(*w, "italic" | "oblique" | "normal")
                        } else {
                            *w != "italic" && *w != "oblique" && *w != "small-caps"
                        }
                    })
                    .last()
                    .map(str::to_string)
            } else if property == "font-family" && k == "font" {
                // the family follows the size
                let mut words = v.split_whitespace();
                words.find(|w| w.starts_with(|c: char| c.is_ascii_digit() || c == '.'))?;
                let family = words.collect::<Vec<_>>().join(" ");
                (!family.is_empty()).then_some(family)
            } else {
                None
            }
        })
        .next_back()
}

fn own(n: Node, rules: &[Rule], property: &str) -> Option<String> {
    n.attribute("style")
        .and_then(|s| declared(s, property))
        .or_else(|| {
            rules
                .iter()
                .enumerate()
                .filter(|(_, r)| matches(n, &r.selector))
                .filter_map(|(at, r)| {
                    let weight = r.selector.iter().fold((0, 0, 0), |w, c| {
                        (
                            w.0 + c.ids.len(),
                            w.1 + c.classes.len(),
                            w.2 + usize::from(c.tag.is_some()),
                        )
                    });
                    Some(((weight, at), declared(r.body, property)?))
                })
                .max_by_key(|r| r.0)
                .map(|r| r.1)
        })
        .or_else(|| n.attribute(property).map(str::to_string))
        .filter(|v| v != "inherit")
}

/// (declaring element, value) as inherited by `n`.
fn inherited<'a, 'i>(
    n: Node<'a, 'i>,
    rules: &[Rule],
    property: &str,
) -> Option<(Node<'a, 'i>, String)> {
    n.ancestors()
        .filter(Node::is_element)
        .find_map(|a| own(a, rules, property).map(|v| (a, v)))
}

fn painted(n: Node, rules: &[Rule]) -> bool {
    let value = |p: &str| inherited(n, rules, p).map(|v| v.1);
    value("visibility").as_deref() != Some("hidden")
        && (value("fill").as_deref() != Some("none")
            || value("stroke").is_some_and(|s| s != "none"))
}

fn names(stack: &str) -> Vec<String> {
    stack
        .split(',')
        .map(|f| f.trim().trim_matches(['\'', '"']).trim().to_string())
        .filter(|f| !f.is_empty())
        .collect()
}

/// The family that was asked for and will not be drawn, if `stack` has one.
fn absent<'a>(stack: &'a [String], installed: &HashSet<String>) -> Option<&'a str> {
    let generic = |f: &str| GENERIC.contains(&f.to_lowercase().as_str());
    let has = |f: &str| installed.contains(&f.to_lowercase());
    let first = stack.first()?;
    // a later family named on purpose and installed is what the author settled for
    let settled = generic(first) || stack.iter().any(|f| !generic(f) && has(f));
    (!settled).then_some(first.as_str())
}

/// What fontconfig makes of the stack, asked through the `fc-match` next to `fc-list`.
fn substitute(fc_list: &Path, stack: &[String]) -> Option<String> {
    fc_match(fc_list, stack, "", false).map(|s| s.lines().next().unwrap_or("").to_string())
}

/// Every family fontconfig would try for the stack in order, then the rest of the system's.
fn order(fc_list: &Path, stack: &[String], weight: u32, style: &str) -> Option<Vec<String>> {
    let slant = match style {
        "italic" => 100,
        "oblique" => 110,
        _ => 0,
    };
    let extra = format!(":weight={}:slant={slant}", fonts::fc_weight(weight));
    let out = fc_match(fc_list, stack, &extra, true)?;
    let mut families: Vec<String> = Vec::new();
    for l in out.lines().filter(|l| !l.is_empty()) {
        if !families.iter().any(|f| f == l) {
            families.push(l.to_string());
        }
    }
    Some(families)
}

fn fc_match(fc_list: &Path, stack: &[String], extra: &str, sorted: bool) -> Option<String> {
    // sumi's own `sumi-fc-list` has `sumi-fc-match` beside it; a real `fc-list` has `fc-match`.
    let own = fc_list
        .file_stem()
        .is_some_and(|s| s.eq_ignore_ascii_case("sumi-fc-list"));
    let binary = fc_list.with_file_name(if own { "sumi-fc-match" } else { "fc-match" });
    if !binary.is_absolute() {
        return None;
    }
    // the names come from the document: escape what fontconfig's pattern syntax would read
    let pattern: Vec<String> = stack
        .iter()
        .map(|f| {
            let mut out = String::new();
            for c in f.chars().filter(|c| !c.is_control()).take(100) {
                if matches!(c, '\\' | '-' | ':' | ',') {
                    out.push('\\');
                }
                out.push(c);
            }
            out
        })
        .take(8)
        .collect();
    let mut cmd = Command::new(binary);
    cmd.args(["--format", "%{family[0]}\n"])
        .args(sorted.then_some("-s"))
        .args(["--", &format!("{}{extra}", pattern.join(","))])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = sys::spawn(&mut cmd, sys::Spawn::default()).ok()?;
    // read while it runs: a long listing would fill the pipe
    let stdout = child.stdout.take()?;
    let limit = if sorted { 200_000 } else { 200 };
    let reader = std::thread::spawn(move || {
        let mut out = String::new();
        stdout
            .take(limit)
            .read_to_string(&mut out)
            .ok()
            .map(|_| out)
    });
    let until = Instant::now() + MATCH_TIMEOUT;
    while child.try_wait().ok()?.is_none() {
        if Instant::now() > until {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let out = reader.join().ok()??;
    (!out.is_empty()).then_some(out)
}

struct Where<'a, 'i> {
    from: Node<'a, 'i>,
    text: Node<'a, 'i>,
    e: Node<'a, 'i>,
    stack: &'a [String],
}

fn weight_of(value: Option<String>) -> u32 {
    match value.as_deref().map(str::trim) {
        Some("bold" | "bolder") => 700,
        Some("lighter") => 300,
        Some(v) => v
            .parse::<f64>()
            .map_or(400, |w| w.clamp(1.0, 1000.0) as u32),
        None => 400,
    }
}

/// Characters of the element's own text that its family does not have and a font outside the
/// stack draws: when the author listed a later family that has them, or a generic family to
/// fall back on, they asked for it and nothing is said.
fn fallback(
    b: &mut InkscapeBackend,
    faces: &[fonts::Face],
    installed: &HashSet<String>,
    list: &[Rule],
    at: &mut Where,
    out: &mut Vec<Missing>,
) {
    let generic = |f: &str| GENERIC.contains(&f.to_lowercase().as_str());
    if at.stack.iter().any(|f| generic(f))
        || at.e.ancestors().any(|a| a.tag_name().name() == "defs")
    {
        return;
    }
    let weight = weight_of(inherited(at.e, list, "font-weight").map(|v| v.1));
    let style = match inherited(at.e, list, "font-style").map(|v| v.1).as_deref() {
        Some("italic") => "italic",
        Some("oblique") => "oblique",
        _ => "normal",
    };
    let named: Vec<&String> = at
        .stack
        .iter()
        .filter(|f| installed.contains(&f.to_lowercase()))
        .collect();
    let Some(primary) = named.first() else {
        return;
    };
    let chosen: Vec<&fonts::Face> = named
        .iter()
        .filter_map(|f| fonts::pick(faces, f, weight, style))
        .collect();
    let mut lacking: Vec<char> = Vec::new();
    for t in
        at.e.children()
            .filter(Node::is_text)
            .filter_map(|t| t.text())
    {
        for c in t.chars() {
            let emoji = matches!(c as u32, 0x1f000..=0x1faff);
            if !fonts::ignorable(c)
                && !emoji
                && !lacking.contains(&c)
                && lacking.len() < MAX_GLYPHS
                && !chosen.iter().any(|f| f.has(c))
            {
                lacking.push(c);
            }
        }
    }
    if lacking.is_empty() {
        return;
    }
    let key = (at.stack.to_vec(), weight, style);
    // an answer is kept for the session; a lookup that did not answer is tried again next time
    let order = match b.font_orders.get(&key) {
        Some(o) => o.clone(),
        None => {
            let o = order(&b.env.fc_list_binary, at.stack, weight, style);
            if o.is_some() {
                b.font_orders.insert(key, o.clone());
            }
            o
        }
    };
    let mut drawn = Vec::new();
    for c in lacking {
        let by = order.iter().flatten().find(|f| {
            fonts::pick(faces, f, weight, style).is_some_and(|face| face.has(c))
                && !named.iter().any(|n| n.eq_ignore_ascii_case(f))
        });
        match by {
            // a colour font draws it: `invisible_glyphs` has that
            Some(f) if fonts::pick(faces, f, weight, style).is_some_and(|x| x.color) => {}
            Some(f) => drawn.push((c, Some(f.clone()))),
            // nothing draws it as such: not this warning's business
            None if order.is_some() => {}
            None => drawn.push((c, None)),
        }
    }
    if drawn.is_empty() {
        return;
    }
    let joined = format!("{}|{weight}|{style}", at.stack.join(", "));
    let i = match out.iter().position(|m| m.stack == joined) {
        Some(i) => i,
        None if out.len() < MAX_STACKS => {
            out.push(Missing {
                stack: joined,
                family: (*primary).clone(),
                drawn: None,
                ids: Vec::new(),
                related: HashSet::new(),
                glyphs: Some(Glyphs {
                    weight,
                    style,
                    drawn: Vec::new(),
                }),
            });
            out.len() - 1
        }
        None => return,
    };
    let m = &mut out[i];
    if let Some(g) = &mut m.glyphs {
        for d in drawn {
            if g.drawn.len() < MAX_GLYPHS && !g.drawn.iter().any(|x| x.0 == d.0) {
                g.drawn.push(d);
            }
        }
    }
    let id =
        at.e.ancestors()
            .find_map(|a| a.attribute("id"))
            .or_else(|| at.from.attribute("id"));
    if let Some(id) = id
        && m.ids.len() < MAX_IDS
        && !m.ids.iter().any(|x| x == id)
    {
        m.ids.push(id.to_string());
    }
    m.related.extend(
        at.text
            .ancestors()
            .chain(at.text.descendants().skip(1))
            .filter_map(|a| a.attribute("id"))
            .map(str::to_string),
    );
}

/// Stacks of the drawn text of `doc` that will be substituted. Empty without a font listing.
pub(crate) fn missing(b: &mut InkscapeBackend, doc: &Document) -> Vec<Missing> {
    let sheets: String = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "style")
        .filter_map(|n| n.text())
        .collect::<Vec<_>>()
        .join("\n");
    let mut css = String::with_capacity(sheets.len());
    let mut rest = sheets.as_str();
    while let Some(at) = rest.find("/*") {
        css.push_str(&rest[..at]);
        rest = rest[at + 2..].split_once("*/").map_or("", |r| r.1);
    }
    css.push_str(rest);
    let mentions = css.contains("font")
        || doc.descendants().any(|n| {
            n.attribute("font-family").is_some()
                || n.attribute("style").is_some_and(|s| s.contains("font"))
        });
    if !mentions {
        return Vec::new();
    }
    let Ok(faces) = fonts::installed(b) else {
        return Vec::new();
    };
    let installed: HashSet<String> = faces
        .iter()
        .flat_map(|f| &f.families)
        .map(|f| f.to_lowercase())
        .collect();
    let mut list = Vec::new();
    rules(&css, &mut list);
    let mut out: Vec<Missing> = Vec::new();
    let mut seen = HashSet::new();
    for n in doc.descendants().filter(Node::is_text) {
        let Some(e) = n.parent_element() else {
            continue;
        };
        let text = e
            .ancestors()
            .find(|a| matches!(a.tag_name().name(), "text" | "flowRoot"));
        let Some(text) = text else { continue };
        if n.text().is_none_or(|t| t.trim().is_empty())
            || matches!(e.tag_name().name(), "title" | "desc")
            || !seen.insert(e.id())
            || hidden(&e)
        {
            continue;
        }
        let Some((from, stack)) = inherited(e, &list, "font-family") else {
            continue;
        };
        let stack = names(&stack);
        let Some(family) = absent(&stack, &installed) else {
            if painted(e, &list) {
                let mut at = Where {
                    from,
                    text,
                    e,
                    stack: &stack,
                };
                fallback(b, &faces, &installed, &list, &mut at, &mut out);
            }
            continue;
        };
        if !painted(e, &list) {
            continue;
        }
        let joined = stack.join(", ");
        let at = match out.iter().position(|m| m.stack == joined) {
            Some(i) => i,
            None if out.len() < MAX_STACKS => {
                out.push(Missing {
                    family: family.to_string(),
                    stack: joined,
                    drawn: match b.font_matches.get(&stack) {
                        Some(d) => d.clone(),
                        None => {
                            let d = substitute(&b.env.fc_list_binary, &stack);
                            if d.is_some() {
                                b.font_matches.insert(stack.clone(), d.clone());
                            }
                            d
                        }
                    },
                    ids: Vec::new(),
                    related: HashSet::new(),
                    glyphs: None,
                });
                out.len() - 1
            }
            None => continue,
        };
        let m = &mut out[at];
        let id = from.attribute("id").or_else(|| text.attribute("id"));
        if let Some(id) = id
            && m.ids.len() < MAX_IDS
            && !m.ids.iter().any(|i| i == id)
        {
            m.ids.push(id.to_string());
        }
        m.related.extend(
            text.ancestors()
                .chain(text.descendants().skip(1))
                .filter_map(|a| a.attribute("id"))
                .map(str::to_string),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(s: &str) -> Option<String> {
        let installed = ["noto sans", "liberation mono"]
            .map(str::to_string)
            .into_iter()
            .collect();
        absent(&names(s), &installed).map(str::to_string)
    }

    #[test]
    fn only_a_family_that_was_asked_for_and_is_not_drawn_counts() {
        assert_eq!(stack("Inter, sans-serif").as_deref(), Some("Inter"));
        assert_eq!(stack("'Inter'").as_deref(), Some("Inter"));
        for fine in [
            "sans-serif",
            "Sans",
            "noto sans",
            "Inter, 'Noto Sans', serif",
            "monospace, Inter",
        ] {
            assert_eq!(stack(fine), None, "{fine}");
        }
    }

    #[test]
    fn stylesheets_attributes_and_inheritance_decide_the_family() {
        let doc = svgdoc::parse(
            r#"<svg xmlns="http://www.w3.org/2000/svg" font-family="A"><g class="x y" style="font: bold 12px/1.2 B, serif"><text id="t">a</text></g><g id="g"><text class="c">b</text></g></svg>"#,
        )
        .unwrap();
        let mut list = Vec::new();
        rules(
            "g > text.c { font-family: C } @media print { text { font-family: D } } #g .c{font-family:'E'}",
            &mut list,
        );
        let got: Vec<String> = doc
            .descendants()
            .filter(|n| n.tag_name().name() == "text")
            .map(|n| inherited(n, &list, "font-family").unwrap().1)
            .collect();
        assert_eq!(got, ["B, serif", "'E'"]);
    }

    #[cfg_attr(
        not(unix),
        ignore = "Unix only: the stand-in fontconfig tools are shell scripts"
    )]
    #[test]
    fn a_lookup_that_timed_out_is_asked_again_and_then_names_the_font() {
        let dir = tempfile::tempdir().unwrap();
        let script = |name: &str, body: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            path
        };
        let fc_list = script(
            "fc-list",
            "printf 'Arial\\ten\\t80\\t0\\t100\\tFalse\\tTrue\\t20-7e\\n'\n",
        );
        // the first call outlasts the limit, later ones answer
        let seen = dir.path().join("seen");
        script(
            "fc-match",
            &format!(
                "if [ -e '{0}' ]; then echo Arial; else : > '{0}'; sleep 30; fi\n",
                seen.display()
            ),
        );
        let mut env = BackendEnv::new(
            sumi_core::runtime::RuntimeLayout::new(dir.path().join("rt")),
            "t",
        );
        env.fc_list_binary = fc_list;
        let mut b = InkscapeBackend::new(env);
        let doc = svgdoc::parse(
            r#"<svg xmlns="http://www.w3.org/2000/svg"><text id="t" x="1" y="9" font-family="NoSuchFontXyz">Hi</text></svg>"#,
        )
        .unwrap();
        let said = |b: &mut InkscapeBackend| {
            missing(b, &doc)[0].warning(true)["message"]
                .as_str()
                .unwrap()
                .to_string()
        };
        let first = said(&mut b);
        assert!(first.contains("could not be found out"), "{first}");
        let second = said(&mut b);
        assert!(second.contains("drawn with 'Arial'"), "{second}");
    }
}

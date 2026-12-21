//! Reading the SVG text: page size, ids, a small CSS selector engine and the inspect tree.

use roxmltree::{Document, Node, ParsingOptions};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use sumi_core::*;

pub(crate) const INKSCAPE_NS: &str = "http://www.inkscape.org/namespaces/inkscape";

/// The parser and everything after it recurse per level: deeper documents overflow the stack.
pub(crate) const MAX_DEPTH: usize = 500;

/// An upper bound of the element nesting, found without recursion.
pub(crate) fn depth_bound(text: &str) -> usize {
    let b = text.as_bytes();
    let (mut at, mut depth, mut max) = (0, 0usize, 0usize);
    let mut first_element = None;
    let past = |from: usize, end: &str| {
        text[from..]
            .find(end)
            .map_or(b.len(), |i| from + i + end.len())
    };
    while let Some(i) = b[at..].iter().position(|c| *c == b'<') {
        at += i;
        let rest = &b[at..];
        if rest.starts_with(b"<!--") {
            at = past(at + 4, "-->");
        } else if rest.starts_with(b"<![CDATA[") {
            at = past(at + 9, "]]>");
        } else if rest.starts_with(b"<?") {
            at = past(at + 2, "?>");
        } else if rest.starts_with(b"<!") {
            at += 2;
        } else if rest.starts_with(b"</") {
            depth = depth.saturating_sub(1);
            at += 2;
        } else {
            first_element.get_or_insert(at);
            let mut quote = None;
            let end = rest.iter().position(|c| match (quote, *c) {
                (None, b'>') => true,
                (None, q @ (b'"' | b'\'')) => {
                    quote = Some(q);
                    false
                }
                (Some(q), c) if q == c => {
                    quote = None;
                    false
                }
                _ => false,
            });
            max = max.max(depth + 1);
            match end {
                Some(e) if rest[e - 1] == b'/' => at += e + 1,
                Some(e) => {
                    depth += 1;
                    at += e + 1;
                }
                // Not closed (or cut short by an entity's own quotes): what follows still counts.
                None => {
                    depth += 1;
                    at += 1;
                }
            }
        }
    }
    // Entities may hold elements, literally or as character references, and nest ten deep.
    let holds_elements = text.rfind("<!ENTITY").is_some_and(|last| {
        let end = last + super::sanitize::entity_decl_end(&text[last..]);
        first_element.is_some_and(|f| f < end) || text[..end].contains("&#")
    });
    if holds_elements { max * 11 } else { max }
}

pub(crate) fn check_depth(text: &str) -> Result<(), String> {
    match depth_bound(text) {
        d if d > MAX_DEPTH => Err(format!(
            "elements are nested about {d} levels deep; the limit is {MAX_DEPTH}"
        )),
        _ => Ok(()),
    }
}

pub(crate) fn parse(text: &str) -> SumiResult<Document<'_>> {
    check_depth(text).map_err(|e| {
        SumiError::resource(e).with_hint("Remove groups that hold nothing but another group.")
    })?;
    let opts = ParsingOptions {
        allow_dtd: true,
        nodes_limit: 4_000_000,
    };
    let doc = Document::parse_with_options(text, opts).map_err(|e| {
        let refs = super::sanitize::doctype_offences(text);
        if refs.is_empty() {
            SumiError::validation(format!("document is not well-formed XML: {e}"))
        } else {
            super::refused(refs)
        }
    })?;
    if doc.root_element().tag_name().name() != "svg" {
        return Err(SumiError::validation(format!(
            "document root is <{}>, expected <svg>",
            doc.root_element().tag_name().name()
        )));
    }
    Ok(doc)
}

#[derive(Debug, Clone)]
pub(crate) struct Meta {
    pub view_box: [f64; 4],
    pub has_view_box: bool,
    pub width_px: f64,
    pub height_px: f64,
    pub width_attr: Option<String>,
    pub height_attr: Option<String>,
    pub items: u64,
}

impl Meta {
    /// Size in SVG user units (viewBox size when present).
    pub fn user_size(&self) -> (f64, f64) {
        if self.has_view_box {
            (self.view_box[2], self.view_box[3])
        } else {
            (self.width_px, self.height_px)
        }
    }
    /// User units per CSS pixel (x, y).
    pub fn units_per_px(&self) -> (f64, f64) {
        if self.has_view_box && self.width_px > 0.0 && self.height_px > 0.0 {
            (
                self.view_box[2] / self.width_px,
                self.view_box[3] / self.height_px,
            )
        } else {
            (1.0, 1.0)
        }
    }
    pub fn user_origin(&self) -> (f64, f64) {
        if self.has_view_box {
            (self.view_box[0], self.view_box[1])
        } else {
            (0.0, 0.0)
        }
    }
}

pub(crate) fn parse_length(s: &str) -> Option<(f64, String)> {
    let t = s.trim();
    let end = t
        .char_indices()
        .find(|(i, c)| {
            !(c.is_ascii_digit()
                || *c == '.'
                || *c == '+'
                || *c == '-'
                || ((*c == 'e' || *c == 'E')
                    && t[i + 1..]
                        .chars()
                        .next()
                        .is_some_and(|n| n.is_ascii_digit() || n == '-' || n == '+')))
        })
        .map(|(i, _)| i)
        .unwrap_or(t.len());
    let n: f64 = t[..end].parse().ok()?;
    if !n.is_finite() {
        return None;
    }
    Some((n, t[end..].trim().to_ascii_lowercase()))
}

pub(crate) fn unit_to_px(unit: &str) -> Option<f64> {
    Some(match unit {
        "" | "px" => 1.0,
        "mm" => 96.0 / 25.4,
        "cm" => 96.0 / 2.54,
        "q" => 96.0 / 101.6,
        "in" => 96.0,
        "pt" => 96.0 / 72.0,
        "pc" => 16.0,
        "em" => 16.0,
        "ex" => 8.0,
        _ => return None,
    })
}

pub(crate) fn meta(doc: &Document) -> Meta {
    let root = doc.root_element();
    let vb: Option<[f64; 4]> = root.attribute("viewBox").and_then(|v| {
        let nums: Vec<f64> = v
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse().ok())
            .collect();
        (nums.len() == 4 && nums[2] > 0.0 && nums[3] > 0.0)
            .then(|| [nums[0], nums[1], nums[2], nums[3]])
    });
    let dim = |name: &str, fallback: f64| -> f64 {
        root.attribute(name)
            .and_then(parse_length)
            .and_then(|(n, u)| unit_to_px(&u).map(|f| n * f))
            .filter(|v| *v > 0.0)
            .unwrap_or(fallback)
    };
    let (wf, hf) = vb.map(|v| (v[2], v[3])).unwrap_or((100.0, 100.0));
    let width_px = dim("width", wf);
    let height_px = dim("height", hf);
    let items = root.descendants().filter(Node::is_element).count() as u64 - 1;
    Meta {
        view_box: vb.unwrap_or([0.0, 0.0, width_px, height_px]),
        has_view_box: vb.is_some(),
        width_px,
        height_px,
        width_attr: root.attribute("width").map(str::to_string),
        height_attr: root.attribute("height").map(str::to_string),
        items,
    }
}

/// Ids carried by more than one element, with their counts (sorted by id).
pub(crate) fn duplicate_ids(doc: &Document) -> Vec<(String, usize)> {
    let mut counts: std::collections::BTreeMap<&str, usize> = Default::default();
    for id in doc
        .descendants()
        .filter(Node::is_element)
        .filter_map(|n| n.attribute("id"))
    {
        *counts.entry(id).or_default() += 1;
    }
    counts
        .into_iter()
        .filter(|(_, n)| *n > 1)
        .map(|(id, n)| (id.to_string(), n))
        .collect()
}

pub(crate) fn all_ids(doc: &Document) -> HashSet<String> {
    doc.descendants()
        .filter(Node::is_element)
        .filter_map(|n| n.attribute("id").map(str::to_string))
        .collect()
}

pub(crate) fn fmt_num(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

// ---------------------------------------------------------------- id assignment

/// Give every listed element without an id a unique one; returns the new text.
pub(crate) fn assign_ids(text: &str, targets: &[roxmltree::NodeId]) -> SumiResult<String> {
    name_elements(&parse(text)?, targets, "")
}

/// While loading, Inkscape calls the first unnamed rect `rect1` and then renames a later element
/// that really has that id, so commands would reach the wrong one. Names such unnamed elements.
pub(crate) fn shield_ids(text: &str) -> SumiResult<Option<String>> {
    let doc = parse(text)?;
    let taken: HashSet<&str> = doc
        .descendants()
        .filter_map(|n| n.attribute("id"))
        .filter_map(|id| {
            let name = id.trim_end_matches(|c: char| c.is_ascii_digit());
            (name.len() < id.len()).then_some(name)
        })
        .collect();
    let unnamed: Vec<_> = doc
        .descendants()
        .filter(|n| {
            n.is_element() && n.attribute("id").is_none() && taken.contains(n.tag_name().name())
        })
        .map(|n| n.id())
        .collect();
    if unnamed.is_empty() {
        return Ok(None);
    }
    name_elements(&doc, &unnamed, "-").map(Some)
}

fn name_elements(doc: &Document, targets: &[roxmltree::NodeId], joint: &str) -> SumiResult<String> {
    let text = doc.input_text();
    let mut used = all_ids(doc);
    let mut next: HashMap<&str, usize> = HashMap::new();
    let mut inserts: Vec<(usize, String)> = Vec::new();
    for id in targets {
        let node = doc
            .get_node(*id)
            .ok_or_else(|| SumiError::internal("stale node"))?;
        if node.attribute("id").is_some() {
            continue;
        }
        let base = node.tag_name().name();
        let n = next.entry(base).or_insert(1);
        let new = loop {
            let c = format!("{base}{joint}{n}");
            *n += 1;
            if used.insert(c.clone()) {
                break c;
            }
        };
        let start = node.range().start;
        let b = text.as_bytes();
        let mut p = start + 1;
        while p < b.len() && !(b[p].is_ascii_whitespace() || b[p] == b'/' || b[p] == b'>') {
            p += 1;
        }
        inserts.push((p, format!(" id=\"{new}\"")));
    }
    inserts.sort_by_key(|i| std::cmp::Reverse(i.0));
    let mut out = text.to_string();
    for (p, s) in inserts {
        out.insert_str(p, &s);
    }
    Ok(out)
}

/// Paint properties Inkscape's path operations keep only when they are in `style`.
const PRESENTATION: &[&str] = &[
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-opacity",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "opacity",
    "paint-order",
    "color",
];

/// Move presentation attributes (`fill="#c33"`) of the elements with `ids` and their descendants
/// into `style`, which already takes precedence in CSS, so rendering is unchanged. Inkscape's
/// boolean and to-path operations drop presentation attributes but keep `style`. None when
/// nothing needed moving.
#[cfg(test)]
pub(crate) fn presentation_to_style(text: &str, ids: &[String]) -> SumiResult<Option<String>> {
    Ok(presentation_to_style_tracked(text, ids)?.map(|(t, _)| t))
}

/// Moved properties per element id, so [`style_to_presentation`] can put them back.
pub(crate) type Moved = Vec<(String, Vec<String>)>;

pub(crate) fn presentation_to_style_tracked(
    text: &str,
    ids: &[String],
) -> SumiResult<Option<(String, Moved)>> {
    let doc = parse(text)?;
    let mut moved_by_id: Moved = Vec::new();
    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    for node in doc.descendants().filter(|n| n.is_element()) {
        let in_scope = node.ancestors().any(|a| {
            a.attribute("id")
                .is_some_and(|i| ids.iter().any(|x| x == i))
        });
        if !in_scope {
            continue;
        }
        let moved: Vec<_> = node
            .attributes()
            .filter(|a| a.namespace().is_none() && PRESENTATION.contains(&a.name()))
            .collect();
        if moved.is_empty() {
            continue;
        }
        if let Some(id) = node.attribute("id") {
            moved_by_id.push((
                id.to_string(),
                moved.iter().map(|a| a.name().to_string()).collect(),
            ));
        }
        let style_attr = node
            .attributes()
            .find(|a| a.namespace().is_none() && a.name() == "style");
        let existing = style_attr.as_ref().map(|a| a.value()).unwrap_or("");
        let declared: HashSet<String> = existing
            .split(';')
            .filter_map(|d| d.split(':').next())
            .map(|k| k.trim().to_ascii_lowercase())
            .filter(|k| !k.is_empty())
            .collect();
        let mut style = existing.trim().trim_end_matches(';').to_string();
        for a in &moved {
            if !declared.contains(a.name()) {
                if !style.is_empty() {
                    style.push(';');
                }
                style.push_str(&format!("{}:{}", a.name(), a.value()));
            }
        }
        let new_style = format!("style=\"{}\"", super::sanitize::xml_escape(&style));
        match &style_attr {
            Some(sa) => edits.push((sa.range(), new_style)),
            None => edits.push((moved[0].range(), new_style)),
        }
        for (i, a) in moved.iter().enumerate() {
            if style_attr.is_none() && i == 0 {
                continue;
            }
            edits.push((a.range(), String::new()));
        }
    }
    if edits.is_empty() {
        return Ok(None);
    }
    Ok(Some((apply(text, edits), moved_by_id)))
}

fn apply(text: &str, mut edits: Vec<(std::ops::Range<usize>, String)>) -> String {
    edits.sort_by_key(|e| std::cmp::Reverse(e.0.start));
    let mut out = text.to_string();
    for (r, t) in edits {
        out.replace_range(r, &t);
    }
    out
}

/// Undo [`presentation_to_style_tracked`] on the elements that still carry those ids (Inkscape's
/// results keep the bottom operand's id): the moved properties become attributes again, so a
/// later `setAttribute("fill", ...)` still takes effect.
pub(crate) fn style_to_presentation(text: &str, moved: &Moved) -> SumiResult<String> {
    let doc = parse(text)?;
    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    for node in doc.descendants().filter(|n| n.is_element()) {
        let Some(id) = node.attribute("id") else {
            continue;
        };
        let Some((_, props)) = moved.iter().find(|(i, _)| i == id) else {
            continue;
        };
        let Some(sa) = node
            .attributes()
            .find(|a| a.namespace().is_none() && a.name() == "style")
        else {
            continue;
        };
        let mut keep: Vec<String> = Vec::new();
        let mut back: Vec<(String, String)> = Vec::new();
        for decl in sa
            .value()
            .split(';')
            .map(str::trim)
            .filter(|d| !d.is_empty())
        {
            let (k, v) = decl.split_once(':').unwrap_or((decl, ""));
            let k = k.trim();
            if props.iter().any(|p| p == k) && node.attribute(k).is_none() {
                back.push((k.to_string(), v.trim().to_string()));
            } else {
                keep.push(decl.to_string());
            }
        }
        if back.is_empty() {
            continue;
        }
        let mut rep: Vec<String> = back
            .iter()
            .map(|(k, v)| format!("{k}=\"{}\"", super::sanitize::xml_escape(v)))
            .collect();
        if !keep.is_empty() {
            rep.push(format!(
                "style=\"{}\"",
                super::sanitize::xml_escape(&keep.join(";"))
            ));
        }
        edits.push((sa.range(), rep.join(" ")));
    }
    Ok(if edits.is_empty() {
        text.to_string()
    } else {
        apply(text, edits)
    })
}

/// Declarations Inkscape's stroke-to-path writes that only restate a default. The second field
/// says whether the property is inherited, so an ancestor's value would make it matter.
const OUTLINE_NOISE: &[(&str, &str, bool)] = &[
    ("baseline-shift", "baseline", false),
    ("display", "inline", false),
    ("overflow", "visible", false),
    ("vector-effect", "none", false),
    ("enable-background", "accumulate", false),
    ("stop-color", "#000000", false),
    ("stop-opacity", "1", false),
    ("opacity", "1", false),
    ("fill-opacity", "1", true),
    ("stroke-opacity", "1", true),
    ("stroke", "none", true),
];

fn declarations(node: &Node) -> Vec<(String, String)> {
    node.attribute("style")
        .unwrap_or("")
        .split(';')
        .filter_map(|d| d.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

fn sets(node: &Node, property: &str) -> bool {
    node.attribute(property).is_some() || declarations(node).iter().any(|d| d.0 == property)
}

/// Clean the styles of stroke-to-path results (the subtrees of `ids`): drop default-valued
/// declarations and state the fill where only the initial value paints the outline. Elements
/// under `as_attributes` ids were painted with attributes, so get their paint back that way.
pub(crate) fn tidy_outlines(
    text: &str,
    ids: &[String],
    as_attributes: &[&str],
) -> SumiResult<String> {
    let doc = parse(text)?;
    let listed = |n: &Node, set: &[&str]| n.attribute("id").is_some_and(|i| set.contains(&i));
    let targets: Vec<&str> = ids.iter().map(String::as_str).collect();
    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    for node in doc.descendants().filter(Node::is_element) {
        if !node.ancestors().any(|a| listed(&a, &targets)) {
            continue;
        }
        let inherited = |p: &str| node.ancestors().skip(1).any(|a| sets(&a, p));
        let mut style = declarations(&node);
        style.retain(|(k, v)| {
            !OUTLINE_NOISE
                .iter()
                .any(|(n, d, inherits)| k == n && v == d && !(*inherits && inherited(k)))
        });
        if node.tag_name().name() == "path" && !sets(&node, "fill") && !inherited("fill") {
            style.push(("fill".into(), "#000000".into()));
        }
        let mut attrs = Vec::new();
        if node.ancestors().any(|a| listed(&a, as_attributes)) {
            style.retain(|(k, v)| {
                let paint =
                    PRESENTATION.contains(&k.as_str()) && node.attribute(k.as_str()).is_none();
                if paint {
                    attrs.push(format!("{k}=\"{}\"", super::sanitize::xml_escape(v)));
                }
                !paint
            });
        }
        if !style.is_empty() {
            let joined: Vec<String> = style.iter().map(|(k, v)| format!("{k}:{v}")).collect();
            attrs.push(format!(
                "style=\"{}\"",
                super::sanitize::xml_escape(&joined.join(";"))
            ));
        }
        let new = attrs.join(" ");
        match node
            .attributes()
            .find(|a| a.namespace().is_none() && a.name() == "style")
        {
            Some(a) if text[a.range()] != new => edits.push((a.range(), new)),
            None if !new.is_empty() => {
                let start = node.range().start;
                let name = text[start..]
                    .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
                    .unwrap_or(0);
                edits.push((start + name..start + name, format!(" {new}")));
            }
            _ => {}
        }
    }
    Ok(apply(text, edits))
}

// ---------------------------------------------------------------- selectors

#[derive(Debug, Clone)]
enum AttrOp {
    Exists,
    Eq(String),
    Word(String),
    Dash(String),
    Prefix(String),
    Suffix(String),
    Substr(String),
}

#[derive(Debug, Clone, Default)]
struct Compound {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    attrs: Vec<(String, AttrOp)>,
    first_child: bool,
    last_child: bool,
    not: Vec<Compound>,
}

#[derive(Debug, Clone, Copy)]
enum Comb {
    Descendant,
    Child,
    Adjacent,
    Sibling,
}

#[derive(Debug, Clone)]
pub(crate) struct Selector {
    parts: Vec<(Comb, Compound)>,
}

impl Selector {
    pub(crate) fn matches(&self, node: &Node) -> bool {
        match_at(&self.parts, self.parts.len() - 1, node)
    }

    /// CSS specificity: ids, classes and the like, element names.
    pub(crate) fn specificity(&self) -> (usize, usize, usize) {
        fn of(c: &Compound) -> (usize, usize, usize) {
            let inner = c.not.iter().map(of).max().unwrap_or_default();
            (
                c.id.iter().count() + inner.0,
                c.classes.len()
                    + c.attrs.len()
                    + usize::from(c.first_child)
                    + usize::from(c.last_child)
                    + inner.1,
                c.tag.iter().count() + inner.2,
            )
        }
        self.parts
            .iter()
            .map(|(_, c)| of(c))
            .fold((0, 0, 0), |a, b| (a.0 + b.0, a.1 + b.1, a.2 + b.2))
    }

    /// Depends on the parent or siblings of what it matches.
    pub(crate) fn positional(&self) -> bool {
        self.parts
            .iter()
            .any(|(comb, c)| !matches!(comb, Comb::Descendant) || c.first_child || c.last_child)
    }
}

struct P<'a> {
    s: &'a [char],
    i: usize,
}

impl P<'_> {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }
    fn ident(&mut self) -> Result<String, String> {
        let mut out = String::new();
        while let Some(c) = self.peek() {
            if c == '\\' {
                self.i += 1;
                match self.peek() {
                    Some(n) => {
                        out.push(n);
                        self.i += 1;
                    }
                    None => return Err("dangling backslash".into()),
                }
            } else if c.is_alphanumeric() || c == '-' || c == '_' {
                out.push(c);
                self.i += 1;
            } else {
                break;
            }
        }
        if out.is_empty() {
            Err(format!("expected a name at position {}", self.i))
        } else {
            Ok(out)
        }
    }
    fn ws(&mut self) -> bool {
        let start = self.i;
        while self.peek().is_some_and(char::is_whitespace) {
            self.i += 1;
        }
        self.i > start
    }
    fn compound(&mut self) -> Result<Compound, String> {
        let mut c = Compound::default();
        let mut any = false;
        if self.peek() == Some('*') {
            self.i += 1;
            any = true;
        } else if self
            .peek()
            .is_some_and(|ch| ch.is_alphabetic() || ch == '_' || ch == '\\')
        {
            c.tag = Some(self.ident()?);
            any = true;
        }
        loop {
            match self.peek() {
                Some('#') => {
                    self.i += 1;
                    c.id = Some(self.ident()?);
                }
                Some('.') => {
                    self.i += 1;
                    c.classes.push(self.ident()?);
                }
                Some('[') => {
                    self.i += 1;
                    self.ws();
                    let name = self.ident()?;
                    self.ws();
                    let op = match self.peek() {
                        Some(']') => AttrOp::Exists,
                        Some(first) => {
                            let kind = if first == '=' {
                                self.i += 1;
                                '='
                            } else if matches!(first, '~' | '|' | '^' | '$' | '*')
                                && self.s.get(self.i + 1) == Some(&'=')
                            {
                                self.i += 2;
                                first
                            } else {
                                return Err("bad attribute selector".into());
                            };
                            self.ws();
                            let v = match self.peek() {
                                Some(q @ ('"' | '\'')) => {
                                    self.i += 1;
                                    let mut v = String::new();
                                    while let Some(ch) = self.peek() {
                                        self.i += 1;
                                        if ch == q {
                                            break;
                                        }
                                        v.push(ch);
                                    }
                                    v
                                }
                                _ => self.ident()?,
                            };
                            self.ws();
                            match kind {
                                '=' => AttrOp::Eq(v),
                                '~' => AttrOp::Word(v),
                                '|' => AttrOp::Dash(v),
                                '^' => AttrOp::Prefix(v),
                                '$' => AttrOp::Suffix(v),
                                _ => AttrOp::Substr(v),
                            }
                        }
                        None => return Err("unterminated [".into()),
                    };
                    if self.peek() != Some(']') {
                        return Err("expected ]".into());
                    }
                    self.i += 1;
                    c.attrs.push((name, op));
                }
                Some(':') => {
                    self.i += 1;
                    let name = self.ident()?;
                    match name.as_str() {
                        "first-child" => c.first_child = true,
                        "last-child" => c.last_child = true,
                        "not" => {
                            if self.peek() != Some('(') {
                                return Err(":not needs (...)".into());
                            }
                            self.i += 1;
                            let inner = self.compound()?;
                            if self.peek() != Some(')') {
                                return Err("expected ) after :not(".into());
                            }
                            self.i += 1;
                            c.not.push(inner);
                        }
                        other => return Err(format!("unsupported pseudo-class :{other}")),
                    }
                }
                _ => break,
            }
            any = true;
        }
        if any {
            Ok(c)
        } else {
            Err(format!("unexpected character at position {}", self.i))
        }
    }
}

pub(crate) fn parse_selector(src: &str) -> Result<Vec<Selector>, String> {
    let chars: Vec<char> = src.chars().collect();
    let mut p = P { s: &chars, i: 0 };
    let mut out = Vec::new();
    loop {
        p.ws();
        let mut parts = vec![(Comb::Descendant, p.compound()?)];
        loop {
            let had_ws = p.ws();
            match p.peek() {
                None | Some(',') => break,
                Some('>') | Some('+') | Some('~') => {
                    let comb = match p.peek() {
                        Some('>') => Comb::Child,
                        Some('+') => Comb::Adjacent,
                        _ => Comb::Sibling,
                    };
                    p.i += 1;
                    p.ws();
                    parts.push((comb, p.compound()?));
                }
                Some(_) if had_ws => parts.push((Comb::Descendant, p.compound()?)),
                Some(c) => return Err(format!("unexpected '{c}' at position {}", p.i)),
            }
        }
        out.push(Selector { parts });
        if p.peek() == Some(',') {
            p.i += 1;
            continue;
        }
        break;
    }
    Ok(out)
}

fn attr_value<'a>(node: &Node<'a, '_>, name: &str) -> Option<&'a str> {
    for a in node.attributes() {
        if a.name() == name {
            return Some(a.value());
        }
        if let Some((prefix, local)) = name.split_once(':')
            && a.name() == local
            && let Some(ns) = a.namespace()
            && node.lookup_prefix(ns) == Some(prefix)
        {
            return Some(a.value());
        }
    }
    None
}

fn compound_matches(c: &Compound, node: &Node) -> bool {
    if let Some(t) = &c.tag
        && node.tag_name().name() != t
    {
        return false;
    }
    if let Some(id) = &c.id
        && node.attribute("id") != Some(id.as_str())
    {
        return false;
    }
    if !c.classes.is_empty() {
        let cls = node.attribute("class").unwrap_or("");
        if !c
            .classes
            .iter()
            .all(|k| cls.split_whitespace().any(|w| w == k))
        {
            return false;
        }
    }
    for (name, op) in &c.attrs {
        let Some(v) = attr_value(node, name) else {
            return false;
        };
        let ok = match op {
            AttrOp::Exists => true,
            AttrOp::Eq(x) => v == x,
            AttrOp::Word(x) => v.split_whitespace().any(|w| w == x),
            AttrOp::Dash(x) => v == x || v.starts_with(&format!("{x}-")),
            AttrOp::Prefix(x) => !x.is_empty() && v.starts_with(x.as_str()),
            AttrOp::Suffix(x) => !x.is_empty() && v.ends_with(x.as_str()),
            AttrOp::Substr(x) => !x.is_empty() && v.contains(x.as_str()),
        };
        if !ok {
            return false;
        }
    }
    if c.first_child && prev_element(node).is_some() {
        return false;
    }
    if c.last_child && node.next_siblings().skip(1).any(|n| n.is_element()) {
        return false;
    }
    !c.not.iter().any(|n| compound_matches(n, node))
}

fn prev_element<'a, 'b>(node: &Node<'a, 'b>) -> Option<Node<'a, 'b>> {
    node.prev_siblings().skip(1).find(Node::is_element)
}

fn match_at(parts: &[(Comb, Compound)], idx: usize, node: &Node) -> bool {
    if !compound_matches(&parts[idx].1, node) {
        return false;
    }
    if idx == 0 {
        return true;
    }
    match parts[idx].0 {
        Comb::Child => node
            .parent()
            .filter(Node::is_element)
            .is_some_and(|p| match_at(parts, idx - 1, &p)),
        Comb::Descendant => node
            .ancestors()
            .skip(1)
            .filter(Node::is_element)
            .any(|p| match_at(parts, idx - 1, &p)),
        Comb::Adjacent => prev_element(node).is_some_and(|p| match_at(parts, idx - 1, &p)),
        Comb::Sibling => node
            .prev_siblings()
            .skip(1)
            .filter(Node::is_element)
            .any(|p| match_at(parts, idx - 1, &p)),
    }
}

pub(crate) fn select<'a, 'b>(doc: &'a Document<'b>, sels: &[Selector]) -> Vec<Node<'a, 'b>> {
    doc.descendants()
        .filter(Node::is_element)
        .filter(|n| {
            sels.iter()
                .any(|s| match_at(&s.parts, s.parts.len() - 1, n))
        })
        .collect()
}

// ---------------------------------------------------------------- inspect tree

pub(crate) struct TreeOpts<'a> {
    pub depth: usize,
    pub limit: usize,
    pub root: Option<&'a str>,
}

pub(crate) fn layer_label(node: &Node) -> Option<String> {
    let is_layer = node.attributes().any(|a| {
        a.name() == "groupmode" && a.namespace() == Some(INKSCAPE_NS) && a.value() == "layer"
    });
    if !is_layer {
        return None;
    }
    Some(
        label_of(node)
            .or_else(|| node.attribute("id").map(str::to_string))
            .unwrap_or_default(),
    )
}

fn label_of(node: &Node) -> Option<String> {
    node.attributes()
        .find(|a| a.name() == "label" && a.namespace() == Some(INKSCAPE_NS))
        .map(|a| a.value().to_string())
}

fn enclosing_layer(node: &Node) -> Option<String> {
    node.ancestors()
        .skip(1)
        .filter(Node::is_element)
        .find_map(|a| layer_label(&a))
}

const SKIP: &[&str] = &["namedview", "metadata"];

pub(crate) fn tree(
    doc: &Document,
    opts: &TreeOpts,
    bbox: &dyn Fn(&str) -> Option<Value>,
) -> SumiResult<(Vec<Value>, bool)> {
    let mut budget = opts.limit;
    let mut truncated = false;
    let mut out = Vec::new();
    let starts: Vec<Node> = match opts.root {
        Some(id) => {
            let n = doc
                .descendants()
                .filter(Node::is_element)
                .find(|n| n.attribute("id") == Some(id))
                .ok_or_else(|| SumiError::not_found(format!("no element with id '{id}'")))?;
            vec![n]
        }
        None => doc
            .root_element()
            .children()
            .filter(Node::is_element)
            .collect(),
    };
    for n in starts {
        if budget == 0 {
            truncated = true;
            break;
        }
        if let Some(v) = emit(&n, 0, opts.depth, &mut budget, &mut truncated, bbox) {
            out.push(v);
        }
    }
    Ok((out, truncated))
}

fn emit(
    node: &Node,
    level: usize,
    max_depth: usize,
    budget: &mut usize,
    truncated: &mut bool,
    bbox: &dyn Fn(&str) -> Option<Value>,
) -> Option<Value> {
    let tag = node.tag_name().name();
    if SKIP.contains(&tag) {
        return None;
    }
    if *budget == 0 {
        *truncated = true;
        return None;
    }
    *budget -= 1;
    let id = node.attribute("id");
    let mut v = json!({
        "id": id,
        "tag": tag,
        "bbox": id.and_then(bbox).unwrap_or(Value::Null),
    });
    let obj = v.as_object_mut().unwrap();
    if let Some(l) = label_of(node) {
        obj.insert("label".into(), json!(l));
    }
    if let Some(l) = enclosing_layer(node) {
        obj.insert("layer".into(), json!(l));
    }
    if tag == "text" {
        let text: String = node
            .descendants()
            .filter(Node::is_text)
            .filter_map(|t| t.text())
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !text.is_empty() {
            obj.insert(
                "text".into(),
                json!(text.chars().take(120).collect::<String>()),
            );
        }
        return Some(v);
    }
    let kids: Vec<Node> = node
        .children()
        .filter(Node::is_element)
        .filter(|c| !SKIP.contains(&c.tag_name().name()))
        .collect();
    if !kids.is_empty() {
        if level < max_depth {
            let mut children = Vec::new();
            for k in kids {
                if let Some(c) = emit(&k, level + 1, max_depth, budget, truncated, bbox) {
                    children.push(c);
                }
            }
            obj.insert("children".into(), Value::Array(children));
        } else {
            obj.insert("child_count".into(), json!(kids.len()));
        }
    }
    Some(v)
}

#[cfg(test)]
mod presentation_tests {
    use super::*;

    #[test]
    fn presentation_attributes_move_into_style() {
        let t = r##"<svg xmlns="http://www.w3.org/2000/svg"><rect id="a" fill="#c33" stroke="red" x="1"/><g id="g" opacity="0.5"><circle fill="blue" style="fill:green"/></g><rect id="z" fill="#000"/></svg>"##;
        let out = presentation_to_style(t, &["a".into(), "g".into()])
            .unwrap()
            .unwrap();
        assert!(
            out.contains(r##"<rect id="a" style="fill:#c33;stroke:red"  x="1"/>"##),
            "{out}"
        );
        assert!(out.contains(r##"<g id="g" style="opacity:0.5">"##), "{out}");
        assert!(out.contains(r##"<circle  style="fill:green"/>"##), "{out}");
        assert!(out.contains(r##"<rect id="z" fill="#000"/>"##), "{out}");
        assert!(
            presentation_to_style(&out, &["a".into()])
                .unwrap()
                .is_none()
        );
        let (_, moved) = presentation_to_style_tracked(t, &["a".into(), "g".into()])
            .unwrap()
            .unwrap();
        let back = style_to_presentation(&out, &moved).unwrap();
        assert!(
            back.contains(r##"<rect id="a" fill="#c33" stroke="red"  x="1"/>"##),
            "{back}"
        );
        assert!(back.contains(r##"<g id="g" opacity="0.5">"##), "{back}");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn outline_styles_lose_their_noise() {
        let noise = "baseline-shift:baseline;display:inline;opacity:1;stop-color:#000000";
        let text = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg"><path id="a" style="{noise}"/><g fill="red"><g id="b" style="opacity:1"><path style="{noise}"/><path style="{noise};fill:#000000;fill-opacity:0.5"/></g></g><g stroke="red"><path id="c" style="fill:#f00;stroke:none"/></g><path id="other" style="{noise}"/></svg>"##
        );
        let ids = ["a", "b", "c"].map(String::from);
        let out = tidy_outlines(&text, &ids, &["b"]).unwrap();
        let doc = parse(&out).unwrap();
        let seen: Vec<_> = doc
            .descendants()
            .filter(|n| n.tag_name().name() == "path" || n.attribute("id") == Some("b"))
            .map(|n| {
                (
                    n.attribute("style"),
                    n.attribute("fill"),
                    n.attribute("fill-opacity"),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (Some("fill:#000000"), None, None),
                (None, None, None),
                (None, None, None),
                (None, Some("#000000"), Some("0.5")),
                (Some("fill:#f00;stroke:none"), None, None),
                (Some(noise), None, None),
            ]
        );
    }

    use super::*;

    const DOC: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" width="210mm" height="297mm" viewBox="0 0 210 297"><g id="L1" inkscape:groupmode="layer" inkscape:label="Layer 1"><rect id="a" class="x y" width="1" height="1"/><circle class="x" r="1"/><g><rect/></g></g><text id="t">Hi <tspan>there</tspan></text></svg>"##;

    #[test]
    fn meta_units() {
        let doc = parse(DOC).unwrap();
        let m = meta(&doc);
        assert!((m.width_px - 793.7007).abs() < 0.01);
        assert_eq!(m.user_size(), (210.0, 297.0));
        assert!((m.units_per_px().0 - 0.264583).abs() < 1e-4);
        assert_eq!(m.items, 7);
        let d2 =
            parse(r#"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600"/>"#).unwrap();
        let m2 = meta(&d2);
        assert_eq!(m2.user_size(), (800.0, 600.0));
        assert_eq!(m2.units_per_px(), (1.0, 1.0));
    }

    #[test]
    fn selectors() {
        let doc = parse(DOC).unwrap();
        let q = |s: &str| select(&doc, &parse_selector(s).unwrap()).len();
        assert_eq!(q("rect"), 2);
        assert_eq!(q(".x"), 2);
        assert_eq!(q("rect.x.y"), 1);
        assert_eq!(q("#a"), 1);
        assert_eq!(q("g > rect"), 2);
        assert_eq!(q("g rect"), 2);
        assert_eq!(q("svg > rect"), 0);
        assert_eq!(q(r#"[inkscape\:label="Layer 1"]"#), 1);
        assert_eq!(q("[id]"), 3);
        assert_eq!(q("rect, circle"), 3);
        assert_eq!(q("rect + circle"), 1);
        assert_eq!(q("rect:first-child"), 2);
        assert_eq!(q("g:not([id])"), 1);
        assert!(parse_selector("rect:hover").is_err());
        assert!(parse_selector("").is_err());
        assert!(parse_selector("rect >").is_err());
    }

    #[test]
    fn id_assignment_is_unique_and_splices() {
        let doc = parse(DOC).unwrap();
        let targets: Vec<_> = select(&doc, &parse_selector("rect, circle").unwrap())
            .iter()
            .map(|n| n.id())
            .collect();
        let out = assign_ids(DOC, &targets).unwrap();
        let d2 = parse(&out).unwrap();
        let ids = all_ids(&d2);
        assert!(
            ids.contains("a") && ids.contains("circle1") && ids.contains("rect1"),
            "{out}"
        );
        assert_eq!(ids.len(), 5, "{ids:?}");
    }

    #[test]
    fn tree_shape() {
        let doc = parse(DOC).unwrap();
        let (t, trunc) = tree(
            &doc,
            &TreeOpts {
                depth: 1,
                limit: 100,
                root: None,
            },
            &|_| None,
        )
        .unwrap();
        assert!(!trunc);
        assert_eq!(t[0]["id"], "L1");
        assert_eq!(t[0]["label"], "Layer 1");
        assert_eq!(t[0]["children"][0]["layer"], "Layer 1");
        assert_eq!(t[0]["children"][2]["child_count"], 1);
        assert_eq!(t[1]["text"], "Hi there");
        let (t2, trunc2) = tree(
            &doc,
            &TreeOpts {
                depth: 8,
                limit: 2,
                root: None,
            },
            &|_| None,
        )
        .unwrap();
        assert!(trunc2);
        assert!(t2.len() <= 2);
    }
}

#[cfg(test)]
mod depth_tests {
    use super::*;

    #[test]
    fn deep_documents_are_refused_not_crashed_on() {
        let nest = |n: usize| {
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg">{}<rect/>{}</svg>"#,
                "<g a='>'>".repeat(n),
                "</g>".repeat(n)
            )
        };
        let ok = nest(490);
        // The daemon parses on its main thread.
        std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn(move || assert!(parse(&ok).is_ok()))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(
            parse(&nest(50_000)).unwrap_err().code,
            ErrorCode::ResourceLimit
        );
        assert_eq!(
            depth_bound(
                r#"<?x <a> ?><svg b="/>"><!-- <g><g> --><g/><a><![CDATA[<g><g>]]></a><b c='"'/></svg>"#
            ),
            2
        );
        let names = format!(r#"<!DOCTYPE svg [<!ENTITY a "http://x/">]>{}"#, nest(60));
        assert!(
            parse(&names).is_ok(),
            "entities that only hold text do not count"
        );
        let bomb = format!(
            r#"<!DOCTYPE svg [<!ENTITY a "{0}{1}"><!ENTITY b "{0}&a;{1}">]><svg xmlns="http://www.w3.org/2000/svg">&b;</svg>"#,
            "<g>".repeat(300),
            "</g>".repeat(300)
        );
        assert_eq!(parse(&bomb).unwrap_err().code, ErrorCode::ResourceLimit);
    }
}

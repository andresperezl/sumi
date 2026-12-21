//! `doc.export clean`: rewrite an SVG without editor data, unused ids and excess digits, keeping
//! what it renders. The parsed tree is copied, pruned and printed again.

pub(crate) mod num;

use super::{sanitize, svgdoc};
use num::Grid;
use roxmltree::{Node, NodeType};
use std::collections::{HashMap, HashSet};
use sumi_core::*;

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const MAX_DEPTH: usize = 256;

pub(crate) struct Options {
    pub precision: u8,
    pub keep_ids: bool,
    /// Only the chosen elements were exported: what they do not use goes too.
    pub isolated: bool,
}

struct Attr {
    qname: String,
    /// Namespace URI.
    ns: Option<String>,
    name: String,
    value: String,
}

struct Element {
    qname: String,
    ns: Option<String>,
    name: String,
    /// Declarations made here: (prefix, uri).
    decls: Vec<(Option<String>, String)>,
    attrs: Vec<Attr>,
    children: Vec<Item>,
}

enum Item {
    Element(Element),
    Text(String),
    Pi(String),
}

impl Element {
    fn is_svg(&self) -> bool {
        self.ns.as_deref().is_none_or(|n| n == SVG_NS)
    }
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|a| a.ns.is_none() && a.name == name)
            .map(|a| a.value.as_str())
    }
    fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|c| match c {
            Item::Element(e) => Some(e),
            _ => None,
        })
    }
    fn walk<'a>(&'a self, f: &mut impl FnMut(&'a Element)) {
        f(self);
        for c in self.elements() {
            c.walk(f);
        }
    }
    fn text(&self) -> String {
        self.children
            .iter()
            .filter_map(|c| match c {
                Item::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect()
    }
}

fn is_editor(ns: &str) -> bool {
    ns.contains("inkscape.org/namespaces") || ns.contains("sodipodi")
}

fn read(node: Node, text: &str) -> Element {
    let source = &text[node.range().start + 1..];
    let end = source
        .find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')
        .unwrap_or(source.len());
    let parent: Vec<(Option<&str>, &str)> = node
        .parent_element()
        .map(|p| p.namespaces().map(|n| (n.name(), n.uri())).collect())
        .unwrap_or_default();
    let mut decls: Vec<(Option<String>, String)> = node
        .namespaces()
        .filter(|n| n.name() != Some("xml") && !parent.contains(&(n.name(), n.uri())))
        .map(|n| (n.name().map(str::to_string), n.uri().to_string()))
        .collect();
    // xmlns="" undoes an inherited default namespace
    if node.tag_name().namespace().is_none()
        && parent.iter().any(|(p, u)| p.is_none() && !u.is_empty())
        && !decls.iter().any(|(p, _)| p.is_none())
    {
        decls.push((None, String::new()));
    }
    let attrs = node
        .attributes()
        .map(|a| Attr {
            qname: text[a.range_qname()].to_string(),
            ns: a.namespace().map(str::to_string),
            name: a.name().to_string(),
            value: a.value().to_string(),
        })
        .collect();
    let children = node
        .children()
        .filter_map(|c| match c.node_type() {
            NodeType::Element => Some(Item::Element(read(c, text))),
            NodeType::Text => Some(Item::Text(c.text().unwrap_or("").to_string())),
            NodeType::PI => c.pi().map(|pi| {
                Item::Pi(match pi.value {
                    Some(v) => format!("<?{} {v}?>", pi.target),
                    None => format!("<?{}?>", pi.target),
                })
            }),
            _ => None,
        })
        .collect();
    Element {
        qname: source[..end].to_string(),
        ns: node.tag_name().namespace().map(str::to_string),
        name: node.tag_name().name().to_string(),
        decls,
        attrs,
        children,
    }
}

// ---------------------------------------------------------------- what the document depends on

#[derive(Default)]
struct Facts {
    /// Text of the `<style>` elements, CSS escapes decoded, lower case.
    css: String,
    /// Elements may be looked up by id from code or a stylesheet we cannot see.
    opaque_ids: bool,
    /// Selectors that depend on which siblings and children exist.
    structural_css: bool,
}

fn facts(root: &Element, pis: &[String]) -> Facts {
    let mut f = Facts::default();
    root.walk(&mut |e| {
        if e.name == "style" {
            f.css.push_str(&sanitize::lower_unescaped(&e.text()));
            f.css.push('\n');
        }
        if e.name == "script"
            || e.attrs
                .iter()
                .any(|a| a.ns.is_none() && a.name.starts_with("on"))
        {
            f.opaque_ids = true;
        }
    });
    f.opaque_ids |= f.css.contains("[id")
        || f.css.contains("@import")
        || pis.iter().any(|p| p.starts_with("<?xml-stylesheet"));
    f.structural_css = f.css.contains('~')
        || f.css.contains(":nth")
        || f.css.contains(":first")
        || f.css.contains(":last")
        || f.css.contains(":only")
        || f.css.contains(":empty")
        || f.css.split('{').any(|s| {
            let selector = s.rsplit('}').next().unwrap_or("");
            selector.contains('+')
        });
    f
}

/// Every `#name` (and longer forms of it) in `s`: `url(#a)`, `href="#a"`, `#a.cls { }`.
fn hash_refs(s: &str, out: &mut HashSet<String>) {
    let part = |c: char| c.is_alphanumeric() || !c.is_ascii() || matches!(c, '-' | '_' | '.' | ':');
    for (i, _) in s.match_indices('#') {
        let rest = &s[i + 1..];
        let end = rest.find(|c| !part(c)).unwrap_or(rest.len());
        let run = &rest[..end];
        for (j, c) in run.char_indices() {
            if matches!(c, '.' | ':') {
                out.insert(run[..j].to_string());
            }
        }
        out.insert(run.to_string());
        // ids with unusual characters, as a whole url() or href
        let near = &rest[..rest.floor_char_boundary(256)];
        for close in [")", "\")", "')"] {
            if let Some(k) = near.find(close) {
                out.insert(rest[..k].to_string());
            }
        }
    }
}

fn add_refs(value: &str, out: &mut HashSet<String>) {
    if value.starts_with("data:") {
        return;
    }
    let decoded = if value.contains('\\') {
        super::sanitize::css_unescape(value)
    } else {
        value.to_string()
    };
    hash_refs(&decoded, out);
    if let Some(id) = decoded.trim().strip_prefix('#') {
        out.insert(id.to_string());
    }
    if decoded.contains('%') {
        let bytes = sanitize::percent_decode_bytes(&decoded);
        hash_refs(&String::from_utf8_lossy(&bytes), out);
    }
}

fn references_of(e: &Element, out: &mut HashSet<String>) {
    for a in &e.attrs {
        if matches!(a.name.as_str(), "d" | "points") {
            continue;
        }
        add_refs(&a.value, out);
        match a.name.as_str() {
            "aria-labelledby"
            | "aria-describedby"
            | "aria-controls"
            | "aria-owns"
            | "aria-flowto"
            | "aria-details"
            | "aria-errormessage"
            | "aria-activedescendant" => {
                out.extend(a.value.split_whitespace().map(str::to_string));
            }
            // SMIL syncbase values: `id.click+1s; other.end`
            "begin" | "end" => {
                for part in a.value.split(';') {
                    let part = part.trim();
                    for (i, _) in part.match_indices('.') {
                        out.insert(part[..i].replace('\\', ""));
                    }
                }
            }
            _ => {}
        }
    }
    if e.name == "style" {
        add_refs(&e.text(), out);
    }
}

fn references(root: &Element) -> HashSet<String> {
    let mut out = HashSet::new();
    root.walk(&mut |e| references_of(e, &mut out));
    out
}

fn any_id_referenced(e: &Element, used: &HashSet<String>) -> bool {
    let mut hit = false;
    e.walk(&mut |e| hit |= e.attr("id").is_some_and(|i| used.contains(i)));
    hit
}

// ---------------------------------------------------------------- pruning

/// Inkscape writes the two with slightly different rounding.
fn same_place(origin: &[Option<String>; 2], line: &Element) -> bool {
    ["x", "y"].iter().zip(origin).all(|(k, o)| {
        let number = |v: Option<&str>| v.and_then(num::numbers);
        match (number(o.as_deref()), number(line.attr(k))) {
            (Some(a), Some(b)) => {
                a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 0.01)
            }
            (a, b) => a == b,
        }
    })
}

fn strip_editor_attrs(e: &mut Element, f: &Facts) {
    let css_selects =
        |p: &str| f.css.contains(&format!("{p}:")) || f.css.contains(&format!("{p}|"));
    let keep_attrs = css_selects("inkscape") || css_selects("sodipodi");
    let origin = ["x", "y"].map(|k| e.attr(k).map(str::to_string));
    let mut preceded = false;
    for c in &mut e.children {
        let Item::Element(c) = c else { continue };
        // Inkscape places such a line by its role, not its x/y; only a first line that
        // repeats the text's position is safe without it.
        let needs_role = preceded || !same_place(&origin, c);
        preceded = true;
        if !keep_attrs {
            c.attrs.retain(|a| {
                !a.ns.as_deref().is_some_and(is_editor)
                    || (needs_role && a.name == "role" && a.value == "line")
                    // text layout that Inkscape applies on load
                    || matches!(a.name.as_str(), "linespacing" | "layoutOptions")
            });
        }
        strip_editor_attrs(c, f);
    }
}

fn is_editor_data(e: &Element) -> bool {
    e.ns.as_deref().is_some_and(is_editor) || (e.is_svg() && e.name == "metadata")
}

/// References made by what stays when editor data is removed.
fn references_outside_editor_data(e: &Element, out: &mut HashSet<String>) {
    references_of(e, out);
    for c in e.elements().filter(|c| !is_editor_data(c)) {
        references_outside_editor_data(c, out);
    }
}

fn strip_editor_elements(e: &mut Element, used: &HashSet<String>) {
    e.children.retain(|c| {
        let Item::Element(c) = c else { return true };
        !is_editor_data(c) || any_id_referenced(c, used)
    });
    for c in &mut e.children {
        if let Item::Element(c) = c {
            strip_editor_elements(c, used);
        }
    }
}

fn prune_empty(e: &mut Element, f: &Facts, opts: &Options, used: &HashSet<String>) -> bool {
    let mut changed = false;
    let in_switch = e.name == "switch";
    for c in &mut e.children {
        if let Item::Element(c) = c {
            changed |= prune_empty(c, f, opts, used);
        }
    }
    if f.structural_css || in_switch {
        return changed;
    }
    let before = e.children.len();
    e.children.retain(|c| {
        let Item::Element(c) = c else { return true };
        if !c.is_svg() || !matches!(c.name.as_str(), "g" | "defs") {
            return true;
        }
        let empty = c.children.iter().all(|k| match k {
            Item::Text(t) => t.trim().is_empty(),
            _ => false,
        });
        let id_kept = c
            .attr("id")
            .is_some_and(|i| opts.keep_ids || f.opaque_ids || used.contains(i));
        // a filter paints even without content; ARIA makes an empty group meaningful
        let paints = c.name == "g"
            && (f.css.contains("filter")
                || c.attrs.iter().any(|a| {
                    a.name == "filter" || (a.name == "style" && a.value.contains("filter"))
                }));
        let labelled = c
            .attrs
            .iter()
            .any(|a| a.name == "role" || a.name.starts_with("aria-"));
        !empty || id_kept || paints || labelled
    });
    changed || e.children.len() != before
}

/// Elements that are drawn only where something refers to them, and anything in `defs`.
fn removable(e: &Element, in_defs: bool, isolated: bool) -> bool {
    let name = e.name.as_str();
    let by_reference = matches!(
        name,
        "linearGradient"
            | "radialGradient"
            | "meshgradient"
            | "pattern"
            | "clipPath"
            | "mask"
            | "marker"
            | "filter"
    );
    // symbols and views are a library for others, unless only some elements were exported
    let public = matches!(name, "symbol" | "view");
    // these work without being referred to by id
    let global = matches!(
        name,
        "style" | "script" | "font" | "font-face" | "title" | "desc" | "set"
    ) || name.starts_with("animate");
    e.is_svg()
        && !global
        && if public {
            isolated
        } else {
            in_defs || by_reference
        }
}

/// The removable elements in document order, and what keeps each alive.
#[derive(Default)]
struct Definitions {
    parent: Vec<Option<usize>>,
    /// How many removable elements each contains.
    inside: Vec<usize>,
    refs: Vec<HashSet<String>>,
    /// Which of them (None: none) hold each id.
    ids: HashMap<String, Vec<Option<usize>>>,
    anchored: Vec<usize>,
    root_refs: HashSet<String>,
}

impl Definitions {
    fn collect(&mut self, e: &Element, owner: Option<usize>, opts: &Options) {
        let mut refs = HashSet::new();
        if opts.isolated && e.name == "style" {
            // a selector naming an id does not draw it
            for part in e.text().split('{').skip(1) {
                add_refs(part.split('}').next().unwrap_or(""), &mut refs);
            }
        } else {
            references_of(e, &mut refs);
        }
        match owner {
            Some(n) => self.refs[n].extend(refs),
            None => self.root_refs.extend(refs),
        }
        if let Some(id) = e.attr("id") {
            self.ids.entry(id.to_string()).or_default().push(owner);
        }
        if let Some(n) = owner
            && ((opts.keep_ids && e.attr("id").is_some())
                || matches!(e.name.as_str(), "style" | "script" | "font" | "font-face"))
        {
            self.anchored.push(n);
        }
        let in_defs = e.is_svg() && e.name == "defs";
        for c in e.elements() {
            if removable(c, in_defs, opts.isolated) {
                let n = self.parent.len();
                self.parent.push(owner);
                self.inside.push(0);
                self.refs.push(HashSet::new());
                self.collect(c, Some(n), opts);
                self.inside[n] = self.parent.len() - n - 1;
            } else {
                self.collect(c, owner, opts);
            }
        }
    }

    /// Reachability from what is always drawn, so that cycles and chains among the dead go too.
    fn alive(&self) -> Vec<bool> {
        let mut alive = vec![false; self.parent.len()];
        let mut queue: Vec<&str> = self.root_refs.iter().map(String::as_str).collect();
        let mut marked: Vec<usize> = self.anchored.clone();
        loop {
            while let Some(mut n) = marked.pop() {
                while !alive[n] {
                    alive[n] = true;
                    queue.extend(self.refs[n].iter().map(String::as_str));
                    let Some(up) = self.parent[n] else { break };
                    n = up;
                }
            }
            let Some(id) = queue.pop() else { break };
            marked.extend(self.ids.get(id).into_iter().flatten().flatten());
        }
        alive
    }
}

fn sweep(
    e: &mut Element,
    isolated: bool,
    alive: &[bool],
    inside: &[usize],
    at: &mut usize,
) -> bool {
    let in_defs = e.is_svg() && e.name == "defs";
    let mut changed = false;
    e.children.retain_mut(|c| {
        let Item::Element(c) = c else { return true };
        if removable(c, in_defs, isolated) {
            let n = *at;
            *at += 1;
            if !alive[n] {
                *at += inside[n];
                changed = true;
                return false;
            }
        }
        changed |= sweep(c, isolated, alive, inside, at);
        true
    });
    changed
}

fn prune_dead(root: &mut Element, opts: &Options) -> bool {
    let mut d = Definitions::default();
    d.collect(root, None, opts);
    let alive = d.alive();
    sweep(root, opts.isolated, &alive, &d.inside, &mut 0)
}

/// What the document offers a selector.
#[derive(Default)]
struct Names {
    tags: HashSet<String>,
    classes: HashSet<String>,
    ids: HashSet<String>,
}

impl Names {
    /// False only when some part asks for a type, class or id that nothing has.
    fn may_match(&self, selector: &str) -> bool {
        if selector.contains(['(', '[', '"', '\'', '|']) {
            return true;
        }
        selector
            .split(|c: char| c.is_whitespace() || matches!(c, '>' | '+' | '~'))
            .all(|compound| {
                let compound = compound.split(':').next().unwrap_or("");
                let mut kind = ' ';
                let mut rest = compound;
                loop {
                    let end = rest.find(['.', '#']).unwrap_or(rest.len());
                    let name = &rest[..end];
                    let found = name.is_empty()
                        || match kind {
                            '.' => self.classes.contains(name),
                            '#' => self.ids.contains(name),
                            _ => name == "*" || self.tags.contains(name),
                        };
                    if !found {
                        return false;
                    }
                    let Some(next) = rest[end..].chars().next() else {
                        return true;
                    };
                    kind = next;
                    rest = &rest[end + 1..];
                }
            })
    }
}

/// `css` without the rules that cannot match; None to leave it as written.
fn used_rules(css: &str, names: &Names) -> Option<String> {
    let mut plain = String::new();
    let mut rest = css;
    while let Some(at) = rest.find("/*") {
        plain.push_str(&rest[..at]);
        rest = rest[at + 2..].split_once("*/")?.1;
    }
    plain.push_str(rest);
    if plain.contains(['@', '\\']) {
        return None;
    }
    let mut out = String::new();
    let mut dropped = false;
    let mut rest = plain.as_str();
    while !rest.trim().is_empty() {
        let (prelude, after) = rest.split_once('{')?;
        let (body, after) = after.split_once('}')?;
        // braces inside strings or nested blocks would cut this wrongly
        if body.contains('{') || body.matches('"').count() % 2 != 0 {
            return None;
        }
        if prelude.split(',').any(|s| names.may_match(s.trim())) {
            out.push_str(prelude);
            out.push('{');
            out.push_str(body);
            out.push('}');
        } else {
            dropped = true;
        }
        rest = after;
    }
    dropped.then(|| out.trim().to_string())
}

fn prune_css(root: &mut Element) -> bool {
    let mut names = Names::default();
    root.walk(&mut |e| {
        names.tags.insert(e.name.clone());
        if let Some(c) = e.attr("class") {
            names
                .classes
                .extend(c.split_whitespace().map(str::to_string));
        }
        if let Some(i) = e.attr("id") {
            names.ids.insert(i.to_string());
        }
    });
    fn walk(e: &mut Element, names: &Names) -> bool {
        let mut changed = false;
        e.children.retain_mut(|c| {
            let Item::Element(c) = c else { return true };
            if c.name != "style" {
                changed |= walk(c, names);
                return true;
            }
            let Some(css) = used_rules(&c.text(), names) else {
                return true;
            };
            changed = true;
            let keep = !css.is_empty();
            c.children = vec![Item::Text(css)];
            keep
        });
        changed
    }
    walk(root, &names)
}

fn strip_ids(e: &mut Element, used: &HashSet<String>) {
    // symbols and views exist to be referenced, often from other files
    let public = matches!(e.name.as_str(), "symbol" | "view");
    if !public {
        e.attrs
            .retain(|a| !(a.ns.is_none() && a.name == "id" && !used.contains(&a.value)));
    }
    for c in &mut e.children {
        if let Item::Element(c) = c {
            strip_ids(c, used);
        }
    }
}

// ---------------------------------------------------------------- how much elements are magnified

struct Scales {
    /// Largest scale at which a referenced element is drawn.
    by_id: HashMap<String, f64>,
    canvas: f64,
}

fn view_box_side(e: &Element) -> Option<f64> {
    let v = num::numbers(e.attr("viewBox")?)?;
    (v.len() == 4 && v[2] > 0.0 && v[3] > 0.0).then(|| v[2].max(v[3]))
}

impl Scales {
    /// (scale of the parent space, scale of the element's own coordinates)
    fn of(&self, e: &Element, parent: f64, root: bool) -> (f64, f64) {
        let outer = e
            .attr("id")
            .and_then(|i| self.by_id.get(i))
            .map_or(parent, |s| s.max(parent));
        let mut s = outer;
        for name in ["transform", "gradientTransform", "patternTransform"] {
            if let Some(v) = e.attr(name) {
                s *= num::parse_transform(v).map_or(1000.0, |t| num::stretch(&t));
            }
        }
        if !root && let Some(side) = view_box_side(e) {
            s *= (self.canvas / side).max(1.0);
        }
        let units = |name: &str| e.attr(name) == Some("objectBoundingBox");
        match e.name.as_str() {
            // coordinates are fractions of a bounding box of unknown size
            "clipPath" if units("clipPathUnits") => s *= 1000.0,
            "mask" if units("maskContentUnits") => s *= 1000.0,
            "pattern" if units("patternContentUnits") => s *= 1000.0,
            "filter" => s *= 1000.0,
            "marker" if e.attr("markerUnits") != Some("userSpaceOnUse") => s *= 10.0,
            _ => {}
        }
        (outer, s.clamp(1e-6, 1e9))
    }

    fn collect(&mut self, e: &Element, parent: f64, root: bool) {
        let (_, s) = self.of(e, parent, root);
        let mut refs = HashSet::new();
        references_of(e, &mut refs);
        for r in refs {
            let slot = self.by_id.entry(r).or_insert(0.0);
            *slot = slot.max(s);
        }
        for c in e.elements() {
            self.collect(c, s, false);
        }
    }
}

// ---------------------------------------------------------------- noise filters

/// Turbulence and displacement noise comes out differently when the shape under it moves at all,
/// so what such a filter draws keeps its numbers.
#[derive(Default)]
struct Noise {
    filters: HashSet<String>,
    /// A stylesheet applies filters, so any element may be one of them.
    anywhere: bool,
    /// Ids instantiated by filtered `use` elements.
    reused: HashSet<String>,
}

impl Noise {
    fn find(root: &Element, f: &Facts) -> Self {
        let mut filters = HashSet::new();
        // filters can take their primitives from another through href
        for _ in 0..3 {
            root.walk(&mut |e| {
                let inherits = e.attrs.iter().any(|a| {
                    a.name == "href"
                        && a.value
                            .strip_prefix('#')
                            .is_some_and(|i| filters.contains(i))
                });
                if e.name == "filter"
                    && (inherits || e.elements().any(|c| c.name == "feTurbulence"))
                    && let Some(id) = e.attr("id")
                {
                    filters.insert(id.to_string());
                }
            });
        }
        let anywhere = !filters.is_empty() && f.css.contains("filter");
        let mut noise = Noise {
            filters,
            anywhere,
            reused: HashSet::new(),
        };
        // what a filtered `use` instantiates is filtered too
        for _ in 0..3 {
            let mut reused = HashSet::new();
            root.walk(&mut |e| {
                if noise.covers(e) {
                    e.walk(&mut |k| {
                        if k.name == "use" {
                            references_of(k, &mut reused);
                        }
                    });
                }
            });
            noise.reused = reused;
        }
        noise
    }

    fn covers(&self, e: &Element) -> bool {
        let mut refs = HashSet::new();
        for a in &e.attrs {
            if matches!(a.name.as_str(), "filter" | "style") {
                add_refs(&a.value, &mut refs);
            }
        }
        self.anywhere
            || !refs.is_disjoint(&self.filters)
            || e.attr("id").is_some_and(|i| self.reused.contains(i))
    }

    /// Whether `e` or anything inside it is drawn through such a filter.
    fn within(&self, e: &Element) -> bool {
        !self.filters.is_empty() && (self.covers(e) || e.elements().any(|c| self.within(c)))
    }
}

// ---------------------------------------------------------------- numbers

/// Attributes that are a length in user units, or a list of them.
const POSITION: &[&str] = &[
    "x",
    "y",
    "width",
    "height",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "x1",
    "y1",
    "x2",
    "y2",
    "fx",
    "fy",
    "fr",
    "dx",
    "dy",
    "stroke-width",
    "stroke-dasharray",
    "stroke-dashoffset",
];
/// Rounding these to zero would make something vanish.
const SIZE: &[&str] = &[
    "width",
    "height",
    "r",
    "rx",
    "ry",
    "stroke-width",
    "stroke-dasharray",
];
const FACTOR: &[&str] = &[
    "offset",
    "opacity",
    "fill-opacity",
    "stroke-opacity",
    "stop-opacity",
    "flood-opacity",
    "rotate",
];

fn units(s: &str) -> Option<(f64, &str)> {
    let at = ["%", "px", "pt", "pc", "mm", "cm", "in", "em", "ex"]
        .iter()
        .find(|u| s.ends_with(*u))
        .map_or(s.len(), |u| s.len() - u.len());
    let v = num::numbers(&s[..at])?;
    (v.len() == 1 && !s[..at].contains(',')).then(|| (v[0], &s[at..]))
}

/// A list of lengths; `grid` is None for factors, which keep significant digits.
fn lengths(value: &str, grid: Option<Grid>, size: bool, digits: usize) -> Option<String> {
    let tokens: Vec<&str> = value
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return None;
    }
    let out: Option<Vec<String>> = tokens
        .iter()
        .map(|t| {
            let (v, unit) = units(t)?;
            let n = match grid {
                Some(g) if unit.is_empty() || unit == "px" => {
                    let n = g.fmt(v)?;
                    if size && n == "0" && v != 0.0 {
                        num::sig(v, digits)?
                    } else {
                        n
                    }
                }
                _ => num::sig(v, digits)?,
            };
            Some(format!("{n}{unit}"))
        })
        .collect();
    Some(out?.join(" "))
}

fn round(e: &mut Element, scales: &Scales, opts: &Options, noise: &Noise, parent: f64, root: bool) {
    let (outer, own) = scales.of(e, parent, root);
    let precision = usize::from(opts.precision);
    let digits = precision + 4;
    // one more decimal for every factor of ten beyond a doubling
    let grid = |s: f64| Grid::new(precision + ((s / 2.0).log10() - 1e-3).ceil().max(0.0) as usize);
    // foreign content and SVG fonts have their own coordinate systems
    // filter regions set the pixel grid the effect is computed on
    if !e.is_svg()
        || matches!(e.name.as_str(), "foreignObject" | "font" | "filter")
        || noise.covers(e)
    {
        return;
    }
    let moves_noise = noise.within(e);
    // bounding-box fractions and filter parameters are not positions
    let fractional = matches!(
        e.name.as_str(),
        "linearGradient" | "radialGradient" | "pattern" | "mask" | "marker"
    );
    let geometry = !matches!(e.name.as_str(), "style" | "script");
    for a in &mut e.attrs {
        if a.ns.is_some() || !geometry {
            continue;
        }
        let name = a.name.as_str();
        if moves_noise && a.name == "transform" {
            continue;
        }
        let new = if root && matches!(name, "x" | "y" | "width" | "height" | "viewBox") {
            Some(
                a.value
                    .split_whitespace()
                    .map(|t| {
                        let at = t
                            .find(|c: char| {
                                !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | ','))
                            })
                            .unwrap_or(t.len());
                        let n: Vec<String> = t[..at].split(',').map(num::trim_zeros).collect();
                        format!("{}{}", n.join(","), &t[at..])
                    })
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        } else if name == "d" {
            num::path(&a.value, grid(own), digits)
        } else if name == "points" {
            num::points(&a.value, grid(own))
        } else if matches!(name, "transform" | "gradientTransform" | "patternTransform") {
            num::parse_transform(&a.value).and_then(|t| num::transform(&t, grid(outer), digits))
        } else if FACTOR.contains(&name) {
            lengths(&a.value, None, false, digits)
        } else if POSITION.contains(&name) {
            let g = (!fractional).then(|| grid(own));
            lengths(&a.value, g, SIZE.contains(&name), digits)
        } else {
            None
        };
        if let Some(n) = new {
            a.value = n;
        }
    }
    for c in &mut e.children {
        if let Item::Element(c) = c {
            round(c, scales, opts, noise, own, false);
        }
    }
}

// ---------------------------------------------------------------- printing

fn escape(s: &str, attr: bool, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' if !attr => out.push_str("&gt;"),
            '"' if attr => out.push_str("&quot;"),
            '\t' if attr => out.push_str("&#9;"),
            '\n' if attr => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
}

/// Declarations that may go once nothing is written with their prefix.
fn droppable(uri: &str) -> bool {
    is_editor(uri)
        || [
            SVG_NS,
            "http://www.w3.org/1999/xlink",
            "http://purl.org/dc/elements/1.1/",
            "http://creativecommons.org/ns#",
            "http://web.resource.org/cc/",
            "http://www.w3.org/1999/02/22-rdf-syntax-ns#",
        ]
        .contains(&uri)
}

fn prefix_used(root: &Element, prefix: &str) -> bool {
    let tag = format!("{prefix}:");
    let mut used = false;
    root.walk(&mut |e| {
        used |= e.qname.starts_with(&tag)
            || e.attrs
                .iter()
                .any(|a| a.qname.starts_with(&tag) || a.value.starts_with(&tag))
            || (e.name == "style" && e.text().contains(&format!("{prefix}|")));
    });
    used
}

fn print(e: &Element, root: &Element, preserve: bool, out: &mut String) {
    out.push('<');
    out.push_str(&e.qname);
    for (prefix, uri) in &e.decls {
        match prefix {
            Some(p) if droppable(uri) && !prefix_used(root, p) => continue,
            Some(p) => out.push_str(&format!(" xmlns:{p}=\"")),
            None => out.push_str(" xmlns=\""),
        }
        escape(uri, true, out);
        out.push('"');
    }
    for a in &e.attrs {
        out.push(' ');
        out.push_str(&a.qname);
        out.push_str("=\"");
        escape(&a.value, true, out);
        out.push('"');
    }
    // whitespace is content inside text and foreign elements only
    let preserve = preserve
        || !e.is_svg()
        || matches!(
            e.name.as_str(),
            "text"
                | "tspan"
                | "textPath"
                | "tref"
                | "altGlyph"
                | "title"
                | "desc"
                | "style"
                | "script"
                | "foreignObject"
                | "flowRoot"
                | "flowPara"
                | "flowDiv"
                | "flowSpan"
        );
    let mut body = String::new();
    for c in &e.children {
        match c {
            Item::Element(c) => print(c, root, preserve, &mut body),
            Item::Pi(p) => body.push_str(p),
            Item::Text(t) if !preserve && t.trim().is_empty() => {}
            Item::Text(t)
                if matches!(e.name.as_str(), "style" | "script")
                    && t.contains(['<', '>', '&'])
                    && !t.contains("]]>") =>
            {
                body.push_str(&format!("<![CDATA[{t}]]>"));
            }
            Item::Text(t) => escape(t, false, &mut body),
        }
    }
    if body.is_empty() {
        out.push_str("/>");
    } else {
        out.push('>');
        out.push_str(&body);
        out.push_str("</");
        out.push_str(&e.qname);
        out.push('>');
    }
}

pub(crate) fn clean(text: &str, opts: &Options) -> SumiResult<String> {
    let doc = svgdoc::parse(text)?;
    // the passes below recurse
    if doc
        .descendants()
        .filter(Node::is_element)
        .any(|n| n.ancestors().nth(MAX_DEPTH).is_some())
    {
        return Err(SumiError::validation(format!(
            "elements nest more than {MAX_DEPTH} deep: export without clean"
        )));
    }
    let mut root = read(doc.root_element(), text);
    let pis: Vec<String> = doc
        .root()
        .children()
        .filter_map(|c| c.pi())
        .map(|pi| format!("<?{} {}?>", pi.target, pi.value.unwrap_or("")))
        .collect();
    let f = facts(&root, &pis);

    // editor attributes go first, so what only they referenced does not count
    strip_editor_attrs(&mut root, &f);
    // Inkscape picks its handling of the line roles that stay by the version that wrote them
    let mut roles = false;
    root.walk(&mut |e| {
        roles |= e
            .attrs
            .iter()
            .any(|a| a.name == "role" && a.ns.as_deref().is_some_and(is_editor))
    });
    // Inkscape's plain SVG adds the version, its own SVG does not; it means nothing either way
    root.attrs
        .retain(|a| !(a.ns.is_none() && a.name == "version" && matches!(&*a.value, "1.0" | "1.1")));
    root.attrs.retain(|a| {
        f.css.contains("inkscape:")
            || !a.ns.as_deref().is_some_and(is_editor)
            || (roles && a.name == "version" && a.qname.starts_with("inkscape:"))
    });
    if !f.structural_css {
        let mut used = HashSet::new();
        references_outside_editor_data(&root, &mut used);
        strip_editor_elements(&mut root, &used);
    }
    // dropping an empty element can orphan what it referenced
    loop {
        let mut changed = opts.isolated && !f.opaque_ids && prune_css(&mut root);
        if !f.opaque_ids && !f.structural_css {
            changed |= prune_dead(&mut root, opts);
        }
        let used = references(&root);
        changed |= prune_empty(&mut root, &f, opts, &used);
        if !changed {
            break;
        }
    }
    if !opts.keep_ids && !f.opaque_ids {
        let used = references(&root);
        strip_ids(&mut root, &used);
    }

    let canvas = view_box_side(&root).unwrap_or(1000.0);
    let mut scales = Scales {
        by_id: HashMap::new(),
        canvas,
    };
    let mut start = (10.0 / canvas).max(1.0);
    if f.css.contains("transform") {
        start *= 100.0;
    }
    // references chain (use -> symbol -> gradient)
    for _ in 0..4 {
        scales.collect(&root, start, true);
    }
    let noise = Noise::find(&root, &f);
    round(&mut root, &scales, opts, &noise, start, true);

    let mut out = String::with_capacity(text.len());
    for p in pis {
        out.push_str(&p);
        out.push('\n');
    }
    print(&root, &root, false, &mut out);
    out.push('\n');
    Ok(out)
}

#[cfg(test)]
mod tests;

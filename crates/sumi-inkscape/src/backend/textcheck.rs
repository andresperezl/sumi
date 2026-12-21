//! Text that Inkscape silently fails to draw. Both checks ask Inkscape itself about a scratch copy
//! of the document, converted to paths:
//! - a cluster whose probe leaves no outline (a colour-bitmap emoji) is invisible;
//! - flowed text whose outlines reach beyond its live bounding box has hidden overflow.
//!
//! A third uses the live boxes alone: text running past the edge of every page it reaches.

use super::fontcheck::{self, Missing};
use super::ops::{PxBox, parse_query_all};
use super::*;
use roxmltree::Node;
use std::collections::{HashSet, VecDeque};

const MAX_PROBES: usize = 200;
/// CSS px; a hidden line adds at least a good part of the font size.
const SLACK: f64 = 0.75;
const PROBE: &str = "sumiprobe";

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Purpose {
    /// PNG and preview.
    Render,
    /// PDF, EPS and PS with live text: colour glyphs are drawn.
    Vector,
    /// Text converted to paths.
    Outline,
}

#[derive(Clone)]
struct Element {
    id: Option<String>,
    /// First words, to point at an element without an id.
    excerpt: String,
    /// Ids of the element, its ancestors and its descendants.
    related: Vec<String>,
}

#[derive(Clone, Default)]
pub(crate) struct Findings {
    invisible: Vec<(Element, Vec<String>)>,
    overflow: Vec<Element>,
    /// Text not inside every page its ink reaches, or reaching none.
    off_page: Vec<Placed>,
    /// Page areas: x0, y0, x1, y1 in CSS px.
    pages: Vec<[f64; 4]>,
    /// User units per CSS px.
    units: (f64, f64),
    fonts: Vec<Missing>,
    note: Option<String>,
}

impl Findings {
    fn hit(e: &Element, only: Option<&[String]>) -> bool {
        only.is_none_or(|ids| ids.iter().any(|i| e.related.contains(i)))
    }

    pub(crate) fn overflow_ids(&self, only: Option<&[String]>) -> Vec<String> {
        self.overflow
            .iter()
            .filter(|e| Self::hit(e, only))
            .filter_map(|e| e.id.clone())
            .collect()
    }

    /// Judge text against page `n` alone (1-based): only text reaching into it.
    pub(crate) fn on_page(mut self, n: Option<u32>) -> Findings {
        if let Some(page) = n.and_then(|n| self.pages.get((n as usize).checked_sub(1)?).copied()) {
            self.pages = vec![page];
            self.off_page
                .retain(|t| overlaps(&t.ink, &shrunk(&page, t.slack)));
        }
        self
    }

    /// How text `t` leaves the pages, or None when one page holds it.
    fn beyond(&self, t: &Placed) -> Option<String> {
        if self.pages.iter().any(|p| inside(&t.ink, p, t.slack)) {
            return None;
        }
        let several = self.pages.len() > 1;
        let reached = self
            .pages
            .iter()
            .enumerate()
            .filter(|(_, p)| overlaps(&t.ink, &shrunk(p, t.slack)))
            .max_by(|a, b| shared(&t.ink, a.1).total_cmp(&shared(&t.ink, b.1)));
        let Some((i, p)) = reached else {
            let what = if several { "every page" } else { "the page" };
            return Some(format!("lies wholly outside {what}"));
        };
        let [x0, y0, x1, y1] = corners(&t.ink);
        let (ux, uy) = self.units;
        let runs: Vec<String> = [
            ((p[0] - x0) * ux, p[0] - x0, "left"),
            ((p[1] - y0) * uy, p[1] - y0, "top"),
            ((x1 - p[2]) * ux, x1 - p[2], "right"),
            ((y1 - p[3]) * uy, y1 - p[3], "bottom"),
        ]
        .into_iter()
        .filter(|(_, px, _)| *px > t.slack)
        .map(|(user, _, edge)| {
            format!(
                "{} past the {edge} edge",
                svgdoc::fmt_num((user * 10.0).round() / 10.0)
            )
        })
        .collect();
        let page = if several {
            format!("page {}", i + 1)
        } else {
            "the page".to_string()
        };
        Some(format!("runs {} of {page}", runs.join(" and ")))
    }

    pub(crate) fn warnings(&self, purpose: Purpose, only: Option<&[String]>) -> Vec<Value> {
        let mut out = Vec::new();
        let name = |e: &Element| match &e.id {
            Some(i) => format!("'{i}'"),
            None => format!("without id (\"{}\")", e.excerpt),
        };
        let ids = |es: &[&Element]| es.iter().filter_map(|e| e.id.clone()).collect::<Vec<_>>();
        if purpose != Purpose::Vector {
            let bad: Vec<&(Element, Vec<String>)> = self
                .invisible
                .iter()
                .filter(|(e, _)| Self::hit(e, only))
                .collect();
            if !bad.is_empty() {
                let list: Vec<String> = bad
                    .iter()
                    .map(|(e, c)| format!("text {}: {}", name(e), c.join(" ")))
                    .collect();
                let effect = if purpose == Purpose::Outline {
                    "these characters are lost when converted to paths"
                } else {
                    "these characters are missing from the image (a PDF without text_to_path draws them)"
                };
                out.push(json!({
                    "code": "invisible_glyphs",
                    "ids": ids(&bad.iter().map(|(e, _)| e).collect::<Vec<_>>()),
                    "message": format!("{}. Inkscape cannot draw or outline colour-bitmap glyphs, so {effect} (a live-text PDF ignores fill-opacity on them; only opacity: 0 hides them). Use a font with outline glyphs, or place the emoji as an <image>.", list.join("; ")),
                }));
            }
        }
        let over: Vec<&Element> = self
            .overflow
            .iter()
            .filter(|e| Self::hit(e, only))
            .collect();
        if !over.is_empty() {
            let list: Vec<String> = over.iter().map(|e| format!("text {}", name(e))).collect();
            let effect = if purpose == Purpose::Outline {
                "converting to paths draws the hidden text outside its frame"
            } else {
                "the rest is not drawn"
            };
            out.push(json!({
                "code": "text_overflow",
                "ids": ids(&over),
                "message": format!("{}: more text than the flow region holds; {effect}. Shorten it, lower font-size (svg.fit) or enlarge the shape.", list.join(", ")),
            }));
        }
        // Exports of chosen ids are cropped to them, so the page does not matter there.
        if only.is_none() {
            let found: Vec<(&Placed, String)> = self
                .off_page
                .iter()
                .filter_map(|t| self.beyond(t).map(|d| (t, d)))
                .collect();
            if !found.is_empty() {
                let list: Vec<String> = found
                    .iter()
                    .map(|(t, d)| format!("text {} {d}", name(&t.element)))
                    .collect();
                let hint = if found.iter().any(|(t, _)| t.rtl) {
                    " On a right-to-left line text-anchor follows the text direction: start is its right end and end its left end, so text-anchor: end runs rightwards from x."
                } else {
                    ""
                };
                let off: Vec<&Element> = found.iter().map(|(t, _)| &t.element).collect();
                out.push(json!({
                    "code": "text_off_page",
                    "ids": ids(&off),
                    "message": format!("{}, so a page export or preview cuts it off. Check x, y, width and text-anchor.{hint}", list.join("; ")),
                }));
            }
        }
        out.extend(
            self.fonts
                .iter()
                .filter(|m| m.hit(only))
                .map(|m| m.warning(true)),
        );
        if let Some(n) = &self.note {
            out.push(json!({"code": "text_check_incomplete", "ids": [], "message": n}));
        }
        out
    }
}

// ---------------------------------------------------------------------- static scan

pub(crate) fn hidden(n: &Node) -> bool {
    n.ancestors().any(|a| {
        a.attribute("display") == Some("none")
            || a.attribute("style").is_some_and(|s| {
                s.split(';').any(|d| {
                    d.split_once(':')
                        .is_some_and(|(k, v)| k.trim() == "display" && v.trim() == "none")
                })
            })
    })
}

fn property<'a>(n: &Node<'a, '_>, name: &str) -> Option<&'a str> {
    let styled = n.attribute("style").and_then(|s| {
        s.split(';').rev().find_map(|d| {
            d.split_once(':')
                .filter(|(k, _)| k.trim() == name)
                .map(|(_, v)| v.trim())
        })
    });
    styled.or_else(|| n.attribute(name).map(str::trim))
}

/// Right-to-left with a start or end anchor, where anchors do the opposite of what they do in LTR.
fn rtl_anchored(t: &Node) -> bool {
    let rtl = t.ancestors().find_map(|a| property(&a, "direction")) == Some("rtl");
    let anchor = t
        .ancestors()
        .find_map(|a| property(&a, "text-anchor"))
        .or_else(|| {
            t.descendants()
                .skip(1)
                .find_map(|d| property(&d, "text-anchor"))
        })
        .unwrap_or("start");
    rtl && anchor != "middle"
}

/// Not drawn where it stands: a definition, a clip or a mask.
fn in_definition(n: &Node) -> bool {
    n.ancestors().any(|a| {
        matches!(
            a.tag_name().name(),
            "defs" | "symbol" | "clipPath" | "mask" | "marker" | "pattern"
        )
    })
}

/// Biggest font size in user units in or above `t`: glyphs may overhang their box by part of it.
fn font_size(t: &Node) -> f64 {
    let size = |n: &Node| {
        let (v, unit) = svgdoc::parse_length(property(n, "font-size")?)?;
        match unit.as_str() {
            "%" => Some(v * 0.16),
            u => Some(v * svgdoc::unit_to_px(u)?),
        }
    };
    let own = t.descendants().filter_map(|n| size(&n)).fold(0.0, f64::max);
    let inherited = t.ancestors().skip(1).find_map(|a| size(&a));
    own.max(inherited.unwrap_or(16.0))
}

/// x0, y0, x1, y1 of an x, y, width, height box.
fn corners(b: &[f64; 4]) -> [f64; 4] {
    [b[0], b[1], b[0] + b[2], b[1] + b[3]]
}

fn shrunk(p: &[f64; 4], by: f64) -> [f64; 4] {
    [p[0] + by, p[1] + by, p[2] - by, p[3] - by]
}

/// Whether the box `b` reaches into the area `p` (x0, y0, x1, y1).
fn overlaps(b: &[f64; 4], p: &[f64; 4]) -> bool {
    let [x0, y0, x1, y1] = corners(b);
    x0 < p[2] && p[0] < x1 && y0 < p[3] && p[1] < y1
}

fn inside(b: &[f64; 4], p: &[f64; 4], slack: f64) -> bool {
    let [x0, y0, x1, y1] = corners(b);
    x0 >= p[0] - slack && y0 >= p[1] - slack && x1 <= p[2] + slack && y1 <= p[3] + slack
}

fn shared(b: &[f64; 4], p: &[f64; 4]) -> f64 {
    let [x0, y0, x1, y1] = corners(b);
    (x1.min(p[2]) - x0.max(p[0])).max(0.0) * (y1.min(p[3]) - y0.max(p[1])).max(0.0)
}

fn is_flowed(n: &Node, sheet: bool) -> bool {
    n.tag_name().name() == "flowRoot"
        || sheet
        || n.attribute("shape-inside").is_some()
        || n.attribute("style")
            .is_some_and(|s| s.contains("shape-inside"))
}

/// Characters with the marks, joiners and selectors that render together with them.
pub(crate) fn clusters(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut join = false;
    for c in s.chars() {
        let n = c as u32;
        let extends = matches!(n, 0x200d | 0x20e3 | 0xfe00..=0xfe0f | 0x1f3fb..=0x1f3ff | 0xe0020..=0xe007f | 0x300..=0x36f);
        let flag_pair = matches!(n, 0x1f1e6..=0x1f1ff)
            && out.last().is_some_and(|l| {
                l.chars().count() == 1 && l.chars().all(|c| matches!(c as u32, 0x1f1e6..=0x1f1ff))
            });
        match out.last_mut() {
            Some(last) if extends || join || flag_pair => last.push(c),
            _ => out.push(c.to_string()),
        }
        join = n == 0x200d;
    }
    out
}

pub(crate) struct Colour {
    pub(crate) faces: Option<Arc<Vec<fonts::Face>>>,
    /// The document asks for a colour font by name, so even digits may come from it.
    pub(crate) named: bool,
}

impl Colour {
    fn covers(&self, c: char) -> bool {
        match &self.faces {
            Some(f) => f.iter().any(|f| f.color && f.has(c)),
            None => matches!(c as u32, 0x2300..=0x2bff | 0x1f000..=0x1faff),
        }
    }

    /// Worth probing: only characters some colour font has, and plain ASCII or `©` only in an
    /// emoji sequence.
    pub(crate) fn suspect(&self, cluster: &str) -> bool {
        let sequence = cluster.contains(['\u{fe0f}', '\u{20e3}']);
        cluster.chars().any(|c| {
            !c.is_whitespace() && self.covers(c) && (sequence || self.named || c >= '\u{2000}')
        })
    }
}

const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";
const NOT_COPIED: &[&str] = &[
    "id",
    "x",
    "y",
    "dx",
    "dy",
    "rotate",
    "textLength",
    "lengthAdjust",
    "clip-path",
    "mask",
    "filter",
    "shape-inside",
    "shape-subtract",
    "inline-size",
    "role",
];

/// The font-relevant attributes of `n`, serialized.
fn attrs_of(n: &Node, keep_transform: bool) -> String {
    let mut out = String::new();
    for a in n.attributes() {
        let name = match a.namespace() {
            None => a.name().to_string(),
            Some(XML_NS) => format!("xml:{}", a.name()),
            Some(_) => continue,
        };
        if NOT_COPIED.contains(&name.as_str()) || (name == "transform" && !keep_transform) {
            continue;
        }
        let value = if name == "style" {
            a.value()
                .split(';')
                .filter(|d| {
                    let k = d.split(':').next().unwrap_or("").trim();
                    !NOT_COPIED.contains(&k)
                })
                .collect::<Vec<_>>()
                .join(";")
        } else {
            a.value().to_string()
        };
        out.push_str(&format!(" {name}=\"{}\"", sanitize::xml_escape(&value)));
    }
    out
}

struct Probe {
    /// Attributes of the text element, then of each element down to the characters.
    chain: Vec<String>,
    parent: Option<usize>,
    /// Where the probe goes: right after its text element, so inheritance matches.
    at: usize,
    cluster: String,
    users: Vec<usize>,
}

impl Probe {
    fn xml(&self, id: &str, content: &str) -> String {
        let mut s = format!(
            "<text xmlns=\"http://www.w3.org/2000/svg\" id=\"{id}\"{}>",
            self.chain[0]
        );
        for a in &self.chain[1..] {
            s.push_str(&format!("<tspan{a}>"));
        }
        s.push_str(&sanitize::xml_escape(content));
        s.push_str(&"</tspan>".repeat(self.chain.len() - 1));
        s.push_str("</text>");
        s
    }
}

struct Plan {
    elements: Vec<Element>,
    /// (element index, id in the scratch copy)
    flowed: Vec<(usize, String)>,
    /// (element index, id in the scratch copy, slack in px, right-to-left anchored) of text
    /// drawn in place
    placed: Vec<(usize, String, f64, bool)>,
    pages: Vec<[f64; 4]>,
    units: (f64, f64),
    probes: Vec<Probe>,
    inserts: Vec<(usize, String)>,
    skipped: usize,
}

fn plan(b: &mut InkscapeBackend, text: &str) -> SumiResult<Plan> {
    let doc = svgdoc::parse(text)?;
    let texts: Vec<Node> = doc
        .descendants()
        .filter(|n| n.is_element() && matches!(n.tag_name().name(), "text" | "flowRoot"))
        .filter(|n| !hidden(n))
        .collect();
    let mut p = Plan {
        elements: Vec::new(),
        flowed: Vec::new(),
        placed: Vec::new(),
        pages: Vec::new(),
        units: (1.0, 1.0),
        probes: Vec::new(),
        inserts: Vec::new(),
        skipped: 0,
    };
    if texts.is_empty() {
        return Ok(p);
    }
    let m = svgdoc::meta(&doc);
    p.pages = super::pages::px_areas(&m, text);
    p.units = m.units_per_px();
    let sheet = doc.descendants().any(|n| {
        n.tag_name().name() == "style" && n.text().is_some_and(|t| t.contains("shape-inside"))
    });
    let faces = fonts::installed(b).ok();
    let lower = text.to_lowercase();
    let named = faces.as_ref().is_some_and(|f| {
        f.iter()
            .filter(|f| f.color)
            .flat_map(|f| &f.families)
            .any(|n| lower.contains(&n.to_lowercase()))
    });
    let colour = Colour { faces, named };
    let mut used = svgdoc::all_ids(&doc);
    for t in texts {
        let index = p.elements.len();
        let excerpt: String = t
            .descendants()
            .filter(|n| n.is_text())
            .filter_map(|n| n.text())
            .flat_map(str::split_whitespace)
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(30)
            .collect();
        p.elements.push(Element {
            id: t.attribute("id").map(str::to_string),
            excerpt,
            related: t
                .ancestors()
                .chain(t.descendants().skip(1))
                .filter_map(|n| n.attribute("id").map(str::to_string))
                .collect(),
        });
        let flowed = is_flowed(&t, sheet);
        let placed = !in_definition(&t);
        if flowed || placed {
            let id = match t.attribute("id") {
                Some(i) => i.to_string(),
                None => {
                    let id = (0..)
                        .map(|n| format!("{PROBE}f{n}"))
                        .find(|i| used.insert(i.clone()))
                        .expect("unbounded");
                    let start = t.range().start;
                    let tag = text[start..]
                        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
                        .unwrap_or(0);
                    p.inserts.push((start + tag, format!(" id=\"{id}\"")));
                    id
                }
            };
            if placed {
                // Antialiasing, and an overhang of part of the font size.
                let slack = 0.5 + 0.15 * font_size(&t) / p.units.0.max(p.units.1);
                p.placed.push((index, id.clone(), slack, rtl_anchored(&t)));
            }
            if flowed && !id.contains([',', ';', '\n']) {
                p.flowed.push((index, id));
            }
        }
        for node in t.descendants().filter(Node::is_text) {
            let Some(content) = node.text() else { continue };
            for cluster in clusters(content) {
                if !colour.suspect(&cluster) {
                    continue;
                }
                let mut chain: Vec<Node> =
                    node.ancestors().skip(1).take_while(|a| *a != t).collect();
                chain.push(t);
                chain.reverse();
                let chain: Vec<String> = chain
                    .iter()
                    .enumerate()
                    .map(|(i, n)| attrs_of(n, i == 0))
                    .collect();
                let parent = t.parent().map(|p| p.range().start);
                let same = p
                    .probes
                    .iter()
                    .position(|q| q.cluster == cluster && q.chain == chain && q.parent == parent);
                match same {
                    Some(i) => p.probes[i].users.push(index),
                    None if p.probes.len() < MAX_PROBES => p.probes.push(Probe {
                        chain,
                        parent,
                        at: t.range().end,
                        cluster,
                        users: vec![index],
                    }),
                    None => p.skipped += 1,
                }
            }
        }
    }
    Ok(p)
}

// ---------------------------------------------------------------------- asking Inkscape

fn lookup<'a>(boxes: &'a [PxBox], id: &str) -> Option<&'a [f64; 4]> {
    boxes
        .iter()
        .find(|(i, _)| i == id)
        .map(|(_, b)| b)
        .filter(|b| b[2] > 0.01 || b[3] > 0.01)
}

fn outside(inner: &[f64; 4], outer: &[f64; 4]) -> bool {
    outer[0] < inner[0] - SLACK
        || outer[1] < inner[1] - SLACK
        || outer[0] + outer[2] > inner[0] + inner[2] + SLACK
        || outer[1] + outer[3] > inner[1] + inner[3] + SLACK
}

#[derive(Clone)]
struct Placed {
    element: Element,
    /// Ink box: x, y, width, height in CSS px.
    ink: [f64; 4],
    slack: f64,
    rtl: bool,
}

/// The text some page it reaches does not hold, and text reaching no page.
fn off_page(p: &Plan, live: &[PxBox]) -> Findings {
    let off_page = p
        .placed
        .iter()
        .filter_map(|(i, id, slack, rtl)| {
            let ink = *lookup(live, id)?;
            let reached: Vec<&[f64; 4]> = p
                .pages
                .iter()
                .filter(|page| overlaps(&ink, &shrunk(page, *slack)))
                .collect();
            let held = !reached.is_empty() && reached.iter().all(|page| inside(&ink, page, *slack));
            (!held).then(|| Placed {
                element: p.elements[*i].clone(),
                ink,
                slack: *slack,
                rtl: *rtl,
            })
        })
        .collect();
    Findings {
        off_page,
        pages: p.pages.clone(),
        units: p.units,
        ..Findings::default()
    }
}

fn run_plan(
    b: &mut InkscapeBackend,
    text: &str,
    mut p: Plan,
    deadline: Option<Instant>,
) -> SumiResult<Findings> {
    let mut select: Vec<String> = p.flowed.iter().map(|f| f.1.clone()).collect();
    let mut inserts = std::mem::take(&mut p.inserts);
    for (n, q) in p.probes.iter().enumerate() {
        let (id, control) = (format!("{PROBE}{n}"), format!("{PROBE}c{n}"));
        inserts.push((
            q.at,
            format!("{}{}", q.xml(&id, &q.cluster), q.xml(&control, "x")),
        ));
        select.extend([id, control]);
    }
    inserts.sort_by_key(|i| std::cmp::Reverse(i.0));
    let mut scratch = text.to_string();
    // Stroke and filter bounds are estimated differently before and after conversion, so the
    // overflow comparison leaves them out.
    if !p.flowed.is_empty()
        && let Some(end) = scratch.rfind("</")
    {
        let selectors: Vec<String> = p
            .flowed
            .iter()
            .filter(|f| !f.1.contains(['"', '\\', '<', '&']))
            .flat_map(|f| [format!("[id=\"{}\"]", f.1), format!("[id=\"{}\"] *", f.1)])
            .collect();
        scratch.insert_str(
            end,
            &format!(
                "<style xmlns=\"http://www.w3.org/2000/svg\">{}{{stroke:none!important;filter:none!important;marker:none!important}}</style>",
                selectors.join(",")
            ),
        );
    }
    for (at, s) in inserts {
        scratch.insert_str(at, &s);
    }
    b.load_scratch(&scratch)?;
    let live = parse_query_all(&b.run_line("query-all", deadline)?.out);
    let mut f = off_page(&p, &live);
    if select.is_empty() {
        return Ok(f);
    }
    let line = format!(
        "select-clear; select-by-id:{}; object-to-path; select-clear; query-all",
        select.join(",")
    );
    let outlined = parse_query_all(&b.run_line(&line, deadline)?.out);

    for (index, id) in &p.flowed {
        if let Some(after) = lookup(&outlined, id)
            && lookup(&live, id).is_none_or(|before| outside(before, after))
        {
            f.overflow.push(p.elements[*index].clone());
        }
    }
    let mut bad: VecDeque<(usize, String)> = VecDeque::new();
    for (n, q) in p.probes.iter().enumerate() {
        // The control shows the context is rendered at all (not hidden or in <defs>).
        if lookup(&outlined, &format!("{PROBE}{n}")).is_none()
            && lookup(&outlined, &format!("{PROBE}c{n}")).is_some()
        {
            bad.extend(q.users.iter().map(|u| (*u, q.cluster.clone())));
        }
    }
    let mut seen = HashSet::new();
    for (index, element) in p.elements.iter().enumerate() {
        let chars: Vec<String> = bad
            .iter()
            .filter(|(u, c)| *u == index && seen.insert((index, c.clone())))
            .map(|(_, c)| c.clone())
            .collect();
        if !chars.is_empty() {
            f.invisible.push((element.clone(), chars));
        }
    }
    if p.skipped > 0 {
        f.note = Some(format!(
            "too many different emoji-like characters: only the first {MAX_PROBES} were checked"
        ));
    }
    Ok(f)
}

/// Ids of the text elements the checks would look at, without starting anything.
pub(crate) fn has_flowed(b: &mut InkscapeBackend, ids: &[String]) -> SumiResult<bool> {
    let text = b.doc()?.text.clone();
    let doc = svgdoc::parse(&text)?;
    let sheet = text.contains("<style") && text.contains("shape-inside");
    Ok(doc.descendants().any(|n| {
        matches!(n.tag_name().name(), "text" | "flowRoot")
            && is_flowed(&n, sheet)
            && n.ancestors()
                .filter_map(|a| a.attribute("id"))
                .any(|i| ids.iter().any(|x| x == i))
    }))
}

/// Cached per document generation. Documents without text cost one parse; ordinary ones (no
/// flowed text, no emoji-like characters, ids on every text) one query-all of the document itself.
pub(crate) fn findings(b: &mut InkscapeBackend, deadline: Option<Instant>) -> SumiResult<Findings> {
    let (text, gen_id) = {
        let d = b.doc()?;
        (d.text.clone(), d.gen_id)
    };
    if let Some((g, f)) = &b.text_findings
        && *g == gen_id
    {
        return Ok(f.clone());
    }
    let p = plan(b, &text)?;
    let missing = fontcheck::missing(b, &svgdoc::parse(&text)?);
    let mut found = if p.placed.is_empty() && p.flowed.is_empty() && p.probes.is_empty() {
        Findings::default()
    } else if p.flowed.is_empty() && p.probes.is_empty() && p.inserts.is_empty() {
        b.ensure_synced()?;
        let live = parse_query_all(&b.run_line("query-all", deadline)?.out);
        off_page(&p, &live)
    } else {
        let r = run_plan(b, &text, p, deadline);
        b.loaded_gen = None;
        match r {
            Ok(f) => f,
            Err(e)
                if matches!(
                    e.code,
                    ErrorCode::HostCrashed | ErrorCode::Timeout | ErrorCode::PermissionDenied
                ) =>
            {
                return Err(e);
            }
            Err(e) => {
                return Ok(Findings {
                    fonts: missing,
                    note: Some(format!("text could not be checked: {}", e.message)),
                    ..Findings::default()
                });
            }
        }
    };
    found.fonts = missing;
    b.text_findings = Some((gen_id, found.clone()));
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clusters_keep_emoji_sequences_together() {
        assert_eq!(clusters("a7️⃣❤️👨‍👩‍👧"), ["a", "7️⃣", "❤️", "👨‍👩‍👧"]);
        assert_eq!(clusters("🇨🇴🇺🇸👍🏽"), ["🇨🇴", "🇺🇸", "👍🏽"]);
    }

    #[test]
    fn plain_digits_and_symbols_are_not_suspects() {
        let c = Colour {
            faces: None,
            named: false,
        };
        for plain in ["7", "©", "a", "#", "é"] {
            assert!(!c.suspect(plain), "{plain}");
        }
        assert!(c.suspect("🌙") && c.suspect("✨"));
    }
}

//! `inkscape.text.measure`: lays text out in a scratch copy holding only the root tag, the
//! stylesheets and the ancestors of where the text is or will go. The document is not changed.

use super::fontcheck;
use super::ops::{bbox_json, parse_query_all};
use super::textcheck::{Colour, clusters};
use super::*;
use roxmltree::{Document, Node};
use std::collections::HashMap;

const PREFIX: &str = "sumimeasure";
/// Where Noto Color Emoji draws, as parts of its advance above and below the baseline.
const EMOJI_ASCENT: f64 = 0.71;
const EMOJI_DESCENT: f64 = 0.19;
const EMOJI_BEARING: f64 = 0.05;

/// XML attribute names a caller may set; namespaced ones other than `xml:` are refused.
fn valid_name(k: &str) -> bool {
    let k = k.strip_prefix("xml:").unwrap_or(k);
    k.starts_with(|c: char| c.is_ascii_alphabetic())
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && k != "xmlns"
}

fn attributes(attrs: Option<&Value>) -> SumiResult<String> {
    let mut out = String::new();
    for (k, v) in attrs.and_then(Value::as_object).into_iter().flatten() {
        if matches!(k.as_str(), "id" | "x" | "y") {
            continue;
        }
        let value = match v {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => {
                return Err(SumiError::validation(format!(
                    "attribute '{k}' must be a string or a number"
                )));
            }
        };
        if !valid_name(k) {
            return Err(SumiError::validation(format!(
                "'{k}' is not an attribute name measure can use"
            )));
        }
        out.push_str(&format!(" {k}=\"{}\"", sanitize::xml_escape(&value)));
    }
    Ok(out)
}

/// An element named by id, or by its element-child indexes from the root.
fn locate<'a, 'i>(doc: &'a Document<'i>, what: &Value) -> SumiResult<Node<'a, 'i>> {
    let found = match what {
        Value::String(id) => {
            let id = id.strip_prefix('#').unwrap_or(id);
            doc.descendants()
                .find(|n| n.is_element() && n.attribute("id") == Some(id))
        }
        Value::Array(path) => path.iter().try_fold(doc.root_element(), |n, i| {
            n.children()
                .filter(Node::is_element)
                .nth(i.as_u64()? as usize)
        }),
        _ => None,
    };
    found.ok_or_else(|| SumiError::not_found(format!("no element {what} to measure")))
}

/// The elements from below the root down to `n` itself.
fn chain<'a, 'i>(n: Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
    let mut out: Vec<Node> = n.ancestors().filter(Node::is_element).collect();
    out.pop();
    out.reverse();
    out
}

fn tag_name<'a>(text: &'a str, n: &Node) -> &'a str {
    text[n.range().start + 1..]
        .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .next()
        .unwrap_or("g")
}

/// An ancestor's start and end tags without what moves or hides its content, so that boxes come
/// out in the user units of the innermost one.
fn wrapper(text: &str, n: &Node, in_text: bool) -> (String, String) {
    let mut tag = tag_name(text, n).to_string();
    let local = n.tag_name().name();
    if matches!(
        local,
        "defs" | "symbol" | "marker" | "pattern" | "clipPath" | "mask"
    ) {
        tag = tag.replace(local, "g");
    }
    let dropped = |name: &str| {
        matches!(
            name,
            "transform" | "clip-path" | "mask" | "filter" | "display"
        ) || (local == "svg" && matches!(name, "x" | "y" | "width" | "height" | "viewBox"))
            || (in_text && matches!(name, "id" | "x" | "y" | "dx" | "dy" | "rotate"))
    };
    let mut open = format!("<{tag}");
    // Namespace declarations are not attributes to roxmltree.
    for ns in n.namespaces() {
        let inherited = n.parent_element().is_some_and(|p| {
            p.namespaces()
                .any(|o| o.name() == ns.name() && o.uri() == ns.uri())
        });
        if !inherited && ns.name() != Some("xml") {
            let name = ns.name().map_or(String::new(), |n| format!(":{n}"));
            open.push_str(&format!(
                " xmlns{name}=\"{}\"",
                sanitize::xml_escape(ns.uri())
            ));
        }
    }
    for a in n.attributes() {
        let raw = &text[a.range()];
        let name = raw.split(['=', ' ']).next().unwrap_or(raw);
        if name == "style" {
            let kept: Vec<&str> = a
                .value()
                .split(';')
                .filter(|d| !dropped(d.split(':').next().unwrap_or("").trim()))
                .collect();
            open.push_str(&format!(
                " style=\"{}\"",
                sanitize::xml_escape(&kept.join(";"))
            ));
        } else if !dropped(name) {
            open.push(' ');
            open.push_str(raw);
        }
    }
    open.push('>');
    (open, format!("</{tag}>"))
}

/// One string laid out below `parent`.
struct Line {
    content: String,
    attrs: String,
}

/// What shares a scratch document: the same ancestors.
struct Group<'a, 'i> {
    ancestors: Vec<Node<'a, 'i>>,
    lines: Vec<Line>,
    /// (element to copy, element to query inside it)
    elements: Vec<(Node<'a, 'i>, Node<'a, 'i>)>,
}

impl Group<'_, '_> {
    fn line(&mut self, content: &str, attrs: &str) -> usize {
        let same = self
            .lines
            .iter()
            .position(|l| l.content == content && l.attrs == attrs);
        same.unwrap_or_else(|| {
            self.lines.push(Line {
                content: content.to_string(),
                attrs: attrs.to_string(),
            });
            self.lines.len() - 1
        })
    }

    /// The scratch document, and the ids of the queried elements.
    fn scratch(&self, text: &str, doc: &Document) -> SumiResult<(String, Vec<String>)> {
        let root = doc.root_element();
        let start = root.range().start;
        let after = root
            .attributes()
            .map(|a| a.range().end)
            .max()
            .unwrap_or(start + 1);
        let close = after
            + text[after..]
                .find('>')
                .ok_or_else(|| SumiError::internal("unterminated root tag"))?;
        let mut out = text[start..close].trim_end_matches('/').to_string();
        out.push('>');
        for n in root
            .descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "style")
        {
            out.push_str(&text[n.range()]);
        }
        // Paths and shapes the copied elements are laid out along.
        let mut defs = String::new();
        for (top, _) in &self.elements {
            for n in top.descendants().filter(Node::is_element) {
                for a in n.attributes() {
                    if !matches!(a.name(), "href" | "shape-inside" | "style") {
                        continue;
                    }
                    for (i, _) in a.value().match_indices('#') {
                        let id = a.value()[i + 1..]
                            .split([')', '"', '\'', ';'])
                            .next()
                            .unwrap_or("");
                        if let Some(r) = doc.descendants().find(|d| d.attribute("id") == Some(id))
                            && !r.ancestors().any(|x| x == *top)
                        {
                            defs.push_str(&text[r.range()]);
                        }
                    }
                }
            }
        }
        if !defs.is_empty() {
            out.push_str(&format!(
                "<defs xmlns=\"http://www.w3.org/2000/svg\">{defs}</defs>"
            ));
        }
        let split = self
            .ancestors
            .iter()
            .position(|n| n.tag_name().name() == "text")
            .unwrap_or(self.ancestors.len());
        let (outer, inner) = self.ancestors.split_at(split);
        let outer: Vec<_> = outer.iter().map(|n| wrapper(text, n, false)).collect();
        let inner: Vec<_> = inner.iter().map(|n| wrapper(text, n, true)).collect();
        out.extend(outer.iter().map(|w| w.0.as_str()));
        for (i, l) in self.lines.iter().enumerate() {
            let id = format!("{PREFIX}{i}");
            let content = sanitize::xml_escape(&l.content);
            if inner.is_empty() {
                out.push_str(&format!(
                    "<text xmlns=\"http://www.w3.org/2000/svg\" id=\"{id}\" x=\"0\" y=\"0\"{}>{content}</text>",
                    l.attrs
                ));
            } else {
                out.extend(inner.iter().map(|w| w.0.as_str()));
                out.push_str(&format!(
                    "<tspan xmlns=\"http://www.w3.org/2000/svg\" id=\"{id}\"{}>{content}</tspan>",
                    l.attrs
                ));
                out.extend(inner.iter().rev().map(|w| w.1.as_str()));
            }
        }
        let mut ids = Vec::new();
        let mut copied: Vec<Node> = Vec::new();
        for (n, (top, target)) in self.elements.iter().enumerate() {
            ids.push(match target.attribute("id") {
                Some(i) => i.to_string(),
                None => format!("{PREFIX}e{n}"),
            });
            if copied.contains(top) {
                continue;
            }
            copied.push(*top);
            // Targets sharing this copy get their ids written into it.
            let mut inserts: Vec<(usize, String)> = self
                .elements
                .iter()
                .enumerate()
                .filter(|(_, (t, e))| t == top && e.attribute("id").is_none())
                .map(|(m, (_, e))| {
                    let at = e.range().start + 1 + tag_name(text, e).len();
                    (at - top.range().start, format!(" id=\"{PREFIX}e{m}\""))
                })
                .collect();
            inserts.sort_by_key(|i| std::cmp::Reverse(i.0));
            let mut copy = text[top.range()].to_string();
            for (at, s) in inserts {
                copy.insert_str(at, &s);
            }
            out.push_str(&copy);
        }
        out.extend(outer.iter().rev().map(|w| w.1.as_str()));
        out.push_str(&format!("</{}>", tag_name(text, &root)));
        Ok((out, ids))
    }
}

/// Ink boxes of a group's lines and elements.
type Boxes = (Vec<Option<[f64; 4]>>, Vec<Option<[f64; 4]>>);

/// What an item asked for, as indexes into its group.
enum Ask {
    Text { group: usize, line: usize },
    Element { group: usize, element: usize },
}

struct Emoji {
    /// (cluster alone, cluster between two H)
    clusters: Vec<(String, usize, usize)>,
    /// The string between two H; "HH", "HHH" and "H".
    whole: usize,
    frame: [usize; 3],
}

fn sets(n: &Node, property: &str) -> bool {
    n.attribute(property).is_some()
        || n.attribute("style").is_some_and(|s| {
            s.split(';').any(|d| {
                d.split(':')
                    .next()
                    .is_some_and(|k| k.trim() == property || k.trim() == "font")
            })
        })
}

/// Text measured for the root while groups set the font: it will not be drawn that size there.
fn unstyled(doc: &Document, attrs: Option<&Value>) -> bool {
    let attrs = attrs.and_then(Value::as_object);
    let given = |p: &str| {
        attrs.is_some_and(|a| {
            a.contains_key(p)
                || a.contains_key("class")
                || a.contains_key("font")
                || a.get("style")
                    .and_then(Value::as_str)
                    .is_some_and(|s| s.contains(p) || s.contains("font:"))
        })
    };
    ["font-family", "font-size"].iter().any(|p| {
        !given(p)
            && doc.descendants().any(|n| {
                matches!(n.tag_name().name(), "g" | "a" | "svg")
                    && n != doc.root_element()
                    && sets(&n, p)
            })
    })
}

fn right_to_left(text: &str) -> bool {
    text.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| matches!(c as u32, 0x590..=0x8ff | 0xfb1d..=0xfdff | 0xfe70..=0xfefc))
}

fn warning(code: &str, ids: Vec<String>, message: &str) -> Value {
    json!({"code": code, "ids": ids, "message": message})
}

pub(crate) fn measure(
    b: &mut InkscapeBackend,
    params: &Value,
    deadline: Option<Instant>,
) -> SumiResult<Value> {
    let items = params
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| SumiError::validation("'items' is required"))?;
    if items.is_empty() {
        return Ok(json!({"items": []}));
    }
    let text = b.doc()?.text.clone();
    let doc = svgdoc::parse(&text)?;
    let m = b.meta()?;
    let faces = fonts::installed(b).ok();
    let lower = text.to_lowercase() + &params.to_string().to_lowercase();
    let named = faces.as_ref().is_some_and(|f| {
        f.iter()
            .filter(|f| f.color)
            .flat_map(|f| &f.families)
            .any(|n| lower.contains(&n.to_lowercase()))
    });
    let colour = Colour { faces, named };

    let mut groups: Vec<Group> = Vec::new();
    let mut asks = Vec::new();
    let mut emoji: HashMap<usize, Emoji> = HashMap::new();
    let mut warnings: Vec<Value> = Vec::new();
    let mut without_parent = false;
    for (index, item) in items.iter().enumerate() {
        let element = item.get("element").filter(|v| !v.is_null());
        let (ancestors, target) = match element {
            Some(e) => {
                let target = locate(&doc, e)?;
                if target == doc.root_element() {
                    return Err(SumiError::validation("measure an element inside the root"));
                }
                let top = target
                    .ancestors()
                    .find(|a| a.tag_name().name() == "text")
                    .unwrap_or(target);
                let mut up = chain(top);
                up.pop();
                (up, Some((top, target)))
            }
            None => match item.get("parent").filter(|v| !v.is_null()) {
                Some(p) => (chain(locate(&doc, p)?), None),
                None => (Vec::new(), None),
            },
        };
        let at = groups.iter().position(|g| g.ancestors == ancestors);
        let at = at.unwrap_or_else(|| {
            groups.push(Group {
                ancestors,
                lines: Vec::new(),
                elements: Vec::new(),
            });
            groups.len() - 1
        });
        let g = &mut groups[at];
        if let Some((top, target)) = target {
            let coloured: Vec<String> = target
                .descendants()
                .filter(Node::is_text)
                .filter_map(|n| n.text())
                .flat_map(clusters)
                .filter(|c| colour.suspect(c))
                .collect();
            for c in &coloured {
                g.line(c, "");
            }
            g.elements.push((top, target));
            asks.push(Ask::Element {
                group: at,
                element: g.elements.len() - 1,
            });
            continue;
        }
        let content = item["text"]
            .as_str()
            .ok_or_else(|| SumiError::validation("each item needs 'text' or 'element'"))?;
        without_parent |= item.get("parent").is_none() && unstyled(&doc, item.get("attrs"));
        let attrs = attributes(item.get("attrs"))?;
        let line = g.line(content, &attrs);
        let trimmed = content.trim();
        let suspects: Vec<String> = clusters(trimmed)
            .into_iter()
            .filter(|c| colour.suspect(c))
            .collect();
        if !suspects.is_empty() {
            let found = Emoji {
                clusters: suspects
                    .into_iter()
                    .map(|c| {
                        let alone = g.line(&c, &attrs);
                        let framed = g.line(&format!("H{c}H"), &attrs);
                        (c, alone, framed)
                    })
                    .collect(),
                whole: g.line(&format!("H{trimmed}H"), &attrs),
                frame: ["HH", "HHH", "H"].map(|h| g.line(h, &attrs)),
            };
            emoji.insert(index, found);
        }
        asks.push(Ask::Text { group: at, line });
    }

    // Page px back to user units (around the anchor at (0, 0) for strings).
    let mut boxes: Vec<Boxes> = Vec::new();
    for g in &groups {
        let (scratch, ids) = g.scratch(&text, &doc)?;
        warnings.extend(
            fontcheck::missing(b, &svgdoc::parse(&scratch)?)
                .iter()
                .map(|m| m.warning(false)),
        );
        b.load_scratch(&scratch)?;
        b.loaded_gen = None;
        let found: HashMap<String, [f64; 4]> =
            parse_query_all(&b.run_line("query-all", deadline)?.out)
                .into_iter()
                .collect();
        let get = |id: &str| {
            let p = found.get(id).filter(|p| p[2] > 0.0 && p[3] > 0.0)?;
            let v = bbox_json(&m, p);
            Some(["x", "y", "width", "height"].map(|k| v[k].as_f64().unwrap_or(0.0)))
        };
        boxes.push((
            (0..g.lines.len())
                .map(|i| get(&format!("{PREFIX}{i}")))
                .collect(),
            ids.iter().map(|i| get(i)).collect(),
        ));
    }

    let round = |v: f64| (v * 1e6).round() / 1e6;
    let mut measured = Vec::new();
    for (index, ask) in asks.iter().enumerate() {
        let found = match ask {
            Ask::Element { group, element } => {
                let found = boxes[*group].1[*element];
                let (_, target) = groups[*group].elements[*element];
                let ids: Vec<String> = target
                    .attribute("id")
                    .map(str::to_string)
                    .into_iter()
                    .collect();
                let lines = &groups[*group].lines;
                if lines.iter().zip(&boxes[*group].0).any(|(l, b)| {
                    b.is_none()
                        && target
                            .descendants()
                            .any(|n| n.text().is_some_and(|t| t.contains(&l.content)))
                }) {
                    warnings.push(warning(
                        "emoji_not_measured",
                        ids.clone(),
                        "colour emoji in the element are not counted in its box; measure its strings instead",
                    ));
                }
                if found.is_none() {
                    warnings.push(warning(
                        "not_measured",
                        ids,
                        "the element drew nothing (empty, hidden by a stylesheet, or no font has its characters); its box is all zeros",
                    ));
                }
                found
            }
            Ask::Text { group, line } => {
                let of = |i: usize| boxes[*group].0[i];
                let width = |i: usize| of(i).map_or(0.0, |b| b[2]);
                let mut found = of(*line);
                let mut colour_found = false;
                if let Some(e) = emoji.get(&index) {
                    let [hh, hhh, h] = e.frame;
                    let drawn: Vec<&(String, usize, usize)> =
                        e.clusters.iter().filter(|c| of(c.1).is_none()).collect();
                    let advance = width(e.whole) - width(hh);
                    let step = width(hhh) - width(hh);
                    if !drawn.is_empty()
                        && step > 0.0
                        && let Some(mark) = of(h)
                    {
                        colour_found = true;
                        // Where the anchor cuts the advance: 0, half or all of it.
                        let k = ((0.5 - (mark[0] + mark[2] / 2.0) / step) * 2.0).round() / 2.0;
                        let from = -k.clamp(0.0, 1.0) * advance;
                        let one = drawn
                            .iter()
                            .map(|c| width(c.2) - width(hh))
                            .fold(0.0, f64::max);
                        let text = groups[*group].lines[*line].content.trim();
                        let first = drawn.iter().any(|c| text.starts_with(&c.0));
                        let last = drawn.iter().any(|c| text.ends_with(&c.0));
                        let (left, right) = if right_to_left(text) {
                            (last, first)
                        } else {
                            (first, last)
                        };
                        let inset = EMOJI_BEARING * one;
                        let [mut x0, mut y0, mut x1, mut y1] = match found {
                            Some([x, y, w, h]) => [x, y, x + w, y + h],
                            None => [from + inset, 0.0, from + advance - inset, 0.0],
                        };
                        if left {
                            x0 = x0.min(from + inset);
                        }
                        if right {
                            x1 = x1.max(from + advance - inset);
                        }
                        y0 = y0.min(-EMOJI_ASCENT * one);
                        y1 = y1.max(EMOJI_DESCENT * one);
                        found = Some([x0, y0, x1 - x0, y1 - y0]);
                    }
                }
                if found.is_none()
                    && !colour_found
                    && !groups[*group].lines[*line].content.trim().is_empty()
                {
                    warnings.push(warning(
                        "not_measured",
                        Vec::new(),
                        "some text drew nothing (hidden by a stylesheet, or no font has its characters); its box is all zeros",
                    ));
                }
                found
            }
        };
        let [x, y, w, h] = found.unwrap_or_default().map(round);
        measured.push(json!({"x": x, "y": y, "width": w, "height": h}));
    }
    if without_parent {
        warnings.push(warning(
            "measured_without_parent",
            Vec::new(),
            "groups in this document set fonts, and text was measured outside them with the font not given: pass the parent it will go in (svg.measure(text, attrs, parent), svg.wrap and svg.fit(text, width, attrs, parent)) or the font attributes",
        ));
    }
    warnings.dedup();
    let mut out = json!({"items": measured});
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}

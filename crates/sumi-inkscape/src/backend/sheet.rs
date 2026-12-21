//! The opacity, filter and mask an element ends up with: attribute, `<style>` rules, inline style.

use super::svgdoc::{self, Selector};
use roxmltree::{Document, Node};

const PROPERTIES: [&str; 3] = ["opacity", "filter", "mask"];

pub(crate) struct Sheet {
    rules: Vec<Rule>,
    /// Opacity is set by rules sumi cannot evaluate (`@media`, unusual selectors).
    pub unsure: bool,
}

struct Rule {
    property: &'static str,
    selector: Selector,
    value: Decl,
}

#[derive(Clone)]
struct Decl {
    value: String,
    important: bool,
}

pub(crate) struct Opacity {
    pub value: f64,
    /// Set by a rule that a group around the element would detach it from.
    pub positional: bool,
}

/// The last (or the last important) `property` in a declaration block.
fn declared(block: &str, property: &str) -> Option<Decl> {
    let mut found: Option<Decl> = None;
    for d in block.split(';') {
        let Some((k, v)) = d.split_once(':') else {
            continue;
        };
        if !k.trim().eq_ignore_ascii_case(property) {
            continue;
        }
        let (value, important) = match v.split_once('!') {
            Some((v, flag)) => (v, flag.trim().eq_ignore_ascii_case("important")),
            None => (v, false),
        };
        if important || !found.as_ref().is_some_and(|f| f.important) {
            found = Some(Decl {
                value: value.trim().to_string(),
                important,
            });
        }
    }
    found
}

/// `opacity` as an inline style gives it.
pub(crate) fn inline_opacity(style: &str) -> Option<String> {
    declared(style, "opacity").map(|d| d.value)
}

fn number(v: &str) -> Option<f64> {
    let f = match v.strip_suffix('%') {
        Some(p) => p.trim().parse::<f64>().ok()? / 100.0,
        None => v.parse::<f64>().ok()?,
    };
    f.is_finite().then(|| f.clamp(0.0, 1.0))
}

fn without_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        out.push(' ');
        rest = rest[i + 2..].find("*/").map_or("", |e| &rest[i + e + 4..]);
    }
    out.push_str(rest);
    out
}

impl Sheet {
    pub fn read(doc: &Document) -> Sheet {
        let mut sheet = Sheet {
            rules: Vec::new(),
            unsure: false,
        };
        for style in doc
            .descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "style")
        {
            let css: String = style.children().filter_map(|c| c.text()).collect();
            if PROPERTIES.iter().any(|p| css.contains(p)) {
                sheet.add(&without_comments(&css));
            }
        }
        sheet
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty() && !self.unsure
    }

    fn add(&mut self, css: &str) {
        let mut rest = css;
        while let Some(open) = rest.find('{') {
            let mut prelude = rest[..open].trim();
            // Statements without a block, such as @import and @charset.
            while prelude.starts_with('@')
                && let Some(end) = prelude.find(';')
            {
                prelude = prelude[end + 1..].trim();
            }
            let mut depth = 0usize;
            let end = rest[open..].find(|c| {
                match c {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                }
                depth == 0
            });
            let end = end.map_or(rest.len(), |e| open + e);
            let block = &rest[open + 1..end];
            rest = rest.get(end + 1..).unwrap_or("");
            if prelude.starts_with('@') {
                self.unsure |= block
                    .split(['{', '}'])
                    .any(|part| declared(part, "opacity").is_some());
                continue;
            }
            let found: Vec<(&'static str, Decl)> = PROPERTIES
                .iter()
                .filter_map(|p| Some((*p, declared(block, p)?)))
                .collect();
            if found.is_empty() {
                continue;
            }
            match svgdoc::parse_selector(prelude) {
                Ok(list) => {
                    for (selector, (property, value)) in
                        list.iter().flat_map(|s| found.iter().map(move |f| (s, f)))
                    {
                        self.rules.push(Rule {
                            property,
                            selector: selector.clone(),
                            value: value.clone(),
                        });
                    }
                }
                Err(_) => self.unsure |= found.iter().any(|(p, _)| *p == "opacity"),
            }
        }
    }

    /// The winning value of `property` on `n` itself, and whether a positional rule gave it.
    fn value(&self, n: &Node, property: &str) -> Option<(String, bool)> {
        let inline = n.attribute("style").and_then(|s| declared(s, property));
        let rule = self
            .rules
            .iter()
            .enumerate()
            .filter(|(_, r)| r.property == property && r.selector.matches(n))
            .max_by_key(|(i, r)| (r.value.important, r.selector.specificity(), *i))
            .map(|(_, r)| r);
        match (inline, rule) {
            (Some(i), Some(r)) if r.value.important && !i.important => {
                Some((r.value.value.clone(), r.selector.positional()))
            }
            (Some(i), _) => Some((i.value, false)),
            (None, Some(r)) => Some((r.value.value.clone(), r.selector.positional())),
            (None, None) => Some((n.attribute(property)?.trim().to_string(), false)),
        }
    }

    /// Whether `n` itself has a `filter` or `mask`.
    pub fn has(&self, n: &Node, property: &str) -> bool {
        self.value(n, property).is_some_and(|(v, _)| v != "none")
    }

    /// The opacity of `n` itself when it is below 1.
    pub fn opacity(&self, n: &Node) -> Option<Opacity> {
        let (value, positional) = self.value(n, "opacity")?;
        number(&value)
            .filter(|v| *v < 1.0)
            .map(|value| Opacity { value, positional })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cascade_decides() {
        let doc = Document::parse(
            r##"<svg><style>/* .a{opacity:.1} */ @import url("#x"); .a{opacity:.5} #b{opacity:.4;fill:red}
            .a.c{opacity:.3} text{opacity:.9} .i{opacity:.2 !important} g > .k{opacity:.6} .f{fill-opacity:.1}</style>
            <text id="1" class="a"/><text id="b" class="a c"/><text id="3" class="a c" opacity=".7"/>
            <text id="4" class="a" style="opacity:50%;opacity:.25"/><text id="5" class="i" style="opacity:1"/>
            <text id="6" class="i" style="opacity:1!important"/><rect id="7" opacity=".7"/><g><use id="8" class="k"/></g>
            <use id="9" class="f"/></svg>"##,
        )
        .unwrap();
        let sheet = Sheet::read(&doc);
        assert!(!sheet.unsure);
        let of = |id: &str| {
            let n = doc.descendants().find(|n| n.attribute("id") == Some(id));
            sheet.opacity(&n.unwrap()).map(|o| (o.value, o.positional))
        };
        for (id, want) in [
            ("1", Some(0.5)),
            ("b", Some(0.4)),
            ("3", Some(0.3)),
            ("4", Some(0.25)),
            ("5", Some(0.2)),
            ("6", None),
            ("7", Some(0.7)),
            ("9", None),
        ] {
            assert_eq!(of(id), want.map(|v| (v, false)), "{id}");
        }
        assert_eq!(of("8"), Some((0.6, true)));
        for css in [
            "@media print{.a{opacity:.5}}",
            "text::first-line{opacity:.5}",
        ] {
            let doc = format!("<svg><style>{css}</style></svg>");
            assert!(Sheet::read(&Document::parse(&doc).unwrap()).unsure, "{css}");
        }
    }
}

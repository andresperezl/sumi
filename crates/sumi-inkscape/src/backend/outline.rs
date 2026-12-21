//! `text_to_path`: every `<text>` replaced by its outlines, the rest of the file left as it is.
//! Inkscape's own export option applies the opacity of text and its groups twice, draws text in
//! symbols twice and leaves text in `<defs>` alone in SVG.

use super::*;
use std::collections::HashMap;
use std::ops::Range;

const TEXT: &[&str] = &["text", "flowRoot"];
/// Inkscape does not convert what is in these.
const HIDING: &[&str] = &["defs", "symbol", "clipPath", "mask", "pattern", "marker"];

pub(crate) fn outline(b: &mut InkscapeBackend, svg: &str) -> SumiResult<String> {
    let named = {
        let doc = svgdoc::parse(svg)?;
        let lacking: Vec<_> = doc
            .descendants()
            .filter(|n| TEXT.contains(&n.tag_name().name()) && n.attribute("id").is_none())
            .map(|n| n.id())
            .collect();
        svgdoc::assign_ids(svg, &lacking)?
    };
    let doc = svgdoc::parse(&named)?;
    let sheet = sheet::Sheet::read(&doc);
    let texts: Vec<_> = doc
        .descendants()
        .filter(|n| TEXT.contains(&n.tag_name().name()))
        .collect();
    if texts.is_empty() {
        return Ok(svg.to_string());
    }

    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for n in doc.descendants().filter(|n| n.is_element()) {
        let name = n.tag_name().name();
        if HIDING.contains(&name) {
            rename(&named, &n, name, &mut edits);
        }
        if sheet.opacity(&n).is_some() || (sheet.unsure && name != "style") {
            vectorfix::opaque(&named, &n, &mut edits);
        }
    }
    let scratch = sanitize::apply_edits(&named, &edits);
    b.loaded_gen = None;
    b.load_scratch(&scratch)?;
    let out = b.scratch_file("svg")?;
    let done = ops::export_outlines(b, &out).and_then(|_| {
        std::fs::read_to_string(&out).map_err(|e| SumiError::io(format!("{}: {e}", out.display())))
    });
    let _ = std::fs::remove_file(&out);
    b.loaded_gen = None;
    let done = done?;

    let traced = svgdoc::parse(&done)?;
    let by_id: HashMap<&str, _> = traced
        .descendants()
        .filter_map(|n| Some((n.attribute("id")?, n)))
        .collect();
    let mut edits = Vec::new();
    for t in &texts {
        let Some(p) = t.attribute("id").and_then(|id| by_id.get(id)) else {
            continue;
        };
        if TEXT.contains(&p.tag_name().name()) {
            continue;
        }
        let r = p.range();
        let mut new = done[r.clone()].to_string();
        // Rules for `text` no longer match, those for its class still do: say it on the element.
        let own = t.attribute("style").and_then(sheet::inline_opacity);
        let value = sheet.opacity(t).map(|o| o.value);
        let mut inner: Vec<(Range<usize>, String)> = Vec::new();
        if value.is_some() || own.is_some() {
            let flag = if sheet.is_empty() { "" } else { " !important" };
            let o = format!("opacity:{}{flag}", value.unwrap_or(1.0));
            match p.attributes().find(|a| a.name() == "style") {
                Some(a) => {
                    let end = a.range_value().end - r.start;
                    inner.push((end..end, format!(";{o}")));
                }
                None => inner.push(insert_at(&done, &r, format!(" style=\"{o}\""))),
            }
        }
        if t.tag_name().name() != "text" || doc_prefix(&named, t) {
            inner.push(insert_at(
                &done,
                &r,
                " xmlns=\"http://www.w3.org/2000/svg\"".into(),
            ));
        }
        if !inner.is_empty() {
            new = sanitize::apply_edits(&new, &inner);
        }
        edits.push((t.range(), new));
    }
    Ok(sanitize::apply_edits(&named, &edits))
}

/// Whether the element is written with a namespace prefix (`<svg:text>`).
fn doc_prefix(svg: &str, n: &roxmltree::Node) -> bool {
    vectorfix::tag(svg, n).contains(':')
}

fn insert_at(svg: &str, r: &Range<usize>, what: String) -> (Range<usize>, String) {
    let tag = svg[r.start + 1..r.end]
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .unwrap_or(0);
    (tag + 1..tag + 1, what)
}

/// Make a plain group of it, start and end tag.
fn rename(svg: &str, n: &roxmltree::Node, name: &str, edits: &mut Vec<(Range<usize>, String)>) {
    let r = n.range();
    let tag = vectorfix::tag(svg, n);
    let open = r.start + 1 + tag.len() - name.len();
    edits.push((open..open + name.len(), "g".into()));
    let all = &svg[r.clone()];
    if (n.has_children() || !all.ends_with("/>"))
        && let Some(i) = all.rfind("</")
    {
        let c = r.start + i + 2 + tag.len() - name.len();
        edits.push((c..c + name.len(), "g".into()));
    }
}

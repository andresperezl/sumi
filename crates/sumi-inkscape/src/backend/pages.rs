//! One `inkscape:page` on its own: its area for PNG and previews, a document of its own for the
//! other formats. Pages are numbered from 1 in document order, as in the PDF; a document without
//! pages is one page, its own width and height.

use super::*;
use roxmltree::Node;
use std::ops::Range;

/// Elements that take a `transform` attribute; anything else drawn at the top is wrapped.
const MOVABLE: &[&str] = &[
    "g",
    "a",
    "switch",
    "use",
    "image",
    "text",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "flowRoot",
    "foreignObject",
];
const DRAWN: &[&str] = &[
    "g",
    "a",
    "switch",
    "svg",
    "use",
    "image",
    "text",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "flowRoot",
    "foreignObject",
];

fn is_page(n: &Node) -> bool {
    n.tag_name().name() == "page" && n.tag_name().namespace() == Some(svgdoc::INKSCAPE_NS)
}

fn number(n: &Node, k: &str) -> Option<f64> {
    let v = n.attribute(k)?.trim();
    v.strip_suffix("px")
        .unwrap_or(v)
        .parse()
        .ok()
        .filter(|v: &f64| v.is_finite())
}

/// The `page` option or param: None when absent.
pub(crate) fn wanted(v: &Value) -> SumiResult<Option<u64>> {
    match v.get("page") {
        None | Some(Value::Null) => Ok(None),
        Some(p) => p
            .as_u64()
            .filter(|n| *n >= 1)
            .map(Some)
            .ok_or_else(|| SumiError::validation("page must be a whole number from 1")),
    }
}

/// Every page as x, y, width, height in user units from the document's top left corner, which
/// is how Inkscape reads them (the viewBox origin is not subtracted).
fn list(svg: &str) -> SumiResult<Vec<[f64; 4]>> {
    if !svg.contains(":page") {
        return Ok(Vec::new());
    }
    let doc = svgdoc::parse(svg)?;
    doc.descendants()
        .filter(is_page)
        .enumerate()
        .map(|(i, n)| {
            let (w, h) = (number(&n, "width"), number(&n, "height"));
            match (w, h) {
                (Some(w), Some(h)) if w > 0.0 && h > 0.0 => Ok([
                    number(&n, "x").unwrap_or(0.0),
                    number(&n, "y").unwrap_or(0.0),
                    w,
                    h,
                ]),
                _ => Err(SumiError::validation(format!(
                    "page {} has no positive width and height",
                    i + 1
                ))),
            }
        })
        .collect()
}

/// Page `n` in user units: x, y (the document's coordinates), width, height.
pub(crate) fn user_box(m: &svgdoc::Meta, svg: &str, n: u64) -> SumiResult<[f64; 4]> {
    let pages = list(svg)?;
    let (ox, oy) = m.user_origin();
    let count = pages.len().max(1);
    if n as usize > count {
        let has = if count == 1 {
            "1 page".to_string()
        } else {
            format!("{count} pages")
        };
        return Err(SumiError::validation(format!(
            "page {n} does not exist: the document has {has}"
        ))
        .with_detail("pages", json!(count))
        .with_hint(if pages.is_empty() {
            "Without inkscape:page elements the document's own area is page 1."
        } else {
            "Pages are numbered from 1 in document order, as in the PDF."
        }));
    }
    Ok(match pages.get(n as usize - 1) {
        Some([x, y, w, h]) => [ox + x, oy + y, *w, *h],
        None => {
            let (w, h) = m.user_size();
            [ox, oy, w, h]
        }
    })
}

/// Every page for doc.inspect, in user units; empty without `inkscape:page`.
pub(crate) fn described(m: &svgdoc::Meta, svg: &str) -> Vec<Value> {
    let count = list(svg).map_or(0, |p| p.len());
    (1..=count as u64)
        .filter_map(|n| user_box(m, svg, n).ok())
        .map(|[x, y, w, h]| json!({"x": x, "y": y, "width": w, "height": h}))
        .collect()
}

/// Page `n` as an export area: x0, y0, x1, y1 in CSS px from the document's corner.
pub(crate) fn px_area(m: &svgdoc::Meta, svg: &str, n: u64) -> SumiResult<[f64; 4]> {
    let [x, y, w, h] = user_box(m, svg, n)?;
    let (ux, uy) = m.units_per_px();
    let (ox, oy) = m.user_origin();
    let (x0, y0) = ((x - ox) / ux, (y - oy) / uy);
    Ok([x0, y0, x0 + w / ux, y0 + h / uy])
}

/// Every page's export area, in order; the document's own area when it has no valid pages.
pub(crate) fn px_areas(m: &svgdoc::Meta, svg: &str) -> Vec<[f64; 4]> {
    let count = list(svg).map_or(0, |p| p.len()) as u64;
    match (1..=count).map(|n| px_area(m, svg, n)).collect() {
        Ok(areas) if count > 0 => areas,
        _ => vec![[0.0, 0.0, m.width_px, m.height_px]],
    }
}

/// `svg` as a document of page `n` alone: its size, a viewBox from 0,0, the drawing moved onto
/// it and no `inkscape:page`. What lies wholly off the page is left out, when it is not
/// referenced; `boxes` are visual bounds in CSS px.
pub(crate) fn document(
    svg: &str,
    m: &svgdoc::Meta,
    n: u64,
    boxes: &HashMap<String, [f64; 4]>,
) -> SumiResult<String> {
    let [x, y, w, h] = user_box(m, svg, n)?;
    let area = px_area(m, svg, n)?;
    let doc = svgdoc::parse(svg)?;
    let root = doc.root_element();
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let (ux, uy) = m.units_per_px();
    let num = |v: f64| svgdoc::fmt_num((v * 1e6).round() / 1e6);
    let length = |old: Option<&str>, px: f64| {
        let unit = old
            .and_then(svgdoc::parse_length)
            .map(|(_, u)| u)
            .filter(|u| !u.is_empty() && u != "px" && svgdoc::unit_to_px(u).is_some());
        match unit {
            Some(u) => format!("{}{u}", num(px / svgdoc::unit_to_px(&u).unwrap_or(1.0))),
            None => num(px),
        }
    };
    let start_end = {
        let r = root.range();
        r.start + svg[r.start..].find('>').unwrap_or(0)
    };
    let tag_end = if svg[..start_end].ends_with('/') {
        start_end - 1
    } else {
        start_end
    };
    let mut added = String::new();
    for (k, v) in [
        ("width", length(root.attribute("width"), w / ux)),
        ("height", length(root.attribute("height"), h / uy)),
        ("viewBox", format!("0 0 {} {}", num(w), num(h))),
    ] {
        match root
            .attributes()
            .find(|a| a.namespace().is_none() && a.name() == k)
        {
            Some(a) => edits.push((a.range_value(), v)),
            None => added.push_str(&format!(" {k}=\"{v}\"")),
        }
    }
    if !added.is_empty() {
        edits.push((tag_end..tag_end, added));
    }
    for p in doc.descendants().filter(is_page) {
        edits.push((p.range(), String::new()));
    }
    let referenced = |id: &str| {
        ['"', '\'', ')']
            .iter()
            .any(|q| svg.contains(&format!("#{id}{q}")))
    };
    let off_page = |n: &Node| {
        n.attribute("id")
            .filter(|id| !referenced(id))
            .and_then(|id| boxes.get(id))
            .is_some_and(|b| {
                b[0] >= area[2]
                    || b[1] >= area[3]
                    || b[0] + b[2] <= area[0]
                    || b[1] + b[3] <= area[1]
            })
    };
    let css_moves = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "style")
        .any(|s| s.text().is_some_and(|t| t.contains("transform")));
    let shift = format!("translate({} {})", num(-x), num(-y));
    let moved = x != 0.0 || y != 0.0;
    let is_layer = |n: &Node| {
        n.tag_name().name() == "g"
            && n.attribute((svgdoc::INKSCAPE_NS, "groupmode")) == Some("layer")
    };
    for c in root.children().filter(Node::is_element) {
        let name = c.tag_name().name();
        if !DRAWN.contains(&name) {
            continue;
        }
        if off_page(&c) {
            edits.push((c.range(), String::new()));
            continue;
        }
        if is_layer(&c) {
            drop_off_page(&c, &off_page, &is_layer, &mut edits);
        }
        if !moved {
            continue;
        }
        let own = c
            .attributes()
            .find(|a| a.namespace().is_none() && a.name() == "transform");
        let styled = c
            .attribute("style")
            .is_some_and(|s| s.contains("transform"));
        if MOVABLE.contains(&name) && !styled && !css_moves {
            match own {
                Some(a) => edits.push((
                    a.range_value(),
                    sanitize::xml_escape(&format!("{shift} {}", a.value())),
                )),
                None => {
                    let at = c.range().start + 1 + vectorfix::tag(svg, &c).len();
                    edits.push((at..at, format!(" transform=\"{shift}\"")));
                }
            }
        } else {
            let tag = vectorfix::tag(svg, &c);
            let prefix = tag.find(':').map_or("", |i| &tag[..=i]);
            let r = c.range();
            edits.push((
                r.start..r.start,
                format!("<{prefix}g transform=\"{shift}\">"),
            ));
            edits.push((r.end..r.end, format!("</{prefix}g>")));
        }
    }
    Ok(sanitize::apply_edits(svg, &edits))
}

fn drop_off_page(
    layer: &Node,
    off_page: &dyn Fn(&Node) -> bool,
    is_layer: &dyn Fn(&Node) -> bool,
    edits: &mut Vec<(Range<usize>, String)>,
) {
    for c in layer.children().filter(Node::is_element) {
        if !DRAWN.contains(&c.tag_name().name()) {
            continue;
        }
        if off_page(&c) {
            edits.push((c.range(), String::new()));
        } else if is_layer(&c) {
            drop_off_page(&c, off_page, is_layer, edits);
        }
    }
}

/// Export page `n` as a document of its own, then return to the document.
pub(crate) fn export(
    b: &mut InkscapeBackend,
    req: &ExportRequest,
    n: u64,
) -> SumiResult<ExportResult> {
    let o = &req.options;
    if o.get("ids").is_some() {
        return Err(SumiError::validation("page and ids cannot be combined")
            .with_hint("ids already chooses the area; leave out page."));
    }
    if o.get("area")
        .and_then(Value::as_str)
        .is_some_and(|a| a != "page")
    {
        return Err(SumiError::validation(
            "page and area: drawing cannot be combined",
        ));
    }
    let m = b.meta()?;
    let text = b.doc()?.text.clone();
    if req.format == "png" {
        px_area(&m, &text, n)?;
        return ops::export(b, req);
    }
    user_box(&m, &text, n)?;
    let boxes: HashMap<String, [f64; 4]> = ops::query_px(b, None)?.into_iter().skip(1).collect();
    let single = document(&text, &m, n, &boxes)?;
    let mut options = o.clone();
    if let Some(map) = options.as_object_mut() {
        map.remove("page");
    }
    let alone = ExportRequest {
        options,
        ..req.clone()
    };
    let path = b.doc()?.path.clone();
    let original = b.doc.take();
    let checked = b.text_findings.take();
    b.set_doc(single.into(), path);
    let r = Backend::export(b, &alone);
    b.doc = original;
    b.text_findings = checked;
    b.meta_cache = None;
    b.loaded_gen = None;
    r
}

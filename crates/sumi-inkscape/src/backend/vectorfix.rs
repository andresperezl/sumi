//! Rewrites of the scratch copy around what Inkscape's PDF, EPS and PS output gets wrong. The
//! document is never changed.

use super::*;
use roxmltree::{Attribute, Node};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

const RASTER: &str = "sumi-raster-mask";
const GRAPHICS: &[&str] = &[
    "g", "a", "svg", "use", "image", "text", "path", "rect", "circle", "ellipse", "line",
    "polyline", "polygon", "flowRoot",
];

#[derive(Default)]
pub(crate) struct Fixed {
    /// The copy to export, when anything had to change.
    pub text: Option<String>,
    pub warnings: Vec<Value>,
    /// Bytes of bitmap the masks cost at 96 dpi: cairo keeps them all until the file is written.
    pub mask_bytes: f64,
    pub masks: Vec<String>,
}

/// What the rasterised masks are confined to.
pub(crate) struct Frame {
    pub meta: svgdoc::Meta,
    /// Visual bounds in page pixels by id.
    pub boxes: HashMap<String, [f64; 4]>,
}

type Matrix = [f64; 6];

fn times(a: &Matrix, b: &Matrix) -> Matrix {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

impl Frame {
    /// Bounds in page pixels, with room for antialiasing.
    fn px(&self, n: &Node) -> Option<[f64; 4]> {
        let [x, y, w, h] = *self.boxes.get(n.attribute("id")?)?;
        let (mx, my) = (2.0 + w * 0.02, 2.0 + h * 0.02);
        Some([x - mx, y - my, x + w + mx, y + h + my])
    }

    /// The same box in the user space of the element's parent, or None when it cannot be told.
    fn region(&self, n: &Node) -> Option<[f64; 4]> {
        let b = self.px(n)?;
        let (ux, uy) = self.meta.units_per_px();
        if (ux / uy - 1.0).abs() > 1e-3 {
            return None;
        }
        let mut m: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        for a in n.ancestors().skip(1).filter(Node::is_element) {
            if a == n.document().root_element() {
                break;
            }
            if !matches!(a.tag_name().name(), "g" | "a" | "switch")
                || a.attribute("style")
                    .is_some_and(|s| s.contains("transform"))
            {
                return None;
            }
            if let Some(t) = a.attribute("transform") {
                m = times(&clean::num::matrix(&clean::num::parse_transform(t)?), &m);
            }
        }
        if n.document().root_element().has_attribute("transform") {
            return None;
        }
        let det = m[0] * m[3] - m[1] * m[2];
        if !det.is_finite() || det.abs() < 1e-12 {
            return None;
        }
        let (ox, oy) = self.meta.user_origin();
        let mut r = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for (px, py) in [(b[0], b[1]), (b[2], b[1]), (b[0], b[3]), (b[2], b[3])] {
            let (x, y) = (ox + px * ux - m[4], oy + py * uy - m[5]);
            let (x, y) = ((m[3] * x - m[2] * y) / det, (m[0] * y - m[1] * x) / det);
            r = [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)];
        }
        r.iter().all(|v| v.is_finite()).then_some(r)
    }

    fn bytes(&self, n: &Node, confined: bool) -> f64 {
        let (w, h) = (self.meta.width_px, self.meta.height_px);
        let [x0, y0, x1, y1] = self.px(n).filter(|_| confined).unwrap_or([0.0, 0.0, w, h]);
        if n.document().input_text().contains("inkscape:page") {
            return (x1 - x0) * (y1 - y0) * 4.0;
        }
        (x1.min(w) - x0.max(0.0)).max(0.0) * (y1.min(h) - y0.max(0.0)).max(0.0) * 4.0
    }
}

/// Elements to rasterise as a whole. Inkscape draws masks at 72 ppi otherwise, and applies the
/// opacity of a group twice when something in it is filtered, which includes our own rasterising.
fn targets<'a, 'input>(
    doc: &'a roxmltree::Document<'input>,
    sheet: &sheet::Sheet,
) -> Vec<Node<'a, 'input>> {
    let special: HashSet<roxmltree::NodeId> = doc
        .descendants()
        .filter(|n| n.is_element() && (sheet.has(n, "filter") || sheet.has(n, "mask")))
        .map(|n| n.id())
        .collect();
    if special.is_empty() {
        return Vec::new();
    }
    let by_id: HashMap<&str, Node> = doc
        .descendants()
        .filter_map(|n| Some((n.attribute("id")?, n)))
        .collect();
    // What something special is in, also by way of <use>.
    let mut holders: HashSet<roxmltree::NodeId> = HashSet::new();
    let mut grown = true;
    while grown {
        grown = false;
        for n in doc.descendants().filter(Node::is_element) {
            let used = {
                n.tag_name().name() == "use"
                    && n.attributes()
                        .find(|a| a.name() == "href")
                        .and_then(|a| by_id.get(a.value().trim().strip_prefix('#')?))
                        .is_some_and(|t| special.contains(&t.id()) || holders.contains(&t.id()))
            };
            if special.contains(&n.id()) || used {
                for a in n.ancestors().skip(1) {
                    grown |= holders.insert(a.id());
                }
                grown |= used && holders.insert(n.id());
            }
        }
    }
    let mut found: Vec<Node> = Vec::new();
    for n in doc.descendants().filter(Node::is_element) {
        if !GRAPHICS.contains(&n.tag_name().name()) || n == doc.root_element() {
            continue;
        }
        let masked = sheet.has(&n, "mask");
        let faint =
            holders.contains(&n.id()) && sheet.opacity(&n).is_some() && !sheet.has(&n, "filter");
        if !masked && !faint {
            continue;
        }
        let inside = n.ancestors().skip(1).any(|a| {
            ["clipPath", "mask", "pattern", "marker", "text"].contains(&a.tag_name().name())
                || sheet.has(&a, "filter")
                || sheet.has(&a, "mask")
                || found.contains(&a)
        });
        if !inside {
            found.push(n);
        }
    }
    found
}

/// The document with an id on every element to rasterise, or None when there is none.
pub(crate) fn name_rasterised(svg: &str) -> SumiResult<Option<String>> {
    if !svg.contains("mask") && !svg.contains("filter") {
        return Ok(None);
    }
    let doc = svgdoc::parse(svg)?;
    let found = targets(&doc, &sheet::Sheet::read(&doc));
    if found.is_empty() {
        return Ok(None);
    }
    let lacking: Vec<_> = found
        .iter()
        .filter(|n| n.attribute("id").is_none())
        .map(Node::id)
        .collect();
    if lacking.is_empty() {
        return Ok(Some(svg.to_string()));
    }
    svgdoc::assign_ids(svg, &lacking).map(Some)
}

/// The value of property `name` as set on the element itself (style beats attribute).
fn own<'a>(n: &Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attribute("style")
        .and_then(|s| {
            s.split(';').rev().find_map(|d| {
                let (k, v) = d.split_once(':')?;
                (k.trim() == name).then(|| v.trim())
            })
        })
        .or_else(|| n.attribute(name))
}

fn attr<'a, 'input>(n: &Node<'a, 'input>, name: &str) -> Option<Attribute<'a, 'input>> {
    n.attributes()
        .find(|a| a.namespace().is_none() && a.name() == name)
}

fn number(v: &str) -> Option<f64> {
    let v = v.trim();
    v.strip_suffix("px").unwrap_or(v).parse().ok()
}

/// `paged`: the output is a PDF with one page per `inkscape:page`; otherwise those are ignored.
pub(crate) fn fix(
    svg: &str,
    paged: bool,
    ids: &[String],
    frame: Option<&Frame>,
) -> SumiResult<Fixed> {
    let filtered = svg.contains("filter");
    let mut out = Fixed::default();
    if !svg.contains("opacity") && !filtered && frame.is_none() && !svg.contains(":page") {
        return Ok(out);
    }
    let doc = svgdoc::parse(svg)?;
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let sheet = sheet::Sheet::read(&doc);
    let mut wrapper = Wrapper {
        svg,
        ids,
        named: HashSet::new(),
        ends: Vec::new(),
    };
    let mut tspans: Vec<&str> = Vec::new();
    let mut doubled: Vec<&str> = Vec::new();
    let (mut ignored, mut unfixed) = (false, sheet.unsure);
    let mut lost: Vec<&str> = Vec::new();
    if let Some(frame) = frame
        && let Some(end) = svg.rfind("</")
    {
        let mut filters = String::new();
        let mut largest = 0f64;
        for (i, n) in targets(&doc, &sheet).iter().enumerate() {
            let region = frame.region(n);
            let bytes = frame.bytes(n, region.is_some());
            out.mask_bytes += bytes;
            largest = largest.max(bytes);
            out.masks.extend(n.attribute("id").map(str::to_string));
            let [x0, y0, x1, y1] = region.unwrap_or([-1e5, -1e5, 1e5, 1e5]);
            filters.push_str(&format!(
                "<filter xmlns=\"http://www.w3.org/2000/svg\" id=\"{RASTER}{i}\" filterUnits=\"userSpaceOnUse\" x=\"{x0}\" y=\"{y0}\" width=\"{}\" height=\"{}\" color-interpolation-filters=\"sRGB\"><feOffset dx=\"0\" dy=\"0\"/></filter>",
                x1 - x0,
                y1 - y0
            ));
            wrapper.wrap(n, &format!("filter=\"url(#{RASTER}{i})\""), &mut edits);
        }
        // Measured: the one being drawn exists about four times over.
        out.mask_bytes += 4.0 * largest;
        edits.push((end..end, filters));
    }
    for n in doc.descendants().filter(Node::is_element) {
        let name = n.tag_name().name();
        if name == "text"
            && let Some(o) = sheet.opacity(&n)
        {
            if o.positional {
                unfixed = true;
                doubled.extend(n.attribute("id"));
            } else {
                opaque(svg, &n, &mut edits);
                wrapper.wrap(&n, &format!("style=\"opacity:{}\"", o.value), &mut edits);
            }
        }
        // It has no effect in browsers and in Inkscape's own rendering, only in cairo's PDF.
        if matches!(name, "tspan" | "textPath") && sheet.opacity(&n).is_some() {
            opaque(svg, &n, &mut edits);
            ignored = true;
            tspans.extend(
                n.ancestors()
                    .find(|a| a.tag_name().name() == "text")
                    .and_then(|t| t.attribute("id")),
            );
        }
        if name == "page" && n.tag_name().namespace() == Some(svgdoc::INKSCAPE_NS) {
            if !paged {
                edits.push((n.range(), String::new()));
            } else if let (Some(x), Some(y)) = (attr(&n, "x"), attr(&n, "y"))
                && number(x.value()) == Some(0.0)
                && number(y.value()) == Some(0.0)
            {
                // Inkscape gives a page at the origin the size of the whole canvas.
                edits.push((x.range_value(), "0.000001".into()));
            }
        }
        if name == "use" && filtered {
            let (x, y) = (attr(&n, "x"), attr(&n, "y"));
            let at = |a: &Option<Attribute>| a.as_ref().map_or(Some(0.0), |a| number(a.value()));
            if x.is_some() || y.is_some() {
                match (at(&x), at(&y)) {
                    (Some(dx), Some(dy)) if dx == 0.0 && dy == 0.0 => {}
                    // clip-path and mask on the use would move with its transform.
                    (Some(dx), Some(dy))
                        if !own(&n, "clip-path").is_some_and(|v| v != "none")
                            && !sheet.has(&n, "mask") =>
                    {
                        move_into_transform(&n, dx, dy, &mut edits);
                    }
                    _ => lost.extend(n.attribute("id")),
                }
            }
        }
    }
    if ignored {
        tspans.dedup();
        out.warnings.push(json!({
            "code": "ignored_opacity",
            "ids": tspans,
            "message": "opacity on a tspan has no effect, here as in previews and browsers; use fill-opacity and stroke-opacity.",
        }));
    }
    if unfixed {
        out.warnings.push(json!({
            "code": "pdf_opacity",
            "ids": doubled,
            "message": "opacity that a <style> rule with >, +, ~, :first-child, @media or another unusual selector sets on text comes out twice as strong in PDF, EPS and PS; set it on the element or by class, or use fill-opacity.",
        }));
    }
    if !lost.is_empty() {
        out.warnings.push(json!({
            "code": "pdf_dropped_content",
            "ids": lost,
            "message": "Inkscape omits filtered content inside a <use> placed with x/y from PDF, EPS and PS; place it with transform=\"translate(x y)\".",
        }));
    }
    if !edits.is_empty() {
        wrapper.ends.append(&mut edits);
        out.text = Some(sanitize::apply_edits(svg, &wrapper.ends));
    }
    Ok(out)
}

/// Puts groups around elements.
struct Wrapper<'a> {
    svg: &'a str,
    /// Elements that are exported by id.
    ids: &'a [String],
    named: HashSet<String>,
    /// End tags, which go before whatever starts at the same place.
    ends: Vec<(Range<usize>, String)>,
}

impl Wrapper<'_> {
    fn wrap(&mut self, n: &Node, attrs: &str, edits: &mut Vec<(Range<usize>, String)>) {
        let r = n.range();
        let tag = tag(self.svg, n);
        let prefix = tag.find(':').map_or("", |i| &tag[..=i]);
        let mut name = String::new();
        // Whoever asks for the element by id has to get the group too.
        if let Some(id) = attr(n, "id")
            && (self.ids.iter().any(|i| i == id.value())
                || ['"', '\'']
                    .iter()
                    .any(|q| self.svg.contains(&format!("href={q}#{}{q}", id.value()))))
            && self.named.insert(id.value().to_string())
        {
            edits.push((id.range(), String::new()));
            name = format!("id=\"{}\" ", sanitize::xml_escape(id.value()));
        }
        edits.push((r.start..r.start, format!("<{prefix}g {name}{attrs}>")));
        self.ends.push((r.end..r.end, format!("</{prefix}g>")));
    }
}

/// Give the element itself full opacity, whatever rules say.
pub(crate) fn opaque(svg: &str, n: &Node, edits: &mut Vec<(Range<usize>, String)>) {
    const OPAQUE: &str = "opacity:1 !important";
    if let Some(a) = attr(n, "style") {
        let r = a.range_value();
        edits.push((r.end..r.end, format!(";{OPAQUE}")));
    } else {
        let at = n.range().start + 1 + tag(svg, n).len();
        edits.push((at..at, format!(" style=\"{OPAQUE}\"")));
    }
}

/// The element's name as written, prefix included.
pub(crate) fn tag<'a>(svg: &'a str, n: &Node) -> &'a str {
    let tag = &svg[n.range().start + 1..n.range().end];
    &tag[..tag
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .unwrap_or(0)]
}

fn move_into_transform(n: &Node, x: f64, y: f64, edits: &mut Vec<(Range<usize>, String)>) {
    let old = attr(n, "transform");
    let value = sanitize::xml_escape(&format!(
        "{} translate({x} {y})",
        old.as_ref().map_or("", |a| a.value())
    ));
    let mut new = Some(format!("transform=\"{value}\""));
    if let Some(a) = old {
        edits.push((a.range_value(), value));
        new = None;
    }
    for a in ["x", "y"].iter().filter_map(|k| attr(n, k)) {
        edits.push((a.range(), new.take().unwrap_or_default()));
    }
}

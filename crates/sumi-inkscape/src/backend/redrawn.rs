//! Inkscape draws stars, arcs, offsets and path effects from their parameters; a clean export
//! keeps only `d`. Where `d` was edited by hand the two differ: found by comparing their boxes
//! as written and rotated.

use super::ops::parse_query_all;
use super::*;
use roxmltree::Node;

const SODIPODI: &str = "http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd";
const INKSCAPE: &str = "http://www.inkscape.org/namespaces/inkscape";
const MAX_SHAPES: usize = 200;
/// CSS px.
const SLACK: f64 = 0.1;
const PREFIX: &str = "sumiredrawn";

fn parametric(n: &Node) -> bool {
    n.tag_name().name() == "path"
        && n.attribute("d").is_some()
        && (n.attribute((SODIPODI, "type")).is_some()
            || n.attribute((INKSCAPE, "original-d")).is_some())
}

/// The element again as `id`; `live` keeps the parameters Inkscape redraws it from.
fn copy(n: &Node, id: &str, live: bool) -> String {
    let mut out = format!(
        "<path xmlns=\"http://www.w3.org/2000/svg\" xmlns:sodipodi=\"{SODIPODI}\" xmlns:inkscape=\"{INKSCAPE}\" id=\"{id}\""
    );
    for a in n.attributes() {
        let prefix = match a.namespace() {
            None if a.name() != "id" => "",
            Some(SODIPODI) if live => "sodipodi:",
            Some(INKSCAPE) if live => "inkscape:",
            _ => continue,
        };
        out.push_str(&format!(
            " {prefix}{}=\"{}\"",
            a.name(),
            sanitize::xml_escape(a.value())
        ));
    }
    out + "/>"
}

/// A `redrawn_shape` warning for the shapes under `only` (all when empty).
pub(crate) fn warnings(b: &mut InkscapeBackend, only: &[String]) -> SumiResult<Vec<Value>> {
    let text = b.doc()?.text.clone();
    if !text.contains("sodipodi:type") && !text.contains("original-d") {
        return Ok(Vec::new());
    }
    let doc = svgdoc::parse(&text)?;
    let shapes: Vec<Node> = doc
        .descendants()
        .filter(Node::is_element)
        .filter(parametric)
        .filter(|n| {
            only.is_empty()
                || n.ancestors()
                    .filter_map(|a| a.attribute("id"))
                    .any(|i| only.iter().any(|o| o == i))
        })
        .take(MAX_SHAPES)
        .collect();
    if shapes.is_empty() {
        return Ok(Vec::new());
    }
    let mut scratch = text.to_string();
    let mut pairs = Vec::new();
    // from the end, so earlier offsets stay right
    for (i, n) in shapes.iter().enumerate().rev() {
        let [live, plain, turned, turned_plain] =
            ["a", "b", "c", "d"].map(|k| format!("{PREFIX}{i}{k}"));
        let turn = |s: String| {
            format!("<g xmlns=\"http://www.w3.org/2000/svg\" transform=\"rotate(33)\">{s}</g>")
        };
        scratch.insert_str(
            n.range().end,
            &[
                copy(n, &live, true),
                copy(n, &plain, false),
                turn(copy(n, &turned, true)),
                turn(copy(n, &turned_plain, false)),
            ]
            .concat(),
        );
        pairs.push((i, [(live, plain), (turned, turned_plain)]));
    }
    b.ensure_shell()?;
    b.load_scratch(&scratch)?;
    b.loaded_gen = None;
    let boxes: std::collections::HashMap<String, [f64; 4]> =
        parse_query_all(&b.run_line("query-all", None)?.out)
            .into_iter()
            .collect();
    let changed: Vec<&Node> = pairs
        .iter()
        .rev()
        .filter(|(_, pairs)| {
            pairs.iter().any(|(live, plain)| {
                matches!((boxes.get(live), boxes.get(plain)), (Some(a), Some(b))
                    if a.iter().zip(b).any(|(a, b)| (a - b).abs() > SLACK))
            })
        })
        .map(|(i, _)| &shapes[*i])
        .collect();
    if changed.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<&str> = changed.iter().filter_map(|n| n.attribute("id")).collect();
    Ok(vec![json!({
        "code": "redrawn_shape",
        "ids": ids,
        "message": format!("{} shape(s) have a d that differs from what their star, arc, offset or path-effect parameters draw. The session shows the parameters; the clean file keeps only d, so it looks different. To keep what you see, rewrite d or convert with inkscape.path.from_object first.", changed.len()),
    })])
}

//! Commands, rendering and export on top of the warm Inkscape shell.

use super::images;
use super::pdfbox;
use super::textcheck::{self, Purpose};
use super::vectorfix;
use super::*;
use std::collections::HashSet;

/// Puts every export option the shell remembers back to a known state; Inkscape keeps them
/// between `export-do` calls.
const RESET: &str = "export-id:; export-id-only:false; export-width:0; export-height:0; export-dpi:96; export-background-opacity:0; export-text-to-path:false; export-ignore-filters:false; export-plain-svg:false; export-png-compression:6; ";

// ---------------------------------------------------------------------- documents

pub(crate) fn valid_css_color(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '#' | '(' | ')' | ',' | '.' | '%' | ' ' | '/' | '-')
        })
}

pub(crate) fn blank_document(req: &NewDocument) -> SumiResult<String> {
    let ok = |v: f64| v.is_finite() && v > 0.0 && v <= 1e7;
    if !ok(req.width) || !ok(req.height) {
        return Err(SumiError::validation(
            "width and height must be positive numbers",
        ));
    }
    let unit = req.units.as_deref().unwrap_or("px");
    if !["px", "mm", "cm", "in", "pt", "pc"].contains(&unit) {
        return Err(SumiError::validation(format!(
            "unknown unit '{unit}' (px, mm, cm, in, pt, pc)"
        )));
    }
    let (w, h) = (svgdoc::fmt_num(req.width), svgdoc::fmt_num(req.height));
    let suffix = if unit == "px" { "" } else { unit };
    let mut body = String::new();
    match req.background.as_deref() {
        None | Some("transparent") | Some("none") => {}
        Some(c) if valid_css_color(c) => {
            body.push_str(&format!(
                "\n  <rect id=\"background\" x=\"0\" y=\"0\" width=\"{w}\" height=\"{h}\" fill=\"{c}\"/>"
            ));
        }
        Some(c) => {
            return Err(SumiError::validation(format!("'{c}' is not a CSS colour")));
        }
    }
    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" xmlns:inkscape=\"{}\" xmlns:sodipodi=\"http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd\" width=\"{w}{suffix}\" height=\"{h}{suffix}\" viewBox=\"0 0 {w} {h}\">{body}\n</svg>\n",
        svgdoc::INKSCAPE_NS
    ))
}

/// Inkscape names the document after the sync file; put the real name back (or drop it).
pub(crate) fn fix_docname(text: &str, name: Option<&str>) -> String {
    let Ok(doc) = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            nodes_limit: 4_000_000,
        },
    ) else {
        return text.to_string();
    };
    let root = doc.root_element();
    let Some(a) = root
        .attributes()
        .find(|a| a.name() == "docname" && a.namespace().is_some_and(|n| n.contains("sodipodi")))
    else {
        return text.to_string();
    };
    match name {
        Some(n) => {
            let r = a.range_value();
            format!(
                "{}{}{}",
                &text[..r.start],
                sanitize::xml_escape(n),
                &text[r.end..]
            )
        }
        None => {
            let r = a.range();
            let mut start = r.start;
            let b = text.as_bytes();
            while start > 0 && b[start - 1].is_ascii_whitespace() {
                start -= 1;
            }
            format!("{}{}", &text[..start], &text[r.end..])
        }
    }
}

// ---------------------------------------------------------------------- dispatch

pub(crate) fn call(
    b: &mut InkscapeBackend,
    cmd: &str,
    params: Value,
    ctx: &CallContext,
) -> SumiResult<Value> {
    if !cmd.starts_with("inkscape.") {
        return Err(SumiError::unsupported(format!(
            "{cmd} is not an Inkscape command"
        )));
    }
    let deadline = ctx.deadline;
    match cmd {
        "inkscape.action.list" => action_list(b, &params),
        "inkscape.font.list" => super::fonts::list(b, &params),
        "inkscape.query" => query(b, &params, deadline),
        "inkscape.text.measure" => super::measure::measure(b, &params, deadline),
        "inkscape.path.boolean" => {
            let op = str_param(&params, "op")?;
            let verb = match op.as_str() {
                "union" | "difference" | "intersection" | "exclusion" | "division" | "cut"
                | "combine" => format!("path-{op}"),
                other => {
                    return Err(SumiError::validation(format!(
                        "unknown boolean op '{other}'"
                    )));
                }
            };
            geometry(b, &params, &verb, deadline)
        }
        "inkscape.path.break_apart" => geometry(b, &params, "path-break-apart", deadline),
        "inkscape.path.simplify" => geometry(b, &params, "path-simplify", deadline),
        "inkscape.path.stroke_to_path" => geometry(b, &params, "object-stroke-to-path", deadline),
        "inkscape.object.to_path" => geometry(b, &params, "object-to-path", deadline),
        "inkscape.object.align" => {
            let mut parts: Vec<String> = Vec::new();
            for k in ["h", "v"] {
                if let Some(v) = params.get(k).and_then(Value::as_str) {
                    parts.push(v.to_string());
                }
            }
            if parts.is_empty() {
                return Err(SumiError::validation("give h and/or v"));
            }
            parts.push(
                params
                    .get("relative_to")
                    .and_then(Value::as_str)
                    .unwrap_or("selection")
                    .to_string(),
            );
            if params.get("as_group").and_then(Value::as_bool) == Some(true) {
                parts.push("group".into());
            }
            geometry(
                b,
                &params,
                &format!("object-align:{}", parts.join(" ")),
                deadline,
            )
        }
        "inkscape.object.distribute" => {
            let mode = str_param(&params, "mode")?;
            geometry(b, &params, &format!("object-distribute:{mode}"), deadline)
        }
        "inkscape.action.run" => action_run(b, &params, deadline),
        "inkscape.trace" => super::trace::trace(b, &params, ctx),
        other => Err(SumiError::unsupported(format!(
            "{other} is not implemented by the Inkscape backend"
        ))),
    }
}

fn str_param(p: &Value, key: &str) -> SumiResult<String> {
    p.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| SumiError::validation(format!("'{key}' is required")))
}

pub(super) fn str_list(p: &Value, key: &str) -> Vec<String> {
    p.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn host_errors(out: &ShellOutput) -> SumiResult<()> {
    let bad: Vec<&String> = out
        .err
        .iter()
        .filter(|l| l.contains("could not find action") || l.contains("Invalid"))
        .collect();
    if bad.is_empty() {
        Ok(())
    } else {
        Err(SumiError::host(format!(
            "Inkscape rejected the actions: {}",
            bad.iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        ))
        .with_detail("host_message", json!(out.err)))
    }
}

fn require_ids(b: &InkscapeBackend, ids: &[String]) -> SumiResult<()> {
    let text = b.doc()?.text.clone();
    let doc = svgdoc::parse(&text)?;
    let have = svgdoc::all_ids(&doc);
    let missing: Vec<&String> = ids.iter().filter(|i| !have.contains(*i)).collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(SumiError::not_found(format!(
        "no element with id {}",
        missing
            .iter()
            .map(|s| format!("'{s}'"))
            .collect::<Vec<_>>()
            .join(", ")
    ))
    .with_detail("missing", json!(missing)))
}

// ---------------------------------------------------------------------- query

pub(crate) type PxBox = (String, [f64; 4]);

pub(crate) fn parse_query_all(lines: &[String]) -> Vec<PxBox> {
    lines
        .iter()
        .filter_map(|l| {
            let mut it = l.rsplitn(5, ',');
            let h = it.next()?.trim().parse().ok()?;
            let w = it.next()?.trim().parse().ok()?;
            let y = it.next()?.trim().parse().ok()?;
            let x = it.next()?.trim().parse().ok()?;
            let id = it.next()?.to_string();
            Some((id, [x, y, w, h]))
        })
        .collect()
}

/// Visual bounding boxes of every object (CSS px, page origin), Inkscape's first entry being the
/// whole drawing.
pub(crate) fn query_px(
    b: &mut InkscapeBackend,
    deadline: Option<Instant>,
) -> SumiResult<Vec<PxBox>> {
    b.ensure_synced()?;
    let out = b.run_line("query-all", deadline)?;
    Ok(parse_query_all(&out.out))
}

fn round6(v: f64) -> f64 {
    (v * 1e6).round() / 1e6
}

pub(crate) fn bbox_json(m: &svgdoc::Meta, p: &[f64; 4]) -> Value {
    let (ux, uy) = m.units_per_px();
    let (ox, oy) = m.user_origin();
    json!({
        "x": round6(ox + p[0] * ux),
        "y": round6(oy + p[1] * uy),
        "width": round6(p[2] * ux),
        "height": round6(p[3] * uy),
    })
}

fn query(b: &mut InkscapeBackend, params: &Value, deadline: Option<Instant>) -> SumiResult<Value> {
    let mut wanted = str_list(params, "ids");
    let selector = params.get("selector").and_then(Value::as_str);
    if let Some(sel) = selector {
        let sels = svgdoc::parse_selector(sel)
            .map_err(|e| SumiError::validation(format!("selector '{sel}': {e}")))?;
        let text = b.doc()?.text.clone();
        let doc = svgdoc::parse(&text)?;
        let nodes = svgdoc::select(&doc, &sels);
        let lacking: Vec<_> = nodes
            .iter()
            .filter(|n| n.attribute("id").is_none())
            .map(|n| n.id())
            .collect();
        let doc_text = if lacking.is_empty() {
            None
        } else {
            Some(svgdoc::assign_ids(&text, &lacking)?)
        };
        drop(doc);
        let text = match doc_text {
            Some(t) => {
                b.commit_text(t.clone(), false)?;
                Arc::<str>::from(t)
            }
            None => text,
        };
        let doc = svgdoc::parse(&text)?;
        for n in svgdoc::select(&doc, &sels) {
            if let Some(id) = n.attribute("id") {
                wanted.push(id.to_string());
            }
        }
    }
    let filtered = params.get("ids").is_some() || selector.is_some();
    if filtered {
        require_ids(b, &wanted)?;
    }
    let (overflow, warnings) = if !filtered || textcheck::has_flowed(b, &wanted)? {
        let only = filtered.then_some(wanted.as_slice());
        let f = textcheck::findings(b, deadline)?;
        let mut w = f.warnings(Purpose::Render, only);
        w.retain(|w| w["code"] == "text_overflow");
        (f.overflow_ids(only), w)
    } else {
        (Vec::new(), Vec::new())
    };
    let m = b.meta()?;
    let known: HashSet<String> = {
        let text = b.doc()?.text.clone();
        svgdoc::all_ids(&svgdoc::parse(&text)?)
    };
    let boxes = query_px(b, deadline)?;
    let want: HashSet<&String> = wanted.iter().collect();
    // The first entry is the root element (the whole drawing).
    let items: Vec<Value> = boxes
        .iter()
        .skip(1)
        .filter(|(id, _)| known.contains(id) && (!filtered || want.contains(id)))
        .map(|(id, p)| {
            let mut v = bbox_json(&m, p);
            v.as_object_mut().unwrap().insert("id".into(), json!(id));
            v
        })
        .collect();
    let mut out = json!({ "items": items });
    if !overflow.is_empty() {
        out["overflow"] = json!(overflow);
    }
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}

// ---------------------------------------------------------------------- geometry commands

fn geometry(
    b: &mut InkscapeBackend,
    params: &Value,
    actions: &str,
    deadline: Option<Instant>,
) -> SumiResult<Value> {
    let ids = str_list(params, "ids");
    if ids.is_empty() {
        return Err(SumiError::validation("ids must list at least one element"));
    }
    if ids
        .iter()
        .any(|i| i.contains(|c: char| c == ',' || c == ';' || c.is_whitespace()) || i.is_empty())
    {
        return Err(SumiError::validation(
            "ids must not be empty or contain ',' ';' or whitespace",
        )
        .with_hint(
            "Give such an element another id first: svg.get(id).set({id: 'new-id'}) in a script.",
        ));
    }
    require_ids(b, &ids)?;
    let outlines = ["object-to-path", "object-stroke-to-path"].contains(&actions)
        || actions.starts_with("path-");
    let warnings = if outlines {
        textcheck::findings(b, deadline)?.warnings(Purpose::Outline, Some(&ids))
    } else {
        Vec::new()
    };
    // Inkscape keeps `style` but drops presentation attributes (fill="...") on its results:
    // fold them into style for the operation and put them back afterwards.
    let original = b.doc()?.text.clone();
    let moved = match svgdoc::presentation_to_style_tracked(&original, &ids)? {
        Some((text, moved)) => {
            b.commit_text(text, false)?;
            moved
        }
        None => Vec::new(),
    };
    let mut result = geometry_inner(b, &ids, actions, deadline);
    if result.is_err() && !moved.is_empty() {
        // The command failed: leave the document exactly as it was.
        b.commit_text(original.to_string(), false)?;
    }
    if result.is_ok() && !moved.is_empty() {
        let restored = svgdoc::style_to_presentation(&b.doc()?.text.clone(), &moved)?;
        if restored.as_str() != &*b.doc()?.text
            && let Err(e) = b.commit_text(restored, false)
        {
            result = Err(e);
        }
    }
    if result.is_ok() && actions == "object-stroke-to-path" {
        let painted: Vec<&str> = moved.iter().map(|m| m.0.as_str()).collect();
        let tidy = svgdoc::tidy_outlines(&b.doc()?.text, &ids, &painted)?;
        if let Err(e) = b.commit_text(tidy, false) {
            result = Err(e);
        }
    }
    if result.is_err() {
        // Inkscape's copy may have been edited; resync before the next use.
        b.loaded_gen = None;
    }
    if !warnings.is_empty()
        && let Ok(v) = result.as_mut()
    {
        v["warnings"] = json!(warnings);
    }
    result
}

fn geometry_inner(
    b: &mut InkscapeBackend,
    ids: &[String],
    actions: &str,
    deadline: Option<Instant>,
) -> SumiResult<Value> {
    b.ensure_synced()?;
    let out_file = b.scratch_file("svg")?;
    let line = format!(
        "select-clear; select-by-id:{}; {actions}; select-list; select-clear; {RESET}export-filename:{}; export-type:svg; export-overwrite; export-do",
        ids.join(","),
        out_file.display()
    );
    let out = b.run_line(&line, deadline)?;
    host_errors(&out)?;
    let produced = std::fs::read_to_string(&out_file).map_err(|_| {
        SumiError::host("Inkscape produced no output document")
            .with_detail("host_message", json!(out.err))
    });
    let _ = std::fs::remove_file(&out_file);
    let produced = produced?;
    let new_text = b.accept_output(&produced)?;
    let result_ids: Vec<String> = out
        .out
        .iter()
        .filter_map(|l| l.split_whitespace().next().map(str::to_string))
        .collect();
    let have = svgdoc::all_ids(&svgdoc::parse(&new_text)?);
    let removed: Vec<&String> = ids.iter().filter(|i| !have.contains(*i)).collect();
    b.commit_text(new_text, true)?;
    Ok(json!({ "ids": result_ids, "removed": removed }))
}

fn action_run(
    b: &mut InkscapeBackend,
    params: &Value,
    deadline: Option<Instant>,
) -> SumiResult<Value> {
    let acts = str_list(params, "actions");
    if acts.is_empty() {
        return Err(SumiError::validation(
            "actions must list at least one action",
        ));
    }
    let mut denied = Vec::new();
    for a in &acts {
        if let Some(why) = actions::refusal(a) {
            denied.push(json!({"action": a, "reason": why}));
        } else if !b.headless_actions.is_empty() {
            let name = actions::action_name(a).unwrap_or("");
            if !b.headless_actions.iter().any(|(n, _)| n == name) {
                denied
                    .push(json!({"action": a, "reason": "not in Inkscape's headless action list"}));
            }
        }
    }
    if !denied.is_empty() {
        let names: Vec<String> = denied
            .iter()
            .filter_map(|d| d["action"].as_str().map(str::to_string))
            .collect();
        return Err(
            SumiError::permission(format!("action(s) not allowed: {}", names.join(", ")))
                .with_hint("Run inkscape.action.list to see allowed actions.")
                .with_detail("denied", Value::Array(denied)),
        );
    }
    let mutating = acts
        .iter()
        .any(|a| !actions::is_read_only(actions::action_name(a).unwrap_or("")));
    let r = action_run_inner(b, &acts, mutating, deadline);
    if r.is_err() {
        b.loaded_gen = None;
    }
    r
}

fn action_run_inner(
    b: &mut InkscapeBackend,
    acts: &[String],
    mutating: bool,
    deadline: Option<Instant>,
) -> SumiResult<Value> {
    b.ensure_synced()?;
    let mut line = format!("select-clear; {}", acts.join("; "));
    let out_file = if mutating {
        let f = b.scratch_file("svg")?;
        line.push_str(&format!(
            "; select-clear; {RESET}export-filename:{}; export-type:svg; export-overwrite; export-do",
            f.display()
        ));
        Some(f)
    } else {
        None
    };
    let out = b.run_line(&line, deadline)?;
    if let Some(f) = out_file {
        let produced = std::fs::read_to_string(&f).map_err(|_| {
            SumiError::host("Inkscape produced no output document")
                .with_detail("host_message", json!(out.err))
        });
        let _ = std::fs::remove_file(&f);
        let text = b.accept_output(&produced?)?;
        b.commit_text(text, true)?;
    }
    Ok(json!({ "output": out.out, "warnings": out.err }))
}

fn action_list(b: &mut InkscapeBackend, params: &Value) -> SumiResult<Value> {
    if b.headless_actions.is_empty() {
        b.ensure_shell()?;
    }
    let query = params
        .get("query")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase);
    let allowed_only = params
        .get("allowed_only")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let list: Vec<Value> = b
        .headless_actions
        .iter()
        .map(|(n, d)| (n, d, actions::name_allowed(n)))
        .filter(|(_, _, a)| *a || !allowed_only)
        .filter(|(n, d, _)| {
            query.as_ref().is_none_or(|q| {
                n.to_ascii_lowercase().contains(q) || d.to_ascii_lowercase().contains(q)
            })
        })
        .map(|(n, d, a)| json!({"name": n, "description": d, "allowed": a}))
        .collect();
    Ok(json!({ "actions": list }))
}

// ---------------------------------------------------------------------- rendering

pub(crate) fn parse_color(s: &str) -> Option<(String, f64)> {
    let t = s.trim().to_ascii_lowercase();
    if t == "transparent" || t == "none" {
        return Some(("#000000".into(), 0.0));
    }
    if let Some(h) = t.strip_prefix('#') {
        if !h.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let x = |i: usize, n: usize| u8::from_str_radix(&h[i..i + n], 16).ok();
        let dbl = |c: char| u8::from_str_radix(&format!("{c}{c}"), 16).ok();
        let cs: Vec<char> = h.chars().collect();
        let (r, g, bl, a) = match h.len() {
            3 => (dbl(cs[0])?, dbl(cs[1])?, dbl(cs[2])?, 255),
            4 => (dbl(cs[0])?, dbl(cs[1])?, dbl(cs[2])?, dbl(cs[3])?),
            6 => (x(0, 2)?, x(2, 2)?, x(4, 2)?, 255),
            8 => (x(0, 2)?, x(2, 2)?, x(4, 2)?, x(6, 2)?),
            _ => return None,
        };
        return Some((format!("#{r:02x}{g:02x}{bl:02x}"), a as f64 / 255.0));
    }
    if let Some(inner) = t
        .strip_prefix("rgba(")
        .or_else(|| t.strip_prefix("rgb("))
        .and_then(|r| r.strip_suffix(')'))
    {
        let nums: Vec<&str> = inner
            .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
            .filter(|p| !p.is_empty())
            .collect();
        if nums.len() < 3 || nums.len() > 4 {
            return None;
        }
        let chan = |p: &str| -> Option<u8> {
            let v = match p.strip_suffix('%') {
                Some(pct) => pct.parse::<f64>().ok()? * 2.55,
                None => p.parse::<f64>().ok()?,
            };
            Some(v.clamp(0.0, 255.0).round() as u8)
        };
        let a = match nums.get(3) {
            Some(p) => match p.strip_suffix('%') {
                Some(pct) => pct.parse::<f64>().ok()? / 100.0,
                None => p.parse::<f64>().ok()?,
            }
            .clamp(0.0, 1.0),
            None => 1.0,
        };
        return Some((
            format!(
                "#{:02x}{:02x}{:02x}",
                chan(nums[0])?,
                chan(nums[1])?,
                chan(nums[2])?
            ),
            a,
        ));
    }
    if !t.is_empty() && t.chars().all(|c| c.is_ascii_alphabetic()) {
        return named_color(&t).map(|h| (h.to_string(), 1.0));
    }
    None
}

fn named_color(n: &str) -> Option<&'static str> {
    Some(match n {
        "white" => "#ffffff",
        "black" => "#000000",
        "red" => "#ff0000",
        "green" => "#008000",
        "lime" => "#00ff00",
        "blue" => "#0000ff",
        "yellow" => "#ffff00",
        "cyan" | "aqua" => "#00ffff",
        "magenta" | "fuchsia" => "#ff00ff",
        "gray" | "grey" => "#808080",
        "silver" => "#c0c0c0",
        "maroon" => "#800000",
        "olive" => "#808000",
        "navy" => "#000080",
        "purple" => "#800080",
        "teal" => "#008080",
        "orange" => "#ffa500",
        "pink" => "#ffc0cb",
        "brown" => "#a52a2a",
        "gold" => "#ffd700",
        "lightgray" | "lightgrey" => "#d3d3d3",
        "darkgray" | "darkgrey" => "#a9a9a9",
        "transparent" => "#000000",
        _ => return None,
    })
}

struct Exp<'a> {
    ty: &'a str,
    out: &'a Path,
    area: Option<[f64; 4]>,
    width: Option<u32>,
    height: Option<u32>,
    dpi: Option<f64>,
    bg: Option<(String, f64)>,
    ids: &'a [String],
    id_only: bool,
    text_to_path: bool,
    plain: bool,
    compression: u8,
}

fn export_line(e: &Exp) -> String {
    let mut l = String::from(RESET);
    if let Some(a) = e.area {
        l.push_str(&format!(
            "export-area:{}:{}:{}:{}; ",
            a[0], a[1], a[2], a[3]
        ));
    }
    l.push_str(&format!(
        "export-filename:{}; export-type:{}; export-overwrite; ",
        e.out.display(),
        e.ty
    ));
    if e.ty == "png" {
        l.push_str(&format!("export-png-compression:{}; ", e.compression));
    }
    if let Some(w) = e.width {
        l.push_str(&format!("export-width:{w}; "));
    }
    if let Some(h) = e.height {
        l.push_str(&format!("export-height:{h}; "));
    }
    if let Some(d) = e.dpi {
        l.push_str(&format!("export-dpi:{d}; "));
    }
    if let Some((hex, a)) = &e.bg {
        l.push_str(&format!(
            "export-background:{hex}; export-background-opacity:{a}; "
        ));
    }
    if e.id_only && !e.ids.is_empty() {
        l.push_str(&format!("export-id:{}; export-id-only; ", e.ids.join(",")));
    }
    if e.text_to_path {
        l.push_str("export-text-to-path; ");
    }
    if e.plain {
        l.push_str("export-plain-svg; ");
    }
    l.push_str("export-do");
    l
}

fn run_export(
    b: &mut InkscapeBackend,
    e: &Exp,
    deadline: Option<Instant>,
) -> SumiResult<ShellOutput> {
    let line = export_line(e);
    let _ = std::fs::remove_file(e.out);
    let out = b.run_line(&line, deadline)?;
    if e.id_only || e.text_to_path || e.plain {
        b.loaded_gen = None;
    }
    if !e.out.exists() {
        return Err(SumiError::host(format!(
            "Inkscape did not write the {} output{}",
            e.ty,
            if out.err.is_empty() {
                String::new()
            } else {
                format!(": {}", out.err.join("; "))
            }
        ))
        .with_detail("host_message", json!(out.err)));
    }
    Ok(out)
}

pub(crate) fn preview(b: &mut InkscapeBackend, req: &PreviewRequest) -> SumiResult<PreviewImage> {
    let m = b.meta()?;
    let (ux, uy) = m.units_per_px();
    let (ox, oy) = m.user_origin();
    let area = match (&req.region, req.page) {
        (Some(_), Some(_)) => {
            return Err(SumiError::validation("page and region cannot be combined")
                .with_hint("region is in the document's coordinates: give it alone."));
        }
        (None, Some(n)) => pages::px_area(&m, &b.doc()?.text.clone(), n.into())?,
        (Some(r), None) => {
            if !(r.width > 0.0 && r.height > 0.0 && r.width.is_finite() && r.height.is_finite()) {
                return Err(SumiError::validation(
                    "region width and height must be positive",
                ));
            }
            let x0 = (r.x - ox) / ux;
            let y0 = (r.y - oy) / uy;
            [x0, y0, x0 + r.width / ux, y0 + r.height / uy]
        }
        (None, None) => [0.0, 0.0, m.width_px, m.height_px],
    };
    let size = req.max_size.clamp(16, 4096);
    let (aw, ah) = (area[2] - area[0], area[3] - area[1]);
    let (width, height) = if aw >= ah {
        (Some(size), None)
    } else {
        (None, Some(size))
    };
    let bg = match &req.background {
        Some(c) => Some(
            parse_color(c)
                .ok_or_else(|| SumiError::validation(format!("'{c}' is not a CSS colour")))?,
        ),
        None => None,
    };
    let mut warnings = textcheck::findings(b, None)?
        .on_page(req.page)
        .warnings(Purpose::Render, None);
    b.ensure_synced()?;
    warnings.extend(image_warnings(b, &[])?);
    let out = b.scratch_file("png")?;
    let e = Exp {
        ty: "png",
        out: &out,
        area: Some(area),
        width,
        height,
        dpi: None,
        bg,
        ids: &[],
        id_only: false,
        text_to_path: false,
        plain: false,
        compression: 1,
    };
    let r = run_export(b, &e, None);
    if let Err(e) = r {
        let _ = std::fs::remove_file(&out);
        return Err(e);
    }
    let (w, h) = png_size(&out).ok_or_else(|| SumiError::host("Inkscape wrote an invalid PNG"))?;
    place_file(&out, &req.path)?;
    Ok(PreviewImage {
        path: req.path.clone(),
        width: w,
        height: h,
        warnings,
    })
}

fn image_warnings(b: &InkscapeBackend, only: &[String]) -> SumiResult<Vec<Value>> {
    let doc = b.doc()?;
    let base = doc.path.as_deref().and_then(Path::parent);
    images::warnings(&doc.text, base, &b.undecodable, only)
}

pub(crate) fn export(b: &mut InkscapeBackend, req: &ExportRequest) -> SumiResult<ExportResult> {
    let o = &req.options;
    let fmt = req.format.as_str();
    if !["png", "pdf", "svg", "plain-svg", "eps", "ps"].contains(&fmt) {
        return Err(SumiError::validation(format!(
            "Inkscape cannot export '{fmt}' (png, pdf, svg, plain-svg, eps, ps)"
        )));
    }
    let text = b.doc()?.text.clone();
    let ids = str_list(o, "ids");
    let text_to_path = o
        .get("text_to_path")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let svg_like = fmt == "svg" || fmt == "plain-svg";
    if fmt == "svg" && !text_to_path && ids.is_empty() {
        let warnings = image_warnings(b, &ids)?;
        return write_svg(b, req, &text).map(|r| ExportResult { warnings, ..r });
    }
    require_ids(b, &ids)?;
    let purpose = if text_to_path {
        Some(Purpose::Outline)
    } else if fmt == "png" {
        Some(Purpose::Render)
    } else {
        (!svg_like).then_some(Purpose::Vector)
    };
    let mut warnings = match purpose {
        Some(p) => {
            let page = pages::wanted(o)?.map(|n| n.min(u32::MAX as u64) as u32);
            textcheck::findings(b, None)?
                .on_page(page)
                .warnings(p, (!ids.is_empty()).then_some(ids.as_slice()))
        }
        None => Vec::new(),
    };
    let m = b.meta()?;
    b.ensure_synced()?;
    warnings.extend(image_warnings(b, &ids)?);
    let ext = if svg_like { "svg" } else { fmt };
    let mut max_dpi = None;
    let vector = matches!(fmt, "pdf" | "eps" | "ps");
    // Asks Inkscape about the document itself, so before anything else is loaded.
    let area = if svg_like {
        None
    } else {
        Some(export_area(b, o, &m, &ids)?)
    };
    let text = if text_to_path {
        let outlined = outline::outline(b, &text)?;
        if fmt == "svg" && ids.is_empty() {
            return write_svg(b, req, &outlined).map(|r| ExportResult { warnings, ..r });
        }
        if !vector {
            b.load_scratch(&outlined)?;
        }
        outlined.into()
    } else {
        text
    };
    let paged =
        fmt == "pdf" && ids.is_empty() && o.get("area").and_then(Value::as_str) != Some("drawing");
    if vector {
        let named = vectorfix::name_rasterised(&text)?;
        let frame = match &named {
            Some(t) => {
                if text_to_path || **t != *text {
                    b.loaded_gen = None;
                    b.load_scratch(t)?;
                }
                let boxes = b.run_line("query-all", None)?.out;
                Some(vectorfix::Frame {
                    meta: m.clone(),
                    boxes: parse_query_all(&boxes).into_iter().collect(),
                })
            }
            None => None,
        };
        let source = named.as_deref().unwrap_or(&text);
        let fixed = vectorfix::fix(source, paged, &ids, frame.as_ref())?;
        warnings.extend(fixed.warnings);
        if fixed.mask_bytes > 0.0 {
            let dpi = o.get("dpi").and_then(Value::as_f64).unwrap_or(VECTOR_DPI);
            let need = fixed.mask_bytes * (dpi / 96.0).powi(2);
            let room = b.env.memory.tightest().headroom() as f64 * 0.8;
            if need > room {
                let fits = (dpi * (room / need).sqrt()).floor().max(dpi.min(72.0));
                max_dpi = Some(fits);
                let human = |v: f64| sumi_core::memory::human(v as u64);
                warnings.push(json!({
                    "code": "low_resolution_mask",
                    "ids": fixed.masks,
                    "message": format!("masks and filters were rasterised at {fits} instead of {dpi} dpi: at {dpi} the {} masked elements need about {} of memory and {} can be used now. Use clip-path or gradient stop-opacity instead of mask, mask smaller areas, or close sessions you do not need.", fixed.masks.len(), human(need), human(room)),
                }));
            }
        }
        let scratch = fixed
            .text
            .or_else(|| text_to_path.then(|| source.to_string()));
        if let Some(scratch) = scratch {
            b.loaded_gen = None;
            b.load_scratch(&scratch)?;
        }
    }
    let out = b.scratch_file(ext)?;
    let result = export_inner(b, req, &m, area, paged, max_dpi, &out);
    if text_to_path {
        b.loaded_gen = None;
    }
    let _ = std::fs::remove_file(&out);
    result.map(|r| ExportResult { warnings, ..r })
}

/// What to export, in page pixels.
fn export_area(
    b: &mut InkscapeBackend,
    o: &Value,
    m: &svgdoc::Meta,
    ids: &[String],
) -> SumiResult<[f64; 4]> {
    if let Some(n) = pages::wanted(o)? {
        return pages::px_area(m, &b.doc()?.text, n);
    }
    let page = [0.0, 0.0, m.width_px, m.height_px];
    if !ids.is_empty() {
        let boxes = query_px(b, None)?;
        let hit: Vec<&[f64; 4]> = boxes
            .iter()
            .filter(|(id, _)| ids.contains(id))
            .map(|(_, p)| p)
            .collect();
        if hit.is_empty() {
            return Err(SumiError::not_found(
                "none of the ids has a visible bounding box",
            ));
        }
        let x0 = hit.iter().map(|p| p[0]).fold(f64::MAX, f64::min);
        let y0 = hit.iter().map(|p| p[1]).fold(f64::MAX, f64::min);
        let x1 = hit.iter().map(|p| p[0] + p[2]).fold(f64::MIN, f64::max);
        let y1 = hit.iter().map(|p| p[1] + p[3]).fold(f64::MIN, f64::max);
        return Ok([x0, y0, x1, y1]);
    }
    if o.get("area").and_then(Value::as_str) == Some("drawing") {
        let boxes = query_px(b, None)?;
        if let Some((_, p)) = boxes.first()
            && p[2] > 0.0
            && p[3] > 0.0
        {
            return Ok([p[0], p[1], p[0] + p[2], p[1] + p[3]]);
        }
    }
    Ok(page)
}

/// Write SVG `text` whose references are those of the document, for where it goes.
fn write_svg(b: &InkscapeBackend, req: &ExportRequest, text: &str) -> SumiResult<ExportResult> {
    let embed = req.options.get("embed_images").and_then(Value::as_bool) == Some(true);
    let text = b.relocated(text, &req.path, embed)?;
    if let Some(opts) = clean_options(&req.options) {
        return write_clean(&req.path, &text, &opts);
    }
    let data = svg_bytes(&req.path, &text)?;
    write_atomic(&req.path, &data)?;
    Ok(ExportResult {
        path: req.path.clone(),
        bytes: data.len() as u64,
        bytes_before: None,
        location: None,
        width: None,
        height: None,
        warnings: Vec::new(),
    })
}

/// The loaded document as plain SVG with its text converted to paths.
pub(crate) fn export_outlines(b: &mut InkscapeBackend, out: &Path) -> SumiResult<ShellOutput> {
    let e = Exp {
        ty: "svg",
        out,
        area: None,
        width: None,
        height: None,
        dpi: None,
        bg: None,
        ids: &[],
        id_only: false,
        text_to_path: true,
        plain: true,
        compression: 6,
    };
    run_export(b, &e, None)
}

/// Resolution of what has to be rasterised in a PDF, EPS or PS; Inkscape's default is 96.
const VECTOR_DPI: f64 = 300.0;

#[allow(clippy::too_many_arguments)]
fn export_inner(
    b: &mut InkscapeBackend,
    req: &ExportRequest,
    m: &svgdoc::Meta,
    area: Option<[f64; 4]>,
    paged: bool,
    max_dpi: Option<f64>,
    out: &Path,
) -> SumiResult<ExportResult> {
    let o = &req.options;
    let fmt = req.format.as_str();
    let svg_like = fmt == "svg" || fmt == "plain-svg";
    let ids = str_list(o, "ids");
    let ids = ids.as_slice();
    let id_only = o.get("id_only").and_then(Value::as_bool).unwrap_or(false);
    let width = o.get("width").and_then(Value::as_u64).map(|v| v as u32);
    let height = o.get("height").and_then(Value::as_u64).map(|v| v as u32);
    let dpi = o.get("dpi").and_then(Value::as_f64);
    let bg = match o.get("background").and_then(Value::as_str) {
        Some(c) => Some(
            parse_color(c)
                .ok_or_else(|| SumiError::validation(format!("'{c}' is not a CSS colour")))?,
        ),
        None => None,
    };
    let boxes = pdfbox::options(o, m, &b.doc()?.text)?;
    let date = pdfbox::date(o)?;
    if boxes.is_some() && !ids.is_empty() {
        return Err(SumiError::validation(
            "trim and bleed cannot be combined with ids",
        ));
    }
    if fmt == "png" {
        png_fits(area, width, height, dpi)?;
    }
    let ty = if svg_like { "svg" } else { fmt };
    let e = Exp {
        ty,
        out,
        area,
        width,
        height,
        dpi: if matches!(fmt, "pdf" | "eps" | "ps") {
            max_dpi.or(Some(dpi.unwrap_or(VECTOR_DPI)))
        } else if width.is_none() && height.is_none() {
            dpi
        } else {
            None
        },
        bg,
        ids,
        id_only,
        text_to_path: false,
        plain: fmt == "plain-svg",
        compression: 6,
    };
    run_export(b, &e, None)?;
    if svg_like {
        let produced = std::fs::read_to_string(out)
            .map_err(|e| SumiError::io(format!("{}: {e}", out.display())))?;
        let text = b.accept_output(&produced)?;
        return write_svg(b, req, &text);
    }
    let (w, h) = if fmt == "png" {
        png_size(out)
            .map(|(w, h)| (Some(w), Some(h)))
            .unwrap_or((None, None))
    } else {
        (None, None)
    };
    let sizes = if paged {
        pdfbox::page_sizes(m, &b.doc()?.text)?
    } else {
        Vec::new()
    };
    if boxes.is_some() || date.is_some() || !sizes.is_empty() {
        pdfbox::apply(out, boxes, date.as_deref(), &sizes)?;
    }
    if fmt == "eps" || fmt == "ps" {
        strip_creation_date(out)?;
    }
    let bytes = place_file(out, &req.path)?;
    Ok(ExportResult {
        path: req.path.clone(),
        bytes,
        bytes_before: None,
        location: None,
        width: w,
        height: h,
        warnings: Vec::new(),
    })
}

/// cairo has no larger images: Inkscape aborts on an assertion.
fn png_fits(
    area: Option<[f64; 4]>,
    width: Option<u32>,
    height: Option<u32>,
    dpi: Option<f64>,
) -> SumiResult<()> {
    const MAX: f64 = 32767.0;
    let (w, h) = area.map_or((1.0, 1.0), |a| (a[2] - a[0], a[3] - a[1]));
    let size = match (width.map(f64::from), height.map(f64::from)) {
        (Some(x), Some(y)) => (x, y),
        (Some(x), None) => (x, x * h / w),
        (None, Some(y)) => (y * w / h, y),
        (None, None) => (
            w * dpi.unwrap_or(96.0) / 96.0,
            h * dpi.unwrap_or(96.0) / 96.0,
        ),
    };
    if size.0.max(size.1).round() <= MAX {
        return Ok(());
    }
    Err(SumiError::new(
        ErrorCode::ResourceLimit,
        format!(
            "a PNG of {:.0}x{:.0} pixels: Inkscape can draw at most {MAX} on a side",
            size.0, size.1
        ),
    )
    .with_hint(
        "Export smaller, export pdf or svg, or export parts (ids of frame rects) and join them.",
    ))
}

fn svg_bytes(path: &Path, text: &str) -> SumiResult<Vec<u8>> {
    if path
        .to_string_lossy()
        .to_ascii_lowercase()
        .ends_with(".svgz")
    {
        gzip_bytes(text.as_bytes()).map_err(SumiError::io)
    } else {
        Ok(text.as_bytes().to_vec())
    }
}

fn clean_options(o: &Value) -> Option<clean::Options> {
    (o.get("clean").and_then(Value::as_bool) == Some(true)).then(|| clean::Options {
        precision: o
            .get("precision")
            .and_then(Value::as_u64)
            .unwrap_or(3)
            .min(8) as u8,
        keep_ids: o.get("keep_ids").and_then(Value::as_bool) == Some(true),
        isolated: o.get("id_only").and_then(Value::as_bool) == Some(true)
            && !str_list(o, "ids").is_empty(),
    })
}

fn write_clean(path: &Path, text: &str, opts: &clean::Options) -> SumiResult<ExportResult> {
    let before = svg_bytes(path, text)?.len() as u64;
    let data = svg_bytes(path, &clean::clean(text, opts)?)?;
    write_atomic(path, &data)?;
    Ok(ExportResult {
        warnings: Vec::new(),
        path: path.to_path_buf(),
        bytes: data.len() as u64,
        bytes_before: Some(before),
        location: None,
        width: None,
        height: None,
    })
}

/// cairo stamps PostScript with the wall clock and ignores SOURCE_DATE_EPOCH; the DSC comment is
/// optional, so it is dropped to keep exports reproducible.
fn strip_creation_date(path: &Path) -> SumiResult<()> {
    let data =
        std::fs::read(path).map_err(|e| SumiError::io(format!("{}: {e}", path.display())))?;
    let head = &data[..data.len().min(4096)];
    let Some(start) = head.windows(16).position(|w| w == b"%%CreationDate: ") else {
        return Ok(());
    };
    if start > 0 && data[start - 1] != b'\n' {
        return Ok(());
    }
    let end = data[start..]
        .iter()
        .position(|c| *c == b'\n')
        .map_or(data.len(), |i| start + i + 1);
    let mut out = data[..start].to_vec();
    out.extend_from_slice(&data[end..]);
    std::fs::write(path, out).map_err(|e| SumiError::io(format!("{}: {e}", path.display())))
}

// ---------------------------------------------------------------------- inspect

pub(crate) fn inspect(b: &mut InkscapeBackend, params: &Value) -> SumiResult<Value> {
    let depth = params.get("depth").and_then(Value::as_u64).unwrap_or(8) as usize;
    let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(500) as usize;
    let root = params.get("root").and_then(Value::as_str);
    let m = b.meta()?;
    let mut unavailable: Option<Value> = None;
    let mut boxes: HashMap<String, Value> = HashMap::new();
    match query_px(b, None) {
        Ok(list) => {
            for (id, p) in list.into_iter().skip(1) {
                boxes.insert(id, bbox_json(&m, &p));
            }
        }
        Err(e) if e.code == ErrorCode::PermissionDenied => {
            unavailable = e.details.get("references").cloned();
        }
        Err(e) => return Err(e),
    }
    let text = b.doc()?.text.clone();
    let doc = svgdoc::parse(&text)?;
    let (elements, truncated) =
        svgdoc::tree(&doc, &svgdoc::TreeOpts { depth, limit, root }, &|id| {
            boxes.get(id).cloned()
        })?;
    let (w, h) = m.user_size();
    let (ux, _) = m.units_per_px();
    let mut v = json!({
        "width": w,
        "height": h,
        "viewBox": m.view_box,
        "units_per_px": ux,
        "elements": elements,
        "truncated": truncated,
    });
    if let Some(u) = unavailable {
        v["bbox_unavailable"] = u;
    }
    let pages = pages::described(&m, &text);
    if !pages.is_empty() {
        v["pages"] = json!(pages);
    }
    let dups = svgdoc::duplicate_ids(&doc);
    if !dups.is_empty() {
        // url(#id) and href="#id" resolve to the first element in document order.
        v["duplicate_ids"] = json!(dups.iter().map(|(id, _)| id).collect::<Vec<_>>());
    }
    Ok(v)
}

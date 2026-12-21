//! Schema fragments shared by several specs.

use crate::schema::b::*;
use serde_json::{Value, json};

pub fn doc_info() -> Value {
    out(vec![
        (
            "backend",
            enm(&["gimp", "inkscape"], "Backend holding the document"),
        ),
        (
            "path",
            json!({"type": ["string", "null"], "description": "File the document came from or was last saved to"}),
        ),
        ("format", json!({"type": ["string", "null"]})),
        (
            "width",
            num("Width in document units (GIMP px, Inkscape viewBox user units)"),
        ),
        ("height", num("Height in document units")),
        (
            "units",
            str(
                "What one document unit is: px, or the physical unit the page was made in (mm, cm, in, pt)",
            ),
        ),
        (
            "resolution",
            json!({"type": ["number", "null"], "description": "GIMP dpi"}),
        ),
        (
            "items",
            int("GIMP: layers including nested; Inkscape: elements under the root"),
        ),
    ])
}

pub fn session_info() -> Value {
    out(vec![
        ("session", str("Session name")),
        ("daemon_pid", int("")),
        ("protocol", int("")),
        ("build", str("")),
        (
            "backend",
            json!({"type": ["string", "null"], "enum": ["gimp", "inkscape", null]}),
        ),
        (
            "host",
            json!({"type": ["object", "null"], "description": "{binary, version, pid} of GIMP/Inkscape"}),
        ),
        (
            "doc",
            json!({"type": ["object", "null"], "description": "DocInfo, see session.open"}),
        ),
        (
            "dirty",
            boolean("Unsaved changes since the last session.save"),
        ),
        (
            "reproducible",
            boolean("GIMP was started for byte-identical rebuilds"),
        ),
        ("round", int("Committed mutating rounds since open")),
        ("snapshots", int("Named snapshots held")),
        (
            "undo_depth",
            int("How many snapshot.undo steps are available"),
        ),
        (
            "memory",
            object(
                "In bytes: session_bytes (daemon and host), host_bytes, daemon_bytes, available_bytes and limit_bytes (this machine, or the cgroup limit sumi runs under: limit_is), reserve_bytes (sumi stops a step before less than this is left), session_limit_bytes (SUMI_MEMORY, null = none), backstop, document_bytes (the pixels), undo_bytes (history: often the largest part after a long session; the oldest steps give way past undo_limit_bytes), snapshot_bytes (named snapshots), undo_limit_bytes (undo_limit_is: cgroup or machine = half of that memory for GIMP, which swaps undo steps to disk, an eighth for Inkscape; setting = SUMI_UNDO_LIMIT), undo_dropped (steps dropped to stay within it), swap_dir, swap_bytes, disk {dir, free_bytes, total_bytes} (where GIMP swaps to), and warnings[] when something needs attention. Each figure is a momentary sample, not a peak, and peaks of the same work differ with what was free and how many sessions ran when GIMP started (it sizes its tile cache then), so compare runs only under the same cap and neighbours",
            ),
        ),
        ("idle_timeout_secs", int("")),
        ("session_dir", str("")),
        ("log_path", str("")),
    ])
}

pub fn preview_params_props() -> Vec<(&'static str, Value)> {
    vec![
        (
            "path",
            path_write(
                "PNG to write. Default: a new file in the session's previews directory. Must not exist unless overwrite.",
            ),
        ),
        (
            "overwrite",
            def(boolean("Replace an existing file at path"), json!(false)),
        ),
        (
            "max_size",
            range(
                def(int("Longest side of the preview in pixels"), json!(1024)),
                16.0,
                4096.0,
            ),
        ),
        (
            "region",
            rect(
                "Part of the document to show, in document units. Default: the whole canvas/page.",
            ),
        ),
        (
            "page",
            range(
                int(
                    "inkscape: show only this page of the inkscape:page elements, numbered from 1 in document order as in the PDF (doc.inspect lists them); without pages, page 1 is the document's area. Not with region",
                ),
                1.0,
                10000.0,
            ),
        ),
        (
            "background",
            color(
                "Colour composited under transparent areas. Default: none (the PNG keeps alpha).",
            ),
        ),
        (
            "reference",
            path_read(
                "Image to compare against: adds reference metrics and a side-by-side diff image",
            ),
        ),
        (
            "attach",
            def(
                enm(
                    &["small", "full", "none"],
                    "MCP only. small: the preview, at most 768 px on its longer side, whatever max_size is. full: the preview as rendered (up to 2000 px), and the comparison with reference if given. none: nothing",
                ),
                json!("small"),
            ),
        ),
    ]
}

pub fn image_stats() -> Value {
    out(vec![
        ("width", int("")),
        ("height", int("")),
        (
            "mean_luma",
            num("Mean Rec.709 luma of RGB composited on black, 0-255"),
        ),
        ("mean_alpha", num("Mean alpha, 0-255")),
        (
            "clipped_pct",
            num("Percent of pixels with any channel at 0 or 255 among opaque pixels"),
        ),
        ("blank", boolean("Every pixel identical")),
    ])
}

pub fn compare_result() -> Value {
    out(vec![
        (
            "rmse",
            num("Root mean square error over RGBA, 0-255, after resizing b to a's size"),
        ),
        (
            "psnr",
            num("Peak signal-to-noise ratio in dB (infinite -> 999)"),
        ),
        (
            "changed_pct",
            num("Percent of pixels whose max channel difference exceeds threshold"),
        ),
        (
            "diff_path",
            str("PNG: absolute per-pixel difference, amplified x4"),
        ),
        ("path", str("PNG: a | b | diff side by side")),
        ("resized", boolean("b was resized to a's size")),
    ])
}

pub fn preview_result() -> Value {
    let mut v = out(vec![
        ("path", str("Absolute path of the PNG written")),
        ("width", int("")),
        ("height", int("")),
        ("stats", image_stats()),
    ]);
    v["properties"]["reference"] = json!({"type": "object", "description": "Present with params.reference: image.compare result: rmse, psnr, changed_pct, diff_path, path (side by side), resized"});
    v
}

pub const GIMP_LAYER_MODES: &[&str] = &[
    "normal",
    "dissolve",
    "behind",
    "multiply",
    "screen",
    "overlay",
    "difference",
    "addition",
    "subtract",
    "darken_only",
    "lighten_only",
    "hsv_hue",
    "hsv_saturation",
    "hsl_color",
    "hsv_value",
    "divide",
    "dodge",
    "burn",
    "hardlight",
    "softlight",
    "grain_extract",
    "grain_merge",
    "color_erase",
    "exclusion",
    "linear_burn",
    "vivid_light",
    "pin_light",
    "linear_light",
    "hard_mix",
    "luma_darken_only",
    "luma_lighten_only",
    "luminance",
    "lch_hue",
    "lch_chroma",
    "lch_color",
    "lch_lightness",
    "erase",
    "merge",
    "split",
    "pass_through",
    "overwrite",
    "replace",
];

pub const GIMP_INTERPOLATION: &[&str] = &["none", "linear", "cubic", "nohalo", "lohalo"];

pub fn layer_ref(desc: &str) -> Value {
    str(&format!(
        "{desc} Layer name; names are unique within an image (see doc.inspect)."
    ))
}

pub fn select_op() -> Value {
    def(
        enm(
            &["replace", "add", "subtract", "intersect"],
            "How to combine with the current selection",
        ),
        json!("replace"),
    )
}

pub fn ids(desc: &str) -> Value {
    with(arr(str("element id"), desc), "minItems", json!(1))
}

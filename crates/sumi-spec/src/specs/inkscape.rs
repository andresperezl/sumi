//! Inkscape commands. These are the operations that need Inkscape's geometry engine; everything
//! else is plain DOM editing inside script.run (`doc`, `svg.*`). Each syncs the current SVG text
//! into the warm `inkscape --shell` process, runs allowlisted actions, and (for Write) replaces
//! the document with Inkscape's output (Inkscape SVG, which normalizes formatting).

use super::common::*;
use crate::schema::b::*;
use crate::schema::*;
use serde_json::{Value, json};

fn ink(
    name: &'static str,
    category: &'static str,
    summary: &'static str,
    description: &'static str,
    params: Value,
    result: Value,
) -> CommandSpec {
    CommandSpec {
        effect: Effect::Mutate,
        doc_access: DocAccess::Write,
        ..spec(
            name,
            Scope::Inkscape,
            category,
            summary,
            description,
            params,
            result,
        )
    }
}

fn ids_out() -> Value {
    out(vec![
        ("ids", arr(str(""), "Ids of the resulting elements")),
        ("removed", arr(str(""), "Ids that no longer exist")),
    ])
}

/// `result` with a property that is only present when there is something to say.
fn or_absent(mut result: Value, name: &str, schema: Value) -> Value {
    result["properties"][name] = schema;
    result
}

fn warnings() -> Value {
    arr(
        object(
            "{code: invisible_glyphs|text_overflow|text_check_incomplete|missing_font|glyph_fallback|text_off_page, ids, message}",
        ),
        "Only when text is lost, exposed, drawn in another font or off the page",
    )
}

fn outline_out() -> Value {
    or_absent(ids_out(), "warnings", warnings())
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        // Mutate/Write (the `ink` default) because `selector` gives matches without an id one;
        // a query that changes nothing records no undo step.
        CommandSpec {
            examples: vec![
                ex(
                    json!({"ids": ["title", "logo"]}),
                    "Visual bounding boxes of two elements",
                ),
                ex(json!({}), "Every element with an id"),
            ],
            ..ink(
                "inkscape.query",
                "geometry",
                "Visual bounding boxes of elements (includes stroke, text metrics)",
                "Uses Inkscape's query-all on the current document. Units are user units of the root viewBox. Elements without an id are not reported; with selector, matches without an id are given one (a document edit). Boxes of text are those of the drawn glyphs (ink). overflow lists flowed text (shape-inside, flowRoot) with hidden content, and a text_overflow warning says the same; its box covers only what is drawn.",
                obj(
                    vec![
                        ("ids", ids("Only these")),
                        (
                            "selector",
                            str(
                                "CSS selector evaluated on the DOM; matching elements without an id get one",
                            ),
                        ),
                    ],
                    &[],
                ),
                or_absent(
                    or_absent(
                        out(vec![(
                            "items",
                            arr(
                                out(vec![
                                    ("id", str("")),
                                    ("x", num("")),
                                    ("y", num("")),
                                    ("width", num("")),
                                    ("height", num("")),
                                ]),
                                "",
                            ),
                        )]),
                        "overflow",
                        arr(str(""), "Ids of flowed text that does not fit its region"),
                    ),
                    "warnings",
                    arr(
                        object("{code: text_overflow, ids, message}"),
                        "Only when overflow is found (also for flowed text without an id)",
                    ),
                ),
            )
        },
        CommandSpec {
            examples: vec![ex(
                json!({"op": "union", "ids": ["a", "b"]}),
                "Union two shapes into one path",
            )],
            ..ink(
                "inkscape.path.boolean",
                "geometry",
                "Path boolean operations",
                "Shapes and text are converted to paths first. Order matters for difference/division/cut: the topmost in z-order cuts the one below. The result keeps the bottom object's id where Inkscape does.",
                obj(
                    vec![
                        (
                            "op",
                            enm(
                                &[
                                    "union",
                                    "difference",
                                    "intersection",
                                    "exclusion",
                                    "division",
                                    "cut",
                                    "combine",
                                ],
                                "difference subtracts the upper shapes from the bottom one; cut and division split it; combine only merges subpaths",
                            ),
                        ),
                        ("ids", with(ids("Operands"), "minItems", json!(2))),
                    ],
                    &["op", "ids"],
                ),
                outline_out(),
            )
        },
        CommandSpec {
            effect: Effect::Read,
            doc_access: DocAccess::Read,
            examples: vec![ex(
                json!({"items": [{"text": "Headline", "attrs": {"font-size": 32, "font-family": "serif"}}]}),
                "How big one string would be",
            )],
            ..ink(
                "inkscape.text.measure",
                "text",
                "Measure how large strings would be drawn, without adding them to the document",
                "Lays each string out as one line of <text> at anchor (0, 0) below `parent` (id, or element-child indexes from the root; default the root), so it inherits what it would there; or measures `element` where it is. The boxes are those of the drawn glyphs (ink), with colour emoji counted by their advance, in the user units of that parent (of the element's parent, or of its <text>'s parent): transforms on ancestors are not applied. For strings x and y are relative to the anchor. Leading and trailing spaces take no width, and height depends on the letters, so it is not a line height. Batch items into one call. In scripts, svg.measure, svg.wrap and svg.fit use this.",
                obj(
                    vec![(
                        "items",
                        with(
                            arr(
                                obj(
                                    vec![
                                        ("text", with(str("One line"), "maxLength", json!(20000))),
                                        (
                                            "parent",
                                            any(
                                                "Id (or index path) of the element the text will go in",
                                            ),
                                        ),
                                        (
                                            "element",
                                            any(
                                                "Id (or index path) of an element to measure instead of text",
                                            ),
                                        ),
                                        (
                                            "attrs",
                                            object(
                                                "Attributes of the <text>, e.g. {\"font-size\": 12, \"style\": \"font-weight:700\"}; id, x and y are ignored",
                                            ),
                                        ),
                                    ],
                                    &[],
                                ),
                                "Strings to measure, each with its own attributes",
                            ),
                            "maxItems",
                            json!(5000),
                        ),
                    )],
                    &["items"],
                ),
                or_absent(
                    out(vec![(
                        "items",
                        arr(
                            out(vec![
                                ("x", num("")),
                                ("y", num("")),
                                ("width", num("")),
                                ("height", num("")),
                            ]),
                            "In the order given; all zero for blank strings",
                        ),
                    )]),
                    "warnings",
                    arr(
                        object("{code, ids, message}"),
                        "Only when a size may not be what will be drawn",
                    ),
                ),
            )
        },
        CommandSpec {
            effect: Effect::Read,
            doc_access: DocAccess::None,
            examples: vec![
                ex(
                    json!({"query": "noto serif"}),
                    "Families whose name contains \"noto serif\", with their weights",
                ),
                ex(
                    json!({"text": "漢字かな", "limit": 10}),
                    "Families that have every one of these characters",
                ),
            ],
            ..ink(
                "inkscape.font.list",
                "text",
                "List font families for SVG font-family, with their weights and styles",
                "Installed fonts as fontconfig's fc-list reports them (Inkscape picks from the same set); needs no document and does not start Inkscape. Use family as font-family and a listed weight as font-weight: a weight a family does not have renders as a nearby installed face. variable_weight [min, max] marks a variable font, where weights in between may not differ as much as the numbers suggest (check a preview). color_bitmap marks emoji fonts Inkscape cannot draw.",
                obj(
                    vec![
                        (
                            "query",
                            with(
                                str("Case-insensitive part of the family name"),
                                "maxLength",
                                json!(100),
                            ),
                        ),
                        (
                            "text",
                            with(
                                str("Only families with a face that has all these characters"),
                                "maxLength",
                                json!(1000),
                            ),
                        ),
                        (
                            "limit",
                            range(def(int("Most families to return"), json!(40)), 1.0, 2000.0),
                        ),
                    ],
                    &[],
                ),
                out(vec![
                    (
                        "fonts",
                        arr(
                            object(
                                "{family, styles: [{weight 100-900, style: normal|italic|oblique, stretch?}], variable_weight?: [min, max], color_bitmap?}",
                            ),
                            "Sorted by family",
                        ),
                    ),
                    ("total", int("Families that matched")),
                    ("truncated", boolean("More matched than limit")),
                ]),
            )
        },
        ink(
            "inkscape.path.break_apart",
            "geometry",
            "Split paths into their subpaths",
            "",
            obj(vec![("ids", ids("Paths to split"))], &["ids"]),
            ids_out(),
        ),
        ink(
            "inkscape.path.simplify",
            "geometry",
            "Reduce path nodes (Inkscape's default threshold)",
            "",
            obj(
                vec![("ids", ids("Paths to simplify; detail is lost"))],
                &["ids"],
            ),
            ids_out(),
        ),
        ink(
            "inkscape.path.stroke_to_path",
            "geometry",
            "Convert strokes to filled outlines",
            "The outline is filled with the old stroke paint (and its opacity). An element that also had a fill becomes a group of the fill and the outline.",
            obj(
                vec![("ids", ids("Elements whose strokes become outlines"))],
                &["ids"],
            ),
            outline_out(),
        ),
        ink(
            "inkscape.object.to_path",
            "geometry",
            "Convert shapes and text to paths",
            "Text becomes outlined glyph paths (keeps aria-label). warnings says when characters have no outline (colour-bitmap emoji) or when overflowing flowed text becomes visible.",
            obj(vec![("ids", ids("Shapes or text to convert"))], &["ids"]),
            outline_out(),
        ),
        ink(
            "inkscape.object.align",
            "geometry",
            "Align elements by their visual bounding boxes",
            "",
            obj(
                vec![
                    ("ids", ids("Elements to move")),
                    (
                        "h",
                        enm(&["left", "hcenter", "right"], "Horizontal alignment"),
                    ),
                    (
                        "v",
                        enm(&["top", "vcenter", "bottom"], "Vertical alignment"),
                    ),
                    (
                        "relative_to",
                        def(
                            enm(
                                &[
                                    "selection",
                                    "page",
                                    "drawing",
                                    "first",
                                    "last",
                                    "biggest",
                                    "smallest",
                                ],
                                "What the edges are aligned to: the elements' joint box, the page, the whole drawing, or one of the elements (first/last in ids, biggest/smallest)",
                            ),
                            json!("selection"),
                        ),
                    ),
                    (
                        "as_group",
                        def(
                            boolean("Move the elements together as one block"),
                            json!(false),
                        ),
                    ),
                ],
                &["ids"],
            ),
            ids_out(),
        ),
        ink(
            "inkscape.object.distribute",
            "geometry",
            "Distribute elements evenly",
            "",
            obj(
                vec![
                    (
                        "ids",
                        with(
                            ids("At least three elements; the outermost two stay put"),
                            "minItems",
                            json!(3),
                        ),
                    ),
                    (
                        "mode",
                        enm(
                            &[
                                "hgap", "left", "hcenter", "right", "vgap", "top", "vcenter",
                                "bottom",
                            ],
                            "hgap/vgap make the gaps equal; the others space that edge or centre evenly",
                        ),
                    ),
                ],
                &["ids", "mode"],
            ),
            ids_out(),
        ),
        CommandSpec {
            examples: vec![
                ex(
                    json!({"path": "/work/ink.png", "threshold": 0.55, "turdsize": 4, "color": "#1a1816", "id": "ink", "x": 0, "y": 0, "width": 480}),
                    "Trace dark ink in a PNG into one path, 480 units wide",
                ),
                ex(
                    json!({"path": "/work/wash.png", "levels": [{"threshold": 0.3}, {"threshold": 0.6}, {"threshold": 0.85}], "color": "#223344", "id": "wash"}),
                    "Three tones: one path per level, lighter levels underneath, translucent",
                ),
            ],
            ..ink(
                "inkscape.trace",
                "geometry",
                "Trace a PNG or JPEG into filled path elements (potrace)",
                "Decodes the image in sumi, thresholds it to a 1-bit bitmap, runs the fixed `potrace` binary on that bitmap and adds the traced outlines as ordinary <path> elements (absolute coordinates, no wrapper group, no transform) at the end of `parent`. Ink is where the pixel is darker than `threshold` (transparent pixels count as white, and translucent ones are put on white the way the program that painted them shows them, see `alpha_blend`; `source: \"alpha\"` makes opaque pixels ink instead; `invert` flips it). `levels` traces at several thresholds and stacks one path per level, lightest first, with default opacities that step evenly from light to full. The image maps onto the box x, y, width, height in the parent's user units: give width and/or height (the other follows the aspect ratio; both stretch); with neither, one image pixel is one user unit. Needs potrace 1.16 (see `sumi doctor`); nothing else depends on it. Decoding is limited to 36 megapixels.",
                obj(
                    vec![
                        (
                            "path",
                            path_read(
                                "PNG or JPEG file to trace (confined like any file parameter)",
                            ),
                        ),
                        (
                            "threshold",
                            range(
                                num(
                                    "Ink is darker than this (0 black .. 1 white). Default 0.5. Not with levels.",
                                ),
                                0.0,
                                1.0,
                            ),
                        ),
                        (
                            "levels",
                            with(
                                with(
                                    arr(
                                        obj(
                                            vec![
                                                (
                                                    "threshold",
                                                    range(num("As for threshold"), 0.0, 1.0),
                                                ),
                                                (
                                                    "color",
                                                    color("Fill of this level. Default: color"),
                                                ),
                                                (
                                                    "opacity",
                                                    range(
                                                        num(
                                                            "Fill opacity of this level, 0-1. Default: 1/(levels not lighter than this one), which steps the tones evenly",
                                                        ),
                                                        0.0,
                                                        1.0,
                                                    ),
                                                ),
                                            ],
                                            &["threshold"],
                                        ),
                                        "Trace at each threshold and stack the results (replaces threshold). Result ids are <id>-1.. in this order.",
                                    ),
                                    "minItems",
                                    json!(1),
                                ),
                                "maxItems",
                                json!(8),
                            ),
                        ),
                        (
                            "source",
                            def(
                                enm(
                                    &["luma", "alpha"],
                                    "luma: brightness of the image composited on white; alpha: opaque pixels are ink (threshold 0.5 keeps alpha above 0.5)",
                                ),
                                json!("luma"),
                            ),
                        ),
                        (
                            "alpha_blend",
                            def(
                                enm(
                                    &["auto", "linear", "srgb"],
                                    "How translucent pixels are put on white. auto: PNGs that sumi exported from GIMP in linear light, as GIMP shows them (35% black is 0.83), others in sRGB, as SVG and browsers do (35% black is 0.65). The result says which in image.alpha_blend",
                                ),
                                json!("auto"),
                            ),
                        ),
                        (
                            "invert",
                            def(boolean("Trace the light pixels instead"), json!(false)),
                        ),
                        (
                            "turdsize",
                            range(
                                def(
                                    int("Suppress speckles up to this many pixels in area"),
                                    json!(2),
                                ),
                                0.0,
                                1000000.0,
                            ),
                        ),
                        (
                            "alphamax",
                            range(
                                def(
                                    num(
                                        "Corner threshold: 0 keeps every corner sharp (polygons), 1 is potrace's default, 1.3334 makes everything smooth",
                                    ),
                                    json!(1.0),
                                ),
                                0.0,
                                1.3334,
                            ),
                        ),
                        (
                            "opttolerance",
                            range(
                                def(
                                    num(
                                        "Curve optimisation tolerance: larger merges more segments into fewer curves",
                                    ),
                                    json!(0.2),
                                ),
                                0.0,
                                10.0,
                            ),
                        ),
                        (
                            "optimize_curves",
                            def(
                                boolean(
                                    "false turns curve optimisation off (more, shorter segments)",
                                ),
                                json!(true),
                            ),
                        ),
                        (
                            "color",
                            def(
                                color(
                                    "Fill colour (#rrggbb, rgb(), a basic name; alpha becomes fill-opacity)",
                                ),
                                json!("#000000"),
                            ),
                        ),
                        (
                            "id",
                            str(
                                "Id of the new path (<id>-1.. with levels). Default: a free \"trace\" id. An id already in use is refused.",
                            ),
                        ),
                        (
                            "parent",
                            str(
                                "Id of the <svg>, <g>, <a> or <symbol> that receives the paths. Default: the root.",
                            ),
                        ),
                        (
                            "x",
                            def(num("Left of the box, in the parent's user units"), json!(0)),
                        ),
                        ("y", def(num("Top of the box"), json!(0))),
                        (
                            "width",
                            with(
                                num("Width of the box; omit to follow height or the pixel size"),
                                "exclusiveMinimum",
                                json!(0),
                            ),
                        ),
                        (
                            "height",
                            with(
                                num("Height of the box; omit to follow width or the pixel size"),
                                "exclusiveMinimum",
                                json!(0),
                            ),
                        ),
                    ],
                    &["path"],
                ),
                out(vec![
                    (
                        "ids",
                        arr(
                            str(""),
                            "Ids of the added paths, in painting order (bottom first)",
                        ),
                    ),
                    (
                        "items",
                        arr(
                            object(
                                "{id, threshold, fill, opacity, coverage (fraction of pixels that are ink), subpaths, nodes, bytes}",
                            ),
                            "One per added path, bottom first",
                        ),
                    ),
                    (
                        "skipped",
                        arr(
                            object("{threshold, reason}"),
                            "Levels that had no ink and added nothing",
                        ),
                    ),
                    (
                        "box",
                        object("{x, y, width, height}: where the image was placed"),
                    ),
                    (
                        "image",
                        object(
                            "{width, height, tones: {min, median, max}}: pixels of the traced image and its value range (0 black .. 1 white) for choosing thresholds",
                        ),
                    ),
                    ("potrace", str("Version line of the potrace that ran")),
                ]),
            )
        },
        CommandSpec {
            examples: vec![ex(
                json!({"actions": ["select-by-id:a,b", "path-exclusion", "select-clear"]}),
                "Raw action sequence",
            )],
            ..ink(
                "inkscape.action.run",
                "action",
                "Run a sequence of allowlisted Inkscape actions",
                "Escape hatch for actions without a dedicated command. File, export, window, dialog and quit actions are PERMISSION_DENIED; see inkscape.action.list. Output lines (e.g. from query-*) are returned.",
                obj(
                    vec![(
                        "actions",
                        with(
                            arr(
                                str("action[:args]"),
                                "Actions run in order, each \"name\" or \"name:args\", e.g. \"select-by-id:a\"",
                            ),
                            "minItems",
                            json!(1),
                        ),
                    )],
                    &["actions"],
                ),
                out(vec![
                    ("output", arr(str(""), "stdout lines of the actions")),
                    ("warnings", arr(str(""), "stderr lines")),
                ]),
            )
        },
        CommandSpec {
            effect: Effect::Read,
            doc_access: DocAccess::None,
            ..ink(
                "inkscape.action.list",
                "action",
                "List Inkscape actions and whether inkscape.action.run allows them",
                "",
                obj(
                    vec![
                        ("query", str("Substring")),
                        (
                            "allowed_only",
                            def(
                                boolean(
                                    "false also lists the actions that inkscape.action.run refuses",
                                ),
                                json!(true),
                            ),
                        ),
                    ],
                    &[],
                ),
                out(vec![(
                    "actions",
                    arr(object("{name, description, allowed}"), ""),
                )]),
            )
        },
    ]
}

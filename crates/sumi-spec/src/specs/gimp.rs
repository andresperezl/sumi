//! GIMP commands. Each is implemented by a handler of the same name in the Python bridge
//! (crates/sumi-gimp/bridge/sumi_bridge/ops_*.py). Coordinates are image pixels, origin top-left.
//! Ops that draw respect the current selection when it is not empty.

use super::common::*;
use crate::schema::b::*;
use crate::schema::*;
use serde_json::{Value, json};

fn g(
    name: &'static str,
    category: &'static str,
    summary: &'static str,
    description: &'static str,
    params: Value,
    result: Value,
) -> CommandSpec {
    CommandSpec {
        effect: Effect::Mutate,
        ..spec(
            name,
            Scope::Gimp,
            category,
            summary,
            description,
            params,
            result,
        )
    }
}

fn read(mut s: CommandSpec) -> CommandSpec {
    s.effect = Effect::Read;
    s
}

fn layer_out() -> Value {
    out(vec![(
        "layer",
        str("Name of the resulting layer (may differ from the requested one if it was taken)"),
    )])
}

fn target() -> Value {
    def(
        enm(
            &["layer", "mask"],
            "Work on the layer's pixels or on its mask (white shows, black hides)",
        ),
        json!("layer"),
    )
}

fn interp() -> Value {
    def(enm(GIMP_INTERPOLATION, "Resampling"), json!("cubic"))
}

fn parent() -> Value {
    str("Group layer to insert into; omit for the top level")
}

fn position() -> Value {
    def(int("Stack index within the parent, 0 = top"), json!(0))
}

fn mode() -> Value {
    def(enm(GIMP_LAYER_MODES, "Blend mode"), json!("normal"))
}

fn opacity() -> Value {
    range(def(num("Percent"), json!(100)), 0.0, 100.0)
}

fn shape_select(name: &'static str, summary: &'static str) -> CommandSpec {
    g(
        name,
        "select",
        summary,
        "",
        obj(
            vec![
                ("x", num("Left edge in image px")),
                ("y", num("Top edge in image px")),
                ("width", num("px")),
                ("height", num("px")),
                ("op", select_op()),
                (
                    "feather",
                    def(num("Feather radius px, 0 = hard edge"), json!(0)),
                ),
            ],
            &["x", "y", "width", "height"],
        ),
        selection_out(),
    )
}

fn selection_out() -> Value {
    out(vec![
        ("empty", boolean("Nothing is selected")),
        (
            "bounds",
            any("[x0,y0,x1,y1] in image px (x1, y1 exclusive), or null when empty"),
        ),
    ])
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        // ---- image
        g(
            "gimp.image.resize_canvas",
            "image",
            "Change the canvas size without scaling content",
            "Only layers that cover the old canvas exactly are resized with it (layers:image_sized); others keep their size. A resized layer without alpha gets the background colour (white) in the new area. gimp.image.flatten fills whatever no layer covers with its background (default white).",
            obj(
                vec![
                    ("width", int("New canvas width in px")),
                    ("height", int("New canvas height in px")),
                    (
                        "offset_x",
                        def(int("Where the old content lands"), json!(0)),
                    ),
                    (
                        "offset_y",
                        def(
                            int(
                                "px from the new top edge to the old content; negative cuts off the top",
                            ),
                            json!(0),
                        ),
                    ),
                    (
                        "layers",
                        def(
                            enm(
                                &["none", "image_sized", "all"],
                                "Which layers to resize with the canvas",
                            ),
                            json!("image_sized"),
                        ),
                    ),
                ],
                &["width", "height"],
            ),
            doc_info(),
        ),
        g(
            "gimp.image.scale",
            "image",
            "Scale the whole image",
            "Give width, height or both; one keeps the aspect ratio.",
            obj(
                vec![
                    (
                        "width",
                        int("Target width in px; with height too, the aspect ratio is not kept"),
                    ),
                    (
                        "height",
                        int("Target height in px; alone, width follows the aspect ratio"),
                    ),
                    ("interpolation", interp()),
                ],
                &[],
            ),
            doc_info(),
        ),
        g(
            "gimp.image.crop",
            "image",
            "Crop the image to a rectangle",
            "",
            obj(
                vec![
                    (
                        "x",
                        int("Left edge in image px; the rectangle must lie inside the canvas"),
                    ),
                    ("y", int("Top edge in image px")),
                    ("width", int("New canvas width in px")),
                    ("height", int("New canvas height in px")),
                ],
                &["x", "y", "width", "height"],
            ),
            doc_info(),
        ),
        g(
            "gimp.image.flip",
            "image",
            "Mirror the whole image",
            "",
            obj(
                vec![(
                    "axis",
                    enm(
                        &["horizontal", "vertical"],
                        "horizontal swaps left and right; vertical swaps top and bottom",
                    ),
                )],
                &["axis"],
            ),
            doc_info(),
        ),
        g(
            "gimp.image.rotate",
            "image",
            "Rotate the whole image by a multiple of 90 degrees clockwise",
            "",
            obj(
                vec![(
                    "angle",
                    json!({"type": "integer", "enum": [90, 180, 270], "description": "Degrees clockwise; 90 and 270 swap the canvas width and height"}),
                )],
                &["angle"],
            ),
            doc_info(),
        ),
        g(
            "gimp.image.flatten",
            "image",
            "Merge all layers into one, removing alpha",
            "Like GIMP's Flatten Image: visible layers are composited onto background and hidden layers are dropped; the result has no alpha. keep_alpha:true merges the visible layers into one layer that keeps its transparency instead (no background).",
            obj(
                vec![
                    (
                        "background",
                        color("Opaque colour under transparent areas (default white)"),
                    ),
                    (
                        "keep_alpha",
                        def(
                            boolean("Merge visible layers but keep transparency"),
                            json!(false),
                        ),
                    ),
                ],
                &[],
            ),
            layer_out(),
        ),
        g(
            "gimp.image.convert",
            "image",
            "Change the colour mode, or convert to sRGB",
            "Converting keeps the look and changes the numbers; opening a file keeps its own profile.",
            obj(
                vec![
                    (
                        "mode",
                        enm(
                            &["rgb", "gray", "indexed"],
                            "Target mode; gray and indexed discard colour information for good",
                        ),
                    ),
                    (
                        "profile",
                        enm(
                            &["srgb"],
                            "Convert from the image's colour profile (Adobe RGB, Display P3, ...) to sRGB, what the web expects (an indexed image becomes rgb)",
                        ),
                    ),
                    (
                        "colors",
                        range(def(int("indexed: palette size"), json!(256)), 2.0, 256.0),
                    ),
                    (
                        "dither",
                        def(
                            enm(
                                &["none", "fs", "fs_lowbleed", "fixed"],
                                "indexed: dithering",
                            ),
                            json!("none"),
                        ),
                    ),
                ],
                &[],
            ),
            doc_info(),
        ),
        // ---- layers
        CommandSpec {
            examples: vec![ex(
                json!({"name": "shade", "fill": "#00000080", "mode": "multiply", "opacity": 60}),
                "Semi-transparent multiply layer",
            )],
            ..g(
                "gimp.layer.new",
                "layer",
                "Add a raster layer",
                "Size defaults to the image size. fill is a colour or \"transparent\". A blend mode only reaches layers outside its group if the group is pass_through (see gimp.layer.new_group); otherwise the result has a mode_in_isolated_group warning.",
                obj(
                    vec![
                        (
                            "name",
                            str(
                                "Layer name; if taken GIMP appends a number, so read the returned one",
                            ),
                        ),
                        ("width", int("px (default: image width)")),
                        ("height", int("px (default: image height)")),
                        ("x", def(int("Left offset"), json!(0))),
                        ("y", def(int("Top offset"), json!(0))),
                        ("fill", def(color("Initial content"), json!("transparent"))),
                        ("opacity", opacity()),
                        ("mode", mode()),
                        ("parent", parent()),
                        ("position", position()),
                    ],
                    &["name"],
                ),
                layer_out(),
            )
        },
        g(
            "gimp.layer.new_group",
            "layer",
            "Add a layer group",
            "A new group is isolated (mode normal), GIMP's own default: layers inside blend only with each other, so a multiply, overlay or softlight layer inside it does nothing to what lies below the group. Use mode pass_through for a group that only organises; setting a blend mode on a layer in an isolated group returns a mode_in_isolated_group warning.",
            obj(
                vec![
                    (
                        "name",
                        str("Group name, to pass as parent; if taken GIMP appends a number"),
                    ),
                    ("parent", parent()),
                    ("position", position()),
                    ("mode", mode()),
                    ("opacity", opacity()),
                ],
                &["name"],
            ),
            layer_out(),
        ),
        g(
            "gimp.layer.from_file",
            "layer",
            "Load an image file as new layer(s)",
            "Multi-layer files (xcf, psd, ora) add every layer and recreate their groups. Imported layers keep the file's own names, with \" #1\" appended when a name is taken, so read the returned names. Layers arrive at the file's own pixel size unless fit is given.",
            obj(
                vec![
                    ("path", path_read("Image file")),
                    (
                        "fit",
                        def(
                            enm(
                                &["none", "contain", "cover"],
                                "Scale the file to the canvas and centre it: contain shows all of it, cover fills the canvas (the overflow stays on the layer). x, y shift the result",
                            ),
                            json!("none"),
                        ),
                    ),
                    ("name", str("Name for a single resulting layer")),
                    (
                        "x",
                        def(
                            int(
                                "px added to the left offset (0 is the image edge, or the fitted position)",
                            ),
                            json!(0),
                        ),
                    ),
                    ("y", def(int("px added to the top offset"), json!(0))),
                    ("parent", parent()),
                    ("position", position()),
                ],
                &["path"],
            ),
            out(vec![
                (
                    "layers",
                    arr(
                        str(""),
                        "Names of the added (non-group) layers, depth-first, top first",
                    ),
                ),
                (
                    "groups",
                    arr(str(""), "Names of the recreated layer groups"),
                ),
            ]),
        ),
        g(
            "gimp.layer.set",
            "layer",
            "Change layer properties",
            "Only given properties change. x/y move the layer. A blend mode on a layer inside an isolated (normal) group blends only within that group: set the group to pass_through to reach the layers below it (the result warns with mode_in_isolated_group).",
            obj(
                vec![
                    ("layer", layer_ref("")),
                    ("name", str("Rename")),
                    ("opacity", range(num("Percent"), 0.0, 100.0)),
                    (
                        "mode",
                        enm(GIMP_LAYER_MODES, "Blend mode against the layers below"),
                    ),
                    (
                        "visible",
                        boolean("false hides the layer from previews and exports"),
                    ),
                    (
                        "x",
                        num("New left edge in image px, rounded to whole pixels"),
                    ),
                    (
                        "y",
                        num("New top edge in image px, rounded to whole pixels"),
                    ),
                    (
                        "lock_alpha",
                        boolean(
                            "true keeps each pixel's transparency: painting and filling change colour only",
                        ),
                    ),
                    ("add_alpha", boolean("Add an alpha channel if missing")),
                ],
                &["layer"],
            ),
            layer_out(),
        ),
        g(
            "gimp.layer.duplicate",
            "layer",
            "Copy a layer above itself",
            "",
            obj(
                vec![
                    ("layer", layer_ref("")),
                    (
                        "name",
                        str("Name of the copy (default: GIMP derives one from the original)"),
                    ),
                ],
                &["layer"],
            ),
            layer_out(),
        ),
        g(
            "gimp.layer.delete",
            "layer",
            "Remove a layer (and a group's children)",
            "",
            obj(vec![("layer", layer_ref(""))], &["layer"]),
            out(vec![("deleted", str(""))]),
        ),
        g(
            "gimp.layer.move",
            "layer",
            "Move a layer in the stack or into/out of a group",
            "",
            obj(
                vec![
                    ("layer", layer_ref("")),
                    (
                        "parent",
                        json!({"type": ["string", "null"], "description": "Target group; null = top level; omitted = keep parent"}),
                    ),
                    ("position", int("Index within the parent, 0 = top")),
                ],
                &["layer", "position"],
            ),
            layer_out(),
        ),
        g(
            "gimp.layer.merge_down",
            "layer",
            "Merge a layer into the one below",
            "",
            obj(
                vec![
                    ("layer", layer_ref("")),
                    (
                        "mode",
                        def(
                            enm(
                                &["expand", "clip_to_image", "clip_to_bottom"],
                                "Extent of the result: expand covers both layers, clip_to_image cuts to the canvas, clip_to_bottom keeps the lower layer's bounds",
                            ),
                            json!("expand"),
                        ),
                    ),
                ],
                &["layer"],
            ),
            layer_out(),
        ),
        g(
            "gimp.layer.scale",
            "layer",
            "Scale one layer",
            "Give width, height or both; one keeps the aspect ratio. By default the layer keeps its centre, so its top-left moves: set it with gimp.layer.set {x, y}. The result has the new x, y, width, height.",
            obj(
                vec![
                    ("layer", layer_ref("")),
                    (
                        "width",
                        int("Target width in px; with height too, the aspect ratio is not kept"),
                    ),
                    (
                        "height",
                        int("Target height in px; alone, width follows the aspect ratio"),
                    ),
                    ("interpolation", interp()),
                    (
                        "local_origin",
                        def(
                            boolean(
                                "Keep the layer's centre in place; false scales its position about the image origin",
                            ),
                            json!(true),
                        ),
                    ),
                ],
                &["layer"],
            ),
            out(vec![
                ("layer", str("")),
                ("x", int("")),
                ("y", int("")),
                ("width", int("")),
                ("height", int("")),
            ]),
        ),
        g(
            "gimp.layer.resize",
            "layer",
            "Change a layer's boundary without scaling",
            "Pads or crops. Use it before a large blur: gegl:gaussian-blur does not grow a layer, so the blur is cut off at the layer's edge.",
            obj(
                vec![
                    ("layer", layer_ref("")),
                    (
                        "width",
                        int("New layer width in px; the pixels are not scaled"),
                    ),
                    ("height", int("New layer height in px")),
                    (
                        "offset_x",
                        def(
                            int(
                                "Where the old left edge lands in the new bounds: positive pads on the left, negative crops",
                            ),
                            json!(0),
                        ),
                    ),
                    ("offset_y", def(int("Same for the top edge"), json!(0))),
                ],
                &["layer", "width", "height"],
            ),
            layer_out(),
        ),
        CommandSpec {
            examples: vec![ex(
                json!({"layer": "tile", "x": 256, "y": 256}),
                "Move the seams of a 512 px tile to its middle",
            )],
            ..g(
                "gimp.layer.offset",
                "layer",
                "Shift a layer's pixels inside its bounds, wrapping around the edges",
                "The step for seamless tiles: offset by half the size, paint over the seams, offset back. The layer itself does not move (gimp.layer.set {x, y} does that).",
                obj(
                    vec![
                        ("layer", layer_ref("")),
                        ("x", int("Pixels to the right")),
                        ("y", int("Pixels down")),
                        (
                            "edge",
                            def(
                                enm(
                                    &["wrap", "transparent", "color"],
                                    "What fills the uncovered part",
                                ),
                                json!("wrap"),
                            ),
                        ),
                        ("color", color("For edge:color")),
                    ],
                    &["layer", "x", "y"],
                ),
                layer_out(),
            )
        },
        g(
            "gimp.layer.transform",
            "layer",
            "Rotate, flip or matrix-transform a layer",
            "Exactly one of rotate, flip, matrix. Rotation is clockwise degrees around center (default: the layer centre). flip mirrors about the vertical (horizontal) or horizontal (vertical) line through center.",
            obj(
                vec![
                    ("layer", layer_ref("")),
                    ("rotate", num("Degrees clockwise")),
                    (
                        "flip",
                        enm(
                            &["horizontal", "vertical"],
                            "horizontal mirrors left to right; vertical top to bottom",
                        ),
                    ),
                    (
                        "matrix",
                        with(
                            with(
                                arr(
                                    json!({"type": "number"}),
                                    "3x3 row-major affine/perspective matrix",
                                ),
                                "minItems",
                                json!(9),
                            ),
                            "maxItems",
                            json!(9),
                        ),
                    ),
                    (
                        "center",
                        with(
                            point(),
                            "description",
                            json!(
                                "[x,y] pivot in image px (default: the layer's centre); flip uses only the matching coordinate"
                            ),
                        ),
                    ),
                    ("interpolation", interp()),
                    (
                        "clip",
                        def(
                            enm(
                                &["adjust", "clip"],
                                "adjust grows the layer to fit; clip keeps its size",
                            ),
                            json!("adjust"),
                        ),
                    ),
                ],
                &["layer"],
            ),
            layer_out(),
        ),
        g(
            "gimp.layer.mask",
            "layer",
            "Add, apply or discard a layer mask",
            "",
            obj(
                vec![
                    ("layer", layer_ref("")),
                    (
                        "action",
                        enm(
                            &["add", "apply", "discard"],
                            "add creates a mask; apply bakes it into the layer's alpha; discard drops it and leaves the pixels",
                        ),
                    ),
                    (
                        "init",
                        def(
                            enm(
                                &["white", "black", "alpha", "selection", "copy"],
                                "add: initial mask content",
                            ),
                            json!("white"),
                        ),
                    ),
                ],
                &["layer", "action"],
            ),
            layer_out(),
        ),
        // ---- text
        CommandSpec {
            examples: vec![ex(
                json!({"text": "Hello", "x": 40, "y": 40, "size": 72, "font": "Sans-serif Bold", "color": "#ffffff"}),
                "White headline",
            )],
            ..g(
                "gimp.text.new",
                "text",
                "Add an editable text layer",
                "size is in pixels. x, y place the layer's top-left; baseline instead places the first line's baseline at that y (the result's baseline is its offset from the layer's top). box fixes the text box size (wraps). The colour must be opaque (GIMP text has no colour alpha); use gimp.layer.set {opacity}.",
                obj(
                    vec![
                        ("text", str("The words; \\n starts a new line")),
                        (
                            "x",
                            def(num("Left edge of the layer in image px"), json!(0)),
                        ),
                        ("y", def(num("Top of the layer"), json!(0))),
                        (
                            "baseline",
                            num("Y of the first line's baseline (instead of y)"),
                        ),
                        (
                            "font",
                            def(str("Font name, see gimp.font.list"), json!("Sans-serif")),
                        ),
                        ("size", def(num("px"), json!(32))),
                        (
                            "color",
                            def(
                                color("Opaque text colour; a translucent one is refused"),
                                json!("#000000"),
                            ),
                        ),
                        ("name", str("Layer name (default: the text)")),
                        (
                            "justify",
                            def(
                                enm(
                                    &["left", "right", "center", "fill"],
                                    "Alignment of the lines against each other, or within box; it does not move x",
                                ),
                                json!("left"),
                            ),
                        ),
                        (
                            "line_spacing",
                            num("Extra px between lines (default 0, negative tightens)"),
                        ),
                        (
                            "letter_spacing",
                            num("Extra px between letters (default 0, negative tightens)"),
                        ),
                        (
                            "box",
                            with(
                                obj(
                                    vec![
                                        ("width", num("Box width in px")),
                                        ("height", num("Box height in px")),
                                    ],
                                    &["width", "height"],
                                ),
                                "description",
                                json!(
                                    "Fixed text box; lines wrap at its width (default: sized to the text)"
                                ),
                            ),
                        ),
                        (
                            "antialias",
                            def(
                                boolean("Smooth glyph edges; false gives hard pixel edges"),
                                json!(true),
                            ),
                        ),
                        ("parent", parent()),
                        ("position", position()),
                    ],
                    &["text"],
                ),
                out(vec![
                    ("layer", str("")),
                    ("width", int("")),
                    ("height", int("")),
                    ("baseline", int("First baseline, px below the layer's top")),
                ]),
            )
        },
        g(
            "gimp.text.set",
            "text",
            "Change an existing text layer",
            "",
            obj(
                vec![
                    ("layer", layer_ref("Text layer.")),
                    ("text", str("Replaces the whole text")),
                    ("font", str("Font name, see gimp.font.list")),
                    ("size", num("Font size in px")),
                    (
                        "color",
                        color("Opaque text colour; a translucent one is refused"),
                    ),
                    (
                        "justify",
                        enm(
                            &["left", "right", "center", "fill"],
                            "Alignment of the lines",
                        ),
                    ),
                    ("line_spacing", num("Extra px between lines")),
                    ("letter_spacing", num("Extra px between letters")),
                    (
                        "box",
                        with(
                            obj(
                                vec![
                                    ("width", num("Box width in px")),
                                    ("height", num("Box height in px")),
                                ],
                                &["width", "height"],
                            ),
                            "description",
                            json!("Fixed text box; lines wrap at its width"),
                        ),
                    ),
                ],
                &["layer"],
            ),
            out(vec![
                ("layer", str("")),
                ("width", int("")),
                ("height", int("")),
                ("baseline", int("First baseline, px below the layer's top")),
            ]),
        ),
        read(g(
            "gimp.font.list",
            "text",
            "List installed fonts",
            "",
            obj(
                vec![
                    ("query", str("Case-insensitive substring")),
                    (
                        "limit",
                        def(
                            int("Most names to return; total counts all matches"),
                            json!(50),
                        ),
                    ),
                ],
                &[],
            ),
            out(vec![("fonts", arr(str(""), "")), ("total", int(""))]),
        )),
        read(g(
            "gimp.brush.list",
            "draw",
            "List installed brushes (names for gimp.draw.paint brush)",
            "spacing is each brush's own distance between stamps in percent of its size (100 or more paints separate dots; gimp.draw.paint can override it). random names the listed brushes that pick their stamp at random or in turn: the same stroke paints different pixels each time and nothing can seed them, so a rebuild will not match byte for byte.",
            obj(
                vec![
                    ("query", str("Case-insensitive substring")),
                    (
                        "limit",
                        def(
                            int("Most names to return; total counts all matches"),
                            json!(50),
                        ),
                    ),
                ],
                &[],
            ),
            out(vec![
                ("brushes", arr(str(""), "")),
                ("total", int("")),
                (
                    "random",
                    arr(str(""), "Brushes whose strokes are not repeatable"),
                ),
                ("spacing", object("{name: percent of size}")),
            ]),
        )),
        // ---- selection
        shape_select("gimp.select.rect", "Select a rectangle"),
        shape_select(
            "gimp.select.ellipse",
            "Select an ellipse inscribed in a rectangle",
        ),
        g(
            "gimp.select.polygon",
            "select",
            "Select a polygon",
            "",
            obj(
                vec![
                    (
                        "points",
                        with(arr(point(), "[[x,y],...]"), "minItems", json!(3)),
                    ),
                    ("op", select_op()),
                    (
                        "feather",
                        def(num("Feather radius in px, 0 = hard edge"), json!(0)),
                    ),
                ],
                &["points"],
            ),
            selection_out(),
        ),
        g(
            "gimp.select.by_color",
            "select",
            "Select every pixel near a colour",
            "",
            obj(
                vec![
                    ("color", color("Colour to match")),
                    (
                        "layer",
                        layer_ref("Layer to sample; omit with sample_merged."),
                    ),
                    ("threshold", range(def(num("0-255"), json!(15)), 0.0, 255.0)),
                    (
                        "criterion",
                        def(
                            enm(
                                &[
                                    "composite",
                                    "rgb_red",
                                    "rgb_green",
                                    "rgb_blue",
                                    "hsv_hue",
                                    "hsv_saturation",
                                    "hsv_value",
                                    "lch_lightness",
                                    "lch_chroma",
                                    "lch_hue",
                                    "alpha",
                                ],
                                "What is compared within threshold; composite uses the colour as a whole",
                            ),
                            json!("composite"),
                        ),
                    ),
                    (
                        "sample_merged",
                        def(boolean("Sample the visible composite"), json!(false)),
                    ),
                    ("op", select_op()),
                ],
                &["color"],
            ),
            selection_out(),
        ),
        g(
            "gimp.select.fuzzy",
            "select",
            "Magic wand: select the contiguous region around a point",
            "",
            obj(
                vec![
                    ("x", num("Seed point in image px")),
                    ("y", num("Seed point in image px")),
                    (
                        "layer",
                        layer_ref("Layer to search (default: the selected one)."),
                    ),
                    ("threshold", range(def(num("0-255"), json!(15)), 0.0, 255.0)),
                    (
                        "sample_merged",
                        def(
                            boolean("Match against the visible composite instead of one layer"),
                            json!(false),
                        ),
                    ),
                    ("op", select_op()),
                ],
                &["x", "y"],
            ),
            selection_out(),
        ),
        g(
            "gimp.select.alpha",
            "select",
            "Select a layer's opaque pixels",
            "",
            obj(
                vec![("layer", layer_ref("")), ("op", select_op())],
                &["layer"],
            ),
            selection_out(),
        ),
        g(
            "gimp.select.set",
            "select",
            "Select all, nothing, or invert",
            "none clears the selection: later drawing, filters and colour commands act on whole layers. If the last gimp.select.* call selected nothing, selection-scoped commands are refused (INVALID_STATE) instead of widening to the whole layer; gimp.select.set {action:'none'} says you mean the whole layer.",
            obj(
                vec![(
                    "action",
                    enm(
                        &["all", "none", "invert"],
                        "all selects the canvas; none clears the selection; invert swaps inside and outside",
                    ),
                )],
                &["action"],
            ),
            selection_out(),
        ),
        g(
            "gimp.select.modify",
            "select",
            "Grow, shrink, feather, border or sharpen the selection",
            "",
            obj(
                vec![
                    (
                        "action",
                        enm(
                            &["grow", "shrink", "feather", "border", "sharpen"],
                            "What to do to the current selection outline",
                        ),
                    ),
                    ("radius", def(num("px; ignored by sharpen"), json!(1))),
                ],
                &["action"],
            ),
            selection_out(),
        ),
        CommandSpec {
            examples: vec![
                ex(
                    json!({"path": "tri"}),
                    "Select inside a path made by gimp.path.new",
                ),
                ex(
                    json!({"path": "leaf", "op": "subtract"}),
                    "Cut a path's shape out of the selection",
                ),
            ],
            ..g(
                "gimp.select.from_path",
                "select",
                "Select the inside of a path",
                "",
                obj(
                    vec![
                        (
                            "path",
                            str(
                                "Path name, from gimp.path.new; open subpaths are closed with a straight line",
                            ),
                        ),
                        ("op", select_op()),
                    ],
                    &["path"],
                ),
                selection_out(),
            )
        },
        read(g(
            "gimp.select.bounds",
            "select",
            "Report the selection bounds",
            "",
            empty(),
            selection_out(),
        )),
        // ---- paths
        CommandSpec {
            examples: vec![
                ex(
                    json!({"name": "tri", "d": "M 10 10 L 90 10 L 50 80 Z"}),
                    "A triangle",
                ),
                ex(
                    json!({"name": "leaf", "d": "M 20 60 C 20 20 80 20 80 60 C 80 90 20 90 20 60 Z"}),
                    "A closed curve",
                ),
            ],
            ..g(
                "gimp.path.new",
                "path",
                "Create a path from SVG path data",
                "",
                obj(
                    vec![
                        (
                            "name",
                            str(
                                "Path name, for gimp.path.stroke and gimp.select.from_path; if taken GIMP appends a number",
                            ),
                        ),
                        (
                            "d",
                            str(
                                "SVG path data in image pixels, e.g. \"M 10 10 L 100 10 L 50 80 Z\"",
                            ),
                        ),
                    ],
                    &["name", "d"],
                ),
                out(vec![("path", str("Name of the created path"))]),
            )
        },
        g(
            "gimp.path.delete",
            "path",
            "Remove a path",
            "",
            obj(
                vec![("path", str("Path name, from gimp.path.new"))],
                &["path"],
            ),
            out(vec![("deleted", str(""))]),
        ),
        CommandSpec {
            examples: vec![ex(
                json!({"path": "swoosh", "layer": "ink", "color": "#1a1816", "width": 4}),
                "A plain 4 px line along a path",
            )],
            ..g(
                "gimp.path.stroke",
                "path",
                "Paint along a path onto a layer",
                "A plain line of constant width that follows the curves exactly; it has no brush, opacity or taper (use gimp.draw.paint for those). The colour's alpha sets the line's opacity.",
                obj(
                    vec![
                        ("path", str("Path name, from gimp.path.new")),
                        ("layer", layer_ref("Layer to paint on.")),
                        (
                            "color",
                            def(color("Line colour; alpha is its opacity"), json!("#000000")),
                        ),
                        ("width", def(num("Line width px"), json!(2))),
                        ("antialias", def(boolean("Smooth edges"), json!(true))),
                    ],
                    &["path", "layer"],
                ),
                layer_out(),
            )
        },
        // ---- drawing
        g(
            "gimp.draw.fill",
            "draw",
            "Fill the selection (or the whole layer) with a colour or pattern",
            "A colour's alpha multiplies opacity, and a fully transparent colour is refused (use fill: transparent or gimp.draw.clear) (rgba(0,0,0,0.5) at opacity 100 paints 50 %). If the last gimp.select.* call selected nothing, selection-scoped commands are refused (INVALID_STATE) instead of widening to the whole layer; gimp.select.set {action:'none'} says you mean the whole layer.",
            obj(
                vec![
                    ("layer", layer_ref("")),
                    ("color", color("Required for fill:color")),
                    (
                        "fill",
                        def(
                            enm(
                                &["color", "white", "transparent", "pattern"],
                                "What to fill with: color and pattern need the param of that name; transparent erases (so does gimp.draw.clear); a colour with alpha 0 is refused",
                            ),
                            json!("color"),
                        ),
                    ),
                    ("pattern", str("Pattern name for fill:pattern")),
                    ("opacity", opacity()),
                    ("mode", mode()),
                    ("target", target()),
                ],
                &["layer"],
            ),
            layer_out(),
        ),
        g(
            "gimp.draw.clear",
            "draw",
            "Erase the selection (or the whole layer) to transparent",
            "",
            obj(vec![("layer", layer_ref(""))], &["layer"]),
            layer_out(),
        ),
        CommandSpec {
            examples: vec![
                ex(
                    json!({"layer": "sky", "start": [0, 0], "end": [0, 600], "colors": ["#1b2a5a", "#f4a25c"]}),
                    "Vertical two-colour sky",
                ),
                ex(
                    json!({"layer": "glow", "start": [200, 200], "end": [200, 320], "colors": ["#ffd27fff", "#ffd27f00"], "shape": "radial"}),
                    "Soft glow fading to transparent",
                ),
                ex(
                    json!({"layer": "sky", "start": [0, 0], "end": [0, 600], "colors": ["#1b2a5a", "#c65d7b", "#f4a25c", "#ffe3a3"], "positions": [0, 0.55, 0.85, 1]}),
                    "Sunset with four stops",
                ),
            ],
            ..g(
                "gimp.draw.gradient",
                "draw",
                "Fill with a gradient from start to end",
                "Give colors (two or more stops, evenly spaced unless positions says where) or gradient (an installed gradient). It fills the selection or the whole layer. start and end are image pixels: beyond them the end colours continue unless repeat says otherwise. A colour's alpha is kept.",
                obj(
                    vec![
                        ("layer", layer_ref("Layer to fill.")),
                        (
                            "start",
                            with(
                                point(),
                                "description",
                                json!("[x,y] of the first colour (radial: the centre)"),
                            ),
                        ),
                        (
                            "end",
                            with(
                                point(),
                                "description",
                                json!("[x,y] of the last colour (radial: a point on the rim)"),
                            ),
                        ),
                        (
                            "colors",
                            with(
                                arr(
                                    color(""),
                                    "Colour stops from start to end; each keeps its alpha",
                                ),
                                "minItems",
                                json!(2),
                            ),
                        ),
                        (
                            "positions",
                            with(
                                arr(
                                    range(num(""), 0.0, 1.0),
                                    "Where each colour sits between start (0) and end (1): same length as colors, ascending, first 0, last 1 (default: evenly spaced)",
                                ),
                                "minItems",
                                json!(2),
                            ),
                        ),
                        (
                            "gradient",
                            str("Installed gradient name, instead of colors"),
                        ),
                        (
                            "shape",
                            def(
                                enm(
                                    &[
                                        "linear",
                                        "bilinear",
                                        "radial",
                                        "square",
                                        "conical_symmetric",
                                        "conical_asymmetric",
                                        "shapeburst_angular",
                                        "shapeburst_spherical",
                                        "shapeburst_dimpled",
                                        "spiral_clockwise",
                                        "spiral_anticlockwise",
                                    ],
                                    "Geometry of the colour ramp",
                                ),
                                json!("linear"),
                            ),
                        ),
                        (
                            "repeat",
                            def(
                                enm(
                                    &["none", "sawtooth", "triangular"],
                                    "What happens beyond start and end",
                                ),
                                json!("none"),
                            ),
                        ),
                        ("reverse", def(boolean("Swap the two ends"), json!(false))),
                        ("opacity", opacity()),
                        ("mode", mode()),
                        ("target", target()),
                    ],
                    &["layer", "start", "end"],
                ),
                layer_out(),
            )
        },
        g(
            "gimp.draw.stroke_selection",
            "draw",
            "Paint along the selection outline",
            "",
            obj(
                vec![
                    ("layer", layer_ref("")),
                    (
                        "color",
                        def(
                            color("Line colour; its alpha is the line's opacity"),
                            json!("#000000"),
                        ),
                    ),
                    ("width", def(num("px"), json!(2))),
                ],
                &["layer"],
            ),
            layer_out(),
        ),
        CommandSpec {
            examples: vec![
                ex(
                    json!({"layer": "ink", "points": [[20, 80], [120, 40], [220, 90]], "size": 24, "color": "#1a1816", "brush": "2. Hardness 050"}),
                    "One soft-edged stroke",
                ),
                ex(
                    json!({"layer": "ink", "size": 6, "color": "#2f5d3a", "strokes": [{"points": [[10, 90], [14, 40]]}, {"points": [[20, 90], [30, 50]], "size": 4, "opacity": 60}]}),
                    "Many strokes in one call",
                ),
            ],
            ..g(
                "gimp.draw.paint",
                "draw",
                "Paint strokes through points with a brush tool",
                "Give points (one stroke) or strokes (many, far faster than one call each). Points are joined by straight segments, so sample curves densely. Within one stroke opacity does not build up where it crosses itself; separate strokes build up. Size and opacity are constant along a stroke. A brush stamps every `spacing` percent of its size: at 100 or more the stamps stand apart as dots, so lower it for a continuous line. Stamps do not turn with the stroke (only angular pipes such as Charcoal 03 do); set `angle` per stroke. Colour brushes (e.g. Sparks) paint their own colours and ignore color.",
                obj(
                    vec![
                        ("layer", layer_ref("Layer to paint on.")),
                        (
                            "points",
                            with(
                                arr(
                                    point(),
                                    "[[x,y],...] in image pixels; one point paints a dab",
                                ),
                                "minItems",
                                json!(1),
                            ),
                        ),
                        (
                            "strokes",
                            with(
                                arr(
                                    obj(
                                        vec![
                                            (
                                                "points",
                                                with(
                                                    arr(point(), "[[x,y],...]"),
                                                    "minItems",
                                                    json!(1),
                                                ),
                                            ),
                                            ("size", num("Brush size px")),
                                            ("opacity", range(num("Percent"), 0.0, 100.0)),
                                            (
                                                "color",
                                                color(
                                                    "This stroke's colour; its alpha multiplies opacity",
                                                ),
                                            ),
                                            ("hardness", range(num("0-1"), 0.0, 1.0)),
                                            ("spacing", range(num("Percent of size"), 1.0, 1000.0)),
                                            ("angle", range(num("Degrees"), -180.0, 180.0)),
                                            (
                                                "brush",
                                                str("This stroke's brush, see gimp.brush.list"),
                                            ),
                                        ],
                                        &["points"],
                                    ),
                                    "Instead of points: one entry per stroke; what an entry omits comes from the top-level size, opacity, color, hardness, brush, spacing, angle",
                                ),
                                "minItems",
                                json!(1),
                            ),
                        ),
                        (
                            "tool",
                            def(
                                enm(
                                    &["paintbrush", "pencil", "airbrush", "eraser"],
                                    "pencil has hard aliased edges; eraser removes alpha",
                                ),
                                json!("paintbrush"),
                            ),
                        ),
                        (
                            "color",
                            def(
                                color("Paint colour; its alpha multiplies opacity"),
                                json!("#000000"),
                            ),
                        ),
                        ("size", def(num("Brush size px"), json!(10))),
                        (
                            "brush",
                            str("Brush name, see gimp.brush.list (default: a round hard brush)"),
                        ),
                        (
                            "hardness",
                            range(
                                num("Edge hardness 0-1 (default: the brush's own)"),
                                0.0,
                                1.0,
                            ),
                        ),
                        (
                            "spacing",
                            range(
                                num(
                                    "Distance between stamps, percent of size (default: the brush's own, see gimp.brush.list)",
                                ),
                                1.0,
                                1000.0,
                            ),
                        ),
                        (
                            "angle",
                            range(
                                num(
                                    "Turns the stamp, degrees (default 0); no effect on a round brush",
                                ),
                                -180.0,
                                180.0,
                            ),
                        ),
                        ("opacity", opacity()),
                        ("target", target()),
                    ],
                    &["layer"],
                ),
                layer_out(),
            )
        },
        CommandSpec {
            examples: vec![
                ex(
                    json!({"layer": "photo", "source": [420, 310], "points": [[515, 300], [540, 305]], "size": 40, "hardness": 0.5, "heal": true}),
                    "Heal a blemish from clean skin beside it",
                ),
                ex(
                    json!({"layer": "retouch", "source_layer": "photo", "source": [100, 100], "points": [[300, 100]], "size": 60}),
                    "Copy a patch onto an empty layer",
                ),
            ],
            ..g(
                "gimp.draw.clone",
                "draw",
                "Clone or heal: paint pixels taken from another spot",
                "A stroke along points that paints what lies at the same offset from source: the first point receives the source pixel and both move together. heal:true also matches the surrounding tone and texture, for blemishes; it blends with the pixels under the brush, so a fully transparent target is refused (VALIDATION_ERROR): heal on a duplicate of the source layer. GIMP's heal has no sample-merged option. source and points are image coordinates, on any layer offset.",
                obj(
                    vec![
                        ("layer", layer_ref("Layer to paint on.")),
                        (
                            "points",
                            with(
                                arr(point(), "[[x,y],...] to repair; one point is a dab"),
                                "minItems",
                                json!(1),
                            ),
                        ),
                        (
                            "source",
                            with(
                                point(),
                                "description",
                                json!("[x,y] copied to the first point"),
                            ),
                        ),
                        (
                            "source_layer",
                            layer_ref("Layer to copy from (default: layer)."),
                        ),
                        ("size", def(num("Brush size px"), json!(20))),
                        (
                            "hardness",
                            range(
                                num("Edge hardness 0-1 (default: the brush's own)"),
                                0.0,
                                1.0,
                            ),
                        ),
                        ("brush", str("Brush name (default: a round brush)")),
                        ("opacity", opacity()),
                        ("heal", def(boolean("Heal instead of clone"), json!(false))),
                    ],
                    &["layer", "points", "source"],
                ),
                layer_out(),
            )
        },
        // ---- filters (GEGL)
        CommandSpec {
            examples: vec![
                ex(
                    json!({"layer": "Background", "op": "gegl:gaussian-blur", "props": {"std-dev-x": 6, "std-dev-y": 6}}),
                    "Blur",
                ),
                ex(
                    json!({"layer": "photo", "op": "gegl:unsharp-mask", "props": {"std-dev": 2, "scale": 0.8}}),
                    "Sharpen",
                ),
            ],
            ..g(
                "gimp.filter.apply",
                "filter",
                "Apply a GEGL operation to a layer and merge it",
                "Restricted to the selection when there is one. Some ops resize the layer (usually past the canvas, moving its x, y): the result gives the layer's bounds afterwards and resized says whether they changed, so read them before positioning or flipping it. Use gimp.filter.list / gimp.filter.describe for ops and their properties; unknown props are VALIDATION_ERROR. Ops that load or save files (gegl:load, gegl:*-load, gegl:*-save, gegl:ff-*) are PERMISSION_DENIED.",
                obj(
                    vec![
                        ("layer", layer_ref("")),
                        ("op", str("GEGL op name, e.g. gegl:gaussian-blur")),
                        ("props", def(object("Op properties by name"), json!({}))),
                        ("opacity", opacity()),
                        ("mode", mode()),
                        ("target", target()),
                    ],
                    &["layer", "op"],
                ),
                out(vec![
                    ("layer", str("")),
                    ("op", str("")),
                    ("x", int("Layer offset after the filter")),
                    ("y", int("")),
                    ("width", int("")),
                    ("height", int("")),
                    ("resized", boolean("The filter changed the layer's bounds")),
                ]),
            )
        },
        read(g(
            "gimp.filter.list",
            "filter",
            "List the GEGL operations GIMP can apply to a layer",
            "",
            obj(
                vec![
                    ("query", str("Substring")),
                    (
                        "limit",
                        def(
                            int("Most names to return (-1 = all); total counts all matches"),
                            json!(100),
                        ),
                    ),
                ],
                &[],
            ),
            out(vec![("ops", arr(str(""), "")), ("total", int(""))]),
        )),
        read(g(
            "gimp.filter.describe",
            "filter",
            "Show a GEGL operation's properties",
            "",
            obj(
                vec![(
                    "op",
                    str("GEGL op name from gimp.filter.list, e.g. gegl:gaussian-blur"),
                )],
                &["op"],
            ),
            out(vec![
                ("op", str("")),
                ("description", str("")),
                (
                    "properties",
                    arr(
                        object("{name,type,default,minimum?,maximum?,enum?,blurb,unset?}"),
                        "unset, when present, says what omitting the property does; it overrides default",
                    ),
                ),
                (
                    "resizes_with_defaults",
                    boolean(
                        "Tried on a test layer with default props; other values may differ, so gimp.filter.apply reports what happened",
                    ),
                ),
            ]),
        )),
        // ---- colour
        g(
            "gimp.color.adjust",
            "color",
            "Brightness/contrast and hue/saturation/lightness in one call",
            "Only given adjustments run. The ranges differ: brightness and contrast are -1..1, hue is in degrees -180..180, saturation and lightness are -100..100.",
            obj(
                vec![
                    ("layer", layer_ref("")),
                    ("brightness", range(num("-1..1, 0 = unchanged"), -1.0, 1.0)),
                    ("contrast", range(num("-1..1, 0 = unchanged"), -1.0, 1.0)),
                    ("hue", range(num("Degrees"), -180.0, 180.0)),
                    (
                        "saturation",
                        range(num("-100..100, 0 = unchanged; -100 is grey"), -100.0, 100.0),
                    ),
                    (
                        "lightness",
                        range(num("-100..100, 0 = unchanged"), -100.0, 100.0),
                    ),
                ],
                &["layer"],
            ),
            layer_out(),
        ),
        g(
            "gimp.color.levels",
            "color",
            "Levels on one channel (values 0-1)",
            "",
            obj(
                vec![
                    ("layer", layer_ref("")),
                    (
                        "channel",
                        def(
                            enm(
                                &["value", "red", "green", "blue", "alpha"],
                                "Which values are mapped; value changes red, green and blue together",
                            ),
                            json!("value"),
                        ),
                    ),
                    (
                        "low_input",
                        def(
                            num("Input 0..1 that becomes black (low_output); below high_input"),
                            json!(0.0),
                        ),
                    ),
                    (
                        "high_input",
                        def(
                            num("Input 0..1 that becomes white (high_output)"),
                            json!(1.0),
                        ),
                    ),
                    (
                        "gamma",
                        def(num("Midtones, 0.1..10; above 1 brightens"), json!(1.0)),
                    ),
                    ("low_output", def(num("Darkest output, 0..1"), json!(0.0))),
                    (
                        "high_output",
                        def(num("Brightest output, 0..1"), json!(1.0)),
                    ),
                ],
                &["layer"],
            ),
            layer_out(),
        ),
        g(
            "gimp.color.curves",
            "color",
            "Curves on one channel through control points (0-1)",
            "",
            obj(
                vec![
                    ("layer", layer_ref("")),
                    (
                        "channel",
                        def(
                            enm(
                                &["value", "red", "green", "blue", "alpha"],
                                "Which values are mapped; value changes red, green and blue together",
                            ),
                            json!("value"),
                        ),
                    ),
                    (
                        "points",
                        with(
                            arr(point(), "[[in,out],...] sorted by in"),
                            "minItems",
                            json!(2),
                        ),
                    ),
                ],
                &["layer", "points"],
            ),
            layer_out(),
        ),
        g(
            "gimp.color.desaturate",
            "color",
            "Remove colour",
            "",
            obj(
                vec![
                    ("layer", layer_ref("")),
                    (
                        "mode",
                        def(
                            enm(
                                &["luminance", "luma", "lightness", "average", "value"],
                                "How grey is computed: luminance (linear light), luma (encoded values), lightness (mean of max and min), average, or value (max)",
                            ),
                            json!("luminance"),
                        ),
                    ),
                ],
                &["layer"],
            ),
            layer_out(),
        ),
        g(
            "gimp.color.invert",
            "color",
            "Invert colours",
            "",
            obj(
                vec![
                    ("layer", layer_ref("")),
                    (
                        "linear",
                        def(
                            boolean("Invert in linear light, which gives different midtones"),
                            json!(false),
                        ),
                    ),
                ],
                &["layer"],
            ),
            layer_out(),
        ),
        // ---- pixels
        read(g(
            "gimp.pixels.read",
            "pixels",
            "Read raw RGBA8 pixels of a region",
            "Omit layer for the visible composite. At most 65536 pixels per call.",
            obj(
                vec![
                    ("layer", layer_ref("")),
                    ("x", int("Left edge in image px, also when reading a layer")),
                    ("y", int("Top edge in image px")),
                    (
                        "width",
                        int("px; the region must lie inside the layer or image"),
                    ),
                    ("height", int("px")),
                ],
                &["x", "y", "width", "height"],
            ),
            out(vec![
                ("width", int("")),
                ("height", int("")),
                ("format", str("rgba8")),
                ("data", str("base64, row-major, 4 bytes per pixel")),
            ]),
        )),
        g(
            "gimp.pixels.write",
            "pixels",
            "Write raw RGBA8 pixels into a region",
            "At most 65536 pixels per call; the layer needs alpha.",
            obj(
                vec![
                    ("layer", layer_ref("")),
                    ("x", int("Left edge in image px")),
                    ("y", int("Top edge in image px")),
                    ("width", int("px; the region must lie inside the layer")),
                    ("height", int("px")),
                    ("data", str("base64 RGBA8, width*height*4 bytes")),
                ],
                &["layer", "x", "y", "width", "height", "data"],
            ),
            layer_out(),
        ),
        read(g(
            "gimp.pixels.sample",
            "pixels",
            "Sample the colour at a point",
            "",
            obj(
                vec![
                    ("x", num("Image px, also when sampling a layer")),
                    ("y", num("Image px")),
                    ("layer", layer_ref("Omit for the composite.")),
                    ("radius", def(num("Average over this radius"), json!(0))),
                ],
                &["x", "y"],
            ),
            out(vec![
                ("color", str("#rrggbbaa")),
                ("rgba", arr(json!({"type": "integer"}), "0-255")),
            ]),
        )),
        read(g(
            "gimp.pixels.histogram",
            "pixels",
            "Statistics of a channel over a layer or the selection",
            "",
            obj(
                vec![
                    ("layer", layer_ref("Omit for the composite.")),
                    (
                        "channel",
                        def(
                            enm(
                                &["value", "red", "green", "blue", "alpha", "luminance"],
                                "What to measure; luminance is in linear light, the others in encoded 0-255",
                            ),
                            json!("value"),
                        ),
                    ),
                ],
                &[],
            ),
            out(vec![
                ("mean", num("0-255")),
                ("std_dev", num("0-255 scale")),
                ("median", num("0-255")),
                (
                    "pixels",
                    int("Pixels considered, weighted by the selection"),
                ),
                ("count", int("Pixels in range; the same as pixels here")),
            ]),
        )),
        // ---- PDB
        read(g(
            "gimp.pdb.search",
            "pdb",
            "Search allowed GIMP procedures",
            "Refused procedures (file I/O, interpreters, plug-in management, GUI) are not listed.",
            obj(
                vec![
                    ("query", str("Regex or substring over name and blurb")),
                    (
                        "limit",
                        def(
                            int("Most results (-1 = all); total counts all matches"),
                            json!(50),
                        ),
                    ),
                ],
                &["query"],
            ),
            out(vec![
                ("procedures", arr(object("{name, blurb}"), "")),
                ("total", int("")),
            ]),
        )),
        read(g(
            "gimp.pdb.describe",
            "pdb",
            "Show a GIMP procedure's arguments",
            "",
            obj(
                vec![(
                    "procedure",
                    str("Procedure name, e.g. gimp-drawable-invert (underscores work too)"),
                )],
                &["procedure"],
            ),
            out(vec![
                ("name", str("")),
                ("blurb", str("")),
                ("allowed", boolean("")),
                ("arguments", arr(object("{name,type,blurb,default?}"), "")),
                ("returns", arr(object("{name,type,blurb}"), "")),
            ]),
        )),
        CommandSpec {
            examples: vec![ex(
                json!({"procedure": "gimp-drawable-levels-stretch", "args": {"drawable": "Background"}}),
                "Auto-stretch levels",
            )],
            ..g(
                "gimp.pdb.run",
                "pdb",
                "Run an allowed GIMP procedure",
                "Arguments by name. GimpImage arguments may be omitted (the document); GimpDrawable/GimpLayer/GimpItem take layer names; GimpPath takes path names; colours take CSS strings. run-mode is always non-interactive. Refused procedures are PERMISSION_DENIED.",
                obj(
                    vec![
                        (
                            "procedure",
                            str("Procedure name, see gimp.pdb.search and gimp.pdb.describe"),
                        ),
                        ("args", def(object("By argument name"), json!({}))),
                    ],
                    &["procedure"],
                ),
                out(vec![(
                    "values",
                    arr(
                        any(""),
                        "Return values after the status, JSON-converted (items as names)",
                    ),
                )]),
            )
        },
    ]
}

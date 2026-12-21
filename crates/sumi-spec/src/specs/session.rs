//! Daemon-handled commands available for both backends.

use super::common::*;
use crate::schema::b::*;
use crate::schema::*;
use serde_json::json;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            effect: Effect::Control,
            script: ScriptAccess::Refused,
            mcp_tool: true,
            examples: vec![
                ex(
                    json!({"backend": "gimp", "width": 1920, "height": 1080}),
                    "Blank white 1080p raster",
                ),
                ex(
                    json!({"backend": "inkscape", "width": 210, "height": 297, "units": "mm"}),
                    "A4 page; the viewBox is 0 0 210 297",
                ),
            ],
            ..spec(
                "session.new",
                Scope::Session,
                "session",
                "Replace the session's document with a new empty one",
                "Starts the backend's host process if needed (GIMP ~1.5 s, Inkscape ~0.2 s, first GIMP start ~5 s). Discards any open document and its snapshots and undo history. The new document has no path until session.save.",
                obj(
                    vec![
                        (
                            "backend",
                            enm(
                                &["gimp", "inkscape"],
                                "gimp for raster images, inkscape for SVG",
                            ),
                        ),
                        (
                            "width",
                            range(
                                num("Width: pixels (gimp) or `units` (inkscape)"),
                                1.0,
                                262144.0,
                            ),
                        ),
                        ("height", range(num("Height"), 1.0, 262144.0)),
                        (
                            "background",
                            color(
                                "gimp default white; inkscape default none. \"transparent\" for none. Inkscape draws it as a page-sized <rect id=\"background\">, an ordinary element you may edit or delete.",
                            ),
                        ),
                        ("resolution", def(num("gimp only: dpi"), json!(72))),
                        (
                            "mode",
                            def(
                                enm(&["rgb", "gray"], "gimp only: colour mode"),
                                json!("rgb"),
                            ),
                        ),
                        (
                            "units",
                            def(
                                enm(
                                    &["px", "mm", "cm", "in", "pt"],
                                    "inkscape only: unit of width/height; the viewBox uses the same numbers",
                                ),
                                json!("px"),
                            ),
                        ),
                        (
                            "reproducible",
                            def(
                                boolean(
                                    "gimp only: rebuilding the document from the same script gives the same bytes (GIMP runs with BABL_TOLERANCE=-1). Builds take 1.3 to 5 times as long, more the more colour conversion they do (a single curves or noise step on a photo 5 to 15 times); worth it only when two builds must match byte for byte and no random brush is used",
                                ),
                                json!(false),
                            ),
                        ),
                    ],
                    &["backend", "width", "height"],
                ),
                doc_info(),
            )
        },
        CommandSpec {
            effect: Effect::Control,
            script: ScriptAccess::Refused,
            mcp_tool: true,
            examples: vec![
                ex(json!({"path": "/work/photo.jpg"}), "Open a photo in GIMP"),
                ex(json!({"path": "/work/logo.svg"}), "Open an SVG in Inkscape"),
            ],
            ..spec(
                "session.open",
                Scope::Session,
                "session",
                "Replace the session's document with a file",
                "The backend is chosen from the extension (.svg/.svgz -> inkscape; .xcf .png .jpg .jpeg .webp .tif .tiff .bmp .gif .psd .ora .exr -> gimp) unless given. GIMP turns a photo with an Exif orientation upright and says so in warnings (code rotated). Discards any open document, its snapshots and undo history, but only once the file has loaded: an open that fails leaves the session as it was. Open once per task and keep working live; do not reopen to inspect.",
                obj(
                    vec![
                        ("path", path_read("File to open")),
                        (
                            "backend",
                            enm(
                                &["gimp", "inkscape"],
                                "Override the backend chosen from the extension",
                            ),
                        ),
                        (
                            "strict",
                            def(
                                boolean(
                                    "Fail (VALIDATION_ERROR, details.warning) on a file that would load only in part, such as truncated_file, and keep the open document. For batches. Inkscape already refuses damaged files",
                                ),
                                json!(false),
                            ),
                        ),
                        (
                            "reproducible",
                            def(
                                boolean(
                                    "gimp only: rebuilding the document from the same script gives the same bytes (GIMP runs with BABL_TOLERANCE=-1). Builds take 1.3 to 5 times as long, more the more colour conversion they do (a single curves or noise step on a photo 5 to 15 times); worth it only when two builds must match byte for byte and no random brush is used",
                                ),
                                json!(false),
                            ),
                        ),
                    ],
                    &["path"],
                ),
                doc_info(),
            )
        },
        CommandSpec {
            mcp_tool: true,
            ..spec(
                "session.info",
                Scope::Session,
                "session",
                "Describe the session: backend, document, dirty state, rounds, snapshots",
                "Works with or without an open document. recovery is present after the session restored a parked or crashed document; notice holds what went missing without any command having reported it yet.",
                empty(),
                session_info(),
            )
        },
        CommandSpec {
            effect: Effect::Control,
            mcp_tool: true,
            examples: vec![
                ex(json!({}), "Save to the current path (native format only)"),
                ex(
                    json!({"path": "/work/photo.xcf"}),
                    "Save as XCF; the document's path becomes this file",
                ),
            ],
            ..spec(
                "session.save",
                Scope::Session,
                "session",
                "Write the document in its native format (GIMP .xcf/.xcf.gz, Inkscape .svg)",
                "Without path, saves to the document's current path when that is a native format; otherwise fails with VALIDATION_ERROR (use doc.export for PNG, JPEG and other formats). Clears dirty. Overwrites only with overwrite:true or when path is the document's current path.",
                obj(
                    vec![
                        (
                            "path",
                            path_write("Target file; .xcf or .xcf.gz for gimp, .svg for inkscape"),
                        ),
                        (
                            "overwrite",
                            def(
                                boolean(
                                    "Allow replacing an existing file other than the current path",
                                ),
                                json!(false),
                            ),
                        ),
                    ],
                    &[],
                ),
                out(vec![
                    ("path", str("")),
                    ("bytes", int("")),
                    ("doc", doc_info()),
                ]),
            )
        },
        CommandSpec {
            effect: Effect::Control,
            script: ScriptAccess::Refused,
            mcp_tool: true,
            ..spec(
                "session.close",
                Scope::Session,
                "session",
                "Stop the session's daemon and host process",
                "Unsaved changes are lost unless save:true. Close only sessions you created.",
                obj(
                    vec![(
                        "save",
                        def(
                            boolean("session.save first (to the current path)"),
                            json!(false),
                        ),
                    )],
                    &[],
                ),
                out(vec![
                    ("closed", boolean("")),
                    ("saved", json!({"type": ["string", "null"]})),
                    (
                        "unrestored",
                        str(
                            "where a checkpoint that could not be loaded was put; open it with session.open",
                        ),
                    ),
                ]),
            )
        },
        CommandSpec {
            script: ScriptAccess::Refused,
            ..spec(
                "session.ping",
                Scope::Session,
                "session",
                "Check the daemon answers",
                "Starts the daemon if needed but never a host process. Does not count as activity: pinging never postpones idle parking.",
                empty(),
                out(vec![
                    ("pong", boolean("")),
                    ("protocol", int("")),
                    ("build", str("")),
                ]),
            )
        },
        // ---- script
        CommandSpec {
            effect: Effect::Mutate,
            script: ScriptAccess::Refused,
            doc_access: DocAccess::Write,
            returns_image: true,
            mcp_tool: true,
            examples: vec![
                ex(
                    json!({"code": "gimp.layer.new({name:'glow', fill:'transparent'}); gimp.filter.apply({layer:'glow', op:'gegl:gaussian-blur', props:{'std-dev-x':8,'std-dev-y':8}}); return sumi.doc.inspect({}).layers.length", "post": {"preview": {}}}),
                    "One GIMP round with a preview",
                ),
                ex(
                    json!({"code": "const r = svg.el('rect', {x:10, y:10, width:80, height:40, fill:'#e33'}); return r.id", "post": {"preview": {"max_size": 512}}}),
                    "Add a rectangle in an Inkscape session",
                ),
                ex(
                    json!({"path": "/work/round3.js", "root": "/work", "params": {"n": 3}}),
                    "Run a file with fs access under /work",
                ),
            ],
            ..spec(
                "script.run",
                Scope::Session,
                "script",
                "Run one round of confined JavaScript against the live document",
                "Runs JavaScript in an embedded QuickJS sandbox: no network, no processes, no host Python or Inkscape extensions. Every command is a synchronous function: sumi.<group>.<name>(params) for all commands, gimp.* / inkscape.* for the backend's own, plus `params`, `console`, and `fs` (only with root). Inkscape sessions also get `doc` (a W3C DOM Document of the SVG) and the `svg` helpers. `await` works but is never needed; `return` sets result. The whole run is one round: if it throws or times out, the document and fs writes are restored exactly and the error has details.rolled_back:true. rollback:true always restores (probe mode; persistent commands are refused). post runs after commit: preview (render.preview params), export (doc.export params), snapshot (a name).",
                obj(
                    vec![
                        ("code", str("Program text; mutually exclusive with path")),
                        (
                            "path",
                            path_read("Program file (.js); mutually exclusive with code"),
                        ),
                        ("params", object("Value of the global `params`")),
                        (
                            "root",
                            path_read(
                                "Absolute directory for fs and relative path params; omitted = no file access",
                            ),
                        ),
                        (
                            "module_paths",
                            arr(
                                path_read("dir"),
                                "Extra read-only directories for ES module imports",
                            ),
                        ),
                        (
                            "timeout_ms",
                            range(def(int("Run budget"), json!(60000)), 100.0, 3_600_000.0),
                        ),
                        (
                            "max_heap_mb",
                            range(def(int("JS heap limit"), json!(512)), 16.0, 1048576.0),
                        ),
                        (
                            "rollback",
                            def(
                                boolean("Probe: restore the document and files even on success"),
                                json!(false),
                            ),
                        ),
                        (
                            "fail_on",
                            arr(
                                str("A warning code, or all"),
                                "Warning codes that roll the round back as a VALIDATION_ERROR (details.warnings, details.rolled_back) instead of committing it: those of the run's helpers and commands, and in Inkscape those a whole-document preview would give (text, fonts, images), checked before commit. Warnings only a post step gives (a page: N preview, an export's own) are reported, not failed on",
                            ),
                        ),
                        (
                            "post",
                            with(
                                obj(
                                    vec![
                                        (
                                            "preview",
                                            object("render.preview params ({} for defaults)"),
                                        ),
                                        ("export", object("doc.export params")),
                                        (
                                            "snapshot",
                                            str("snapshot.save name to take after commit"),
                                        ),
                                    ],
                                    &[],
                                ),
                                "description",
                                json!(
                                    "Steps run after the round commits, each taking that command's params; a failing step skips the rest but keeps the round"
                                ),
                            ),
                        ),
                    ],
                    &[],
                ),
                {
                    let mut v = out(vec![
                        (
                            "result",
                            any("Returned value (JSON); null if over 1 MiB, see result_file"),
                        ),
                        ("logs", arr(object("{level, message}"), "console output")),
                        (
                            "mutated",
                            boolean(
                                "Whether the document changed (false: no undo step was recorded)",
                            ),
                        ),
                        ("elapsed_ms", num("")),
                    ]);
                    v["properties"]["warnings"] = arr(
                        object("{code, ids, message}"),
                        "Only when something may not be drawn as written: every warning of the run's helpers, commands and post steps (which keep their own copies), one per code and ids, and (after a changing round, once per change) a font that is not installed or a broken linked image",
                    );
                    v["properties"]["result_file"] =
                        str("Present when result was too large: JSON file in session scratch");
                    v["properties"]["post"] = object(
                        "{preview?: render.preview result, export?: doc.export result, snapshot?: name, error?: SumiError of the first failed post step}",
                    );
                    v["properties"]["previews"] = arr(
                        str("png path"),
                        "Every preview PNG written during the run and post, in order",
                    );
                    v
                },
            )
        },
        // ---- snapshots
        CommandSpec {
            effect: Effect::Control,
            mcp_tool: true,
            ..spec(
                "snapshot.save",
                Scope::Session,
                "snapshot",
                "Keep the current document state under a name",
                "Exact and in memory (GIMP: copy-on-write image duplicate, so it costs what changes afterwards; Inkscape: the SVG text). Never dropped to save room: it counts towards SUMI_UNDO_LIMIT, undo steps give way first, a warning comes at half of it and RESOURCE_LIMIT when named snapshots alone fill it. Survives parking; lost when the session closes or the host crashes; session.save for durability.",
                obj(
                    vec![
                        ("name", str("1-64 chars [A-Za-z0-9_.-]")),
                        (
                            "overwrite",
                            def(
                                boolean(
                                    "Replace a snapshot that already has this name; otherwise that is ALREADY_EXISTS",
                                ),
                                json!(false),
                            ),
                        ),
                    ],
                    &["name"],
                ),
                out(vec![("name", str("")), ("round", int(""))]),
            )
        },
        CommandSpec {
            effect: Effect::Control,
            mcp_tool: true,
            ..spec(
                "snapshot.restore",
                Scope::Session,
                "snapshot",
                "Make a named snapshot the current document",
                "Keeps the undo history and every named snapshot, and is itself one undo step (inside script.run, part of the script's step), so snapshot.undo returns to the state before it. Inside script.run, element or layer references taken earlier may be stale.",
                obj(
                    vec![(
                        "name",
                        str(
                            "A name given to snapshot.save; the snapshot is kept and can be restored again",
                        ),
                    )],
                    &["name"],
                ),
                out(vec![
                    ("name", str("")),
                    ("doc", doc_info()),
                    ("round", int("")),
                ]),
            )
        },
        CommandSpec {
            mcp_tool: true,
            ..spec(
                "snapshot.list",
                Scope::Session,
                "snapshot",
                "List named snapshots and the undo history depth",
                "",
                empty(),
                out(vec![
                    (
                        "snapshots",
                        arr(
                            out(vec![
                                ("name", str("")),
                                ("round", int("")),
                                ("created_unix_ms", int("")),
                                ("bytes", int("What this snapshot keeps alive")),
                            ]),
                            "",
                        ),
                    ),
                    ("undo_depth", int("")),
                    ("undo_bytes", int("")),
                ]),
            )
        },
        CommandSpec {
            effect: Effect::Control,
            ..spec(
                "snapshot.delete",
                Scope::Session,
                "snapshot",
                "Drop a named snapshot",
                "",
                obj(
                    vec![(
                        "name",
                        str("A name given to snapshot.save; frees what it held in memory"),
                    )],
                    &["name"],
                ),
                out(vec![("deleted", str(""))]),
            )
        },
        CommandSpec {
            effect: Effect::Control,
            script: ScriptAccess::Refused,
            mcp_tool: true,
            ..spec(
                "snapshot.undo",
                Scope::Session,
                "snapshot",
                "Step back over committed rounds",
                "Every committed mutating round (a script.run, a mutating command, a restore) records the state before it; history keeps the last 20 (config undo_depth). Undo is linear: a new round after an undo discards the undone steps.",
                obj(
                    vec![(
                        "steps",
                        range(
                            def(
                                int(
                                    "Rounds to step back; more than the history holds goes to the oldest kept (see undone)",
                                ),
                                json!(1),
                            ),
                            1.0,
                            1000.0,
                        ),
                    )],
                    &[],
                ),
                out(vec![
                    ("undone", int("Steps actually undone")),
                    ("round", int("")),
                    ("doc", doc_info()),
                ]),
            )
        },
        // ---- render / doc
        CommandSpec {
            returns_image: true,
            doc_access: DocAccess::Read,
            mcp_tool: true,
            examples: vec![
                ex(json!({}), "1024 px preview into the session's previews dir"),
                ex(
                    json!({"max_size": 512, "region": {"x": 0, "y": 0, "width": 400, "height": 300}}),
                    "Zoom into a region",
                ),
                ex(json!({"page": 2}), "Inkscape: the second page alone"),
                ex(
                    json!({"reference": "/work/target.png", "attach": "full"}),
                    "Compare with a target image",
                ),
            ],
            ..spec(
                "render.preview",
                Scope::Session,
                "render",
                "Render the live document to a PNG you can look at",
                "Fast (GIMP <=1024 px ~10-30 ms via the image thumbnail; Inkscape ~20 ms at 1024 px). Includes image stats; with reference adds rmse/psnr and a side-by-side diff. Over MCP the PNG is attached. Inkscape: warnings [{code, ids, message}] appears only when something is not drawn as written (colour-bitmap emoji, overflowing flowed text, text_off_page: text running past the edge of the page or of every page, with page: N that page, a missing or undecodable linked image).",
                obj(preview_params_props(), &[]),
                preview_result(),
            )
        },
        CommandSpec {
            doc_access: DocAccess::Read,
            mcp_tool: true,
            examples: vec![
                ex(
                    json!({"path": "/work/out.png"}),
                    "Flattened PNG at full size",
                ),
                ex(json!({"path": "/work/out.jpg", "quality": 85}), "GIMP JPEG"),
                ex(
                    json!({"path": "/work/logo.pdf", "text_to_path": true}),
                    "Inkscape PDF with text converted",
                ),
                ex(
                    json!({"path": "/work/logo.min.svg", "format": "plain-svg", "clean": true, "precision": 2}),
                    "Inkscape: small SVG without editor data",
                ),
                ex(
                    json!({"path": "/work/page2.svg", "page": 2}),
                    "Inkscape: the second page as an SVG of its own",
                ),
                ex(
                    json!({"path": "/work/icon.png", "width": 256, "ids": ["icon"]}),
                    "Inkscape: one element at 256 px",
                ),
            ],
            ..spec(
                "doc.export",
                Scope::Session,
                "doc",
                "Write a derived file without changing the document (GIMP: PNG JPEG WebP TIFF BMP GIF; Inkscape: PNG PDF SVG plain-SVG EPS PS; clean: minified SVG)",
                "Format from the extension unless given. gimp: png jpg webp tif bmp gif (flattened). inkscape: png pdf svg plain-svg eps ps. Options not applying to the backend or format are VALIDATION_ERROR. Exports carry no timestamps or editor metadata, so the same document exports to the same bytes. GIMP keeps the image's colour profile (png jpg webp tif) unless it is the built-in sRGB; EXIF/IPTC/XMP are written only with metadata: true. animate: true makes a gif or webp frame of each visible top-level layer, bottom layer first; without it the layers are merged into one frame. Inkscape svg/plain-svg with clean: true writes a small tidy file that renders the same (title, desc, role, aria-* and ids that are referenced stay) and also returns bytes_before. Does not clear dirty. Inkscape: warnings [{code, ids, message}] appears when the file does not show the document as written (colour-bitmap emoji in PNG or with text_to_path, overflowing flowed text, text_off_page: text running past the edge of the page or of every page, with page: N that page, a broken linked image).",
                obj(
                    vec![
                        ("path", path_write("Output file")),
                        (
                            "format",
                            enm(
                                &[
                                    "png",
                                    "jpg",
                                    "webp",
                                    "tif",
                                    "bmp",
                                    "gif",
                                    "pdf",
                                    "svg",
                                    "plain-svg",
                                    "eps",
                                    "ps",
                                ],
                                "Default: from the extension",
                            ),
                        ),
                        (
                            "overwrite",
                            def(
                                boolean(
                                    "Replace an existing file at path; otherwise that is ALREADY_EXISTS",
                                ),
                                json!(false),
                            ),
                        ),
                        (
                            "quality",
                            range(def(int("jpg/webp quality"), json!(90)), 1.0, 100.0),
                        ),
                        (
                            "lossless",
                            boolean(
                                "gimp webp: keep every pixel exactly, also with animate; quality then only trades time for size",
                            ),
                        ),
                        (
                            "compression",
                            range(
                                int("gimp png: zlib level 0 (fastest) to 9 (smallest, default)"),
                                0.0,
                                9.0,
                            ),
                        ),
                        (
                            "colors",
                            range(
                                int(
                                    "gimp png/gif: reduce to an indexed palette of at most this many colours (PNG8: much smaller for flat art; gif default 255)",
                                ),
                                2.0,
                                256.0,
                            ),
                        ),
                        (
                            "dither",
                            boolean(
                                "gimp png/gif with colors: Floyd-Steinberg dithering (default false)",
                            ),
                        ),
                        (
                            "metadata",
                            boolean(
                                "gimp jpg/png/webp/tif: keep the opened file's EXIF, IPTC and XMP (webp: no IPTC; edit history and other nested XMP is left out). Default false. Where it was taken (GPS, city, country) is removed unless keep_location; the result's location says removed, kept or none",
                            ),
                        ),
                        (
                            "keep_location",
                            boolean(
                                "With metadata: also keep GPS position and place names (default false)",
                            ),
                        ),
                        (
                            "copyright",
                            str(
                                "gimp jpg/png/webp/tif: write this copyright notice to EXIF, IPTC and XMP, with or without metadata",
                            ),
                        ),
                        (
                            "creator",
                            str("Likewise the creator (EXIF Artist, IPTC Byline, XMP dc:creator)"),
                        ),
                        (
                            "srgb",
                            boolean(
                                "gimp: convert the file to sRGB for the web, leaving the document as it is (default false: keep its colour profile)",
                            ),
                        ),
                        (
                            "animate",
                            boolean(
                                "animated gif/webp (gimp): one frame per visible top-level layer or group, bottom first (default false). gif stores only what changes between frames; webp merges identical consecutive frames",
                            ),
                        ),
                        (
                            "delay_ms",
                            range(
                                int(
                                    "with animate: time per frame (default 100; gif rounds to 10 ms)",
                                ),
                                10.0,
                                60000.0,
                            ),
                        ),
                        (
                            "loop",
                            boolean("with animate: repeat forever (default true)"),
                        ),
                        (
                            "layer",
                            str(
                                "gimp: export only this layer or group, on the document's canvas, at its own opacity and with normal blending",
                            ),
                        ),
                        (
                            "crop_to_layer",
                            boolean(
                                "gimp, with layer: crop the file to the layer's own bounds (the part on the canvas), for a cut-out",
                            ),
                        ),
                        (
                            "width",
                            int(
                                "output width px (keeps aspect unless height too): inkscape png, or gimp any format (flattened copy scaled with cubic interpolation; never upscale a print master)",
                            ),
                        ),
                        (
                            "height",
                            int(
                                "output height px: inkscape png (overrides dpi), or gimp any format, like width",
                            ),
                        ),
                        (
                            "dpi",
                            num(
                                "inkscape png: resolution (default 96; ignored when width or height is set). pdf/eps/ps: resolution of filtered and masked parts, which are rasterised (default 300)",
                            ),
                        ),
                        (
                            "area",
                            def(
                                enm(
                                    &["page", "drawing"],
                                    "inkscape: page or bounding box of all drawing",
                                ),
                                json!("page"),
                            ),
                        ),
                        (
                            "ids",
                            ids(
                                "inkscape png, svg, pdf: export only these elements' area; a rect with no fill or stroke works as a frame. svg and pdf need id_only: true with it",
                            ),
                        ),
                        (
                            "page",
                            range(
                                int(
                                    "inkscape png, svg, plain-svg, pdf, eps, ps: only this page, numbered from 1 as in the PDF (doc.inspect lists them; without inkscape:page elements page 1 is the document's area). png: that page's area. svg: a document of that page alone, its viewBox from 0,0 and the drawing moved onto it, leaving out elements with an id that lie wholly off it and are not referenced. pdf: one page; trim and bleed are measured from its corner. Not with ids or area: drawing",
                                ),
                                1.0,
                                10000.0,
                            ),
                        ),
                        (
                            "trim",
                            rect("inkscape pdf: the finished page in user units; sets TrimBox"),
                        ),
                        (
                            "bleed",
                            num(
                                "inkscape pdf: bleed around trim in user units; sets BleedBox. Without trim, the finished size is the page minus this on every side. The page must contain trim plus bleed",
                            ),
                        ),
                        (
                            "embed_images",
                            def(
                                boolean(
                                    "inkscape svg and plain-svg: put linked PNG, JPEG, GIF and WebP files into the SVG, so that it is one file. Otherwise relative links are adjusted to the destination",
                                ),
                                json!(false),
                            ),
                        ),
                        (
                            "date",
                            str(
                                "inkscape pdf: creation date, 2026-03-14, 2026-03-14T09:30:00+01:00 or now. Without it every PDF is dated 2026-01-01 12:00 UTC, so that the same document gives the same bytes",
                            ),
                        ),
                        (
                            "id_only",
                            def(
                                boolean("inkscape with ids: hide everything else"),
                                json!(false),
                            ),
                        ),
                        (
                            "background",
                            color("inkscape raster: background colour (default transparent)"),
                        ),
                        (
                            "text_to_path",
                            def(
                                boolean("inkscape pdf/eps/ps/svg: convert text to paths"),
                                json!(false),
                            ),
                        ),
                        (
                            "clean",
                            def(
                                boolean(
                                    "inkscape svg/plain-svg: drop comments, metadata, editor elements and attributes, unused ids and empty groups, and round numbers",
                                ),
                                json!(false),
                            ),
                        ),
                        (
                            "precision",
                            range(
                                def(
                                    int(
                                        "with clean: decimals of coordinates (more inside scaled-up content; factors keep precision+4 significant digits)",
                                    ),
                                    json!(3),
                                ),
                                0.0,
                                8.0,
                            ),
                        ),
                        (
                            "keep_ids",
                            def(
                                boolean(
                                    "with clean: keep unreferenced ids, for files styled or scripted by id from outside",
                                ),
                                json!(false),
                            ),
                        ),
                    ],
                    &["path"],
                ),
                out(vec![
                    ("path", str("")),
                    ("bytes", int("")),
                    ("format", str("")),
                ]),
            )
        },
        CommandSpec {
            doc_access: DocAccess::Read,
            mcp_tool: true,
            ..spec(
                "doc.inspect",
                Scope::Session,
                "doc",
                "Summarize the document structure",
                "gimp: {width,height,base_type,precision,resolution,layers:[{name,kind:layer|group|text,visible,opacity,mode,x,y,width,height,has_mask,has_alpha,text?,children?}],selection:{empty,bounds},paths:[name],channels:[name]}. inkscape: {width,height,viewBox,units_per_px,elements:[{id,tag,label?,layer?,bbox:{x,y,width,height}|null,children?}],truncated,duplicate_ids?,pages?:[{x,y,width,height}]} (pages: the inkscape:page elements in user units, page 1 first). bboxes are visual, in user units, from Inkscape's query-all.",
                obj(
                    vec![
                        (
                            "depth",
                            def(int("How many levels of groups/layers to expand"), json!(8)),
                        ),
                        (
                            "limit",
                            def(
                                int("Maximum entries returned (inkscape elements)"),
                                json!(500),
                            ),
                        ),
                        (
                            "root",
                            str(
                                "Only this subtree: a layer group name (gimp) or element id (inkscape)",
                            ),
                        ),
                    ],
                    &[],
                ),
                object("Backend-specific tree, see description"),
            )
        },
        // ---- local image utilities (in the daemon, no host app)
        CommandSpec {
            ..spec(
                "image.stats",
                Scope::Session,
                "image",
                "Measure a PNG/JPEG: size, mean luma, alpha, clipping",
                "Computed in sumi; works in any session (no document needed).",
                obj(
                    vec![
                        ("path", path_read("Image file")),
                        ("region", rect("Pixel region")),
                    ],
                    &["path"],
                ),
                image_stats(),
            )
        },
        CommandSpec {
            returns_image: true,
            ..spec(
                "image.compare",
                Scope::Session,
                "image",
                "Compare two images: rmse, psnr, changed pixels, diff images",
                "b is resized to a's size when they differ (reported as resized:true).",
                obj(
                    vec![
                        ("a", path_read("First image")),
                        ("b", path_read("Second image")),
                        (
                            "out",
                            path_write("Side-by-side PNG to write. Default: session previews dir"),
                        ),
                        (
                            "threshold",
                            def(int("Per-channel difference counted as changed"), json!(8)),
                        ),
                    ],
                    &["a", "b"],
                ),
                compare_result(),
            )
        },
    ]
}

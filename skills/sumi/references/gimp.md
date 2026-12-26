# GIMP reference

Everything here runs in a GIMP session (`session.open` of a raster file or `session.new --backend gimp`). Inside
`script.run` call the commands as `gimp.<group>.<name>({...})`; on the CLI as `sumi gimp.<group>.<name> --key value`.
`sumi describe <command> --full` has every parameter.

```sh
sumi --session ref-g session.open --path photo.png
sumi --session ref-g gimp.layer.new --name base-copy --fill '#ff000040'
sumi --session ref-g doc.inspect
```

## Document model

- A camera photo with an Exif orientation opens upright (`session.open` and `gimp.layer.from_file`): `warnings` then has
  code `rotated`, and `width`/`height` are those of the upright picture.
- `doc.inspect` returns `width`, `height`, `precision`, `layers[]` (top first: `name`, `kind`, `visible`, `opacity`, `mode`,
  `x`, `y`, `width`, `height`, `has_mask`, `has_alpha`, groups with `children`), `selection`, `paths`.
- A layer is addressed only by its **name**, which GIMP keeps unique across the whole tree (a clash becomes
  `name #1`, so read the returned `layer`). Names survive snapshots and undo. Text layers are named after their text.
- `gimp.layer.new` sizes to the image unless `width`/`height` are given; `fill` is a colour or `transparent`;
  `position` 0 is the top of the stack or parent. `gimp.layer.new_group` + `parent:` build groups, which are isolated
  (mode `normal`) as in GIMP: a `multiply`/`overlay`/`softlight` layer inside one blends only with the group's own layers and
  does nothing to what lies below it. Give a group that only organises `mode: "pass_through"`; a blend mode set inside an isolated group returns a `mode_in_isolated_group` warning;
  `gimp.layer.move {layer, position, parent}` reorders (`parent: null` moves out of a group).
- `gimp.layer.set` changes `name`, `opacity` (0-100), `mode` (`multiply`, `screen`, `overlay`, `softlight`, ...),
  `visible`, `x`, `y`, `lock_alpha`, `add_alpha`. `duplicate`, `delete`, `merge_down`, `scale` (give `width`, `height` or both; one keeps the aspect), `resize`, `transform`
  (rotate degrees, flip, matrix; `center` is the pivot of a rotation and the mirror line of a flip) and `mask` (`add|apply|discard`, `init: white|black|...`) round it out. A mask hides parts without giving the layer an alpha channel.
  `gimp.draw.fill`, `gradient` and `paint` take `target: "mask"` to draw on the layer's mask (white shows, black hides).
  GIMP 3.2 has no adjustment layers: grade with a fill layer in `overlay`/`softlight`/`multiply`/`screen` under a mask (in a `pass_through` group).
  `scale` keeps the layer's centre, so its top-left moves (the result has the new `x`, `y`).
- `gimp.layer.from_file {path, name?}` loads an image as layers under the file's own layer names and returns them
  in `layers` (a clash with an existing name becomes `name #1`, e.g. `Background #1`); groups in the file are
  recreated and listed in `groups`. Layers arrive at the file's own size; `fit: "contain"|"cover"` scales them to the canvas
  and centres them; an SVG or a one-page PDF is drawn at that size, so it stays sharp. `name` renames the layer when the file has
  exactly one. Inside a script every path param, this one and
  `doc.export` and `session.save` included, must lie under the script `root`; at top level any absolute path works.

```sh
sumi --session ref-g script - --root . <<'EOF'
const logo = gimp.layer.from_file({path: "photo.png", name: "inset"}).layers[0];
gimp.layer.scale({layer: logo, width: 120, height: 80});
gimp.layer.set({layer: logo, x: 20, y: 20});
const shade = gimp.layer.new({name: "shade", fill: "#00000080", mode: "multiply", opacity: 60}).layer;
gimp.layer.duplicate({layer: "Background", name: "Background copy"});
gimp.layer.set({layer: "Background copy", mode: "overlay", opacity: 35});
gimp.layer.move({layer: shade, position: 0});
gimp.layer.mask({layer: "shade", action: "add", init: "white"});
return sumi.doc.inspect({}).layers.map(l => [l.name, l.mode, l.opacity]);
EOF
```

## Selections

- Select with `rect`, `ellipse`, `polygon`, `by_color`, `fuzzy` (magic wand), `alpha`, `from_path`; `op` is
  `replace|add|subtract|intersect`; `feather` softens. `gimp.select.set {action: all|none|invert}`;
  `gimp.select.modify {action: grow|shrink|feather|border|sharpen, radius}`; `gimp.select.bounds` reports `[x1, y1, x2, y2]`.
- A select that **selects nothing** (`empty: true`) arms a guard: fills, gradients, paint, strokes, filters, colour
  tools, histograms and `gimp.pdb.run` are refused until you select something or call `gimp.select.set {action: "none"}`
  (GIMP would otherwise treat the empty selection as the whole layer).
- **Cut-outs** are drawn by hand: there is no foreground select or refine edge. To read coordinates off a preview, draw a
  labelled grid in a `rollback: true` round with `post.preview` (the preview shows it, the document keeps nothing), then
  `polygon` and `ellipse` with `op: "add"`, `feather` 1–2, and check against a preview on a contrasting background.
- Drawing, filters and colour tools **respect the selection**. A forgotten selection is the usual cause of
  "my fill only hit a corner". Finish a selection step with `gimp.select.set({action: "none"})`.

```sh
sumi --session ref-g script - <<'EOF'
gimp.select.ellipse({x: 140, y: 60, width: 200, height: 200, feather: 6});
gimp.select.modify({action: "shrink", radius: 4});
gimp.layer.new({name: "spot", fill: "transparent"});
gimp.draw.gradient({layer: "spot", start: [140, 60], end: [340, 260], colors: ["#fff3b0", "#ff7a00", "#7a1f4000"], positions: [0, 0.6, 1]});
const b = gimp.select.bounds({});
gimp.select.set({action: "none"});
return b;
EOF
```

## Drawing, text and paths

- Colour alpha is honoured: it multiplies the command's opacity (`rgba(0,0,0,0.2)` fills at 20 %), and gradient
  ends keep their own alpha. Text colours must be opaque; fade text with `gimp.layer.set {opacity}`.
- `gimp.draw.fill {layer, color | pattern}`, `clear`, `gradient {layer, start, end, colors | gradient, positions?, shape, repeat}`
  (`colors` takes two or more stops; `positions` places them from 0 to 1),
  `stroke_selection {layer, color, width}`, `paint {layer, points, brush, tool, size, color}` for freehand strokes;
  `gimp.brush.list {query}` names the installed brushes (`"acrylic"`, `"bristles"`, ...).
- `paint` joins points with straight segments. Opacity does not build up where one stroke crosses itself; separate
  strokes build up. Size and opacity are constant along a stroke. A brush stamps every `spacing` percent of its size
  (`gimp.brush.list` `spacing`): at 100 or more you get separate dots, so pass a smaller `spacing` for a line. Stamps do not
  turn with the stroke (angular pipes such as `Charcoal 03` excepted): set `angle` in degrees per stroke. A named brush keeps its own hardness unless you pass
  `hardness`. Colour brushes (`Sparks`) ignore `color`. For many strokes pass `strokes: [{points, size?, opacity?, color?,
  hardness?, brush?, spacing?, angle?}]` in one call (about 3x faster for 5,000 short strokes, and the same
  pixels as one call each unless the brush is `random`).
- Brushes listed in `gimp.brush.list(...).random` (Acrylic, Chalk, Grunge, Sparks, ...) pick stamps at random or in turn:
  the same stroke does not repeat, and nothing can seed it. Use other brushes where a rebuild must match byte for byte.
- `gimp.draw.clone {layer, source: [x, y], points, size, hardness, opacity, heal?, source_layer?}` paints pixels taken from
  `source` (the first point receives it); `heal: true` matches the surrounding tone, for blemishes.
  Healing blends with the pixels under the brush, so onto a fully transparent layer it paints nothing: sumi refuses that
  (`VALIDATION_ERROR`); heal on a `gimp.layer.duplicate` of the source layer (GIMP's heal has no sample-merged option; a plain clone onto a
  transparent layer does work, and `source_layer` may be another layer). `gimp.draw.fill {color: "transparent"}` and other fully transparent paint colours are refused: clear with `gimp.draw.clear`.
  To retouch, use `heal` (a plain clone shows as a patch wherever the light differs), a brush half as big again as the flaw
  (a tighter one picks up its halo as a grey ring), a soft `hardness`, and a source a brush width or two away in the same texture.
- Not available, and how to do it: **straighten** (`gimp.layer.transform {rotate}`, then crop by hand); **select the subject**
  (`gimp.select.fuzzy` on a median-blurred copy of the layer, then feather); **select by luminance** (`gimp.select.by_color {color: "white",
  criterion: "lch_lightness", threshold: 80}` takes the brightest part, hard-edged; feather it with `gimp.select.modify`).
- `gimp.text.new {text, x, y, font, size, color, justify, box: {width, height}, name}` creates an editable text layer;
  `gimp.text.set {layer, ...}` edits it. `gimp.font.list {query}` finds fonts; the default is `Sans-serif`; bold and italic
  are part of the font name (`"Sans-serif Bold"`). Text `size` is pixels. `x`, `y` place the layer's top-left;
  `baseline: Y` instead puts the first line's baseline on `Y`. The result gives `width`, `height` and `baseline` (px from
  the layer's top), enough to centre it: `gimp.layer.set({layer, x: (W - width) / 2})`.
  A font you have as a file: `font.add {path}` (`.ttf`, `.otf`, `.woff2`; a list for several weights), or `fonts: [...]` with
  `session.new` and `session.open`; write the name its answer gives in `use`. It stays until `session.close` and hides an installed
  family of the same name. An `.xcf` does not hold it: `session.save` warns `session_font` once.
  Text whose font is not installed keeps its look until it is drawn anew, so `gimp.text.set` without `font`, and
  `gimp.image.convert`, refuse it and name the font. Open the file with `fonts` then.
  Scaling (also of the whole image), transforming, filtering or painting on a text layer makes it pixels: `gimp.text.set` then refuses, and
  the error gives the call that makes it text again, without those changes.
- A `box` breaks lines at spaces and at soft hyphens (U+00AD), where it draws the hyphen. To split words by the rules of a language, run
  `return svg.hyphenate(text, "de")` in a script of an Inkscape session and pass the result as `text`.
- GIMP cuts off text that its `box` does not hold. `gimp.text.new`, `gimp.text.set`, previews and exports then warn `text_overflow`, with
  `ids: [layer]` and the `box` that shows all of it at the same width: pass that to `gimp.text.set`, or lower `size`. A word wider than the
  box is split between letters.
- `gimp.path.new {name, d}` makes a path from SVG path data (`M`, `L`, `C`, `Z`); `gimp.path.stroke {path, layer, color, width}`
  paints it; `gimp.select.from_path` selects its inside; `gimp.path.delete` removes it.

```sh
sumi --session ref-g script - <<'EOF'
const W = sumi.doc.inspect({}).width;
const t = gimp.text.new({text: "Centered", name: "caption", size: 36, font: "Sans-serif Bold", color: "#ffffff", baseline: 56});
gimp.layer.set({layer: t.layer, x: Math.round((W - t.width) / 2)});
gimp.path.new({name: "swoosh", d: "M 20 300 C 120 240, 300 340, 460 280"});
gimp.path.stroke({path: "swoosh", layer: "shade", color: "#ffffff", width: 4});
gimp.path.delete({path: "swoosh"});
gimp.draw.paint({layer: "shade", color: "#ffffff", size: 6, strokes: [{points: [[30, 330], [60, 300]]}, {points: [[50, 330], [80, 300]], opacity: 50}]});
gimp.draw.clone({layer: "shade", source_layer: "Background", source: [60, 60], points: [[200, 60], [220, 70]], size: 24, hardness: 0.5});
return {caption: t.layer, size: [t.width, t.height], baseline: t.baseline, brushes: gimp.brush.list({query: "hardness"}).brushes};
EOF
```

## Colour and filters

- `gimp.color.adjust {layer, brightness, contrast, hue, saturation, lightness}`, `levels {layer, channel, low_input,
  high_input, gamma, low_output, high_output}` (values 0-1), `curves {layer, channel, points: [[x, y], ...]}`,
  `desaturate`, `invert`.
- `adjust` ranges differ: brightness and contrast -1..1, hue -180..180, saturation and lightness -100..100.
- **`levels`, `curves` and brightness/contrast operate in linear light on 8-bit images**, so a numerically small
  change is a big visual one: mid-grey (128) with `gamma: 1.5` becomes ~162. Start with a third of the move you
  want and compare previews; measure with `gimp.pixels.sample {x, y}` or `gimp.pixels.histogram {layer, channel}`.
- `gimp.filter.apply {layer, op, props}` applies a GEGL op: `gegl:gaussian-blur {std-dev-x, std-dev-y}`,
  `gegl:unsharp-mask`, `gegl:dropshadow`, `gegl:noise-rgb`, ... Find them with `gimp.filter.list {query: "blur"}`
  and read the props with `gimp.filter.describe {op}`. The list holds only ops GIMP can apply to a layer;
  thresholds and posterize go through `gimp.pdb.run` (`gimp-drawable-threshold`, `gimp-drawable-posterize`). Props use the GEGL names with dashes. Ops that load or save files
  are refused. Noise and pattern ops take `seed` (`gegl:noise-rgb {seed: 7}`): left out it is 0, not random, so change it
  for a different pattern.
- Many filters resize the layer (`gegl:ripple`, `waves`, `dropshadow`, motion blurs, `emboss`, ...), moving its `x`, `y`.
  `gimp.filter.apply` returns `x, y, width, height` afterwards and `resized`; `gimp.filter.describe` says
  `resizes_with_defaults`. Read the result before positioning or flipping the layer.

### Filters that stay editable

`gimp.filter.apply` merges its result into the pixels. `gimp.filter.add` takes the same `op`, `props`, `opacity` and `mode`
but leaves the filter on the layer, so you can still change it rounds later:

- `add {layer, op, props, name, position}` returns the filter's name (`soft #1` if `soft` was taken). `position` 0 is the
  top, applied last; one out of range goes to the nearest end. `stack {layer}` lists them with all their values; `doc.inspect`
  shows which layers have any.
- `set {layer, filter, props, opacity, mode, visible}` changes only what you give. `move {layer, filter, position}`,
  `delete {layer, filter}`. `filter` is the name or the position.
- `merge {layer}` makes the visible ones permanent and gives the layer's bounds afterwards; hidden ones stay. The picture stays
  as it was, but `gegl:mosaic`, `gegl:noise-reduction`, `gegl:box-blur`, `gegl:panorama-projection` and
  `gegl:stereographic-projection` can change a few pixels, also without a selection.
- Undo, snapshots, `.xcf` files and recovery keep them. Other export formats show the result.
- If someone will open the `.xcf` in GIMP itself, `merge` patterns (`gegl:grid`, `checkerboard`, `waves`, `pixelize`, noise)
  added under a selection first: GIMP starts them at the selection's corner instead. Blurs look the same there.
- On a layer without an alpha channel, `gegl:lens-correct` and `gegl:inner-glow` can turn pixels at the area's edge black after the
  `.xcf` is saved and reopened: look at a preview then.
- **A filter covers the selection there was when you added it**, and that area stays where it is on the canvas if the layer
  moves. Selecting something else later changes nothing. The operation sees the whole layer: a blur takes in what lies
  around the area, and a grid starts at the layer's corner, not at the area's as with `apply`. To change the area, delete the
  filter and add it again.
- The layer's own pixels do not change: `gimp.pixels.*` with `layer` reads them without the filters, without `layer` as
  shown. Painting, `gimp.color.*` and `gimp.filter.apply` work on the pixels under the filters.
- A group can have filters over all it holds, but nothing to merge them into; a layer mask can have none.
- Seven ops with a second input cannot stay editable (`gegl:bump-map`, `displace`, `gaussian-blur-selective`, `lens-blur`,
  `negative-darkroom`, `oilify`, `voronoi-diagram`), nor can five that GIMP draws differently from one time to the next
  (`gegl:alpha-inpaint`, `c2g`, `fattal02`, `shuffle-search`, `stress`): apply them to a duplicate of the layer to keep the
  original.

```sh
sumi --session ref-g script - <<'EOF'
const before = gimp.pixels.sample({x: 10, y: 10, layer: "Background"}).rgba;
gimp.color.levels({layer: "Background", gamma: 1.15});
gimp.color.adjust({layer: "Background", saturation: 10});
gimp.filter.apply({layer: "Background", op: "gegl:unsharp-mask", props: {"std-dev": 1.2, "scale": 0.6}});
const after = gimp.pixels.sample({x: 10, y: 10, layer: "Background"}).rgba;
return {before, after, ops: gimp.filter.list({query: "shadow"}).ops};
EOF
sumi --session ref-g script - <<'EOF'
gimp.filter.add({layer: "Background", op: "gegl:gaussian-blur", props: {"std-dev-x": 6, "std-dev-y": 6}, name: "soft"});
gimp.filter.add({layer: "Background", op: "gegl:vignette", name: "edge"});
gimp.filter.set({layer: "Background", filter: "soft", props: {"std-dev-x": 2, "std-dev-y": 2}, opacity: 60});
gimp.filter.move({layer: "Background", filter: "soft", position: 0});
gimp.filter.delete({layer: "Background", filter: "edge"});
const {filters} = gimp.filter.stack({layer: "Background"});
return {filters, merged: gimp.filter.merge({layer: "Background"}).merged};
EOF
```

## Whole-image changes

`gimp.image.scale {width, height}` (give one to keep the aspect), `crop {x, y, width, height}`, `rotate {angle: 90|180|270}`,
`flip {axis}`, `resize_canvas {width, height, offset_x, offset_y}`, `convert {mode: rgb|gray|indexed}`, `flatten`. They act on
the whole image and return the new document info (`flatten` returns the remaining layer's name and removes alpha;
`flatten {keep_alpha: true}` merges the visible layers and keeps transparency). After `scale` or `crop`, layer offsets and sizes change: re-run `doc.inspect`.
`resize_canvas` resizes only layers that covered the old canvas exactly (a layer without alpha gets white in the new area),
and `flatten` fills whatever no layer covers with its background, white by default.

```sh
sumi --session ref-g gimp.image.crop --x 40 --y 20 --width 400 --height 280
sumi --session ref-g gimp.image.scale --width 300
sumi --session ref-g render.preview --max_size 300
```

## Pixels

`gimp.pixels.read {x, y, width, height, layer?}` returns base64 RGBA8; `gimp.pixels.write {layer, x, y, width, height, data}`
writes it back. Both are capped at 65 536 pixels per call, so use them for small patches and probes, not bulk edits.
`gimp.pixels.sample {x, y, radius}` is the cheap way to read a colour; `gimp.pixels.histogram` gives `mean`, `std_dev`, `median`.

```sh
sumi --session ref-g script - <<'EOF'
const px = gimp.pixels.read({x: 0, y: 0, width: 4, height: 1, layer: "Background"});
const bytes = atob(px.data);
return {format: px.format, first: [0, 1, 2, 3].map(i => bytes.charCodeAt(i)), mean: gimp.pixels.histogram({layer: "Background"}).mean};
EOF
```

## The PDB escape hatch

`gimp.pdb.search {query}` lists allowed procedures, `gimp.pdb.describe {procedure}` shows argument names and types
(drawables and images are given by layer name), `gimp.pdb.run {procedure, args}` runs one. Allowed families: image, layer, drawable,
selection, channel, item, path, text layer and paint tools. Getters (`*-get-*`, `*-is-*`, `*-has-*`, bounds, histogram)
cost no undo step. File loading and saving, interpreters, plug-in and
extension management, GUI, help, quit and preferences are `PERMISSION_DENIED`.

```sh
sumi --session ref-g gimp.pdb.search --query levels
sumi --session ref-g gimp.pdb.describe --procedure gimp-drawable-levels-stretch
sumi --session ref-g gimp.pdb.run --procedure gimp-drawable-levels-stretch --json '{"args":{"drawable":"Background"}}'
```

<!-- no-check -->
```sh
sumi --session ref-g gimp.pdb.run --procedure gimp-quit        # PERMISSION_DENIED, exit 4
```

## Finish

To hand painted layers to an SVG, export each with `doc.export {path, layer}` and trace or place it: see *Raster ink* in `svg.md`.

Print: `session.new {resolution: 300}` makes a 300 dpi document (default 72); TIFF and PNG exports carry it, so size the pixels as
inches times dpi (an A4 page at 300 dpi is 2480 x 3508).

`doc.export {path, width}` (or `height`, or both) writes a flattened copy scaled to that size, for web renditions from one master (one of the two keeps the aspect;
with both, another shape is fitted and centred, not stretched, with `fitted` in `warnings`; cubic interpolation). `background` puts a colour behind it and into the
room around it. `sizes` and `.ico` write icons as in *Icons* in `svg.md`. `doc.export {path, layer, crop_to_layer: true}` writes just that layer or group, cropped to its bounds on the canvas: a cut-out without cropping the document.

`doc.export {path}` writes a flattened derived file (`png`, `jpg` with `quality`, `webp` with `quality` or `lossless: true`, `tif`, `bmp`, `gif`; format from the
extension; no PDF from GIMP). PNG takes `compression` (0-9, default 9) and, like GIF, `colors` (2-256) for an indexed
palette (with `dither`): flat art at a fraction of the size. Exports carry no timestamp, so the same image exports to the
same bytes. The image's colour profile is kept (png, jpg, webp, tif) unless it is the built-in sRGB. `srgb: true` converts the file to sRGB for the web;
`gimp.image.convert {profile: "srgb"}` converts the document. Previews are always sRGB. A picture that is opaque is written without alpha.

`doc.export {path: "poster.psd"}` is for someone who goes on in a picture editor: layers, groups and masks stay, with name, opacity, blend mode,
visibility and guides; texts and live filters become pixels. It takes no options, and no EXIF, IPTC or XMP is written. The file looks as other programs show it, which is not always as in GIMP: they
blend see-through parts in gamma. `psd_blending` in `warnings` says how much of the picture changes; then send a PNG along. `psd_mode` and
`psd_mode_differs` name the layers whose blend mode is missing or calculated differently, `psd_merged` the groups that a filter made one layer.
Tried with Krita (shows groups at 100 % opacity), ImageMagick and `psd-tools`. Many large layers take a minute and more: raise `timeout_ms` in a script. Over 2 GB is refused, but only after writing.

`metadata: true` (png, jpg, webp, tif; no IPTC in webp) also writes the opened file's EXIF, IPTC and XMP, without where it was taken:
GPS and place names go unless `keep_location: true`, and `location` in the result says `removed`, `kept` or `none`.
`copyright` and `creator` set those fields, with or without `metadata`.
 `animate: true` (gif, webp) makes each visible top-level layer or group a frame, bottom
first, with `delay_ms` (100) and `loop` (true); gif stores only what changes between frames, webp merges identical consecutive
frames and with `lossless: true` exports several times faster. `session.save {path}` writes `.xcf` (or `.xcf.gz`) with layers. Previews never upscale past the image; use
`region: {x, y, width, height}` to zoom into detail and `reference` to compare against a target.

Two builds from the same script often match byte for byte anyway, and otherwise differ by 1 or 2 of 255 in some pixels,
because GIMP picks colour conversions by timing them (`0.0` does not prevent that). When they must match, pass
`reproducible: true` to `session.new` or `session.open` (it starts GIMP with `BABL_TOLERANCE=-1`; same memory). Measured
cost of a build, by how much of it is colour conversion: 1.3x (seamless patterns, 96-103 s against 75-77 s), about 3x
(stationery), 4-5x (painting, 372-377 s against 73-94 s); one curves or noise step on a photo takes 5 to 15 times as long. Brushes with random stamps (`gimp.brush.list` `random`) defeat it.
sumi has no colour or palette helpers: scripts do that arithmetic themselves.

For a batch, open each input with `session.open {path, strict: true}`: a damaged file (`truncated_file`) is then an error
that leaves the previous document open, instead of a warning beside a half-blank image. `rotated` only reports that a
photo was turned upright.

```sh
sumi --session ref-g render.preview --region '{"x":0,"y":0,"width":120,"height":80}' --max_size 480
sumi --session ref-g doc.export --path ref-g.jpg --quality 85 --overwrite
sumi --session ref-g doc.export --path ref-g-small.png --colors 32 --overwrite
sumi --session ref-g doc.export --path ref-g-anim.gif --animate --delay_ms 200 --overwrite
sumi --session ref-g session.save --path ref-g.xcf --overwrite
sumi --session ref-g session.close
```

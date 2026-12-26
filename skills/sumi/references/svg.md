# SVG reference

Everything here runs in an Inkscape session (`session.open --path file.svg` or `session.new --backend inkscape --width W
--height H`). The SVG text lives in sumi; Inkscape renders it and does geometry. In `script.run` you get `doc` (a W3C DOM
`Document` of the SVG), the `svg` helpers and the `inkscape.*` commands. Edit with the DOM; reach for `inkscape.*` only
when you need what a DOM cannot give: real bounding boxes, boolean paths, shape-to-path, alignment.

```sh
cp poster.svg ref-poster.svg
sumi --session ref-v session.open --path ref-poster.svg
sumi --session ref-v doc.inspect
```

`doc.inspect` returns `width`, `height`, `viewBox`, `units_per_px` and an `elements` tree (`id`, `tag`, `bbox`, `label`,
`layer`, `text`). Sizes in `bbox` are in user units (viewBox units).

## The DOM and the `svg` helpers

| Helper | Does |
|---|---|
| `svg.root` | the `<svg>` element |
| `svg.byId(id)`, `svg.$(css)`, `svg.$$(css)` | find elements (`null` or `[]` when absent) |
| `svg.el(tag, attrs, parent)` | create an SVG-namespace element (default parent: root; an element, an id or `"#id"`), assigns an `id` when absent |
| `svg.text(content, attrs, parent)`, `svg.path(d, attrs, parent)` | shortcuts for `<text>` and `<path>`; `parent` is an element or `"#id"` |
| `svg.measure`, `svg.wrap`, `svg.fit` | text sizes, line breaks, font size for a width (see *Text*) |
| `svg.uid(prefix)` | a fresh unique id |
| `svg.barcode({kind, value, x, y})` | an EAN-13, UPC-A, EAN-8 or Code 128 in its real size (see *Barcodes*) |
| `svg.qr(text, {x, y, width})` | a QR code (see *QR codes*) |
| `svg.ticks`, `svg.slice`, `svg.spread` | axis values, pie pieces and label places for a chart (see *Charts*) |
| `svg.layer(label)`, `svg.layers()` | find or create an Inkscape layer (`<g inkscape:groupmode="layer" inkscape:label=...>`) |
| `svg.style(el, {prop: value})` | merge into `style=""`; `null` removes a property |
| `svg.bbox(elOrId)` | `{x, y, width, height}` visual box via Inkscape (assigns an id when needed) |
| `svg.size()` | `{width, height, viewBox: [x, y, w, h]}` |
| `svg.toString()` | the serialized document |

Standard DOM works too: `setAttribute`, `textContent`, `appendChild`, `remove()`, `querySelector`,
`getAttribute("inkscape:label")`, `el.style.fill = "red"`, `el.classList.add("x")`. Attributes are strings.

### What `doc` does not have

<!-- svgdom:texts begin -->
Members a browser DOM has and `doc` does not throw an error that names what to write instead:

| Member | Reading or calling it throws |
|---|---|
| `addEventListener` (any node) | SumiError: addEventListener is not available; no event ever fires in a headless document, so there is nothing to call |
| `removeEventListener` (any node) | SumiError: removeEventListener is not available; no event ever fires in a headless document, so there is nothing to call |
| `dispatchEvent` (any node) | SumiError: dispatchEvent is not available; no event ever fires in a headless document, so there is nothing to call |
| `attachShadow` (elements) | SumiError: attachShadow is not available; use ordinary children (SVG files have no shadow trees) |
| `shadowRoot` (elements) | SumiError: shadowRoot is not available; use ordinary children (SVG files have no shadow trees) |
| `slot` (elements) | SumiError: slot is not available; use ordinary children (SVG files have no shadow trees) |
| `focus` (elements) | SumiError: focus is not available; a headless document has no focus, so there is nothing to call |
| `tabIndex` (elements) | SumiError: tabIndex is not available; use el.getAttribute('tabindex') |
| `nonce` (elements) | SumiError: nonce is not available; use el.getAttribute('nonce') |
| `getBoundingClientRect` (elements) | SumiError: getBoundingClientRect is not available; use svg.bbox(el), or inkscape.query({ids: [el.id]}) |
| `innerText` (elements) | SumiError: innerText is not available; use el.textContent |
| `dataset` (elements) | SumiError: dataset is not available; use el.getAttribute('data-…') and el.setAttribute('data-…', value) |
| `compareDocumentPosition` (any node) | SumiError: compareDocumentPosition is not available; use a.contains(b), or the order in doc.querySelectorAll('*') |
| `baseURI` (any node) | SumiError: baseURI is not available; use sumi.session.info() for the document's path |
| `toJSON` (any node) | SumiError: toJSON is not available; use el.outerHTML, or return the values you need (el.id, el.getAttribute(…)) |
| `defaultView` (`doc`) | SumiError: defaultView is not available; there is no window, so there is nothing to call |
| `createEvent` (`doc`) | SumiError: createEvent is not available; no event ever fires in a headless document, so there is nothing to call |
| `createAttribute` (`doc`) | SumiError: createAttribute is not available; use el.setAttribute(name, value) |
| `createAttributeNS` (`doc`) | SumiError: createAttributeNS is not available; use el.setAttributeNS(ns, name, value) |
| `createDocumentType` (`doc`) | SumiError: createDocumentType is not available; use doc.doctype (the document keeps its own) |
| `createNodeIterator` (`doc`) | SumiError: createNodeIterator is not available; use root.querySelectorAll('*'), or a walk over childNodes |
| `createTreeWalker` (`doc`) | SumiError: createTreeWalker is not available; use root.querySelectorAll('*'), or a walk over childNodes |
| `createRange` (`doc`) | SumiError: createRange is not available; use insertAdjacentHTML, insertBefore and remove |
| `item` (collections) | TypeError: item is not available; index the array: list[i] (collections here are plain arrays) |
| `getNamedItem` (`attributes`) | TypeError: getNamedItem is not available; use el.getAttributeNode(name), or el.getAttribute(name) for the value |
| `getNamedItemNS` (`attributes`) | TypeError: getNamedItemNS is not available; use el.getAttributeNS(ns, name) |
| `setNamedItem` (`attributes`) | TypeError: setNamedItem is not available; use el.setAttribute(name, value) |
| `setNamedItemNS` (`attributes`) | TypeError: setNamedItemNS is not available; use el.setAttributeNS(ns, name, value) |
| `removeNamedItem` (`attributes`) | TypeError: removeNamedItem is not available; use el.removeAttribute(name) |
| `removeNamedItemNS` (`attributes`) | TypeError: removeNamedItemNS is not available; use el.removeAttributeNS(ns, name) |
| `appendData` (text and comment nodes) | TypeError: appendData is not available; use node.data += text |
| `insertData` (text and comment nodes) | TypeError: insertData is not available; use node.data = node.data.slice(0, i) + text + node.data.slice(i) |
| `deleteData` (text and comment nodes) | TypeError: deleteData is not available; use node.data = node.data.slice(0, i) + node.data.slice(i + n) |
| `replaceData` (text and comment nodes) | TypeError: replaceData is not available; use node.data = node.data.slice(0, i) + text + node.data.slice(i + n) |
| `substringData` (text and comment nodes) | TypeError: substringData is not available; use node.data.slice(i, i + n) |
| `wholeText` (text and comment nodes) | TypeError: wholeText is not available; use node.data (join the data of neighbouring text nodes yourself) |

Other errors a script can meet:

- An attribute used as a node: attributes are not nodes here: attr.parentNode is not available; use attr.ownerElement for the element, and el.getAttribute(attr.name) / el.setAttribute(attr.name, value).
- A property set on an element in an earlier run, read again: el.label: properties set on elements do not survive the run; use el.setAttribute('data-label', value) or a variable.
- An unknown name assigned on `style`: el.style.fooBar = … was not written: it is not an SVG style property; use el.style.setProperty('foo-bar', value).
- `el.style = …`: el.style = … is not available; use el.setAttribute('style', '…') or el.style.cssText = '…'.

Behaviour that differs from a browser and is not an error:

- Collections (`children`, `childNodes`, `attributes`, `querySelectorAll`, `getElementsBy*`) are plain arrays: index them with `[i]`. They are snapshots, so query again after edits.
- An attribute (`attributes[i]`, `getAttributeNode`) has `name`, `value` (live), `ownerElement` and `localName`; it is not a Node.
- `el.style.x = v` works for the SVG style properties (fill, stroke, opacity, strokeWidth, fontSize, display, …); any other name goes through `el.style.setProperty(name, value)`.
- `transform`, `translate`, `rotate`, `scale` and `transform-origin` in `style` or a rule are drawn as in a browser, and `svg.bbox` counts them; `css_transform` warns where not (`em`, `transform-box: stroke-box`, `fill-box` on text or `<use>`). Browsers ignore numbers without a unit: write `rotate(30deg)`. To move an element, prefer the attribute, `el.setAttribute('transform', 'translate(60 0)')`: geometry commands refuse where CSS transforms an element, or where they would delete `animation`, `cursor` or `rx` from `style`, and give the replacement.
- Element objects are handles: the same element is the same object within a run, and properties a script sets on one do not survive into the next run.
- A `<!DOCTYPE …>`, with the line break before it, and processing instructions such as `<?xml-stylesheet …?>` are kept as written.
- Within one run, sumi keeps the trees replaced by `inkscape.*` commands only up to a size limit (about 200 000 nodes in total; for small documents, every one). Reading through a handle whose tree is gone throws: stale element: it belongs to a document that later inkscape.* commands in this run replaced, and that tree is no longer kept; look the element up again after the command, e.g. svg.byId(id) (as an `Error`, not a `SumiError`).
- `doc` is one object for the whole run and is always the current document, also after an `inkscape.*` command or `snapshot.restore` replaced it.
- A command that replaces the document while `doc` has edits not yet written stops the run with: snapshot.restore replaced the document while doc had edits not yet written, so they would be lost and the run was stopped; call snapshot.restore before editing doc, or edit after it.
- `svg.wrap` and `svg.text` with `width` break lines by Unicode's line-breaking rules (UAX #14, strict). Thai, Lao, Khmer and Burmese have no spaces between words, and sumi breaks them only at spaces and zero-width spaces: insert U+200B (`'\u200B'`) where a line may break.
- Nesting is limited to 500 levels, as when a document is opened: an `appendChild` or `insertBefore` that would nest elements deeper throws at once.
- Listing an element's members (`Object.getOwnPropertyNames`, `for…in`) also shows sumi's own read-only `_` names, and not every member: use members by name, do not discover them by listing.

Rounds and exports:

- A round whose edits leave text that is not well-formed XML fails with VALIDATION_ERROR, which names the line, the column and the fault. Most often a prefix is not declared: `svg.root.setAttribute('xmlns:sodipodi', 'http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd')` first, or use unprefixed names.
- `doc.export` `background` takes every CSS colour name, in any letter case, besides `#rgb`, `#rrggbb`, `#rgba`, `#rrggbbaa` and `rgba()`.
<!-- svgdom:texts end -->

```sh
sumi --session ref-v script - --json '{"post":{"preview":{"max_size":512}}}' <<'EOF'
const stars = svg.layer("Stars");
const defs = svg.$("defs") || svg.el("defs");
const grad = svg.el("linearGradient", {id: "sky", x1: 0, y1: 0, x2: 0, y2: 1}, defs);
svg.el("stop", {offset: 0, "stop-color": "#0b1d4a"}, grad);
svg.el("stop", {offset: 1, "stop-color": "#f4a7b9"}, grad);
svg.byId("bg").setAttribute("fill", "url(#sky)");
for (let i = 0; i < 8; i++) {
  svg.el("circle", {cx: 30 + i * 45, cy: 20 + (i % 3) * 25, r: 2 + (i % 2), fill: "#fff"}, stars);
}
svg.text("Night", {x: 280, y: 250, "font-size": 28, fill: "#fff", "text-anchor": "middle"}, stars);
svg.style(svg.byId("sun"), {opacity: "0.9", stroke: "#fff", "stroke-width": "3"});
return {layers: svg.layers().map(l => l.getAttribute("inkscape:label")), size: svg.size()};
EOF
```

A new layer goes to the end of the document, which is the top of the stacking order; reorder with
`parent.insertBefore(el, ref)`. Document order is z-order.

## Geometry commands

All take element **ids** and need no selection. They run in Inkscape on the live document.

| Command | Use |
|---|---|
| `inkscape.query {ids \| selector}` | visual bounding boxes (stroke, transforms and text metrics included): `items[] {id, x, y, width, height}`. A `selector` (CSS) assigns ids to matches. |
| `inkscape.path.boolean {op, ids}` | `union`, `difference`, `intersection`, `exclusion`, `division`, `cut`, `combine`. The topmost element cuts the one below for `difference`, `division`, `cut`. |
| `inkscape.path.break_apart`, `simplify`, `stroke_to_path` | split subpaths, reduce nodes, turn strokes into filled outlines (filled with the old stroke paint, `currentColor` included; rules of a class for `fill` and `stroke` no longer reach them) |
| `inkscape.object.to_path {ids}` | shapes and text become `<path>` (text keeps an `aria-label`) |
| `inkscape.object.align {ids, h, v, relative_to, as_group}` | `h` left/hcenter/right, `v` top/vcenter/bottom; `relative_to` selection, page, drawing, first, last, biggest, smallest |
| `inkscape.object.distribute {ids, mode}` | at least 3 ids; `hgap`, `vgap`, `left`, `hcenter`, `right`, `top`, `vcenter`, `bottom` |
| `inkscape.effect.add {id, op, props}` and `list`, `stack`, `set`, `delete`, `flatten` | live path effects that stay editable (see *Path effects*) |
| `inkscape.place {path, x, y, width, ...}` | puts another SVG (logo, icon) or a page of a PDF in as one group that looks as it does alone (see *Placing one SVG in another*) |
| `inkscape.trace {path, threshold, levels, colors, ...}` | PNG/JPEG to filled paths with potrace, by tone or in colours (see *Raster ink to vector paths*); it adds elements rather than editing existing ones |
| `inkscape.action.run {actions}` / `action.list {query}` | allowlisted Inkscape actions; file, export, window, dialog and quit actions are refused |

Each editing command returns `ids` (the resulting elements) and `removed` (ids that no longer exist).

**Traps with geometry commands**

1. **Handles go stale.** The SVG is re-parsed after a command that changes it. An element you held before it belongs to the old
   document: reads still work, writes throw `stale element`. Re-find elements with `svg.byId(id)` afterwards, or name
   parents by id: `svg.el("rect", {}, "#layer1")`.
2. **The whole file is rewritten** by Inkscape's output: formatting, attribute order, extra `sodipodi`/`inkscape` metadata and
   possibly new ids appear. Do all DOM edits first, geometry last in the round, and do not diff the file as text.
3. `query` with `selector` assigns ids, so it mutates; with `ids` it does not.
4. Ids are your handle: give important elements stable `id`s on creation (`svg.el("rect", {id: "card", ...})`).
5. Boolean results keep the bottom operand's id, paint (`fill=`/`stroke=` attributes or `style`) and `transform`: their `d` is in its units, so copy both.
6. **Path density follows the inputs**: a union of rectangles is a handful of straight segments, a union with a dense brush
   path is dense. `inkscape.path.simplify` uses Inkscape's default threshold, turns straight edges into curves and rounds small
   corners (squares become pillows): simplify only the curved shapes and keep rectilinear ones separate.
7. **Ids must be unique.** A second element with an id already in use would capture `url(#id)` and `href="#id"`, so
   `svg.el` refuses a taken id and a round whose DOM edits create a duplicate fails. Use `svg.uid(prefix)` for a free id.
   A file opened with duplicates still opens; `doc.inspect` lists them under `duplicate_ids`.

```sh
sumi --session ref-v script - --json '{"post":{"preview":{"max_size":512}}}' <<'EOF'
const group = svg.layer("Badge");
svg.el("circle", {id: "b1", cx: 200, cy: 200, r: 40, fill: "#c33"}, group);
svg.el("rect", {id: "b2", x: 180, y: 190, width: 80, height: 20, fill: "#c33"}, group);
svg.el("rect", {id: "b3", x: 300, y: 170, width: 40, height: 40, fill: "#36c"}, group);
const u = inkscape.path.boolean({op: "union", ids: ["b1", "b2"]});
const merged = svg.byId(u.ids[0]);
merged.setAttribute("fill", "#a22");
inkscape.object.align({ids: [u.ids[0], "b3"], v: "vcenter"});
return {union: u, boxes: inkscape.query({ids: [u.ids[0], "b3"]}).items};
EOF
```

### Path effects

`inkscape.effect.add` puts an effect on an object and keeps its original in the document, so you can change or delete the
effect rounds later: rounded corners, offset, roughen, tapered and variable-width strokes, a pattern along a path, bend,
mirror, rotated copies, dashes, interpolation, a transform by two points, a grid, fractals and spiro curves.

- `list {query}` gives every effect with its parameters, ranges and defaults, and says which effects are refused and why.
- `add {id, op, props, position}` returns the effect's id. `stack {id}` lists an object's effects in the order they are
  applied, with all values. `set {id, effect, props, visible}` changes only what you give; `effect` is the id or the position.
- `delete {id, effect}` gives the original shape back (a `<rect>` is a `<rect>` again). `flatten {id}` keeps the shape as it is
  and drops the effects and the original.
- **While it has an effect, the object is a `<path>` whose `d` is the result.** If you edit that `d`, the picture shows your
  edit, but the next `inkscape.effect.*` call on the object computes it again from the original. To change the original, set
  its `inkscape:original-d` (a rect's `x`, `width` ...) and call `set` with only `id` and `effect`. To keep a `d` you edited, `flatten`.
- Works on paths, rects, circles, ellipses, stars, spirals and groups of them. Convert polygons, lines and text first with
  `inkscape.object.to_path`. A clip-path or mask goes on a group around the object.
- `taper_stroke` and `powerstroke` draw the stroke's outline: set `fill` to the stroke's colour and `stroke` to `none`.
- If a copy of the object shares its effect, `set` gives the object you name its own and leaves the other as it is.
- Values that keep Inkscape busy for more than 20 s end the round with `HOST_CRASHED`, which names the effect. Nothing is lost.
- Unlike the other geometry commands these leave the rest of the file as you wrote it.

```sh
sumi --session ref-v script - --json '{"post":{"preview":{"max_size":512}}}' <<'EOF'
svg.el("rect", {id: "plate", x: 20, y: 220, width: 90, height: 50, fill: "#264"});
const corners = inkscape.effect.add({id: "plate", op: "fillet_chamfer", props: {radius: 12}}).effect;
inkscape.effect.add({id: "plate", op: "roughen", props: {displace_x: 2, displace_y: 2}});
inkscape.effect.set({id: "plate", effect: corners, props: {mode: "C"}});
inkscape.effect.delete({id: "plate", effect: 1});
return inkscape.effect.stack({id: "plate"}).effects;
EOF
```

`inkscape.object.to_path` on text freezes the glyphs: do it last, after the wording is final and only when the file will be
used where fonts are missing (or export with `text_to_path: true` and keep the live text).

## Text

**Fonts.** `inkscape.font.list {query?, text?, limit?}` lists what `font-family` can name, with each family's weights and
styles; `text` keeps only families that have every character. It needs no document. A weight that is not listed renders as
a nearby installed face; `variable_weight` marks a variable font (check a preview, in-between weights can look alike).
A font you have as a file: `font.add {path}` (`.ttf`, `.otf`, `.woff2`; a list for several weights), or `fonts: [...]` with
`session.new` and `session.open`. The answer's `use` is what to write. The font belongs to this session: it hides an installed family
of the same name, undo does not take it away, and `session.close` removes it, so give it again when you open the file anew.

**Measuring and wrapping.** SVG has no automatic line breaks, so use these (in `script.run`):

| Helper | Does |
|---|---|
| `svg.measure(text, attrs, parent)` | `{x, y, width, height}` relative to the anchor: `y` is negative above the baseline. One string gives one box, an array of strings gives an array |
| `svg.measure(element \| "#id")` | the box of text (or any element) already in the document, where it is: `y` is the top of the ink, not the baseline |
| `svg.wrap(text, width, attrs, parent)` | array of lines no wider than `width` (greedy; `\n` starts a paragraph) |
| `svg.hyphenate(text, language)` | the text with a soft hyphen (U+00AD) wherever a word may be split; for GIMP, or to see the breaks |
| `svg.fit(text, width, attrs, parent)` | largest `font-size` at which every line of `text` fits `width` |
| `svg.text(text, {..., width, line_height}, parent)` | the wrapped text as one `<tspan>` per line, measured for that `parent`; `line_height` is in multiples of the font size (default 1.25) |
| `svg.text([run, run, ...], {...}, parent)` | one text with mixed styles, wrapped or not: see *Mixed styles* |

- **Say where the text goes.** `attrs` are the `<text>` attributes you will draw with; a font set by a group or layer counts
  only when you pass that `parent` (element, id or `"#id"`), with whatever stylesheet rules reach through it. Without one you
  get the size at the root, and a warning if groups set fonts you did not give.
- **Units** are the parent's user units (for an element, its parent's). Transforms on ancestors are not applied: under
  `scale(2)` the drawn size is twice the answer. `svg.bbox` gives the drawn box in root units. A `transform` on the text
  itself: `width` in `svg.text`, `svg.wrap` and `svg.fit` counts before it, like `x` and `font-size`; `svg.measure` gives the
  box after it.
- Sizes are those of the drawn glyphs (ink): trailing spaces count for nothing and `height` depends on the letters, so use
  `line_height` to space lines. A string is measured with its colour emoji (by their room, approximately) and gives no warning;
  an element's box leaves them out and warns `emoji_not_measured`.
- **Two kinds of `y`.** To set a second line under a first, add the line height to the first baseline (the `y` you drew it
  at), not to an element's measured `y`, which is the top of its letters.
- **Right-to-left text** (`direction: "rtl"`, Arabic, Hebrew) runs leftwards from `x`. As SVG defines it, `text-anchor`
  follows the direction of the text: `start`, the default, puts the right end of the line at `x`, and `end` its left end, so
  `end` at a right margin draws the text off the page. Right-aligned at a margin: keep the default anchor and put `x` on the
  margin; `svg.text(..., {direction: "rtl", width})` then ends every line there. Previews and exports warn `text_off_page`
  when text lies outside the page or runs past its edge.
- **One size for many cells** has no helper of its own: take the smallest size that fits each, e.g.
  `Math.min(...cells.map(c => svg.fit(c.text, c.width, attrs)))`, or for wrapped cells lower `font-size` until every
  `svg.wrap(...).length` is at most the lines the cell holds.
- **Lines** break as Unicode (UAX #14) says, strict for Japanese: after spaces and hyphens, between CJK characters but not
  after an opening bracket or before small kana, at U+200B, and at soft hyphens (a hyphen is drawn only there). Thai, Lao,
  Khmer and Burmese break only at spaces and U+200B, Korean only at spaces.
  Ideographs that belong together, such as the numeral 二十, may be split like any other two; put U+2060 (word joiner)
  between them.
- **Hyphenation** splits words only when asked: `svg.text(body, {x: 10, y: 20, width: 150, hyphenate: "de"})`, the same in `svg.wrap`.
  Languages: `da`, `de`, `en-gb`, `en-us`, `es`, `fr`, `it`, `nl`, `pl`, `pt`. Give `hyphenate` again with `replace`. `svg.fit` breaks no
  lines and refuses it. At least two letters stay before a break and three after it; web and mail addresses, file names and words
  with a digit stay whole. To choose the breaks of a word yourself, write soft hyphens in it (`"Druck\u00aderzeugnis"`): only those are used.
- **The drawn hyphen** is U+2010 or, where the font has none, its ordinary "-". Hyphens you wrote yourself always stay in the text.
- **Hyphens and the words.** `svg.runs` gives the text without the hyphens it drew at line ends. They are part of the drawing, though:
  `textContent` holds them, and in a browser or a PDF a split word may be read aloud, copied or found only with its hyphen. For a
  screen reader, give the text an `"aria-label"` with the plain words.
- **Mixed styles.** Give a list: a string has the text's own style, an object is `{text, ...attributes}` (`fill`, `font-*`,
  `letter-spacing`, `text-decoration`, `class`, `style`, ...). Strings are literal, so `<` and `&` need no escaping; `"\n"` starts
  a line. `svg.text(["Fresh ", {text: "bread", "font-weight": 800, fill: "#d8572a"}, " daily"], {x: 40, y: 90, "font-size": 52})`.
  A run that wraps becomes a `<tspan>` on each line, so it takes no `id`: give it a `class` and find it with `svg.$$("#body .link")`.
  A larger run moves its line down by `line_height` times its own size, unless only a stylesheet sets that size. A price at the
  right margin is a second text with `text-anchor: "end"`. A list of strings only is refused: join lines with `"\n"`.
  `svg.wrap` (each line is then a list) and `svg.fit` take the same list, `svg.measure` takes it as `{runs: [...]}`.
- **Changing a text later.** `svg.runs("#body")` gives its list back; `svg.text(runs, {replace: "#body", width: 220})` sets a list or
  string in it. Id, place, classes, `<title>`, animation and line height stay; give `width` again, the SVG does not hold it.
  Other attributes are set on the text. Parts placed by hand (`x`, `dx`, `rotate`), `<textPath>`, `<a>` and flowed text are refused.
- `textContent` of wrapped text keeps the spaces and paragraph breaks (in `tspan`s of size 0; a PDF gets a tiny size instead), so it can be wrapped again.
- **`warnings` in the `script.run` result** name anything a helper could not get right: `measured_without_parent`,
  `measured_as_text` (a `"#id"` nobody has), `not_measured`, `emoji_not_measured`, `wrap_overflow` (a line wider than asked)
  and `wrap_unsupported_script`.
- **A `font-family` that is not installed** is replaced silently by Inkscape: `missing_font` (in preview, export, measuring and,
  once per change, a `script.run` that changes the document) names it and what is drawn. `Inter, sans-serif` warns when
  Inter is missing; a generic family alone, or a stack with a later installed family, does not. Aliases such as `Helvetica`
  count. Bring the font in with `font.add`. A broken linked image is reported by the same rounds.
- **Characters the family lacks** are drawn by fontconfig from another font, which differs in look and metrics: `glyph_fallback`
  (same rounds as `missing_font`) names the text ids, the characters (with code points) and the family that draws each; Roboto
  Black has no `→`, so DejaVu Sans draws it. It checks the face the weight and style pick, from the font listing already read
  (one `fc-match` only when something is lacking, cached). Silent when a later family in the stack has the character or the
  stack ends in a generic family (`sans-serif`: the author asked for a fallback), and for whitespace, control characters
  and colour emoji (`invisible_glyphs`). Only the element's own text is checked, and `font` shorthand weights are read.

```sh
sumi --session ref-text session.new --backend inkscape --width 400 --height 300 --background white
sumi --session ref-text inkscape.font.list --text "Zażółć" --limit 5
sumi --session ref-text script - --json '{"post":{"preview":{"max_size":400}}}' <<'EOF'
const font = {"font-family": "sans-serif", "font-size": 14};
const title = "Rivers of the north";
const size = svg.fit(title, 360, {"font-family": "sans-serif", "font-weight": 700});
svg.text(title, {x: 20, y: 60, "font-size": size, "font-family": "sans-serif", "font-weight": 700});
const body = svg.text("Snow melt feeds them late into summer, long after the southern streams have shrunk to threads.",
  {...font, id: "body", x: 20, y: 100, width: 220, line_height: 1.4});
const label = svg.measure("Fig. 1", font);
svg.el("rect", {x: 260 + label.x - 4, y: 100 + label.y - 4, width: label.width + 8, height: label.height + 8, fill: "#ffd166"});
svg.text("Fig. 1", {...font, x: 260, y: 100});
return {size, lines: body.children.length, wrapped: svg.wrap("one two three four five", 80, font)};
EOF
sumi --session ref-text session.close
```

**What Inkscape drops silently** is reported as `warnings: [{code, ids, message}]` by `render.preview`, `doc.export` and the
commands that turn text into paths (`to_path`, `stroke_to_path`, booleans):

- `invisible_glyphs`: colour-bitmap emoji (e.g. Noto Color Emoji, including `❤️` and `7️⃣` sequences) are missing from
  previews, PNG and converted paths, though a live-text PDF draws them, opaque even with `fill-opacity: 0` (`opacity: 0` does
  hide them). Use an outline emoji font or place an `<image>`.
- `marker_shapes`: in PDF, EPS and PS only the first shape of these markers is drawn, as rules reach both `<g>` and `<a>`; put their shapes into one `<g>`.
- `filter_not_drawn`: filter functions of CSS (`blur()`), except `drop-shadow()` with nothing beside it; use a `<filter>`. Not reported: letters directly in
  a `<text>` get a filter twice where the CSS has nested rules or a selector with `tspan`, `*`, `:`, `+` or `~`. Put the filter on a `<g>` around the text.
- `hidden_drawn`: something with `visibility: hidden` is drawn, as a `<use>` shows it or only some words of a text are hidden. Give hidden words `fill: none`.
- `text_overflow`: flowed text (`shape-inside`, `flowRoot`) that does not fit is not drawn, and converting it to paths
  draws the rest outside the shape. `inkscape.query` lists such ids under `overflow`, with the same warning. (`inline-size` only wraps, so nothing
  is lost; text running off the end of a `textPath` is not checked, and `textLength` on a `textPath` has no effect.)
- `text_off_page` (previews and page exports, not exports of `ids`): text that runs past the edge of the page, or that no
  single `inkscape:page` holds; the message says by how much and past which edge, in user units, or that it lies wholly
  outside. With `page: N` only text reaching into that page counts. Anchors follow the text direction: with
  `direction: rtl`, `start` is the right end of the line and `end` its left end, so right-align right-to-left text with
  the default anchor and x at the right margin.
- `image_resolution`, `short_of_bleed`, `text_near_trim`: only for a PDF or preview with `bleed` or `trim`, see *PDF for print*.

To make these a failure instead of a report, pass `script.run` `fail_on` with their codes (or `["all"]`): the round is rolled back with `details.warnings`.

```sh
sumi --session ref-over session.new --backend inkscape --width 200 --height 100
sumi --session ref-over script - <<'EOF'
svg.el("rect", {id: "frame", x: 10, y: 10, width: 80, height: 30, fill: "none"});
svg.text("far more words than a frame this small can ever hold",
  {id: "flow", style: "shape-inside:url(#frame);font-size:12px"});
return inkscape.query({ids: ["flow"]}).overflow;
EOF
sumi --session ref-over render.preview --max_size 200
sumi --session ref-over session.close
```

## References, images and units

- `<image href>`, CSS `url()` and `@import` may point to `#fragments`, `data:` URIs, or files under the document's directory,
  under a `script.run` `root` used in the session, or under `$SUMI_SVG_ALLOWED_DIRS`. A round that adds anything else (any
  `http(s):` URL, `file:` or absolute paths elsewhere, a `data:` SVG that itself references files) fails with `SCRIPT_ERROR`,
  cause `PERMISSION_DENIED`, and is rolled back. A file that already contains one opens, but render, export and `inkscape.*`
  commands refuse it until you remove the element.
- `href` is a URL: `%23` is `#`, and a bare `#` or `?` ends the path. An `<image href>` that names an existing file exactly as
  written (`render#2.png`, `100%.png`) is taken as that file; the document keeps your spelling. `sodipodi:absref` is a plain path.
- A reference with a `%` not followed by two hex digits is refused (unless an `<image href>` names an existing file as
  written): write `%25`. The base64 of a `data:` URI must decode (line breaks in it are fine).
- A DOCTYPE may declare only `<!ENTITY name "text">` (text without `<`, `&` or `%`) and comments; any other declaration
  (`<!ATTLIST>`, `<!ELEMENT>`, parameter or external entities) refuses the document with `PERMISSION_DENIED`.
- In an **unsaved** document (from `session.new`) relative references are refused (there is no directory). Use an absolute path
  under the script root, or save first.
- To place a raster, reference it by path or embed it: `href: fs.data_uri("photo.png")` (needs `root`).
- User units follow the `viewBox`. `svg.size()` gives width, height and viewBox; a `210mm` page with `viewBox="0 0 210 297"`
  uses millimetre coordinates. Check one preview before large moves.

```sh
sumi --session ref-new session.new --backend inkscape --width 300 --height 200
sumi --session ref-new script - --root "$PWD" --params "{\"dir\":\"$PWD\"}" <<'EOF'
svg.el("image", {href: params.dir + "/photo.png", x: 10, y: 10, width: 120, height: 80});
svg.el("rect", {x: 150, y: 10, width: 120, height: 80, fill: "#2a9d8f"});
return svg.$$("image").map(i => i.getAttribute("href"));
EOF
sumi --session ref-new render.preview --max_size 300
```

## Placing one SVG in another

`inkscape.place {path | svg, x, y, width, height, fit, id, parent}`, or `svg.place(pathOrText, {...})` in a script, puts a logo or
icon into the document as one `<g>`. It looks as the file does on its own and stays editable. Pasting the file's elements in
instead mixes the two: a `rect {}` rule of the poster repaints the logo, and two gradients called `g` become one.

| You want | Use |
|---|---|
| to recolour it, change or animate parts, or keep one self-contained file | `inkscape.place` |
| only to show it, never to change it | `<image href="logo.svg">`: the file stays separate and must travel with the SVG |
| the same drawing many times | place it once with `parent` a `<defs>`, then a `<use href="#logo">` for each |

- With `width` or `height` alone the other follows; with neither, the file's own size. With both, `fit` is `contain` (default), `cover`
  (fills the box and clips) or `stretch`.
- Names both files use get the group's id in front (`star` becomes `logo-star`); `renamed` lists them. Others stay as they are.
- `warnings` says what had to change: values written against the document's rules, what was left out, animations that no longer run.
- **Rules you add to the document later can reach the logo.** Give them a class of their own (`.card rect`, not `rect`).
- Inkscape lets `font:` in a rule win over an element's own style. Write `font-size`, `font-family` and so on in the document's rules.
- **A page of a PDF or `.ai`** goes in the same way: `{path: "ad.pdf", page: 2}`. Its size is that of the trimmed page (`box`), cut there;
  `bleed: true` keeps what lies outside and adds `bleed_box`. Give missing fonts with `font.add` before, or their texts become shapes. On
  `import_differs`, look at the picture it names; to have it look right, undo and send the call it gives (`import: "exact"`, texts as shapes).
  Each page takes seconds, a heavy one 20, within the script's `timeout_ms` (60000 by default): raise it for several.

Place a logo and change the colour of one of its classes:

```sh
cat > mark.svg <<'EOF'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50">
  <style>.star { fill: #e63946 } .word { fill: #1d3557; font: bold 20px sans-serif }</style>
  <path class="star" d="M25 5L31 19L46 20L34 30L38 45L25 37L12 45L16 30L4 20L19 19Z"/><text class="word" x="50" y="32">Star</text>
</svg>
EOF
sumi --session ref-place session.new --backend inkscape --width 400 --height 200
sumi --session ref-place script - --root "$PWD" --json '{"post":{"preview":{"max_size":400}}}' <<'EOF'
svg.el("style").textContent = ".star { fill: gold } path { stroke: black }";
const logo = svg.place("mark.svg", {id: "logo", x: 20, y: 20, width: 200});
const star = logo.renamed.classes.star;                       // "logo-star": the poster has a .star too
svg.byId("logo").querySelectorAll("." + star).forEach(e => svg.style(e, {fill: "#2a9d8f"}));
return logo;
EOF
```

## Barcodes

`svg.barcode({kind, value, x, y, ...})` draws an `ean13` (also for an ISBN), `upca`, `ean8` or `code128` as one group: background, bars as one path, and the
digits as live text. It returns `{id, ids, kind, value, check_digit, size_mm, box}`, and a `note` where something may not be what you meant.

- **Value:** a string; spaces and hyphens are fine. Without the check digit it is added, with it it is checked (`check_digit`).
- **Size:** `size_mm` is the printed size, in any unit and in scaled groups. `scale` 1 (0.8 to 2 is usual) makes an EAN-13 37.29 mm wide;
  `height` is that of the bars in mm. A document without a size, or with one in percent, counts as 1/96 inch per unit, and `note` says so.
- **`code128`** is for labels and part numbers of your own: any ASCII text, taken as it is; for umlauts use `svg.qr`. Digits in pairs take the
  least room. The check symbol is always added, but it is not part of the text, so instead of `check_digit` the answer has `module_mm`, the
  thinnest bar: 0.33 mm at `scale` 1. Under 0.25 mm `code_hard_to_read` warns. The bars are 15 mm high unless `height` says otherwise, and the
  text below is in the middle; control characters show as spaces. It is plain Code 128, not GS1-128.
- **The quiet zone counts** in `x`, `y`, `scale` and `box`: keep everything else out of `box`, which is in the units of `parent`.
- **Looks:** `fill` and `background` as `#rrggbb`, `font`, `digits: false`, `id`, `parent`.
- `code_hard_to_read` warns of a small scale, no background, or little contrast in red light, which many scanners use (for QR codes it is brightness, because cameras read them). The contrast is estimated from the colours, once,
  when the code is drawn. Test a printed sample.

```sh
sumi --session ref-code session.new --backend inkscape --width 91 --height 61 --units mm --background "#ffffff"
sumi --session ref-code script - <<'EOF'
return svg.barcode({kind: "ean13", value: "400638133393", x: 10, y: 20});
EOF
sumi --session ref-code session.close
```

## QR codes

`svg.qr(text, {x, y, width, level, ...})` draws the smallest QR code that takes the text, as one group: background, and the modules as one outline.
It returns `{id, ids, version, level, module_mm, size_mm, box}`, and a `note` for a document without a size.

- **Text:** a link, a vCard, `WIFI:T:WPA;S:name;P:password;;` or any other text. Digits alone, or capitals with digits and `$%*+-./:` and spaces,
  make a smaller code. Other characters than ASCII are UTF-8 and marked as such; a few old readers do not know the mark.
- **Size:** `width` is in the units of `parent` and includes the quiet zone of 4 modules on each side. Without it a module is 0.5 mm.
- **`level`:** `L`, `M` (default), `Q` or `H`: how much damage the code survives. A higher level means more, smaller modules.
- `code_hard_to_read` also warns of a module (`module_mm`) under 0.4 mm. A shorter text or a larger `width` helps. Test a printed sample.
- `fill`, `background`, `id`, `parent` and `box` are as for barcodes.

```sh
sumi --session ref-qr session.new --backend inkscape --width 91 --height 61 --units mm --background "#ffffff"
sumi --session ref-qr script - <<'EOF'
return svg.qr("https://example.com", {x: 60, y: 30, width: 25});
EOF
sumi --session ref-qr session.close
```

## Charts

Draw the shapes yourself, in the design's own style; these do the arithmetic. They draw nothing, and refuse anything that is not a number.

- **`svg.ticks(min, max, {count, decimal, thousands, unit})`** gives `[{value, label}]`: round values in even steps, the first at or below
  `min`, the last at or above `max`. Use these two as the ends of the axis. `count` is the most steps (5). Labels have the signs you give:
  `{decimal: ",", thousands: ".", unit: " €"}`. `toLocaleString` does not format here.
- **`svg.slice({cx, cy, r, inner, from, to})`** gives the `d` of a piece of a pie, or of a ring with `inner`: degrees, clockwise from the top.
  A full circle works; a piece of 0 gives `""`.
- **`svg.spread([{at, size}], {gap, min, max})`** gives new middles in the order of the list, moved as little as it takes for no two to overlap.
  It throws when they do not fit between `min` and `max`.

Rules for a correct chart: bars start at 0, so take 0 into `svg.ticks`; every position comes from the one function `y`; add up stacked values
above and below 0 separately; give the pieces of a pie `360 * value / total`. For long names wrap under the bars, or lay the bars down.

```sh
sumi --session ref-chart session.new --backend inkscape --width 640 --height 300 --background white
sumi --session ref-chart script - --json '{"post":{"preview":{"max_size":640}}}' <<'EOF'
const rows = [["Fresh bread and rolls", 420, 180], ["Cakes for special occasions", 260, -90], ["Coffee", 310, 75]];
const series = [["Shop", "#1b6ca8"], ["Online", "#f2a65a"]], font = {"font-family": "sans-serif", "font-size": 12, fill: "#333"};
const sum = (r, sign) => r.slice(1).reduce((s, v) => s + (v * sign > 0 ? v : 0), 0);
const ticks = svg.ticks(Math.min(0, ...rows.map(r => sum(r, -1))), Math.max(0, ...rows.map(r => sum(r, 1))), {unit: " €"});
const left = 70, top = 40, width = 280, height = 190, low = ticks[0].value, high = ticks[ticks.length - 1].value;
const y = v => top + height * (high - v) / (high - low), step = width / rows.length;
for (const t of ticks) {
  svg.el("line", {x1: left, x2: left + width, y1: y(t.value), y2: y(t.value), stroke: t.value ? "#ddd" : "#333"});
  svg.text(t.label, {...font, x: left - 8, y: y(t.value) + 4, "text-anchor": "end"});
}
rows.forEach(([name, ...values], i) => {
  const from = {1: 0, "-1": 0};
  values.forEach((v, s) => {
    const sign = v < 0 ? -1 : 1, a = y(from[sign]), b = y(from[sign] += v);
    svg.el("rect", {x: left + step * (i + 0.2), y: Math.min(a, b), width: step * 0.6, height: Math.abs(a - b), fill: series[s][1]});
  });
  svg.text(name, {...font, x: left + step * (i + 0.5), y: top + height + 20, width: step - 8, "text-anchor": "middle"});
});
let x = left;
for (const [name, fill] of series) {
  svg.el("rect", {x, y: 14, width: 10, height: 10, fill});
  x += 30 + svg.measure(svg.text(name, {...font, x: x + 15, y: 23})).width;
}
// Lines: names at their ends, spread so that they stay apart.
const lines = [["2024", "#1b6ca8", [3.1, 4.4, 5.2]], ["2025", "#f2a65a", [2.8, 4.9, 5.3]]];
const all = lines.flatMap(l => l[2]), axis = svg.ticks(Math.min(...all), Math.max(...all)), end = axis[axis.length - 1].value;
const at = v => top + height * (end - v) / (end - axis[0].value);
const names = svg.spread(lines.map(l => ({at: at(l[2][2]), size: 14})), {min: top, max: top + height});
lines.forEach(([name, stroke, values], i) => {
  svg.path("M" + values.map((v, k) => `${430 + 70 * k} ${at(v)}`).join("L"), {fill: "none", stroke, "stroke-width": 2});
  svg.text(name, {...font, x: 578, y: names[i] + 4, fill: stroke});
});
for (const t of axis) svg.text(t.label, {...font, x: 420, y: at(t.value) + 4, "text-anchor": "end"});
EOF
sumi --session ref-chart session.close
```

## Raster ink to vector paths

`inkscape.trace` turns a PNG or JPEG into filled `<path>` elements. (Inkscape 1.4.4's own trace crashes without a window, so
sumi decodes the image itself, thresholds it, and runs the `potrace` binary, the same engine, on the bitmap it wrote.) It needs
`potrace` 1.16 installed (`sumi doctor` says whether it is; without it the command fails with `HOST_UNAVAILABLE` and nothing
else changes).

**From GIMP into an SVG.** Give the scripts of both sessions the same `root`. In GIMP export each ink layer by itself with
`doc.export {path: "wash.png", layer: "wash"}`: no toggling of visibility, and the PNG has the document's size, so all line up. Then
`inkscape.trace {path: "wash.png", ...}`. Translucent ink is traced as light as it looked in GIMP, which blends in linear light
(35% black on white is 0.83 grey); the result says so in `image.alpha_blend`. An `<image>` of the same PNG looks darker (0.65), as SVG and
browsers blend in sRGB: to place a wash instead of tracing it, export the layer as `.jpg`, which puts it on white the way GIMP shows
it, and give the image `style="mix-blend-mode:multiply"`.

| Parameter | Meaning |
|---|---|
| `path` | PNG or JPEG file (confined like every file parameter: inside the script `root` in a script) |
| `threshold` | ink is darker than this, 0 black to 1 white (default 0.5); transparent pixels count as white |
| `levels` | `[{threshold, color?, opacity?}]`, up to 8: one path per level, lightest underneath (replaces `threshold`) |
| `source`, `invert` | `source: "alpha"` traces opacity instead of brightness; `invert` traces the light pixels |
| `alpha_blend` | how translucent pixels are put on white: `auto` (default: PNGs exported by sumi's GIMP as GIMP shows them, others as browsers do), `linear`, `srgb` |
| `colors`, `background`, `max_shapes` | trace in colours, see *A logo in its colours* |
| `turdsize` | drop speckles up to this many pixels (default 2, with `colors` 12) |
| `alphamax` | 0 keeps every corner sharp, 1 default, 1.3334 smooths all |
| `opttolerance`, `optimize_curves` | larger tolerance merges more curves; `false` keeps more, shorter segments |
| `color` | fill (`#rrggbb`, `rgb()`, basic names); an alpha becomes `fill-opacity` |
| `id`, `parent` | id of the new path (`<id>-1`.. with levels; free `trace` id by default); parent `<svg>`, `<g>`, `<a>` or `<symbol>` (default root). New paths go last, on top. |
| `x`, `y`, `width`, `height` | where the image lands, in the parent's user units: give `width` and/or `height` (the other follows the aspect ratio; both stretch); with neither, 1 pixel = 1 unit |

The result lists `ids` (bottom first), `items[] {id, threshold, fill, opacity, coverage, subpaths, nodes, bytes}`, `skipped`
levels (no ink, or only shapes below `turdsize`), the placed `box`, and `image.tones {min, median, max}`: pick thresholds
between `min` and `max`. The paths are ordinary elements with absolute geometry and no transform or wrapper group, so
`svg.byId`, `inkscape.path.simplify`, `inkscape.query` and the rest work on them. It is one round: undo, rollback and
`rollback: true` cover it. A threshold that finds no ink is an error naming the image's value range. Limits: 36 megapixels,
128 MiB files, 60 s; a tone ramp with `levels` steps opacity evenly (the i-th path from the bottom of n gets 1/(n-i)).

<!-- needs-potrace -->
```sh
sumi --session ref-trace session.open --path photo.png
sumi --session ref-trace doc.export --path ink.png --overwrite
sumi --session ref-ink session.new --backend inkscape --width 480 --height 320 --background "#f4efe6"
sumi --session ref-ink inkscape.trace --path ink.png --threshold 0.45 --turdsize 4 --color "#1a1816" --id ink --width 480
sumi --session ref-ink render.preview --max_size 480
```

**A logo in its colours.** `colors` traces a flat logo or icon (PNG, or a JPEG with its noise) in the colours it has:

```sh
sumi --session ref-flat session.new --backend gimp --width 400 --height 400 --background transparent
sumi --session ref-flat script - --root "$PWD" <<'EOF'
gimp.select.ellipse({x: 20, y: 20, width: 360, height: 360}); gimp.draw.fill({layer: "Background", color: "#1d3557"});
gimp.select.ellipse({x: 120, y: 120, width: 160, height: 160}); gimp.draw.fill({layer: "Background", color: "#e63946"});
EOF
sumi --session ref-flat doc.export --path flat.png --overwrite
sumi --session ref-logo session.new --backend inkscape --width 200 --height 200
sumi --session ref-logo inkscape.trace --path flat.png --colors auto --id logo --width 200
sumi --session ref-logo script - --json '{"post":{"preview":{"max_size":400}}}' <<'EOF'
svg.byId("logo-1").setAttribute("fill", "#2a9d8f");           // recolours every shape of the largest colour
EOF
```

- `"auto"` finds the colours, a number (1 to 32) finds at most that many, and a list such as `["#1d3557", "white"]` gives them: every
  pixel gets the nearest. Soft edges do not become colours of their own. More than half transparent is empty, the rest solid.
- The result is a group `<id>`, in it one group per colour with the fill (`<id>-1`.., largest colour first and at the bottom), in it one path
  per shape (`<id>-1-1`..). **The shapes overlap**: each goes on whole under what lies on it and a few pixels under its neighbours, so
  no light shows between them; move one and you see the colour below, not a hole.
- `background: "drop"` leaves out the colour around the drawing, for a logo on white. The same colour inside the drawing stays.
- `warnings` says `gradient` (it became bands: draw a `<linearGradient>` instead) or `colors_missing` (the list or number is too short).
- A photo falls into thousands of shapes and is refused above `max_shapes` (1000) before anything is outlined. Place it as an `<image>`.
- Text becomes shapes, lines become filled outlines. `alphamax: 0` keeps corners sharp in a drawing without curves.
- Edges can be off by about a pixel of the picture and corners come out rounded: start from the largest picture there is, 500 px or more.
- **A logo of simple shapes is better redrawn:** measure its edges with `gimp.pixels.read`, draw circles, rectangles and paths in the old colours,
  check with `image.compare` against the picture, and only then change colours. A trace is a sketch, not a master.

**Texture and grain get big.** Paper grain traced at 1600 px and four levels is about 4 MB and 170k nodes; every speck becomes
a subpath. Size follows the detail in the bitmap, so prepare it in GIMP: scale it to about the size it will be shown
(`gimp.image.scale`), blur it so features are a few pixels across (`gegl:gaussian-blur`, std dev 2 to 4), then trace with
`turdsize` around 10. The same grain at 512 px, blurred by 4 and traced at three levels, is about 50 KB and 1.8k nodes.
Check `bytes` and `nodes` in the result and undo when they are too large.

Several tones, and a trace mixed with DOM edits in one round (the command's `path` is relative to the script `root`):

<!-- needs-potrace -->
<!-- check-session: ref-ink -->
```js
const wash = inkscape.trace({path: "ink.png", id: "wash", color: "#223344", x: 20, y: 20, width: 200,
  levels: [{threshold: 0.35}, {threshold: 0.55}, {threshold: 0.75}]});
svg.byId("wash-2").setAttribute("stroke", "none");
return {ids: wash.ids, opacities: wash.items.map(i => i.opacity), box: wash.box};
```

## Preview, export and save

- `render.preview` renders the page at `max_size` (default 1024; vector previews can be larger than the document);
  `region: {x, y, width, height}` (user units) zooms into a part.
- For the web (logo, icon) use `doc.export` with `clean: true` (below); do not hand-write a tidier. It drops the names of shapes, so give another
  designer `plain-svg` without `clean`.
- `doc.export {path}` formats: `png`, `jpg`, `webp`, `pdf`, `svg` (Inkscape SVG), `plain-svg`, `eps`, `ps`, `psd`; options `width`, `height`, `dpi`,
  `area: "drawing"`, `ids` (only those elements' area) with `id_only`, `background`, `text_to_path`. It never changes
  the session's document. `session.save {path}` writes the Inkscape SVG and clears the dirty flag.
- `svg` and `plain-svg` exports, and `session.save` to another directory, rewrite relative links so that they still reach their files
  from there; `embed_images: true` puts linked images into the exported file, for one that travels alone.
- `embed_fonts: true` puts the fonts of `font.add` that the text uses into an `svg` or `plain-svg` export, whole, as `@font-face`. Browsers
  use them; Inkscape does not, so elsewhere use `text_to_path: true` or a PDF. `embedded_fonts` in the answer has the bytes it adds, and
  a `warning` for a font whose maker forbids embedding. Without it, `session_font` warns once that the file needs a font only this
  session has.
- PNG, JPG and WebP size: `width` or `height` wins over `dpi` (default 96) and keeps the shape. With both, a drawing of another shape is fitted and centred,
  never stretched (`fitted` in `warnings`). PDF, SVG, EPS and PS take neither: they have the document's own size.
- `jpg` has `quality` (90) and is white where nothing is drawn, unless `background` is given. `webp` keeps every pixel, which is also smallest for
  flat art; for photos, gradients and blurs pass `lossless: false` (with `quality`), often a tenth of the size. Each WebP takes about a
  second, because GIMP starts for it.
- **`psd`** is for someone who goes on in a picture editor. Name the layers (`svg.layer("Title")`): they and their sublayers become layers and groups
  with opacity, blend mode and visibility. All are pixels, also texts, so give `width` or `dpi` for the size needed. A layer with a clip, mask or
  filter of its own is one layer (`psd_merged`). A shape blends only within its layer: put `mix-blend-mode` on the layer (`psd_blend`).
  Ordinary groups in a layer are merged into it: make each part that must stay apart a layer or sublayer. Layers end at the page (`psd_cut`); `bleed` or `trim`, as for PDF, put guide lines at the cut. Tried with GIMP (draws some blend modes its own way), Krita (shows groups at 100 % opacity),
  ImageMagick and `psd-tools`. More than 67 million pixels are refused.
- `area` and `ids` crop PNG, JPG and WebP. SVG and PDF crop only with `ids` and `id_only: true`; EPS and PS are always the whole page. Other
  combinations are refused. An SVG icon keeps `transform`, `cursor`, `animation` and variables; its `viewBox` may then not start at 0.
- Inkscape draws the space-separated `hsl(0 90% 50%)` black: write `hsl(0, 90%, 50%)`.
- To export a fixed frame, draw a `rect` with `fill: "none"` around it and pass its id in `ids`; unpainted elements still
  define the area.
- `session.new --background` is a page-sized `<rect id="background">`: an ordinary element, listed, saved and exported.

```sh
sumi --session ref-v render.preview --max_size 400
sumi --session ref-v doc.export --path ref-v.png --width 800 --overwrite
sumi --session ref-v doc.export --path ref-v.jpg --width 800 --quality 85 --overwrite
sumi --session ref-v doc.export --path ref-v.webp --width 800 --lossless false --overwrite
sumi --session ref-v doc.export --path ref-v.pdf --text_to_path --overwrite
sumi --session ref-v doc.export --path ref-v-sun.png --ids '["sun"]' --id_only --overwrite
sumi --session ref-v session.save --path ref-v.svg --overwrite
sumi --session ref-v session.close
```

## Icons

```sh
cat > mark.svg <<'EOF'
<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">
  <rect x="4" y="4" width="56" height="56" rx="12" fill="#1d3557"/><path d="M20 34l8 8 16-20" fill="none" stroke="#fff" stroke-width="8"/>
</svg>
EOF
sumi --session ref-icon session.open --path mark.svg
sumi --session ref-icon doc.export --path 'icon-{size}.png' --sizes '[32, 192, 512]' --overwrite
sumi --session ref-icon doc.export --path 'touch-{size}.png' --sizes '[180]' --margin 0.1 --background '#ffffff' --overwrite
sumi --session ref-icon doc.export --path favicon.ico --overwrite
sumi --session ref-icon session.close
```

- `sizes` are always square; a drawing of another shape is centred, and `fitted` in the answer says so. `{size}` in the path becomes the size.
- An `.ico` holds all its sizes, 16, 32 and 48 unless `sizes` says otherwise, up to 256.
- `margin` is the share left free on each side. A maskable icon may lose 0.1 at its edge; for a square drawing to lie wholly inside its safe
  circle it takes about 0.22. Give such an icon, and Apple's 180 px one, a `background`: they are shown without transparency.
- **An icon that takes the colour of its text on a page:** paint it with `currentColor` (`stroke="currentColor"` on the `<svg>`) and put the SVG into the
  page's HTML; in an `<img>` it stays black. Exports to SVG keep it.
- Every size is the same drawing, so a line needs a full pixel at 16 px (4 units of a 64-unit drawing) not to turn grey: look first, see *See it as an icon*.

### Export a whole set

Loop over `doc.export` in one script: if anything fails or is cancelled, none of its files stays and replaced ones come back.

```sh
cat > set.svg <<'EOF'
<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd" width="260" height="100" viewBox="0 0 260 100">
  <sodipodi:namedview id="nv"><inkscape:page id="p1" x="0" y="0" width="100" height="100"/><inkscape:page id="p2" x="110" y="0" width="150" height="100"/></sodipodi:namedview>
  <g id="icons"><g id="plus"><rect width="24" height="24" fill="none"/><path d="M12 4v16M4 12h16" stroke="#1d3557" stroke-width="4"/></g>
    <g id="dot" transform="translate(40)"><rect width="24" height="24" fill="none"/><circle cx="12" cy="12" r="9" fill="#e63946"/></g></g>
  <g id="logo" transform="translate(120 30)"><circle class="brand" cx="20" cy="20" r="18" fill="#2a9d8f"/><rect class="brand" x="50" y="8" width="60" height="24" fill="#1d3557"/></g>
</svg>
EOF
sumi --session ref-set session.open --path set.svg
sumi --session ref-set script - --root . <<'EOF'
// Icons: every size as PNG, and a small SVG. The empty rect in each icon keeps its 24x24 frame.
const names = Array.from(doc.querySelectorAll('#icons > g')).map(g => g.id);
for (const id of names) {
  sumi.doc.export({path: `png/${id}-{size}.png`, sizes: [16, 32, 48], ids: [id], id_only: true, overwrite: true});
  sumi.doc.export({path: `svg/${id}.svg`, format: 'plain-svg', clean: true, ids: [id], id_only: true, overwrite: true});
}
// One SVG sprite of them, for <use href="sprite.svg#plus"/>. Ids inside the icons must differ from icon to icon.
const symbols = names.map(id => fs.read(`svg/${id}.svg`).replace(/^[^]*?<svg[^>]*?(viewBox="[^"]*")[^>]*>/, `<symbol id="${id}" $1>`).replace('</svg>', '</symbol>'));
fs.write('sprite.svg', `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">${symbols.join('')}</svg>`);
EOF
sumi --session ref-set script - --root . <<'EOF'
// Social media: a page per size.
return ['post', 'link'].map((name, i) => sumi.doc.export({path: `social/${name}.jpg`, page: i + 1, width: 600, overwrite: true}).bytes)
EOF
sumi --session ref-set script - --root . <<'EOF'
// A logo in three colours and three formats, and the document as it was.
const parts = Array.from(doc.querySelectorAll('#logo .brand')), own = parts.map(e => e.getAttribute('fill'));
for (const [name, fill] of [['colour'], ['black', '#000'], ['white', '#fff']]) {
  parts.forEach((e, i) => e.setAttribute('fill', fill ?? own[i]));
  for (const ext of ['svg', 'pdf', 'png'])
    sumi.doc.export({path: `logo/${name}.${ext}`, ids: ['logo'], id_only: true, overwrite: true, ...(ext === 'png' ? {width: 800} : {text_to_path: true})});
}
parts.forEach((e, i) => e.setAttribute('fill', own[i]));
EOF
sumi --session ref-set session.close
```

- A script stops after 60 s and takes its files back: for hundreds of large pictures, SVGs or WebPs pass a larger `--timeout_ms`.
- Two exports to one path are refused, or with `overwrite: true` named in `written_twice`.

## Several sizes and languages

One design as a post, a story and a banner, in every language you translate it to: a page per size, the words in a file per language, and one
script that builds it all. Look at every page in every language, since longer words need more room and nothing warns of texts that overlap.

```sh
echo '{"title": "3 for 2 on croissants"}' > en.json; echo '{"title": "3x2 en cruasanes"}' > es.json
cat > build.js <<'EOF'
const words = JSON.parse(fs.read(`${params.lang}.json`)), view = svg.el("sodipodi:namedview", {id: "view"});
let left = 0;
for (const [name, width, height] of [["post", 1080, 1080], ["story", 1080, 1920], ["banner", 1920, 640]]) {
  svg.el("inkscape:page", {x: left, y: 0, width, height}, view);
  const layer = svg.layer(name);
  svg.el("rect", {x: left, y: 0, width, height, fill: "#1d3557"}, layer);
  svg.text(words.title, {x: left + 80, y: height / 2, width: width - 160, "font-size": 96, fill: "#ffd166"}, layer);
  left += width + 100;
}
["post", "story", "banner"].forEach((name, i) => sumi.doc.export({path: `${name}-${params.lang}.png`, page: i + 1, overwrite: true}));
EOF
for lang in en es; do
  sumi --session ref-lang session.new --backend inkscape --width 4280 --height 1920
  sumi --session ref-lang script build.js --root . --params "{\"lang\": \"$lang\"}"
done
sumi --session ref-lang session.close
```

## PDF for print

- **What becomes a bitmap.** Filtered and masked parts are rasterised at `dpi` (default 300 for pdf, eps and ps); everything
  else stays vector, including `clip-path` and gradients with `stop-opacity`, which are smaller and sharper than a mask.
  Each masked element costs an image of its own area: 200 small ones take a second, 20 that fill a 1200x1600 page 18 s and
  1.7 GB at 300 dpi. File size goes with the square of `dpi`: a board with a full-page grain filter is 28 MB at 300 and 6 MB at
  96, so pass `dpi: 144` for a PDF that is read on screen. If they need more memory than there is, they are drawn at a lower dpi with a `low_resolution_mask` warning.
- **Colour.** Output is RGB; a PDF can be CMYK (PDF/X-4) with `doc.export {cmyk: {}}`, with `profile` if the printer names one.
- **Spot colours and cutting lines.** Draw them in a colour nothing else has, and name the ink the printer asks for:
  `cmyk: {spots: {"CutContour": {color: "#ff00ff", cut: true}, "PANTONE 185 C": {color: "#e4002b"}}}`. `cmyk.spots` in the answer lists
  the ids that got each ink. With `cut` the line overprints, shows as magenta, and is painted last, on top of everything.
  - **Several stickers in one drawing:** `ids: ["sticker-1"], id_only: true` exports one, and only its own spot colours count. For a sheet,
    export the whole drawing; each cutting line can stay in the group of its sticker.
    `bleed` cannot be combined with `ids`: for one sticker with bleed, let its artwork reach past the cutting line, inside the same group.
  - **The printer's own rules for name and width count:** many want `CutContour`, a thin closed stroke and no fill; sumi changes neither. It warns of
    a line that is not closed (`cut_line_open`), has a fill (`cut_line_filled`) or runs past the edge of the exported page (`cut_line_off_page`).
  - Refused, with the ids: a spot colour that is see-through, in a gradient, pattern, filter or mask, off the page, or nowhere. Also in an
    arrowhead, and in a `<use>` where sumi cannot count that every copy arrives. A cutting line in a clip too.
  - Only in a CMYK PDF: some printers want RGB artwork with a cutting line, which sumi cannot write. Tints and layers it cannot either.
  - **No print shop has tried such a file yet:** ask for a proof. PNG and previews show the line in its colour, so hide its layer there.
    `render.preview {cmyk}` takes no `spots` and shows that colour converted to CMYK.
- **Trim and bleed.** Make the page the finished size plus bleed, then pass `bleed` (user units) and, if the finished page
  is not simply the page inset by it, `trim: {x, y, width, height}`. This sets `TrimBox` and `BleedBox`.
- **Crop marks** only if the printer asks: `marks: true` with `bleed` or `trim` (`bleed: 0` if the page is the finished size). At the corners of
  every page, 5 mm long, 3 mm from the trim or outside a wider bleed; with `cmyk` in every ink. The PDF page grows around the drawing and
  the boxes stay; `marks` in the answer has the sizes in mm. Where `trim` lies further inside the page, marks may lie on the drawing.
- **Always pass `bleed` for a printer, `bleed: 0` when there is none:** only `bleed` or `trim` switches these warnings on.
  - `image_resolution`: a picture has too few pixels for its printed size, or `dpi` is too low for a filter or mask. The limit is
    150 ppi on pages up to A3, 100 up to A0 and 50 above, counted after all transforms, also in patterns and `<use>`. Pictures up
    to 16 px, with `image-rendering: pixelated`, or with a `calc()` or `em` size are not judged.
  - `text_near_trim`: text less than 3 mm inside the finished page, or over the cut. `text_off_page` tells of text that runs off the page
    altogether; ignore it for letters that are cut on purpose.
  - `short_of_bleed`: a picture or rectangle (also as a path or polygon) of 5 mm or more ends on the cut or before the bleed does.
    It knows only their boxes: ignore it where the same colour lies behind. A line with `cut: true` is left out; `render.preview` and a PSD know
    nothing of `cut`, so ignore it there for a cutting line: it stays where the cut is.
- **Look at the cut before you export:** `render.preview {bleed: 3}` draws it as a dashed line in the picture, never in the document,
  and gives the same warnings. Look there for what `short_of_bleed` does not see: curved or irregular paths, groups clipped at the
  cut, and edges hidden by something else.
- **Pages.** `inkscape:page` elements in a `sodipodi:namedview` become the pages of one PDF. Boxes apply to each page,
  measured from its own corner; pages may differ in size, and neither has to match the document's. `doc.inspect` lists
  them as `pages` (user units); a page's `x`/`y` count from the document's top left corner, so a viewBox origin is added.
  Without `page`, preview and PNG show the document's own `width`/`height` area. `page: N` picks one, numbered from 1 in
  document order as in the PDF; a document without pages has only page 1, its own area, and a page that does not exist
  is a `VALIDATION_ERROR` saying how many there are. It works for `render.preview` (and `post.preview`) and for every
  `doc.export` format: PNG of the page's box; PDF, EPS or PS of that one page (`trim` and `bleed` from its corner); SVG,
  plain or `clean`, of the page alone: page size, `viewBox` from `0 0`, the drawing moved onto it with a `translate`,
  no `inkscape:page`, and elements with an id that lie wholly on other pages and are not referenced left out. `page` does
  not combine with `region`, `ids` or `area: "drawing"`.
- **Title.** A PDF is called "Untitled" unless the SVG has a `<title>`: `svg.el("title", {}).textContent = "Business card"`.
- **Text.** Most straight lines of live text can be selected and searched. Inkscape writes the PDF's text layer from the glyphs, not
  from your text, so some of it looks right but extracts wrong (`pdftotext`, search, copy, screen readers):
  - `letter-spacing` splits words into letters (`D AY O N E`);
  - Arabic comes out in joined letter forms with pieces missing; right-to-left and Indic text in general, and text on a path,
    come out in pieces;
  - a CJK glyph that a font shares with a Kangxi radical extracts as the radical: with Noto Sans CJK, 日 二 一 食 人 become
    ⽇ ⼆ ⼀ ⾷ ⼈ (they look the same, but search for 日本 finds nothing);
  - some fonts lose whole letters, such as every `l` of Adwaita Sans: `pdf_letters` in `warnings` says so. Use another font;
  - "fi", "fl" and "ffi" may come out as one character: `font-variant-ligatures: none` on the text keeps the letters apart.

  Do not promise a searchable or accessible PDF with such text; leave out `letter-spacing` where it must be found.
- **Date.** Every PDF is dated 2026-01-01 12:00 UTC, so that rebuilds are byte-identical; pass `date: "2026-03-14"` (or a
  time, or `now`) when the print job wants a real one.
- **Corrected on export** (the document is untouched): `opacity` on `<text>` and on groups with filtered or
  masked content, which Inkscape would apply twice, and filtered content under a `<use x y>`, which it would drop.
- **Reported as warnings:** `ignored_opacity` for `opacity` on a `tspan`, which no renderer applies (use `fill-opacity`);
  `pdf_opacity` when a `<style>` rule that depends on position (`g > text`, `:first-child`) or is in an `@media` that applies sets it on text.

```sh
sumi --session ref-print session.new --backend inkscape --width 96 --height 61 --units mm --background "#f4efe6"
sumi --session ref-print script - <<'EOF'
const view = svg.el("sodipodi:namedview", {id: "view"});
svg.el("inkscape:page", {x: 0, y: 0, width: 96, height: 61}, view);
svg.el("inkscape:page", {x: 101, y: 0, width: 96, height: 61}, view);
svg.el("title", {}).textContent = "Business card";
svg.el("rect", {id: "front", x: 3, y: 3, width: 90, height: 55, fill: "none"});   // the finished front, for the web picture
svg.text("Front", {x: 10, y: 32, "font-size": 8});
svg.text("Back", {x: 111, y: 32, "font-size": 8});
return true;
EOF
sumi --session ref-print render.preview --bleed 3 --max_size 800
sumi --session ref-print doc.export --path card.pdf --bleed 3 --marks --cmyk '{}' --overwrite   # for the printer: both pages
sumi --session ref-print doc.export --path card-front.png --ids '["front"]' --width 900 --overwrite   # for the web: without the bleed
sumi --session ref-print render.preview --page 2 --max_size 400
sumi --session ref-print doc.export --path card-back.png --page 2 --overwrite
sumi --session ref-print doc.export --path card-back.svg --page 2 --overwrite
sumi --session ref-print session.close
```

## See it as an icon

`render.preview` (and `post.preview`) shows an Inkscape document as the icons it will be, or under a grid. One of the three at a time:

| Parameter | Shows |
|---|---|
| `icons: true` or `[16, 32]` | each size (true: 16, 24, 32, 48) enlarged pixel by pixel and at its own size, on light and on dark (there `currentColor` is white) |
| `pixel_grid: 16` | the sharp drawing under the pixels of a 16 px icon |
| `grid: true` or a step | lines in document units, their numbers above and to the left |

- `icons` answers per size with `units_per_px` and `blurred`, such as `"card: left and top edge; line: bottom edge"`: straight edges that
  fall between pixels. Move them to multiples of `units_per_px`. Curves and slanted edges are always smoothed and are not named.
- An icon is square: a drawing of another shape is centred with room beside it, never squashed.
- `region` and `page` work with all three. The picture is at most 768 px, which MCP attaches unscaled. For many or large sizes pass
  `max_size: 2000` with `attach: "full"`.
- `pixel_grid` over about 128 needs a `region`; the refusal names one.

```sh
cat > badge.svg <<'EOF'
<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="0 0 64 64">
  <rect id="card" x="6" y="10" width="52" height="44" rx="6" fill="#1d3557"/>
  <path id="line" d="M14 28H50" stroke="#fff"/>
</svg>
EOF
sumi --session ref-icon session.open --path badge.svg
sumi --session ref-icon render.preview --icons '[16, 32]'
sumi --session ref-icon script.run --code "svg.byId('card').setAttribute('x', '4'); svg.byId('card').setAttribute('width', '56')" --post '{"preview": {"icons": [16]}}'
sumi --session ref-icon render.preview --pixel_grid 16
sumi --session ref-icon render.preview --grid 8
```

## See an animation

`render.preview` (and `post.preview`) shows the CSS animation of an Inkscape document. The document does not change.

| Parameter | Shows |
|---|---|
| `time: 0.4` | the drawing 0.4 s in |
| `frames: 8` | a strip of 8 moments with their times: up to and with the last state when it ends, else one cycle |
| `times: [0, 0.3, 1.2]` | a strip of these moments |

Give one of the three; `region`, `page`, `background` and `max_size` (the whole strip, up to 4096) work with it. The answer has `times` and
`animation: {ends, duration}`. An ordinary preview shows the drawing without its animation and says so in `animation.note`.

- Shown: `@keyframes` with `opacity`, colours, `stroke-width`, `stroke-dasharray`, `stroke-dashoffset`, `transform`, `translate`, `rotate`,
  `scale` and the position and size of basic shapes; every easing but `linear()`; delay, repeat, direction, fill mode, `transform-origin`, `transform-box`.
- What is not shown is named in `warnings` as `animation_not_shown {ids, property, message}`, with what to write instead: SMIL
  (`<animate>`), transitions and `:hover`, `filter`, `d`, `em` lengths, `transform-box: fill-box` on text or `<use>`.
- `@media` counts as in an ordinary light browser window of the document's size, in PDF, EPS and PS as in print. A preview with `bleed` shows the screen.
- **Less motion:** draw the finished picture and put the animation into `@media (prefers-reduced-motion: no-preference) {…}`. Whoever wants less motion
  then sees the finished picture at once; previews and GIFs show the motion.
- Turn a shape around its own middle with `transform-box: fill-box; transform-origin: center`, and draw a line with `pathLength="1"`:

```sh
cat > draw.svg <<'EOF'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 60" width="480" height="240">
  <style>
    .line { stroke-dasharray: 1; stroke-dashoffset: 1; animation: draw .8s ease-out forwards }
    .dot { transform-box: fill-box; transform-origin: center; animation: pop .4s .7s cubic-bezier(.3, 1.6, .6, 1) both }
    @keyframes draw { to { stroke-dashoffset: 0 } }
    @keyframes pop { from { transform: scale(0); opacity: 0 } }
  </style>
  <path class="line" pathLength="1" d="M10 45L35 15L60 45L85 15" fill="none" stroke="#1d3557" stroke-width="6" stroke-linejoin="round"/>
  <circle class="dot" cx="102" cy="15" r="7" fill="#e63946"/>
</svg>
EOF
sumi --session ref-move session.open --path draw.svg
sumi --session ref-move render.preview --frames 6
sumi --session ref-move render.preview --time 0.9 --max_size 480
```

### Export it as GIF or WebP

A browser plays the SVG itself, sharp at every size, so hand that over where it can be used. For mail, chat and slides:

```sh
sumi --session ref-move doc.export --path draw.webp --animate --width 480
sumi --session ref-move doc.export --path draw.gif --animate --width 240 --background '#ffffff' --loop --hold_ms 1500
sumi --session ref-move session.close
```

- An endless animation becomes one cycle that closes without a jump; what it does once at its start is left out (`loop: false` shows it).
  One that ends plays once and stays on its last picture; with `loop: true` it holds that picture for `hold_ms` (2000) and starts again.
- `fps` (25, up to 50) or `delay_ms`; `duration` in seconds. `delay_ms` in the answer is what the file holds: GIF counts in 10 ms, so
  30 fps gives `[30, 40]`, and the whole still lasts as long as it should.
- `width` or `height` sets the size; with both, another shape is fitted as in a PNG. `area`, `page`, `ids` and `id_only` work as for PNG and look at
  the drawing at rest: give a frame rect in `ids` when something moves out of it.
- WebP keeps every pixel (`lossless: false` with `quality` for photos). GIF has at most 256 colours: large flat areas keep
  theirs exactly, soft edges and gradients come close. It has no soft edges on a transparent background: they turn hard (`hard_edges` in
  `warnings`), so give a `background` or use WebP.
- **Some mail programs show only the first picture,** which is empty in a logo that builds itself: for mail, let the finished logo stand first, then build it.
- Motion that cannot be shown is refused by name, never left out. Rules on `:hover` and transitions do not count.

## Where browsers differ

- Inkscape does not clip a `<symbol>` to its viewport; browsers do. Keep the drawing inside the symbol's `viewBox`, or clip
  it with a `clip-path` inside the symbol, or set `overflow="visible"` to get the same everywhere.
- `rsvg-convert` drops a `<use x y>` that has a filter; place it with `transform` if it must work there.
- Flowed text (`shape-inside`) is drawn only by Inkscape, and several renderers lack text on a path (`rsvg-convert`) or lay out
  complex scripts on it differently: export with `text_to_path` for anything but Inkscape.
- Colours may be `#rgb`, `#rrggbb`, `#rrggbbaa`, names, `transparent`, `rgb()`, `rgba()`, `hsl()` and `oklch()`, with commas or spaces.
  Pictures show them as a browser does. `color_not_read` warns of others, such as `lab()` or `color-mix()`: they are drawn black.
- `var()` stays in the document and in SVG exports. Pictures, boxes and measurements use its value as a browser does in a light window as
  large as the drawing; `css_variable` warns where they cannot. Geometry commands keep a `var()` colour, but refuse where the result
  depends on another one, such as `stroke-width` for `align` or `font-size` for `to_path`: run the code in `fix_hint` first.
- A linked image that is missing, unreadable or not an image draws as a red cross and adds a `missing_image` warning to
  `render.preview` and `doc.export`.

## Clean SVG export

`doc.export` with `clean: true` (`svg` and `plain-svg`) writes a small SVG that renders the same: comments, `metadata`,
`sodipodi:`/`inkscape:` data, empty `defs` and groups, unreferenced ids, definitions nothing can refer to (unused gradients,
filters, clip paths, anything else idle in `defs`) and the root `version` go, and numbers are rounded to `precision`
decimals (default 3, 0 to 8; `d` stays drift-free). `title`, `desc`, `role` and `aria-*` stay. The result has `bytes` and
`bytes_before`.

- **A whole document** keeps every `<symbol>` and `<view>` with its id, and every id referenced by `url(#…)`, `href`,
  `<style>` selectors, `aria-labelledby`/`describedby` or SMIL timing, so other files can still use the symbols and views.
- **A crop** (`ids` with `id_only: true`) keeps only what the chosen elements reach through `href`, `url(#…)` (clip, mask,
  filter, marker, paint), ARIA and stylesheet declarations: other symbols, images in them, views and rules that can match
  nothing go, so do not use a crop as a symbol library (a sheet with at-rules is kept whole).
- `keep_ids: true` keeps every definition that has an id, for pages that style or script by id. A document with scripts,
  `[id…]` selectors or `@import` keeps all.
- **Left as written:** text, `style` attributes and CSS, `data:` URIs, anything it cannot parse, filter regions, and
  geometry drawn through a noise (`feTurbulence`) filter, which changes visibly when moved at all.
- **Precision** is in user units; scaled-up content gets extra decimals on its own. Rounding moves edges, so "renders the
  same" means to the eye. On 48 icons 24 units wide, against the uncleaned file at 512 px, edge alpha differed by up to
  26/255 at the default 3 and 41/255 at 2, which saved only 3% more. In large units 1 is often enough: on a 1200x1600
  illustration it saved 21% at an rmse of 0.55 (0: 4.7). Traced art already has two decimals, so 3 saves about 1%.
- **Stars, arcs and offsets** are written from their `d`. Inkscape regenerates them from `sodipodi:` parameters, so a `d`
  edited by hand on such a shape shows after cleaning, and the export warns `redrawn_shape`.

```sh
sumi --session ref-clean session.new --backend inkscape --width 24 --height 24
sumi --session ref-clean script - <<'EOF'
svg.el("title", {}).textContent = "Dot";
svg.el("circle", {cx: 12.000004, cy: 11.999996, r: 6.1234567, fill: "#1a1816"});
return true;
EOF
sumi --session ref-clean doc.export --path dot.svg --format plain-svg --clean --precision 2 --overwrite
grep -q 'r="6.12"' dot.svg
grep -q '<title' dot.svg
sumi --session ref-clean session.close
```

# Changelog

## 0.15.1

Close your 0.15.0 sessions before updating: 0.15.1 does not carry them on, and the installer refuses to switch while one runs or is parked.

### Fixed

- **`hyphenate` and soft hyphens use the font's own hyphen.** Where a font has no U+2010, such as Open Sans, the line now ends in its ordinary "-"
  instead of a hyphen from another font, and there is no `glyph_fallback` warning. Nor does the invisible soft hyphen itself cause one.
- **Wrapped text leaves no font of size 0 in a PDF.** Programs that check or draw the PDF no longer complain about it
  ("font matrix not invertible" in poppler). The picture and the copied words stay the same. An EPS with wrapped text, which
  Ghostscript could not draw at all, is fixed the same way.
- **`inkscape.path.stroke_to_path` is much more accurate in small drawings.** On an icon of 24 units the outline of a curved line was about
  0.1 units off, which showed when enlarged. Stroked arrowheads, texts and `<use>` are as before: turn texts and `<use>` into paths first
  (`inkscape.object.to_path`, `inkscape.action.run` with `object-unlink-clones`).
- **`short_of_bleed` no longer names a line with `cut: true`.** It advised extending it past the cut, which would ruin it.
- **`render.preview --icons` draws `currentColor` white on the dark half,** as a dark page would. It was black there. Icons with colours of their own stay as they are.
- **`sumi search` finds spot colours and cutting lines,** which are in `doc.export`. "translate" and "languages" lead to the place in the guide.
- **`inkscape.font.list` says in a `note` when it left out families,** how many there are and how to get them. By default it lists 40.
- **Colours in a GIF.** In an animation with soft edges or fades, large areas came out a little off, such as `#083954` for `#0b3954`.
  They keep their exact colour now, also with a small `colors`.
- **Text in a PDF.** With some fonts, such as Adwaita Sans, letters are lost when the text is searched or copied, though the page looks right.
  `doc.export` warns of it now (`pdf_letters`) and names the fonts.

## 0.15.0

Close your 0.14.0 sessions before updating: 0.15.0 does not carry them on, and the installer refuses to switch while one runs or is parked.

### Added

- **Hyphenation.** `hyphenate: "de"` in `svg.text` and `svg.wrap` splits long words at line ends, by the patterns TeX uses, for Danish, German,
  British and American English, Spanish, French, Italian, Dutch, Polish and Portuguese. `svg.hyphenate(text, "de")` gives the text with soft
  hyphens, for a text box in GIMP. Addresses stay whole, and so do words with a digit or soft hyphens of their own.
- **Helpers for charts.** `svg.ticks` finds round axis values and writes their labels, `svg.slice` gives the path of a piece of a pie or ring, and
  `svg.spread` moves labels apart. `references/svg.md` has a recipe for bars, stacked bars and lines.
- **Spot colours and cutting lines in a CMYK PDF:** `doc.export {cmyk: {spots: {"CutContour": {"color": "#ff00ff", "cut": true}}}}` prints
  everything in exactly that colour with an ink of that name. A cutting line overprints and is painted last, so nothing covers
  it. One that would get lost, as in a see-through group or a gradient, is refused with its ids. No print shop has tried such a file yet.

### Fixed

- **Text made into paths keeps its words in `aria-label` without the hyphens drawn at line ends.** They were read aloud inside the word.
- **Cancelling a command while Inkscape works, or an Inkscape that dies, no longer costs the undo history.** After a script stopped this way, what it had
  changed until then also stayed in the document, although the answer said that nothing did. Now the document is as it was before.

## 0.14.0

Close your 0.13.0 sessions before updating: 0.14.0 does not carry them on, and the installer refuses to switch while one runs or is parked.

### Added

- **`doc.export {path: "poster.psd"}` works in GIMP sessions too:** layers, groups and masks with opacity, blend mode and visibility, and guides. Texts and filters
  are pixels. Other programs blend see-through parts differently: a warning says how much of the picture that changes. Tried with Krita, ImageMagick and `psd-tools`.

### Fixed

- **`stroke_to_path` keeps the `class` of a shape without a fill,** so it still works for `opacity`, `transform` and animations.
  The outline keeps its own colour: no rule or animation for `fill` or `stroke` changes it. A `:hover` for `opacity` works unless a rule or
  `style` already gave the shape one.
- **`stroke_to_path` keeps a `currentColor` or `var()` that the shape inherits,** as in icons with `stroke="currentColor"` on the `<svg>`. The
  outline was black for good, without a warning.
- **`currentcolor` is drawn in any upper and lower case,** as CSS allows. Only `currentColor` was; anything else was missing without a warning.
- **A placed SVG whose `<svg>` is animated stays in its place when an `@media` such as `prefers-reduced-motion` stops the animation.** It jumped to the
  corner of the page while it ran. And `overflow: visible` in an `@media` that does not apply no longer keeps what sticks out.
- **`pdf_opacity` no longer warns of drawings without text, of `@keyframes`, or of an `@media` that does not apply.**
- **A wrong path in a script gets a hint about the path too:** in `fs`, in an `import` and as `root`. It said to run `doc.inspect`.

## 0.13.0

Close your 0.12.0 sessions before updating: 0.13.0 does not carry them on, and the installer refuses to switch while one runs or is parked.

### Fixed

- **An arrowhead keeps its look in `inkscape.path.stroke_to_path` when its shape has a class.** It took on the colours of the class.
  It still does where a rule reaches deeper into the marker, such as `marker g path`. One painted by a group or a rule is still refused.
- **`visibility: hidden` and `collapse` hide in every picture, PDF and PSD,** and the box stays as in a browser. A warning says where a `<use>` keeps
  something drawn, or a text with only some words hidden. What only an animation shows is missing without a `time`, as with `opacity: 0`. Still
  drawn: patterns, markers and symbols hidden only by a group around them, and what nested CSS rules hide. Not drawn, unlike in a browser: a filter
  that paints by itself, such as `<feFlood>`, on something hidden.
- **A marker made of several shapes is drawn whole in PDF, EPS and PS.** Only its first shape was there, without a warning. It
  still is, now with the warning `marker_shapes`, where rules of the document reach both `<g>` and `<a>`, such as `:not(.k) path`.
- **Markers and nested `<svg>` are cut off at their size, as in browsers, unless `overflow` is `visible` or `auto`.** Pictures showed all of them; a PDF cut a
  nested `<svg>` with `visible` and not one with `hidden`. `stroke_to_path` does not cut: what a marker hid of its arrowhead shows afterwards.
- **Pictures with `time` or `frames` know the `initial-value` of an `@property`.** A shape moved by such a variable stayed where it was.
- **A text with a shadow keeps its colour and strength when a rule selects by `[filter]`.** It could have the wrong colour or be too pale, also with
  `g[filter]`, or `g text` with a line break or tab in between.
- **An icon made with `ids` and `id_only` has the `opacity`, filter, clip, mask and blend mode of a rule on `svg` once.** With a percentage or
  `center` in the drawing it had them twice and came out too pale. In a PDF or EPS, a filter or mask still counts twice.
- **A PDF page too narrow for the picture that checks it opens, with the warning `import_not_checked`.** It was refused. The warning now says what
  to look at.
- **A turned PDF page with a trim box opens and is placed at its trim box, with its bleed.** It had a wrong size, and nothing checked it.
- **A PDF page with unequal margins above and below its trim box opens and is placed at that box.** It showed the wrong part of the page.
- **A text with a comment or CDATA keeps the spaces between its parts,** in pictures, PDF and PSD and when a command moves it, and a filter works once
  on its letters. Words ran together. They still do with `xml:space` on a part of a text; two spaces with only a comment between them can stay two.
- **`text_off_page` says "or its shadow or filter" in a drawing with filters.** It said the text ran past the page when only its shadow did.
- **`inkscape.action.run` refuses five actions that did nothing and reported success,** such as `text-put-on-path`, and says what to use instead.
- **A wrong file path gets a hint about the path,** in the commands that read a file. It said to run `doc.inspect`.
- **A script stopped by `timeout_ms` always answers `TIMEOUT`.** It said `SCRIPT_ERROR` if the time ran out inside a command.
- **`<style media="print">` no longer counts in pictures with `time` and in `stroke_to_path`,** nor do other media that do not apply. And
  `stroke_to_path` keeps the line whose colour comes from a rule in an `@media` with a condition, such as `(min-width: 1px)`. It was lost.

## 0.12.0

Close your 0.11.0 sessions before updating: 0.12.0 does not carry them on, and the installer refuses to switch while one runs or is parked.

### Added

- **`doc.export {path: "poster.psd"}` writes a PSD with layers from an Inkscape session:** layers and sublayers become layers and groups, with their
  names, opacity, blend modes and visibility. Everything is pixels, texts too; warnings name what a PSD cannot hold. `bleed` and `trim` put guide lines at the cut. Tried with GIMP, Krita, ImageMagick
  and `psd-tools`.
- **Barcodes (Inkscape sessions).** `svg.barcode({kind: "ean13", value: "400638133393", x: 10, y: 40})` in a script draws an EAN-13, UPC-A or EAN-8
  at its real size in mm, with the digits as live text, and adds or checks the check digit. Test a printed sample.
  `kind: "code128"` takes any ASCII text, for labels and part numbers.
- **Crop marks in a PDF (Inkscape sessions):** `doc.export {path: "card.pdf", bleed: 3, marks: true}`. Every page grows around the drawing and
  gets marks at its corners, 5 mm long and 3 mm from the trim, or outside the bleed if that is wider. With `cmyk` they print in every ink.
- **QR codes (Inkscape sessions).** `svg.qr("https://example.com", {x: 10, y: 10, width: 25})` draws one as a single outline, with the size of a
  module in mm in the answer and a warning where it may be hard to read.

### Fixed

- **`<feFlood>` is drawn with its `flood-color` and `flood-opacity` from `style` or a rule, and with an opacity in percent.** It came out
  black or opaque.
- **`stroke_to_path` keeps `data-…`, `aria-…`, `role`, `onclick` and the like,** on the group the shape becomes.
- **A shape without a stroke in a converted group keeps the attributes that a rule beats.**
- **PNG files over 32 MB from Inkscape can be read.** `image.stats`, `image.compare` and a JPG export called them "malformed".
- **`<feDiffuseLighting>` and `<feSpecularLighting>` are drawn with their `lighting-color` from `style` or a rule.** The light was white.
- **A command keeps the `style` of what it does not touch as it was written.** Its spaces went, and declarations could change places.
- **A PDF page with a `/UserUnit` opens and is placed at its real size,** with its bleed. It came out too small.
- **An `<ellipse>` with `rx` or `ry` in percent is drawn, measured and cut out at its size.** Commands that would get it wrong are refused.
- **`font-size: large` and the like are drawn and measured as in a browser,** not a quarter smaller. In the shorthand `font` they still are.
- **A filter works once on letters directly in a `<text>`, not twice,** in PNG and PDF. It still works twice where the CSS has a selector with `tspan`,
  `*`, `:`, `+` or `~`, or nested rules, or a comment in the text; a `<tspan>` around the letters helps there. The same goes for a text with
  `xml:space` on a part of it, `white-space: pre-line`, a line of Inkscape's between bare letters or a space written as `&#32;`.

Known limits:

- **`visibility: hidden` is drawn,** in PNG, PDF and PSD, without a warning, as in earlier versions. Use `display: none` instead.

## 0.11.0

Close your 0.10.1 sessions before updating: 0.11.0 does not carry them on, and the installer refuses to switch while one runs or is parked.

### Added

- **PDFs for print in CMYK (Inkscape sessions).** `doc.export {path: "card.pdf", bleed: 3, cmyk: {}}` writes a PDF/X-4 in printing inks.
  Give the profile and ink limit your printer names, `cmyk: {profile: "/work/printer.icc", max_ink: 280}`; without them it is coated paper
  (FOGRA39) with 300 %, up to 329 % where black prints over other inks. Black and grey text and areas print with black ink alone, and
  black text prints over what lies below it, so no white edges show. Text stays text. `bleed` is in user units: in a drawing in px, 3 mm
  are 11.34.
- **`render.preview {cmyk: {}}` shows how it will print,** in GIMP sessions too. In Inkscape sessions warnings name colours that
  ink cannot reach (`print_color_shift`), large black areas that may look washed out (`large_black_area`) and small text that may get
  coloured edges (`small_text_inks`).
- **Black from a CMYK PDF stays black.** A page opened from one had `#231f20` for black, which would print in four inks. Now it is `#000`,
  greys are true greys, and both print with black ink alone again. An RGB `#231f20` on such a page becomes black too.
  `print_colors_new` says on export when other inks differ from the original's.
- **`inkscape.place` takes a page of a PDF or `.ai`:** `{path: "ad.pdf", page: 2, x: 40, y: 40, width: 200}`, also in a script and as
  `svg.place`. It is imported as `session.open` would, at the size of the trimmed page and cut there; `bleed: true` keeps what lies
  outside and says in `bleed_box` how far it reaches.

Known limits of CMYK:

- No print shop has checked such a file yet, so ask yours for a proof.
- Only PDFs from Inkscape sessions can be CMYK. There are no spot colours and no print marks, and links are left out.
- Blend modes may print differently than the preview shows, and half-transparent colours a little.
- Grey photos print with four inks and may get a slight colour cast.
- Black from a PDF with its own colour profile inside may print in four inks. `print_colors_new` says so.

### Fixed

- **`align` and other commands keep stroke widths and dashes in `calc()`, `rem`, `vw` and the like,** and `stroke_to_path` takes the right width.
  If the command works a scale into the width, the new number stays. Of a value sumi cannot work out, such as `calc()` with mixed units, the text
  stays, but the stroke is not scaled along, and `stroke_to_path` still takes 1 px.
- **`stroke_to_path` keeps the look that comes from a rule.** The outlines got the stroke and the fill of the class once more. An arrowhead can still
  come out wrong then, and a shape without a stroke in a converted group loses attributes that a rule beats anyway, which changes nothing drawn.
- **A line with a coloured word comes from a PDF as one text,** with the word as a run, no longer as a text for each colour, also from Chrome
  and Ghostscript. A page from Word came as 106 pieces and is 58 texts now. The cells of a table stay apart.
- **A heading with a gradient comes from a PDF of sumi or Inkscape as one text** with one gradient, no longer letter by letter. Letters that have
  to stay apart, as in a heading that fades to clear, are named (`letters_apart`).
- **Opacity in percent is drawn.** `opacity`, `fill-opacity`, `stroke-opacity` and `stop-opacity` such as `50%` came out opaque in pictures and
  PDF, without a word. Drawings with them look different now. `align` and other commands also wrote `1` into the document for `fill-opacity` and
  `stroke-opacity`; now the text stays. Ungrouping passes on a group's opacity in percent, or width in `rem` and the like, as a number.

## 0.10.1

Close your 0.10.0 sessions before updating: 0.10.1 does not carry them on, and the installer refuses to switch while one runs or is parked.

### Fixed

- **A script whose time runs out during a large picture no longer costs the undo history (Inkscape sessions).** An export or preview ran on past
  `timeout_ms`, and 5 s later the session ended itself. Now Inkscape is stopped and only the script is lost.
- **A link with `é` or an apostrophe in its address no longer ruins the PDF.** Inkscape stopped in the middle of the file, which nothing could open.
- **`break_apart` keeps all attributes:** every piece takes `onclick`, `role`, `aria-label`, `data-…` and the others along.
- **Commands keep more of the look.** They still deleted declarations after a comment or with a space before the colon from `style`, and
  `align` left only `url(#f)` of the attribute `filter="url(#f) blur(1px)"`. `FILTER:` in capitals is drawn.
- **`stroke_to_path` no longer hangs when an arrowhead comes from a group or a rule.** It ran into its time limit; it is refused at once now, with
  the code that gives each element its own arrowhead.
- **Stroke widths and dashes in `calc()`, `rem`, `vw` and the like are drawn.** Drawings with them look different than in 0.10.0, which drew the
  stroke 1 px wide without a word. What sumi cannot work out, such as `calc()` with mixed units, gives a `css_size` warning.
  Commands such as `align` and `stroke_to_path` still lose such a value.

## 0.10.0

Close your 0.9.0 sessions before updating: 0.10.0 does not carry them on, and the installer refuses to switch while one runs or
is parked. Then replace the copy of the skill your agent uses.

Some drawings look different than before, because more of their CSS is drawn: see the entries under Fixed.

### Added

- **A page of a PDF can be opened and changed:** `session.open {path: "flyer.pdf", page: 2}` makes it an Inkscape document, also from an
  `.ai` saved with its PDF part. Texts whose font is there stay texts (give missing ones as `fonts`), others become shapes that keep their
  words in `aria-label`; the bleed is kept. Inkscape often loses parts of a PDF, so sumi compares the page with it and warns
  (`import_differs`) with a picture and the call that opens it looking right, `import: "exact"`, with all texts as shapes. The PDF itself is
  never written. Gradients in PDFs made by sumi, which Inkscape alone would lose, are kept. Colours become RGB; when the page uses CMYK or
  spot colours, a warning says so and names them (`print_colors_lost`). Letters that Inkscape would drop where a font draws several as one
  sign (`fexible` for `flexible`) are kept; where sumi cannot do that, `letters_lost` says so. Texts come as words with their
  spaces, one text for each block of lines, and `svg.runs` and `svg.text {replace}` work on them; an unclear gap keeps its text in two parts
  (`text_gap_unclear`). Passwords, forms and PostScript `.ai` files
  are not supported.

### Fixed

- **Gradients on text are right in PDF, EPS and PS.** A gradient in the usual units came out as its last colour alone, so a heading that faded to
  clear was missing; patterns were wrong and meshes gone. The text stays text.
- **`<feDropShadow>` and `drop-shadow()` are drawn.** An element with `<feDropShadow>` vanished from pictures and PDF, and with `drop-shadow()`
  the shadow was missing, both without a warning. Filter functions such as `blur()`, also beside `drop-shadow()`, are still not drawn, but
  `filter_not_drawn` now names them and gives a filter to use.
- **A space at the edge of a `<tspan>` is kept.** `<tspan>Two </tspan><tspan>parts</tspan>` came out as "Twoparts" in pictures, PDF, texts turned
  into paths, `svg.bbox` and an SVG opened in GIMP. Texts now have the spaces a browser shows; the document stays as written.
  Aligning, moving, turning or `action.run` took the space out of the document for good; now such a text keeps its source.
- **Geometry commands leave the region of filters alone.** Inkscape wrote its own `x`, `y`, `width` and `height` into every `<filter>` of the
  document, also far from what the command changed, so that a browser cut off `<feDropShadow>` and outlines in the saved file.
  A region in the drawing's own coordinates (`filterUnits="userSpaceOnUse"`) goes along with a moved shape; where only some of what has the
  filter moved, or it was copied or resized, a `filter_region` warning names the filter.
- **Commands no longer delete a `filter` such as `drop-shadow()` or `blur()` from `style`.** `align`, moves and conversions did, and also dropped
  `mask-image`, `backdrop-filter`, `mix-blend-mode: plus-lighter` and `opacity: 50%`; `break_apart` dropped `class`, `clip-path` and `mask`.
- **Path operations keep `filter`, markers and more.** `union`, `difference` and the others, and `break_apart`, dropped the attributes `filter`,
  `marker-start`, `marker-mid`, `marker-end`, `vector-effect`, `shape-rendering`, `visibility`, `display` and `clip-rule` of the shape.
- **Sizes set in CSS are drawn.** `rx`, `ry`, `x`, `y`, `width`, `height`, `cx`, `cy`, `r` and `d` in `style` or a rule (`rect {rx: 10px}`)
  were ignored without a warning in pictures, PDF, `svg.bbox` and an SVG opened in GIMP, so corners came out square.
  Lengths, percentages and simple `calc()` are worked out; for `max()`, `vw` or `rem` the attribute stays and `css_size` says so.
  `ry: 0` beside an `rx` attribute gives square corners.
- **Style rules that Inkscape does not read are drawn, so some drawings look different from 0.9.0.** Rules with `:not()`, `[class^="a"]`, in
  `@media` or `@supports`, with `calc(2px*3)` or after a nested rule were left out without a warning, `:nth-child()` met the wrong shape.
  Pictures, PDF and boxes now follow them; `css_rule` names rules sumi cannot read either. Geometry commands that need them are refused with code.
- **`@media print` counts in PDF, EPS and PS, `@media screen` in pictures and measurements.** Inkscape applied both everywhere,
  and `media` on a `<style>` not at all. Geometry commands and text turned into paths follow the screen too.
- **Icons keep their percentages, and `ids` with `id_only` takes several elements.** A child with `x="50%"` or `width="20%"` came out empty or too
  small in SVG, PDF, EPS and PS, without a warning; several `ids` failed with "not found".
- **Geometry commands no longer use the wrong size when CSS sets it.** A union, `to_path`, moving or aligning took the attribute, or
  nothing, where `width`, `x`, `r`, `d` or `rx` came from `style` or a rule. Where the result would be wrong they are refused now, with the code
  that writes the sizes into attributes; `align` with only rounded corners from CSS still works, for example.

## 0.9.0

Close your 0.8.1 sessions before updating: 0.9.0 does not carry them on, and the installer refuses to switch while one runs or
is parked. Then replace the copy of the skill your agent uses.

Some scripts and drawings give a different result than before: see the first three entries under Changed and
the last two under Fixed.

### Added

- **`svg.text` takes mixed styles in one text:** `svg.text(["Fresh ", {text: "bread", "font-weight": 800}, " daily"], {width: 300})`. Bold,
  coloured or larger words wrap with the rest, spaces beside them are kept, and lines with larger words get more room.
  `svg.wrap`, `svg.fit` and `svg.measure({runs: [...]})` take the same list, and `inkscape.text.measure` as `runs`.
- **A text can be changed later:** `svg.runs("#body")` reads a `<text>` as such a list, also one written by hand, and
  `svg.text(runs, {replace: "#body", width: 300})` sets it again in the same element. What a list cannot hold is refused by name.
- **Print warnings:** a PDF exported with `bleed` or `trim` (`bleed: 0` for print without bleed) warns of pictures that are too coarse at
  their printed size (`image_resolution`), of text less than 3 mm from the cut (`text_near_trim`) and of pictures and rectangles that end
  on the cut instead of running over it (`short_of_bleed`). Other exports answer as before.
- **`render.preview` takes `bleed` and `trim`:** it draws the cut as a dashed line and gives the same warnings before you export.
- **Inkscape sessions export JPG and WebP.** `doc.export {path: "post.jpg"}` works with `width`, `page`, `ids`, `background` and `margin` as for
  PNG. WebP keeps every pixel unless `lossless: false`, which suits photos and gradients. GIMP starts for each WebP, about a second.
- **`written_twice` warns when a script exports to one path twice** with `overwrite: true`, where only the last file is left.
- **`var()` is drawn.** Previews, PNG, PDF and the other pictures, `svg.bbox`, `svg.measure`, the text and font checks and an SVG opened
  in GIMP now use the value a browser would, with fallbacks, variables made of others, `calc()`, `@property` and `@media`. The document
  keeps the variable. `css_variable` now warns only of what cannot be worked out.

### Changed

- **Drawings with `transform` in `style` or a style sheet look different from before: as in a browser.** Pictures, PDF, `svg.bbox` and an SVG
  opened in GIMP ignored `transform`, `translate`, `rotate`, `scale` and `transform-origin` there. The document stays as written.
  `css_transform` warns where a browser shows something else. Geometry commands that would go wrong are refused with the code to run first.
  `doc.export` with `text_to_path` now keeps `transform`, `animation` and `cursor` of the text, and an SVG of `ids` with `id_only` keeps
  all CSS of an icon and places it as in the PNG.
- **`width` in `svg.text`, `svg.wrap` and `svg.fit` counts in the text's own units, before its `transform`,** as `x` and `font-size` do.
  Until now `transform: "scale(2)"` halved the width of the lines, and `rotate(90)` switched wrapping off. A script that doubled its
  `width` to make up for `scale(2)` has to pass the plain width now. `svg.measure` still gives the box after the transform.
- **A list of strings only is refused in `svg.text`, `svg.wrap` and `svg.fit`.** `svg.text(["one", "two"])` drew `one,two`. For lines, join
  them with `"\n"` into one string; for mixed styles, give a part as `{text: "two", fill: "red"}`.
- **A script that exports many single elements is about five times as fast.** 200 icon PNGs (`ids` with `id_only`) took 2.6 s and take 0.4 s.

### Fixed

- **A command that waits for a slow document is no longer reported as failed and then carried out.** When a new daemon took over 30 s to
  bring back a parked session, or one whose daemon had died, the command got `INTERNAL_ERROR`, "daemon stopped answering", and still ran
  once the document was there; repeating it did it twice. Now it waits and answers. Meanwhile `session.list` and `session.watch` show the
  session as running, not as died, and sumi stops the load if memory runs out. It also notices a shortage, or a session over
  `SUMI_MEMORY`, while many short commands follow each other; before, that could go unnoticed for as long as they did.
- **An export of single elements names only their texts in `missing_font` and `glyph_fallback`.** With `ids`, the warnings listed every text of
  the document with that font, 20 at most, and could leave out the exported one.
- **A PNG no longer keeps the `background` of an earlier export** under its fully transparent pixels: the same document gives the same file.
- **Geometry commands and `inkscape.action.run` no longer go wrong without a word where the result depends on a variable.** Inkscape took
  `stroke-width: var(--w)` for 1 and `font-size: var(--s)` for its default, so `align`, `stroke_to_path` or `to_path` on text gave
  wrong shapes and places. They are now refused before anything changes, and the answer has the code that writes the value first.
  Colours, and what does not matter for the command, such as `opacity` when aligning, still work.
- **`inkscape.place` no longer stops the animation of the drawing it places.** Since 0.7.0, words such as `2s` or `infinite` that the `animation`
  of both files used got the prefix of a name: `animation: spin icon-2s icon-infinite`. sumi showed such a drawing without its motion or
  with another timing, and browsers ignore the whole line. The same fault left `-webkit-animation` with the old name. Saved files keep
  this: take the prefix off times, numbers and keywords in `animation`, but not off a name that has `@keyframes`, or place the drawing again.

## 0.8.1

Save and close your 0.8.0 sessions before updating: 0.8.1 does not carry them on, and the installer refuses to switch while one runs or
is parked. The skill has not changed.

### Fixed

- **Inkscape documents with letters outside plain English no longer fail with `INTERNAL_ERROR (utf8 boundary)`.** In 0.8.0, a text such as
  "Straße am Übergang", "Extra jalapeño" or "Metro 北京南站" broke previews, PNG and PDF exports, `doc.inspect`, `inkscape.object.to_path` and
  `svg.text` with a `width`. It depended on the letters between `tr` and the next such character. Style sheets with a class such as `.größe`
  broke `inkscape.place` and previews with `time`, already in 0.7.0, and next to a modern colour other commands too. No document was damaged:
  opening, saving and recovering worked.

## 0.8.0

Close your 0.7.0 sessions before updating: 0.8.0 does not carry them on, and the installer refuses to switch while one runs or
is parked. Then replace the copy of the skill your agent uses.

If you used `inkscape.object.to_path` or `selection-` actions with 0.7.0 or earlier, check those files: see the first and the last entry under Fixed.

### Added

- **A font file can be used without installing it.** `font.add {path}`, or `fonts: [...]` with `session.new` and `session.open`, takes
  `.ttf`, `.otf` and `.woff2` files into one session, for GIMP and Inkscape. The answer says what to write as the font. It stays through
  undo, parking and crashes until `session.close`, and hides an installed font of the same name. Damaged files are refused.
- **An SVG can carry its font.** `doc.export` with `embed_fonts: true` puts the fonts of `font.add` that the text uses into the file, for
  browsers. The answer says how many bytes that adds, that Inkscape ignores them, and which font's maker forbids embedding. Saving or
  exporting a file that needs such a font without holding it warns once.
- **`inkscape.trace` traces a flat logo or icon in its colours.** `colors: "auto"` finds them, a number limits them and a list gives them.
  The answer is one group per colour with the fill, and in it one path per shape, so changing one `fill` recolours all of them.
  `background: "drop"` leaves out the colour around the drawing. The shapes overlap a little so that no gap shows between them.
  A gradient becomes bands, and the answer says so; a photo is refused. Without `colors` nothing changes.
- **Colours written the modern way are drawn.** Previews, PNG, PDF and the other pictures showed `rgba()`, `#rrggbbaa`, `transparent`,
  `rgb(69 123 157)`, `hsl(200 60% 50%)` and `oklch()` black, without a word. Now they look as in a browser, with their opacity. For a colour
  that still cannot be read there is a `color_not_read` warning, and for `var()` a `css_variable` warning.

### Fixed

- **Geometry commands and `inkscape.action.run` keep `var()`, variables and modern colours.** `inkscape.object.to_path` deleted a `fill` or
  `stroke` with one, and variables set on the element, so the shape turned black. `inkscape.path.stroke_to_path` left out a stroke with
  one and reported success. Now they come back as written, also on the paths a command makes of the element.
- **Geometry commands and `inkscape.action.run` no longer delete `transform` from `style`.** Inkscape drops it, and `translate`, `rotate`,
  `scale`, `animation`, `transition`, `cursor`, `pointer-events` and sizes such as `rx`, whenever it writes a `style` again, so
  `inkscape.object.to_path`, `align` or `selection-ungroup` moved shapes in browsers and reported success. Such a command is now refused
  before the document changes, and the answer has the code that says the same outside `style`.
- **`gimp.text.set` no longer reports success on text that has become pixels.** Scaling, transforming, filtering or painting on a text
  layer makes it pixels, and GIMP then ignores changes to its text. The command now refuses, leaves the layer as it is and gives the call
  that makes it text again, without those changes. If the font is missing, it points to `gimp.text.new`.
- **`gimp.pdb.run` runs `gimp-rasterizable-rasterize`, `gimp-rasterizable-restore` and `gimp-rasterizable-is-rasterized`,** which failed
  with `HOST_ERROR`.
- **An export cut off by a full disk no longer counts as a success.** When only the last bytes of a PNG, JPEG, WebP, TIFF or BMP did not
  fit, GIMP reported no error, and with `overwrite` the cut-off or empty file replaced the good one. Now the export fails, says that the disk
  is full, and the old file stays. `session.save` was not affected.
- **A document survives a GIMP that does not start again.** When `session.open` or `session.new` restarted GIMP (`reproducible`, or to make
  room beside a large document) and it died while starting, every later command answered `HOST_UNAVAILABLE` until the session was parked.
  Now the previous document and its named snapshots are loaded again, and the error says so.
- **`font: 800 46px "Open Sans"` no longer warns `missing_font` about a font that is there.** Weights as numbers, sizes as words, `/line-height`
  and `font: caption` are now read as CSS says. A missing font after a size such as `large` is now reported; it was not.
- **`selection-ungroup` and its like change the document.** Through `inkscape.action.run`, the `selection-` actions (ungroup, group, raise,
  lower, top, bottom, hide, lock and others) reported success, but the change stayed in Inkscape and was missing from the document. It
  could then appear with a later command. `selection-link` is now refused, because it crashes Inkscape.

## 0.7.0

Close your 0.6.2 sessions before updating: 0.7.0 does not carry them on, and the installer refuses to switch while one runs or
is parked. Then replace the copy of the skill your agent uses.

`doc.export` with both `width` and `height` now fits a drawing of another shape instead of stretching it: see Changed.

### Added

- **`inkscape.place` puts a logo or icon into a document, and it looks as it does alone.** The SVG becomes one group, at a position and
  size, and stays editable. Ids, classes, gradients and animations with names the document also uses are renamed, and the document's
  style rules no longer repaint it. The answer lists the new names and what had to change. In a script it is `svg.place`.
- **CSS animations can be seen.** `render.preview` and `post.preview` on an Inkscape document take `time: 0.4` for one moment, and
  `frames: 8` or `times: [...]` for a strip with the time above each frame. Colours, opacity, line drawing, moving, turning and scaling are
  shown with their easing as a browser shows them; `warnings` names what is not, such as `<animate>`, and what to write instead.
- **CSS animations export as GIF and WebP.** `doc.export` from an Inkscape document takes `animate: true`, with `fps`, `duration` and `loop`.
  An endless animation becomes a loop without a jump; one that ends plays once and stays on its last picture. The answer says how long
  each frame really lasts. What cannot be shown is refused by name.
- **A drawing can be judged as an icon before it is exported.** `render.preview` and `post.preview` on an Inkscape document take
  `icons: true` or `icons: [16, 32]`: each size enlarged pixel by pixel and at its own size, on light and on dark. The answer names the
  straight edges that fall between pixels and so look blurred. `pixel_grid: 16` lays the pixels of a 16 px icon over the sharp drawing, and
  `grid: true` shows lines in document units with their numbers.
- **`snapshot.list` shows the size on disk,** `disk_bytes`, for each snapshot and for all together.
- **Icons in all their sizes from one call.** `doc.export {path: "icon-{size}.png", sizes: [16, 32, 180, 512]}` writes one PNG per size,
  and a path ending in `.ico` one file with 16, 32 and 48 px or the `sizes` given. `margin: 0.1` leaves that share free on each side.
  All sizes are drawn before any file is put in place. It works in Inkscape and GIMP sessions.
- **`background` in GIMP exports** puts a colour behind the picture, as it already did in Inkscape sessions.

### Changed

- **`doc.export` with both `width` and `height` no longer stretches.** A drawing of another shape is fitted and centred, the room around it
  is transparent or `background` (white in GIMP's JPEG and BMP), and `warnings` says so as `fitted`. To stretch a GIMP image on purpose,
  use `gimp.image.scale`.

### Fixed

- **Text whose font is not installed no longer turns into another font without a word.** `gimp.text.set` and `gimp.image.convert` refuse
  and name the font, unless `font` chooses another; animated exports and `gimp.pixels.read` and `histogram` keep the text as it looks.
- **Long dashes go around corners.** Inkscape lost pieces of a dash that ran over a corner, and ignored `pathLength`. Previews and PNG
  exports now show the whole dash. PDF, EPS and PS exports still have the fault.
- **An SVG placed with `fit` is sharp.** `gimp.layer.from_file` with `fit: "contain"` or `"cover"` drew the file at its own size and
  then enlarged the pixels, so a 24 px icon on a 600 px canvas was blurred. It is now drawn at the size it ends up with, as is a PDF
  with one page. Size and position are as before. EPS, PS and WMF files, PDFs with several pages and layers wider or higher than GIMP's
  SVG loader draws are still scaled.
- **GIMP text that its box cuts off is reported.** "Summer sale starts on Friday" could become "Summer" without a word. `gimp.text.new`,
  `gimp.text.set`, previews and exports now warn `text_overflow`, as Inkscape sessions do, and name the box that has room for all of it.
  `fail_on: ["text_overflow"]` rolls such a round back.
- **Named snapshots survive a crash.** They were only in memory until the session parked: when GIMP or sumi died, all of them were
  gone, and replacing one with `overwrite` could cost the old one and the new one. Now each is in a file on disk before `snapshot.save` answers, and
  a replaced one goes only once the new one is kept. That takes no longer for most saves; one inside a script, or in GIMP right after an
  edit, writes the document first: about 0.1 s for 30 MB, 0.5 to 0.8 s for 215 MB, more while the disk is busy.
- **A full disk no longer loses a snapshot silently.** Snapshots that did not fit while a session parked were gone. Now `snapshot.save`
  fails when it is asked, says that the disk is full, and what was there before stays.
- **A script that fails no longer costs the snapshots it replaced or deleted.** They are back, whether it threw, was cancelled or died.
- **A snapshot saved in the middle of an Inkscape script holds what the script has done so far.** It held the document as it was before
  the script.
- **Errors say that the disk is full** instead of "os error 28".

## 0.6.2

Close your 0.6.1 sessions before updating: 0.6.2 does not carry them on, and the installer refuses to switch while one runs or
is parked. Then replace the copy of the skill your agent uses.

### Fixed

- **A damaged named snapshot is refused instead of coming back with parts missing.** After a session had parked, GIMP loaded such a
  file with layers missing, and nothing was said. Now the next command and `snapshot.restore` say that it is damaged and name the
  file, the document stays as it is, and `snapshot.list` shows `problem: "damaged"`.
- **A named snapshot that merely did not load is no longer lost.** It was dropped from the list, and deleting or replacing another one
  deleted its file. When the document itself did not load at first, all of them were. Now they are kept, and
  `snapshot.restore` tries again.
- **`session.close`, `new` and `open` keep the files of snapshots that are damaged or did not load,** and name them in
  `unrestored_snapshots`. Only `snapshot.delete`, or `snapshot.save` with `overwrite`, removes them.
- **Closing an Inkscape session no longer takes 2 seconds.** sumi asked Inkscape to end in a way it does not hear, waited 2 s and
  then stopped it. Inkscape now ends by itself within milliseconds, also in `session.stop_all`, on SIGTERM, when an idle session
  parks and when GIMP takes over a session.

### Changed

- **`sumi search` finds the command for what you want to do, near the top.** "round corners", "resize image", "pick a color",
  "text on a path" and "screenshot" missed it or buried it. Every command now has the words people use for its job, also those of other
  programs ("eyedropper", "lasso", "pathfinder"). Words count whole and without their endings, filler such as "on" and "a" not at all,
  and a command's name most. An answer shows at most 8 commands instead of 20, only those not far behind the best, and says how many
  more there are. The same goes for `sumi_describe {query}` over MCP; `ext.list {query}` ignores filler and
  endings too.
- **Clearer help texts.** `help` and `describe` say what more commands are for, such as `gimp.layer.set` and `gimp.draw.clone`, and
  `script.run` has an example for text on a path. The guide and the skill now say that replacing a named snapshot
  (`snapshot.save` with `overwrite`) gives up the old one at once.

## 0.6.1

Close your 0.6.0 sessions before updating: 0.6.1 does not carry them on, and the installer refuses to switch while one runs or
is parked. Then replace the copy of the skill your agent uses.

### Fixed

- **A damaged recovery file no longer blocks the session.** Every command failed until `session.open`, `new` or `close`. Now the
  next command says how many rounds are lost and where the file is kept, the document goes back to the saved or blank one, and
  work goes on. An intact file that GIMP or Inkscape cannot load, for example for lack of memory, is still kept and tried again;
  the error now says what the program answered and how to go on without it.
- **Damage in the middle of a recovery file is noticed.** GIMP loaded such a file with layers missing, and nothing was said.
- **A crash on a full disk no longer costs the last GIMP rounds.** The file that held them was deleted, and the document went back
  to the saved or blank one. Now it goes back to the last checkpoint, and the answer names the file with the missing rounds.
- **A cancel that answers `cancelled: true` ends that round, and only that one.** The round could land all the same, or the cancel
  could hit the next one. One that comes too late now says why in `reason`.
- **A cancelled MCP call that has not begun does not run.** It ran all the same while its session was starting or while it waited
  behind another round. `session.cancel` with the `id` of a waiting request now takes it out of the queue.
- **A stopped round says what is lost.** When a cancel had to stop GIMP, or earlier rounds were lost, the answer still said the
  document was as before. Now it says which round the document is back at and how many are lost.
- **A cancelled or failed `doc.export`, `render.preview` or `image.compare` puts your files back.** The new file could stay, and with
  `overwrite` the old one was lost.
- **A cancelled `session.save` or `session.close` no longer leaves the session marked as saved or closed,** and `session.close` no
  longer reports a finished `session.save` as failed. `snapshot.undo` cannot be cancelled once it has begun.
- **`structuredClone` copies arrays with large gaps** (`a[70000] = 1`, or `new Array(n)` for more than 65,536 elements). The copy came
  out empty, without an error. Named properties of an array, such as `index` and `groups` of a `match` result, are copied too.

### Changed

- **The skill has a page on JavaScript**, `references/javascript.md`: what scripts cannot do or do differently from Node, what to
  write instead, and the limits.
- **Some damaged PNGs are read instead of refused** by `image.stats`, `image.compare` and `inkscape.trace`: a pixel whose colour is
  missing from the file's palette counts as opaque black, and extra data after the picture's own is ignored.
- **Exporting a very large PDF can fail** with `HOST_ERROR` when sumi has to set its page boxes, date or page sizes: one with a list
  or dictionary of more than 1,048,576 entries.

## 0.6.0

Close your 0.5.0 sessions before updating: 0.6.0 does not carry them on, and the installer refuses to switch while one runs or
is parked. Then replace the copy of the skill your agent uses.

### New

- **Extensions.** `sumi ext.install PATH` installs a package of JavaScript operations (a directory or `.tar.gz`) after showing what
  it is and asking on the terminal; agents find, read about and run the operations with `ext.list`, `ext.describe` and `ext.run`.
  An operation may do only what it declares, you granted and its caller may do. See [docs/extensions.md](docs/extensions.md).
- **Editable GIMP filters.** `gimp.filter.add` puts a GEGL filter on a layer or group without touching its pixels;
  `gimp.filter.stack`, `set`, `move`, `delete` and `merge` list, change, reorder, remove and merge filters later. Undo,
  snapshots, `.xcf` files and recovery keep them, and `doc.inspect` shows them. Seven ops with a second input and five
  that GIMP draws differently each time can only be merged, with `gimp.filter.apply`, which works as before.
- **Path effects.** `inkscape.effect.add` puts one of 15 live Inkscape path effects on an object: rounded corners, offset,
  roughen, tapered strokes, a pattern along a path, mirrored and rotated copies and more. `list`, `stack`, `set`, `delete` and
  `flatten` find, show, change and remove them or make them permanent. The original stays in the file, and Inkscape opens it
  with the effects.
- **Rounds on small documents are faster**, as sumi forces its own records to disk once the session is quiet, and every 10 s while it
  is not, instead of in every round. On large ones you will hardly notice. A power cut can cost the rounds since then, and in GIMP
  those since its last checkpoint.

### Fixed

- **A fault inside sumi costs the round, the undo history and the named snapshots, not the session.** The call answers
  `INTERNAL_ERROR` with what went wrong (`details.fault`, `details.at`), files and document are as before the round, and the next
  call runs. Earlier rounds are kept, on large GIMP documents too, unless GIMP is gone or stuck as well; then
  `details.lost_rounds` counts them. Over MCP each tool call runs in a process of its own, so a fault there costs that call only.
- **A finished `session.save` survives a power cut.** It returns only once the file is on disk. If that fails, the call fails and the
  session stays unsaved.
- A crash no longer brings an undone round back or counts it as lost, and a GIMP checkpoint that a power cut left cut short no
  longer comes back with layers missing and nothing said.
- **Scripts got some values wrong without an error.** `normalize` gives all four Unicode forms (it returned its string unchanged);
  `structuredClone` copies what a getter returns, not a tiny number; `Array.fromAsync` collects async generators and async
  iterables (it gave `[]`); `Buffer.from`, `fill` and `alloc` read objects as Node does, with its `TypeError` for one that holds no
  bytes; `for await` and `yield*` over a sync generator that does a lot of work no longer give `undefined`.

## 0.5.0

sumi is now written in [Blood](https://github.com/anomalyco/blood), and scripts run in Psychoscript instead of QuickJS.
Commands, parameters, results and the `doc` DOM are the same as in 0.4.1 except where listed below.

### Platforms

- 0.5.0 runs on Linux; 0.4.1 is the last version for macOS and Windows until further notice.
- x86_64 with glibc 2.36 or newer, on a CPU with AVX2 (x86-64-v3: Intel Haswell, AMD Excavator and later).
- CPUs without AVX2 are no longer supported. **0.4.1 is the last version for them**:
  `curl -fsSL https://raw.githubusercontent.com/andresperezl/sumi/v0.4.1/install.sh | sh -s -- --version 0.4.1`.

### Upgrading from 0.4.1

- Close your 0.4.1 sessions first: 0.5.0 cannot carry on a 0.4.1 document or checkpoint. The installer refuses to
  switch while a session of another version runs or is parked, and lists each with the command that closes it
  (`sumi --session NAME session.close`). On a CPU without AVX2 it names 0.4.1 instead.
- A 0.4.1 daemon still running is named, not used: commands to it answer `INVALID_STATE` with `details.daemon_build`;
  `session.close` and `session.stop_all` still end it.

### What agents meet

- **Scripts.** Engine messages are worded differently and stacks differ: read `error.code`, `details.line` and
  `details.cause.code`, never the stack text. A failed script exits 1 whatever failed inside it (0.4.1 used the cause's status). The engine's own limits
  (arrays of more items than a sixteenth of the heap, 33554432 at 512 MiB, strings past about 16 million characters, 10000 pending promises) are a
  `SCRIPT_ERROR` with a `RangeError`, not `RESOURCE_LIMIT`: write longer output in parts. `max_heap_mb`
  counts what the script holds; what it drops is collected during the run. `eval` and `Function` of strings are not
  available, built-in globals cannot be reassigned, and a named import a module does not export is `undefined`.
- **Speed.** Most work is faster: a round on a large Inkscape document takes 89 ms (0.4.1: 382 ms), and 20,000
  `svg.el` paths 636 ms (0.4.1: 1,242 ms). Building many small script objects is about 1.5 times slower, though more
  of them fit in a 512 MiB heap (5.6 million, 0.4.1 3.7 million). A tiny GIMP round costs about 8 ms more. Build bulk
  content with the `svg.*` helpers or as text.
- **Limits follow the machine.** Without `max_heap_mb` a script's heap is an eighth of the free memory, at least 512 MiB
  (0.4.1: 512 MiB everywhere), and the longest array follows the heap. A round, an export or an `fs.write` needs a
  sixteenth of the disk free, at most 1 GiB (0.4.1: 1 GiB everywhere). `session.info` and `sumi doctor` say the default
  heap and where it comes from.
- **Rounds can be cancelled.** `sumi --session NAME session.cancel` (MCP tool `session_cancel`) cancels the running
  round from another shell or agent and keeps the session; idle, it answers `{cancelled: false}`. `session.close`,
  `session.stop_all` and SIGTERM cancel a running round instead of waiting for it, and MCP `notifications/cancelled`
  cancels the call's round. The round answers `CANCELLED` and is rolled back,
  files included. **Interrupting an MCP call now undoes it**: a `script_run` stopped by the user's interrupt, or timed out
  by the client, is rolled back and never lands, where 0.4.1 finished it and its change appeared seconds later. A round
  is real only once its call has answered. A client that goes away without cancelling (a killed `sumi`) does not cancel:
  the round finishes and lands. A round still running 5 s after it was told to stop, or 5 s past its `timeout_ms`, ends its daemon:
  the call gets the memory guard's `RESOURCE_LIMIT` or the script's `TIMEOUT` when one of those ended it, otherwise
  `HOST_CRASHED` with `details.reason` `daemon`; the next command brings the document back without it.
- **`died` means the daemon ended on its own**, in `session.list` and `session.watch` alike: the list says `died` for a
  killed daemon (0.4.1 said `stopped`), and the watch says `closed` for a session sumi stopped that can still resume
  (0.4.1 said `died`). `recoverable` says whether the document comes back.
- **A session answers during a round.** `session.ping` answers at once, with `busy: {cmd, ms}` while a round runs;
  other commands wait for the round. MCP tool calls to different sessions run at the same time.
- **Helpers.** A stop ends `fc-list`, `fc-match` and potrace without stopping Inkscape, and the version checks of
  Inkscape and potrace when a session starts have 10 s to answer (0.4.1: no limit). A trace the memory guard stops answers as any guard-stopped Inkscape step does.
- **Inkscape documents.** An edit that would leave unreadable XML (a prefix without its namespace) is refused: declare the
  namespace on the root first. A DOCTYPE may declare only plain entities. A file reference that cannot be decoded exactly
  is refused: write `%25` for a literal `%`. Every CSS colour name works as an export background. Clean SVG export may
  write numbers with an exponent.
- **Sets of sessions can be kept apart.** `SUMI_SESSION_BASE` names the directory where sessions register to share memory
  and keep their short socket links; sessions with different bases do not see each other. The default is unchanged. It
  has to be an existing private directory with an absolute path of at most 65 bytes. A command on a session that is not
  running no longer leaves a link behind in `sumi-sock`.
- **Numbers.** A whole number prints as `16`, never `16.0`. `image.compare` resizes with another filter, so figures for
  pictures of different sizes differ slightly.
- **Command line.** A value that starts with `-` can be passed as it is; `--` ends the options.
- **image.compare** refuses inputs of more than a third of the pixel limit with `RESOURCE_LIMIT` and a hint, before
  decoding them: its side-by-side picture is three times as large.
- **Watching** costs the agent less: the quiet before a picture follows the median of the agent's recent rounds and is
  at most 60 s.

Every difference from 0.4.1, with the reason for it, is in [blood/sumi/DIFFERENCES.md](https://github.com/andresperezl/sumi/blob/v0.5.0/blood/sumi/DIFFERENCES.md) and
[blood/svgdom/DIFFERENCES.md](https://github.com/andresperezl/sumi/blob/v0.5.0/blood/svgdom/DIFFERENCES.md).

# Inkscape documents: differences from sumi 0.4.1

Each is chosen; the corpus compared it with 0.4.1 (`blood/conform/expected/` records at the `v0.5.0` tag name the entry or section).

## doc (0.4.1: linkedom)

The tree is held by the daemon (`src/dom.blood`); scripts get handles into it (`js/dom2.js`, selectors in
`js/sel.js`, `style` and `classList` in `js/style.js`). `members.tsv` lists the members kept and where each is
used. The texts below are generated from `texts.json`, as are the errors and the skill's copy.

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
- `documentElement.namespaceURI` is the SVG namespace (0.4.1 said XHTML), and `getAttributeNS` resolves prefixes such as `inkscape:` (0.4.1 returned null).
- `createElement(...).className` is `''` (0.4.1: `null`).
- `el.style.x = v` works for the SVG style properties (fill, stroke, opacity, strokeWidth, fontSize, transform, display, …); any other name goes through `el.style.setProperty(name, value)`.
- Element objects are handles: the same element is the same object within a run, and properties a script sets on one do not survive into the next run.
- A `<!DOCTYPE …>`, with the line break before it, and processing instructions such as `<?xml-stylesheet …?>` are kept as written (0.4.1 wrote a doctype with a public identifier as `<!DOCTYPE >`, mangled one with an internal subset, and dropped processing instructions).
- Within one run, sumi keeps the trees replaced by `inkscape.*` commands only up to a size limit (about 200 000 nodes in total; for small documents, every one). Reading through a handle whose tree is gone throws: stale element: it belongs to a document that later inkscape.* commands in this run replaced, and that tree is no longer kept; look the element up again after the command, e.g. svg.byId(id) (as an `Error`, not a `SumiError`).
- `doc` is one object for the whole run and is always the current document, also after an `inkscape.*` command or `snapshot.restore` replaced it (0.4.1 gave `doc` a new object then, so a copy kept in a variable went stale).
- A command that replaces the document while `doc` has edits not yet written stops the run with: snapshot.restore replaced the document while doc had edits not yet written, so they would be lost and the run was stopped; call snapshot.restore before editing doc, or edit after it.
- `svg.wrap` and `svg.text` with `width` break lines by Unicode's line-breaking rules (UAX #14, strict). Thai, Lao, Khmer and Burmese have no spaces between words, and sumi breaks them only at spaces and zero-width spaces (0.4.1 found word boundaries with ICU's language models): insert U+200B (`'\u200B'`) where a line may break.
- Nesting is limited to 500 levels, as when a document is opened: an `appendChild` or `insertBefore` that would nest elements deeper throws at once (0.4.1 refused the whole round when it was committed, as PERMISSION_DENIED).
- Opening a file that is not well-formed XML, or whose root is not `<svg>`, fails with VALIDATION_ERROR as in 0.4.1, in sumi's own words: the line and column, what is wrong there, and how to fix it.
- Listing an object's members (`Object.getOwnPropertyNames`, `for…in`, walking its prototypes) does not give linkedom's list, in members, order or prototype: an element is a handle whose members are the ones documented here, and a listing also shows sumi's own read-only `_` names. linkedom's extras outside the DOM are gone: `classList` is a token list, not a `Set` (no `union`, `difference` or `clear`), and `style` is not a `Map` (no `get`, `set`, `entries` or `size`; use `getPropertyValue`, `setProperty` and `cssText`). Use members by name; do not discover them by listing.

Inkscape commands and rounds that differ from 0.4.1:

- A round whose edits leave text that is not well-formed XML (most often a prefixed name such as `sodipodi:namedview` whose `xmlns:` is not declared) fails with VALIDATION_ERROR and names the line, the column and the fault; 0.4.1 refused it as PERMISSION_DENIED ("document cannot be verified"). Now: declare the namespace on the root first (`svg.root.setAttribute('xmlns:sodipodi', 'http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd')`), or use unprefixed names.
- `doc.export` `background` accepts all 148 CSS named colours in any letter case (0.4.1 knew 25 and refused the rest as VALIDATION_ERROR). An alpha given in `#rgba`, `#rrggbbaa` or `rgba()` is kept to 1/255, so `rgba(0,0,0,0.5)` is opacity 0.502 rather than 0.5. Now: any CSS colour name; nothing else changes.
- With `clean`, a value whose shortest form is written with an exponent comes out that way: `width="1e-5"` and `1.235e-5` in a transform rather than `0.00001` and `0.00001235`. It is the same number and renders the same. Now: nothing different; a reader of the file must accept SVG's exponent form, as every SVG reader does.
- Attribute values that sumi writes (styles it moves, ids, `transform` and text attributes it sets) carry tab, LF and CR as `&#9;`, `&#10;` and `&#13;`; 0.4.1 wrote them raw, so a reader turned them into spaces. A clean export also writes `>` and `'` in attribute values as `&gt;` and `&apos;`. Now: nothing different.
- Warnings that name characters (missing glyphs, colour emoji) take whole grapheme clusters (Unicode UAX #29): an Indic syllable or a Hangul syllable written in jamo is named as one cluster, where 0.4.1 named its characters one by one. Emoji, keycaps and flags are named as before. Now: nothing different.
<!-- svgdom:texts end -->

## Inkscape backend

### Edits that leave unreadable XML

What changed: A round whose edits leave text that is not well-formed XML (most often a prefixed name such as `sodipodi:namedview` whose `xmlns:` is not declared) fails with VALIDATION_ERROR and names the line, the column and the fault; 0.4.1 refused it as PERMISSION_DENIED ("document cannot be verified").

Why: Nothing is forbidden there: the document is malformed, and the error should say where and how to fix it.

What an agent writes now: declare the namespace on the root first (`svg.root.setAttribute('xmlns:sodipodi', 'http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd')`), or use unprefixed names.

### Every CSS colour name works as an export background

What changed: `doc.export` `background` accepts all 148 CSS named colours in any letter case (0.4.1 knew 25 and refused the rest as VALIDATION_ERROR). An alpha given in `#rgba`, `#rrggbbaa` or `rgba()` is kept to 1/255, so `rgba(0,0,0,0.5)` is opacity 0.502 rather than 0.5.

Why: sumi uses Blood's colour package rather than a list of its own.

What an agent writes now: any CSS colour name; nothing else changes.

### Clean SVG export may write numbers with an exponent

What changed: With `clean`, a value whose shortest form is written with an exponent comes out that way: `width="1e-5"` and `1.235e-5` in a transform rather than `0.00001` and `0.00001235`. It is the same number and renders the same.

Why: sumi prints numbers with Blood's shortest-text formatter rather than its own.

What an agent writes now: nothing different; a reader of the file must accept SVG's exponent form, as every SVG reader does.

### Tabs, line breaks and carriage returns in attribute values are written as character references

What changed: Attribute values that sumi writes (styles it moves, ids, `transform` and text attributes it sets) carry tab, LF and CR as `&#9;`, `&#10;` and `&#13;`; 0.4.1 wrote them raw, so a reader turned them into spaces. A clean export also writes `>` and `'` in attribute values as `&gt;` and `&apos;`.

Why: Raw whitespace in an attribute does not survive reading; the reference keeps the value as it was set. sumi uses Blood's XML escaper.

What an agent writes now: nothing different.

### Text warnings group characters by grapheme cluster

What changed: Warnings that name characters (missing glyphs, colour emoji) take whole grapheme clusters (Unicode UAX #29): an Indic syllable or a Hangul syllable written in jamo is named as one cluster, where 0.4.1 named its characters one by one. Emoji, keycaps and flags are named as before.

Why: sumi uses Blood's grapheme segmentation rather than its own emoji rules.

What an agent writes now: nothing different.

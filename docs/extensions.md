# Extensions

An extension adds operations to sumi: JavaScript that agents call like a command, with JSON in and JSON out. You install it; an
agent can only find, read about and run what you installed.

## Install and manage

<!-- no-check -->
```sh
sumi ext.install ./badges                      # a directory or a .tar.gz; shows what it is and may do, then asks
sumi ext.install badges.tar.gz --grant document   # grant only some of what it asks for
sumi ext.list                                  # what is installed
sumi ext.describe example.badges badge         # one operation: usage, input, example
sumi ext.grant example.badges document,files_read   # replace what it may do (asks); `none` takes everything away
sumi ext.disable example.badges                # and ext.enable, ext.remove
sumi ext.verify                                # are the files still the ones you installed?
```

`ext.install` and `ext.grant` ask on the terminal and have no flag to skip that, so run them yourself. Installing a package of the same id
replaces it. Extensions live in `~/.sumi/extensions` and belong to you, not to a project.

| Permission | Allows |
|---|---|
| none | compute, read the open document and the package's own files |
| `document` | change the open document |
| `files_read` | read files under the `root` its caller has |
| `files_write` | write files there, exports and saving included |

An operation never gets more than its caller: a script without `root` has no files to give it. There is no network, no processes and no
native code, as for scripts. Installing is still trusting somebody's code with your document: an extension with `document` can change all of it (`snapshot.undo` takes the round back).

## Use

<!-- no-check -->
```sh
sumi --session poster ext.run example.badges badge --input '{"text": "OPEN", "x": 200, "y": 200}' --json '{"post":{"preview":{}}}'
```

In a script, inside its round:

<!-- no-check -->
```js
const {result} = sumi.ext.run({id: "example.badges", op: "badge", input: {text: "OPEN", x: 200, y: 200}});
svg.byId(result.id).setAttribute("opacity", "0.9");
```

The operation shares the round but not the variables: only JSON passes. In Inkscape look elements up again afterwards, as after any command
that changes the document. To share functions between your own scripts use `module_paths` and `import`; that needs no extension.

## Write one

A directory with `sumi.ext.json`, the modules it names, and any other files under `data/`:

```json
{
  "schema": "sumi.extension/1",
  "id": "example.badges",
  "version": "1.0.0",
  "summary": "Round badges with a line of text.",
  "keywords": ["badge", "label"],
  "operations": {
    "badge": {
      "entry": "badge.js#badge",
      "program": "inkscape",
      "effects": ["document"],
      "usage": "Draws a badge at x, y and returns the id of its group.",
      "input": {
        "type": "object",
        "properties": {"text": {"type": "string"}, "x": {"type": "number", "default": 100}, "y": {"type": "number", "default": 100}},
        "required": ["text"],
        "additionalProperties": false
      },
      "example": {"text": "OPEN", "x": 200, "y": 200}
    }
  }
}
```

<!-- no-check -->
```js
// badge.js
import { ring } from './ring.js';          // files of the package only, starting with ./ or ../
export function badge(input) {             // may be async
  const g = svg.el('g', {});
  ring(g, input);
  return { id: g.id };                     // JSON
}
```

<!-- no-check -->
```js
// ring.js
export function ring(g, { text, x, y }) {
  svg.el('circle', { cx: x, cy: y, r: 60, fill: 'none', stroke: '#222', 'stroke-width': 4 }, g);
  svg.text(text, { x, y, 'text-anchor': 'middle', 'font-size': 14 }, g);
}
```

- The operation has the globals of a script (`sumi`, `gimp` or `doc` and `svg`, `fs`, `console`) and `pkg`: `pkg.read('data/words.txt')`,
  `pkg.read_bytes('data/logo.png')`.
- `id`: dotted lowercase parts. `program`: `inkscape`, `gimp` or `any`. `effects`: what that operation needs, `[]` for none.
- `input` is checked before your code runs, and defaults are filled in. Schemas use `type`, `properties`, `required`, `additionalProperties`,
  `items`, `enum`, `minimum`, `maximum`, `minItems`, `maxItems`, `default` and `description`; anything else is refused at install, as is an
  `example` that does not fit.
- A package has at most 16 MiB in 1,000 plain files. A file no operation imports has to be under `data/`, a README too.
- `import(name)` with a computed name is not seen at install: import every module by its written name.

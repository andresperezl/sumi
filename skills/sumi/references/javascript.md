# JavaScript in `script.run`

Scripts run in a small engine inside sumi, not in Node or a browser. Modern syntax works: classes, `async`, top-level
`await`, generators, destructuring, `?.`, `??=`, template literals, modules under `--root`. This page is what does not,
worst first. How `doc` differs from a browser's DOM is in `svg.md`.

<!-- check-session: js -->
```sh
sumi --session js session.new --backend inkscape --width 200 --height 100
```

## Different without an error

Nothing warns you about these; the answer is just another one.

- **`sort()` without a comparator is numeric for numbers:** `[10, 9, 1].sort()` is `[1, 9, 10]`. One string, `null` or
  boolean among them makes it compare text again: `[1, 10, "9"]`. Always pass a comparator.
- **Dates have no time zone and no locale.** `toLocaleString`, `toLocaleDateString` and `toLocaleTimeString` give en-US
  text in UTC whatever locale, `timeZone` or format you pass; local getters (`getHours`) and `new Date(2020, 0, 1)` are UTC
  too. Add the offset and read `getUTC*`.
- **Date text other than ISO 8601 or an HTTP date is an invalid date:** `Date.parse("Jan 5, 2020")` and
  `Date.parse("2020-1-5")` are `NaN`.
- **Numbers are not grouped or rounded for a locale:** `(1234567.891).toLocaleString("en-US")` is `1234567.891`. Use
  `toFixed` and a `replace`.
- **`localeCompare` knows only ASCII order** and ignores its options: accented letters come after `z`, `"a10"` before
  `"a9"`, and `sensitivity: "base"` still tells `a` from `A`. Compare a key you make yourself.
- **`Object.values`, `Object.entries` and `Object.assign` fail on an array with a gap of a thousand items or more** (`a[70000] = x`
  in a short array). The first two return `undefined` instead of a list; `Object.assign` from one copies nothing, and into a new
  object returns `undefined`. Go through `Object.keys(a)`, or drop the gaps with `a.filter(() => true)`; `{...a}` works.
- **`using` never disposes.** Close things in `finally`.
- **Set operations in a `v` regex do not work:** `/[\p{L}--[a-z]]/v` and `/[[a-z]&&[aeiou]]/v` do not match what they
  should. Use a lookahead with `u`: `/(?![a-z])\p{L}/u`.
- **`{__proto__: p}` makes an ordinary key** called `__proto__`. Use `Object.create(p)`.
- **A rejected promise nobody awaits is lost,** and the round commits. `await` every promise.
- **A named import the module does not export is `undefined`.** Check the name.
- **`toUpperCase` leaves `ß` and ligatures as they are.**
- **An object as an array index, start or count reads as `0`** in `at`, `slice`, `splice`, `with`, `fill`, `indexOf` and
  `includes`, also when it has a `valueOf`. Pass `Number(x)`. `String.fromCharCode(x)` needs the same.
- **Do not change a collection while a built-in walks it.** `Array.from(a, f)` stops at the length `a` had at the start;
  `sort` keeps an array its comparator shortened; `URLSearchParams` and `Headers` walk a copy; `Object.entries`,
  `Object.values`, `Object.assign` and `{...o}` still list a key that a getter has just deleted.
- **`Buffer.fill(text, encoding)` ignores the encoding** unless you pass all four arguments: `fill("61", 0, 3, "hex")`.
  It clamps an offset out of range, and `fill("")` changes nothing. `write(x)` takes any object as its text.
- **Rare:** `JSON.parse(x)` returns an object unparsed: pass `String(x)`. `Reflect.get(o, key, receiver)` ignores the
  receiver. `new Map(entries)` and `new Set(values)` do not call a replaced `set` or `add`. `structuredClone` of an error
  ignores a `name` or `message` set later.

```js
const names = ["Zoë", "adam", "Émile"];
const key = s => s.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
names.sort((a, b) => (key(a) < key(b) ? -1 : key(a) > key(b) ? 1 : 0));

const tokyo = new Date(Date.UTC(2020, 0, 1, 20) + 9 * 3600e3);
const day = [tokyo.getUTCFullYear(), tokyo.getUTCMonth() + 1, tokyo.getUTCDate()].join("-");

const price = (1234567.891).toFixed(2).replace(/\B(?=(\d{3})+(?!\d))/g, ",");

const sparse = [];
sparse[70000] = "x";
const pairs = Object.keys(sparse).map(k => [k, sparse[k]]);
return {names, day, price, pairs};
```

## Refused with an error

| You write | Write instead |
|---|---|
| an object that contains itself: `a.self = a`, or `child.parent = p` with `p.kids.push(child)` (`… contains a circular value`) | an id in place of the back reference, or a `Map` from child to parent |
| `#private` fields and methods, `static { … }` | ordinary fields, `static x = 1` |
| `new.target`, `import.meta`, `with`, decorators | do without |
| `new f()` where `f` is a function, `f.prototype`, `x instanceof f` | a `class` |
| `Object.setPrototypeOf` | a class, or `Object.create(p)` |
| `"text" + f` where `f` is a function | `String(f)` |
| `class X extends Map`, or any built-in but `Error` and its kinds; `extends null` | a class that holds a `Map` in a field |
| `new String(x)`, `new Number(x)`, `new Boolean(x)`, `Object("text")` | `String(x)`, `Number(x)`, `Boolean(x)` |
| `Symbol("name")`, `Symbol.for("name")` | a string key, or a `Map` keyed by the object |
| `sort()` of plain objects, Maps, Sets or functions without a comparator | `sort((a, b) => a.n - b.n)` |
| `eval`, `new Function(…)` | a function written in the script |
| `JSON = {}` (a built-in global), an undeclared variable | a variable of your own. A method can be replaced for one run (`Math.floor = f`) |
| `Object.defineProperty(array, i, {get})` | a plain object, or the value |
| `new TextDecoder("latin1")` or any encoding but UTF-8 | `Buffer.from(bytes).toString("latin1")`, `"utf16le"` |
| two groups with one name in a regex, `\p{RGI_Emoji}` | two names; `\p{Emoji}` |
| `import` of a package, `node:fs` or a `.json` file | your own `.js` under `--root`; `JSON.parse(fs.read("data.json"))` |
| `String.fromCodePoint(x)`, `buffer.writeIntBE(x, …)` with an object | `Number(x)` |
| `Date.prototype.toJSON.call(x)` with something that is no date | `x.toISOString()` |

```js
// A tree without back references: parents by id.
const nodes = new Map();
const add = (id, parent) => {
  nodes.set(id, {id, parent, kids: []});
  if (parent) nodes.get(parent).kids.push(id);
};
add("root", null);
add("leaf", "root");
return nodes.get(nodes.get("leaf").parent).kids;
```

## Missing

`typeof` gives `"undefined"` for these. sumi's own names are all `Object.getOwnPropertyNames(globalThis)` lists.

| Missing | Instead |
|---|---|
| `setTimeout`, `setInterval`, `fetch`, `process` | nothing waits and nothing reaches the network; `require` loads only your own modules |
| `Proxy` | a function, or a getter |
| `WeakRef`, `FinalizationRegistry` | a `Map` or `WeakMap` |
| `Intl`, `Temporal` | format it yourself, as above |
| `DisposableStack`, `AsyncDisposableStack`, `SuppressedError` | `try` and `finally` |
| `SharedArrayBuffer`, `Atomics`, `WebAssembly` | one script, one thread |
| `escape`, `unescape` | `encodeURIComponent`, `decodeURIComponent` |
| `DOMException`, `AbortController`, `Blob`, `XMLSerializer` | `Error`; `Uint8Array`; `el.outerHTML` |

Of the well-known symbols only `Symbol.iterator`, `asyncIterator`, `toPrimitive` and `toStringTag` exist. An object with a
`Symbol.replace` or `Symbol.split` method is therefore read as its text, and `{[Symbol.split]: f}` has a key called
`undefined`.

## Available

`Buffer`, `URL`, `URLSearchParams`, `Headers`, `structuredClone`, `crypto.getRandomValues`, `crypto.randomUUID`,
`TextEncoder`, `atob`, `btoa`, `queueMicrotask` and `performance.now` work as in Node, but for the lines above. So do
`Object.groupBy`, the `Set` operations (`union`, …), iterator helpers, `Array.fromAsync`, `Promise.withResolvers` and
`RegExp.escape`.

## Limits and errors

| Limit | What you get |
|---|---|
| 16,777,216 characters in a string, also from `join` and `JSON.stringify` | `RangeError: Invalid string length`: write big output in parts |
| 33,554,432 items in an array (more with a heap over 512 MiB) | `RangeError: Invalid array length` |
| 10,000 pending promises, or items in one `Promise.all` | `RangeError`: await in a loop |
| calls nested about 10,000 deep | `RangeError: Maximum call stack size exceeded` |
| a regex that backtracks too much | `RangeError: Regular expression match limit exceeded.` |
| the heap (`max_heap_mb`), or a result over 16,777,216 characters of JSON | `RESOURCE_LIMIT`; `catch` does not see it |
| `timeout_ms` | `TIMEOUT`; `catch` does not see it |

- A `RangeError` from this table means "too big", not a mistake in your logic.
- What you `return` is turned into JSON: a `Map` or `Set` becomes `{}`, `NaN` and `undefined` in a list become `null`, a
  function becomes `null`, and a BigInt or an element is an error. Return `[...map]`, `String(n)`, `el.id`.
- A failed command throws a `SumiError` with `code`, `message`, `fix_hint` and `details`. Uncaught, the script fails with
  `SCRIPT_ERROR` and exit status 1; `details.cause.code` is the command's code and `details.line` the line. Do not read
  the stack or match an engine message word for word.

```js
try {
  inkscape.object.to_path({ids: ["nope"]});
} catch (e) {
  return [e.code, e.message];
}
```

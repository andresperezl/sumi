# sumi 0.5.0 (Blood): differences from sumi 0.4.1

Each difference was chosen. The corpus compared it with 0.4.1: a rule is a directive in `blood/conform/ignore/`, changed
content a record in `blood/conform/expected/`, both as they are at the `v0.5.0` tag; each names its section here. The `script/rooting/` cases are compared
with Node's answers instead (`blood/conform/rooting/reference/`), and sumi's answers where they differ are in
`blood/conform/rooting/expected/`.

## CLI and MCP

### Version

What changed: the Blood build is `sumi 0.5.0`: `sumi --version`, the `--help` header, MCP `serverInfo.version` and the
`build` sessions record.

Why: it is a new build, with the differences listed here.

What an agent writes now: nothing different.

Corpus note: expected records for `texts__help` and each MCP case's `initialize`.

### Numbers

What changed: a whole number prints as `16`, never `16.0` (`"resolution": 72`, `"mean_alpha": 255`, schema
`"minimum": 1`), on the CLI, in MCP results and in `session.watch` lines. Other numbers print exactly as the daemon
computed them; 0.4.1 re-read them through serde_json's fast float parser, which could move the last digit
(`98.52179999999973` came out as `…71`).

Why: one number form is easier to read and to compare, and a re-read that changes a value has no use.

What an agent writes now: nothing different; JSON readers see the same values. Do not depend on a last digit.

Corpus note: `@ numbers 1e-12` in `d3-differences.txt` (numbers agree to 1e-12 relative), and an expected record for
the MCP text block that repeats `session_new`'s result as a string.

### Exit status of a failed script

What changed: a script whose uncaught host call failed exits 1, the status of `SCRIPT_ERROR`, as every other script
error does. 0.4.1 exited with the cause's status (4 for `PERMISSION_DENIED`, 3 for `NOT_FOUND`, …).

Why: the exit status said "the command failed" in a way that depended on what failed inside the script; the error
itself says both (`code` and `details.cause.code`).

What an agent writes now: read `error.details.cause.code` for the code of the command that failed inside the script;
`sumi guide Errors` and `sumi describe --errors` say so.

Corpus note: `@ script-error-exit 1` (a changed exit is accepted only for a `SCRIPT_ERROR` with a cause, and only as 1).

### The card names an unsaved document

What changed: `session_card` reports `"document": "untitled 16×16"` for a document that has no file yet (made by
`session.new`), from the size of its newest change. 0.4.1 said `null`. A document with a file is still named by its
file name; a closed session has none.

Why: the card showed a blank where the person watching expects to see what is being drawn.

What an agent writes now: nothing; `session_card` is the card's own tool and hidden from the model.

Corpus note: `expected/mcp__tools__session_card.json`.

### `session_history` over MCP takes `session`

What changed: the `session_history` tool reads the session from its `session` argument, as every other tool does;
0.4.1 used only the server's `--session` and refused `session` as an unknown parameter. With neither, the error says to
pass `{"session": "name"}`.

Why: a server started without `--session` could not read any session's history.

What an agent writes now: `session_history {"session": "s", "limit": 10}`.

Corpus note: none needed (the corpus case relies on the server's `--session`, which still works).

### Attachments are re-encoded by another encoder

What changed: image blocks attached to MCP results (`script_run` previews, `render_preview`, the card's pictures) are
encoded by the Blood imaging library: the same type and size as 0.4.1's, other bytes.

Why: a different encoder; byte identity carries nothing an agent can use.

What an agent writes now: nothing different.

Corpus note: conform compares image blocks as pictures (mimeType, width and height, a valid file of that type).

### MCP tool calls run at once

What changed: 0.4.1 ran an MCP client's messages one at a time, in order (only `session_card` polls had threads of
their own). `sumi mcp` now runs one tool call per core at once (at least 8, at most 64), plus `session_card` polls on a worker of their own, and
answers each when it finishes, so answers can come in another order than the calls; their JSON-RPC ids say which is
which. Calls stay in order within a session: a call naming a session (or the server's default) starts only when the
session's previous call has been answered. Calls to different sessions overlap; calls that need no session
(`sumi_describe`, `session_list`) never wait.
`initialize`, `tools/list` and `resources/*` are answered at once. Two clients that both start a session's daemon
start one: the spawn lock decides and the other connects to it.

Why: an agent that drives several sessions no longer waits for one session's round before another's starts, and a
card's poll never waits behind a round.

What an agent writes now: nothing different; calls sent back to back to one session run in the order sent. A client
must match answers by id, as MCP requires.

Corpus note: none (the corpus sends one call at a time, which gets the same answers as before);
`blood/sumi/tests/mcp_concurrency.py` checks it.

### notifications/cancelled cancels the round

What changed: 0.4.1 ignored `notifications/cancelled`: the round ran on, committed, and showed up seconds after the
call was given up. Now the server asks the session's daemon to cancel that call's round
(`session.cancel`) and sends no answer to the call, as MCP asks. The round is rolled back; a call that still waits its turn or
whose daemon is still starting does not run. One that has already committed is kept. Clients send
the notification when their user interrupts a turn (OpenCode's interrupt does) and when they time out a long call, so
both now roll the round back.

Why: a client that gives up on a long round frees its session instead of leaving the round to run out, and a call
nobody waits for any more does not change the document behind the agent's back.

What an agent writes now: a round's result is real only once its call has answered. After an interrupt or a timed-out
call, do not assume the round happened: `session_info` `round` says whether it did (the skill's MCP reference, "After a
disconnect"). Give long calls a client timeout longer than their `timeout_ms`.

Corpus note: none (it needs two messages in flight); `blood/sumi/tests/mcp_concurrency.py` checks that the cancelled
call gets no answer.

### JSON errors are worded by std.json

What changed: a `--json` that is not JSON, and an MCP line that is not JSON, are described by Blood's `std.json`
instead of in serde_json's words: `expected a string, found the end of the text at line 1 column 2` where 0.4.1 said
`EOF while parsing an object at line 1 column 1`. The MCP answer is `parse error: ` and the same description.

Why: Blood's library parses JSON; sumi no longer keeps a second parser to copy serde_json's messages.

What an agent writes now: nothing different; the message still says what was expected, what was found and where.

Corpus note: expected records for `inkscape-cmd__cli__bad-json` and `mcp__errors`.

### JSON-RPC messages are checked by pkg/jsonrpc

What changed: `sumi mcp` reads messages with Blood's `pkg/jsonrpc`, which holds them to JSON-RPC 2.0: a request needs
`"jsonrpc": "2.0"`, a string or integer id (a fractional id is answered with id null) and params that are an object or
array. 0.4.1 answered such requests; now they get `-32600 Invalid Request`, with a message that says what a request
needs. Answers put `id` after `result` or `error`.

Why: Blood's library implements JSON-RPC; sumi no longer keeps its own message handling.

What an agent writes now: nothing different; MCP clients send valid JSON-RPC.

Corpus note: `mcp/jsonrpc-checks` (corpus `51-blood-library.json`) with an expected record.

### Suggestions count a swapped pair of letters as one edit

What changed: "Did you mean" for an unknown command uses `std.text.damerau_levenshtein`, so `gimp.layre.new` is one
edit from `gimp.layer.new`, not two. The suggestions can differ from 0.4.1's for such names.

Why: Blood's library has the distance; sumi no longer keeps its own.

What an agent writes now: nothing different.

Corpus note: `commands/unknown-transposed` answers as 0.4.1 did (the same suggestions), so no record is needed.

### Command lines are read by std.cli

What changed: `sumi <command> ...` is parsed by Blood's `std.cli`, with one spec built per command from its
parameters, `--json` and the global options. Lines 0.4.1 took mean the same, with these exceptions:
- a value may start with `-`: `--code --x` passes `--x` as the code; 0.4.1 read `--code` as `true` and refused `--x`;
- a parameter that is not boolean needs a value: `--name` at the end says `--name needs a value`; 0.4.1 sent `true`
  and the schema check refused it;
- `--` ends the options: `sumi search -- --layer` searches for `--layer`;
- `-h` is the same as `--help`;
- another word starting with `-` and a letter (`-x`) is an unknown option, not a positional word.

Why: Blood's library parses command lines; sumi keeps only the mapping from its registry and its own error wording.

What an agent writes now: the same lines. A value that starts with `-` can be passed as it is, and `--` before
words that look like options.

Corpus note: `cli/*` cases in `51-blood-library.json`; expected records for the five that changed.

### A DOCTYPE may declare only plain entities

What changed: the internal subset of a DOCTYPE may hold only comments and `<!ENTITY name "text">` declarations
whose text has no `<`, `&` or `%`; their references are read as that text wherever they appear. Any other
declaration (`<!ATTLIST>`, `<!ELEMENT>`, `<!NOTATION>`, parameter entities, external entities) refuses the document
with PERMISSION_DENIED, naming the declaration. An external DTD is allowed only as the W3C's SVG DTD, as in 0.4.1.
0.4.1 refused the same documents, with its XML parser's words (`document cannot be verified: invalid name token at
1:49` for an `<!ATTLIST>`).

Why: what a declaration can do to the document (an attribute default can add an `href` to every element, an entity
can add markup) is only certain for plain text. Illustrator's namespace entities (`<!ENTITY ns_svg "...">`) are
plain text and open.

What an agent writes now: nothing different; remove other declarations from the DOCTYPE, or the DOCTYPE itself.

Corpus note: `refs/doctype-attlist` (corpus `52-refs.json`) with an expected record.

### References that cannot be decoded exactly are refused

What changed: a reference with a malformed `%`-escape (`a%zz.png`), and a `data:` URI whose base64 does not decode
(`data:image/png;base64,iVBO*Rw0...`), are refused with PERMISSION_DENIED (`reference with a malformed %-escape`,
`data: URI whose base64 does not decode cannot be verified`). 0.4.1 decoded them leniently, kept the round and
warned that the image is missing or not an image. Line breaks and spaces inside base64 are still fine.

Why: Blood's library decodes exactly; a reference read one way by the check and another by Inkscape could reach a
file the check did not see.

What an agent writes now: `%25` for a literal `%` in a file reference, and base64 from an encoder.

Corpus note: `refs/malformed-percent-escape` and `refs/base64-that-does-not-decode` with expected records;
`refs/base64-with-line-breaks` answers as 0.4.1 did.

### Texts describe this build

What changed: `sumi guide` and the skill say scripts run in Psychoscript; 0.4.1's texts said QuickJS. The guide and the
`describe --errors` text are kept in `blood/sumi/texts/` and embedded by `gen_texts.py`.

Why: the texts must describe the program that prints them.

What an agent writes now: nothing different; the sandbox's rules are the same.

Corpus note: expected records for the guide's and `describe --errors`' text cases.

## Scripts and sessions (daemon side)

Corpus note for this section: each case named below has its 0.5.0 record in `blood/conform/expected/`, which the
compare puts in place of 0.4.1's; stack texts are compared by kind only (`d1-script.txt`).

### Engine messages and stacks

What changed: scripts run in Psychoscript, not QuickJS. Messages are worded by the engine (`ReferenceError: Unknown
identifier 'x'.`, `TypeError: Object assignment result contains a circular value.`, BigInt and syntax errors say how
to fix them); `details.stack` frames differ; `details.line` is given in more cases (module and import errors too).

Why: another engine; its messages say what to do, which QuickJS's did not.

What an agent writes now: read `error.code`, `details.line` and `details.cause.code`; never parse the stack text.

Corpus note: `~` lines for `details.stack` and `details.line` in `d1-script.txt` (kind only); the message cases, and
the cases whose one difference is a `details.line` 0.4.1 did not give, in `expected/`.

### Most work is faster; building large arrays is slower; a tiny GIMP round costs about 8 ms more

What changed: release builds, with 0.4.1's default limits (`timeout_ms` 60 s, `max_heap_mb` 512), on one machine:

- Ordinary rounds: on a large Inkscape document a round takes 88.9 ms (median) where 0.4.1 took 381.6 ms, 4.3 times
  faster. On a small GIMP document it takes 37.0 ms where 0.4.1 took 29.3 ms, about 8 ms more (not the heap
  accounting).
- Building in the document: 20,000 `svg.el` paths take 636 ms where 0.4.1 took 1,242 ms.
- Small script objects (`a.push({i})`): 800,000 take 315 ms where 0.4.1 took 205 ms, about 1.5 times slower. In a
  512 MiB heap a script reaches 5.6 million of them in 2.1 s before the heap limit stops it; 0.4.1 stopped at 3.7
  million in 0.78 s, also on the heap limit.
- Numbers (`a.push(i * 1.5)`): an array reaches 33.5 million in 4.2 s and stops on the engine's array length limit
  (33,554,432, a sixteenth of the 512 MiB heap), not the heap limit; 0.4.1 stopped at 26.9 million in 1.4 s on the heap limit. More fit, but they are
  built about 2.5 times more slowly.
- Garbage is collected during a run, under the heap limit. Making and dropping 5 million objects takes 0.83 s and
  peaks at 129 MB; 200 temporary 1 MB strings take 0.55 s and 172 MB; `JSON.stringify` of a 1 KB object 100,000 times
  takes 0.29 s and 282 MB (0.4.1: 0.95 s and 127 MB).

Why: Psychoscript, and the daemon around it, are written in Blood. They are faster at most of a round and slower at
allocating many small objects.

What an agent writes now: nothing for typical rounds. For bulk work, build in the document with the `svg.*` helpers,
or as text, rather than millions of script objects.

Corpus note: none (timings). The figures are the team's measurements of release builds of both on one machine.

### The engine's limits answer first

What changed: a 65 MiB string, an array of more items than a sixteenth of the heap (33554432 at 512 MiB, never fewer), 10000 pending promises or a regex past the
engine's match limit end the run with `SCRIPT_ERROR` (`RangeError`) where 0.4.1 answered `RESOURCE_LIMIT` or `TIMEOUT`.
So does a string past about 16 million characters, by `+`, `+=`, `concat` or `join`, where 0.4.1 ran into its heap limit,
and `JSON.stringify` of a value whose text would pass that length (a structure that shares its parts can stand for far
more text than the heap holds), where 0.4.1 ran until its deadline. A result that would pass that length as JSON ends
the run with `RESOURCE_LIMIT` ("the script's result is too large to send"), within a fraction of a second, where
0.4.1 answered `RESOURCE_LIMIT` at the heap limit or `TIMEOUT` at the deadline.

Why: Psychoscript refuses such values when they are made, before sumi's heap limit or deadline is reached.

What an agent writes now: write text past the string limit in parts; process big data in pieces; treat these
`RangeError`s as "too big", not as a bug in the logic.

Corpus note: `allocation_bomb_is_resource_limit_and_engine_reusable` 3, 6, 7; `built_ins_that_never_come_up_for_air_end_in_time_too`
7, 8, 9; `expensive_builtins_are_interruptible` 4; `timeout_inside_async_job_and_promise_chains` 3;
`params_global_and_result_size_limit` 3 (each with its `-after` case); `built_ins_that_never_come_up_for_air_end_in_time_too`
1, 2, 5 and `a_result_too_large_for_the_heap_says_so` 1 (Psychoscript patch 0004).

### The heap limit counts live data

What changed: `max_heap_mb` bounds what the script holds; what it drops is collected during the run when the heap
nears the limit, so a run that 0.4.1 stopped at 16 MiB for building and dropping arrays may finish. The memory
guard bounds what is not collected yet. What the script holds is sized differently: at 16 MiB
`new Array(n).fill(1.5)` stops past about 1,016,000 elements where 0.4.1 went to 688,000, and `fill(0).map(...)` past
about 508,000 (0.4.1: 295,000).

Why: how Psychoscript accounts its heap (patches 0003, 0006 and 0011).

What an agent writes now: nothing different.

Corpus note: `heap_limit_is_per_run` 1 and 2 stop at 16 MiB as in 0.4.1. Temporary data under the default limit
(`script/limits/five_million_temporary_objects`, `two_hundred_temporary_1mb_strings`,
`json_stringify_of_a_1kb_object_100k_times`, `join_200_byte_chunks_to_8mb` and the others of corpus 13) answers as in
0.4.1.

### The default heap follows the memory there is

What changed: without `max_heap_mb` a script's heap is an eighth of the memory the guard sees free when the round
starts, at least 512 MiB (0.4.1: 512 MiB on every machine), so `describe script.run` and the MCP schema give no fixed
default. `session.info` and `sumi doctor` say the figure (`memory.script_heap_bytes`, and in `session.info`
`memory.script_heap_is`, where it came from); a heap-limit error under a heap sumi chose says it in
`details.heap_bytes` and `details.heap_from`.

Why: sumi adapts to the resources it has (DESIGN.md "Bounds follow the machine"); 512 MiB is 3% of a 16 GB machine and
0.2% of a 256 GB one.

What an agent writes now: nothing different; pass `max_heap_mb` for a heap that is the same everywhere.

Corpus note: `session.info` and `doctor` cases differ by the two fields; `describe script.run`, `tools/list` and
`help script.run` by the default.

### The disk reserve follows the disk

What changed: a round, an export or an `fs.write` needs a sixteenth of the volume free, at most 1 GiB, where 0.4.1 needed
1 GiB on every disk.

Why: on a volume under 16 GiB a fixed 1 GiB is a large share, and on one under 1 GiB sumi could start nothing.

What an agent writes now: nothing different; `SUMI_DISK_RESERVE` still sets it.

### Built-ins are fixed, dynamic code is not available

What changed: assigning to a built-in global (`JSON = {}`) is a `TypeError`; `new Function(…)` and `eval` of strings
are not available. Prototypes of built-ins (`TextEncoder.prototype`) can be changed within a run; every run starts
from fresh built-ins either way. `require` exists (`typeof require` is `function`).

Why: Psychoscript compiles scripts ahead and resolves built-ins at compile time.

What an agent writes now: write functions inline; keep own state in own variables.

Corpus note: `user_globals_do_not_leak_between_runs_and_builtins_are_restored` 1; `dynamic_code_has_no_extra_power` 1;
`text_encoding_everywhere_and_dom_parser_with_the_dom` 1; `ambient_globals_are_absent` 1.

### Proxy, WeakRef, Symbol.for and other built-ins of 0.4.1 are not available

What changed: these globals of 0.4.1 do not exist: `typeof` gives `"undefined"` and using one is a `ReferenceError`.

| Global | 0.4.1 | 0.5.0 |
|---|---|---|
| `Proxy` | a function | absent |
| `WeakRef`, `FinalizationRegistry` | functions | absent |
| `SharedArrayBuffer`, `Atomics` | a function, an object | absent |
| `DisposableStack`, `AsyncDisposableStack`, `SuppressedError` | functions | absent |
| `DOMException`, `InternalError` | functions | absent |
| `escape`, `unescape` | functions | absent |

`Symbol.for` and `Symbol.keyFor` are `undefined` (calling one is `TypeError: Symbol.for is not a function.`).
`Object.getOwnPropertyNames(globalThis)` is `[]`, so code cannot list the globals; test one with `typeof`.

`Symbol.hasInstance`, `Symbol.isConcatSpreadable`, `Symbol.match`, `Symbol.matchAll`, `Symbol.replace`,
`Symbol.search`, `Symbol.split`, `Symbol.species` and `Symbol.unscopables` are `undefined`, so the hooks they name are
not consulted:
- a computed key made from one (`{[Symbol.split]: f}`) is a property named `"undefined"`;
- `replace`, `replaceAll`, `split`, `search`, `match` and `matchAll` treat such an object as text (its `toString`),
  not as a matcher;
- `instanceof` an object with a `Symbol.hasInstance` method is a `TypeError`;
- `concat` does not spread array-likes;
- `Array` and `Promise` cannot be extended at all ("Constructs the engine refuses"), so there is no subclass for
  `Symbol.species` to name.

`Intl` and `AsyncIterator` do not exist either. `Reflect`, `Iterator`, `queueMicrotask`, `Symbol.iterator`,
`Symbol.asyncIterator`, `Symbol.toPrimitive` and `Symbol.toStringTag` do.

Why: Psychoscript does not implement them.

What an agent writes now: call functions where a Proxy trap or a matcher object would run; use a `Map` keyed by the
object instead of a `WeakRef`, and a `Map` of names instead of `Symbol.for`; `try`/`finally` instead of
`DisposableStack`; `encodeURIComponent` instead of `escape`; check types with `typeof` or a method of your own instead
of `Symbol.hasInstance`.

Corpus note: the `script/rooting/` cases marked `absent` in `blood/conform/rooting/entries.json` have their 0.5.0
records in `blood/conform/rooting/expected/`.

### Constructs the engine refuses

What changed: these run on 0.4.1 and throw on 0.5.0, with a message that names the way out.

| Construct | 0.5.0 throws | Write instead |
|---|---|---|
| `new String(x)`, `new Number(x)`, `new Boolean(x)`, `Object(primitive)` | `TypeError: new String(...) is not supported; call String(...) without new instead.` (`Object(number) wrapper objects are not supported; …`) | the primitive: `String(x)`, `Number(x)` |
| `Symbol()` or `Symbol('name')` | `TypeError: Symbol is not callable; only Symbol.asyncIterator, Symbol.iterator, Symbol.toPrimitive and Symbol.toStringTag are available.` | a string key, or a `Map` keyed by the object |
| `class X extends Map` (any built-in but `Error` and its kinds: `Array`, `Set`, `Promise`, `Date`, `RegExp`, typed arrays, `Object`), `extends null` | `TypeError: Extending the built-in Map is not supported. Only classes and Error types can be extended.` | a class that holds a `Map` in a field and forwards to it |
| `Object.defineProperty(array, i, {get})` | `TypeError: Accessor properties are not supported on array elements; store the value or use a plain object.` | store the value, or use a plain object |
| `new f()` where `f` is a function, not a class, bound or not | `TypeError: The called value is not a constructor: only classes can be constructed with new. …` | a `class`, or a function that returns an object |
| `class C { static { … } }` | `SyntaxError: Class static blocks are not supported. Assign static fields instead.` | static fields, or code after the class |
| `Date.prototype.toJSON.call(notADate)` | `TypeError: Date.prototype.toJSON called on incompatible receiver.` | call its `toISOString()` |
| `String.fromCodePoint(obj)` with an object whose `valueOf` gives a code point | `RangeError: Arguments contain a value that is out of range of code points` | `String.fromCodePoint(Number(obj))` |

Why: Psychoscript does not implement them.

What an agent writes now: the right-hand column.

Corpus note: `script/rooting/` cases that use these constructs have their 0.5.0 records in
`blood/conform/rooting/expected/`.

### Values the engine reads wrongly

What changed: these give a wrong answer, most without an error, all in rare code.

Faults, which Psychoscript's other engines do not have:
- `Object.entries`, `Object.values`, `Object.assign` and object spread still list a key that a getter earlier in the
  same call deleted, with `undefined` for its value.
- `Math.log1p(2)` is `1.0986122886681098`, one unit in the last place above the correctly rounded value.
- `Array.from(array, mapper)` stops at the length the array had when it started, though the mapper adds to it.
- `sort` with a comparator that shortens the array keeps the shorter array; the standard writes every element back.
- `Buffer`'s `write(obj)` writes the object's text, where Node throws `TypeError`. Pass `String(x)`.
- `Buffer.fill(string, encoding)` and `fill(string, offset, encoding)` ignore the encoding: `fill('61', 'hex')` writes
  the text `61`. Pass all four arguments. `fill('')` changes nothing, where Node writes zeros, and a negative `offset`
  or an `end` out of range is clamped, where Node throws `RangeError`.
- `structuredClone` of an error ignores an own `name` or `message` set later and keeps other own properties.

Known differences, which Psychoscript lists as unsupported or which its other engines do not do as Node either:
- `Array.prototype` methods read an object given as an index, start, end or count (`at`, `slice`, `splice`,
  `toSpliced`, `with`, `fill`, `includes`, `indexOf`, `lastIndexOf`) as `0`, without calling its `valueOf` or
  `Symbol.toPrimitive`; assigning such an object to `length` is `RangeError: Invalid array length`. Numbers, numeric
  strings and `Date`s work, as do the string and typed-array methods.
- `String.fromCharCode(obj)` gives `"\0"`, not the code its `valueOf` gives.
- `JSON.parse(obj)` returns the object itself instead of parsing its `toString`.
- `Reflect.get(target, key, receiver)` runs a getter with `this` the target, not the receiver.
- `new Map(entries)` and `new Set(values)` do not call a replaced `Map.prototype.set` or `Set.prototype.add`.
- `Buffer`'s `writeIntBE` and kin, and `writeBigInt64BE` and kin, throw `TypeError` for an object with a `valueOf`, and
  `Buffer.alloc(obj)` answers where Node throws `TypeError`. Pass `Number(x)` or `BigInt(x)`.
- `URLSearchParams.prototype.forEach` and `Headers.prototype.forEach` walk a copy taken when they start: a pair the
  callback deletes is still visited, one it appends is not. Change the list after the walk.

Why: the first group are open candidates in `blood/patches/psychoscript/README.md`, which also has the yardstick; the
second is Psychoscript's scope as an embedded language and is not going to be patched here.

What an agent writes now: what each line says; `Number(x)` before an array index and `String(x)` before a string
function, and no changes to a collection while a built-in walks it.

Corpus note: the `script/rooting/` cases that show these have their 0.5.0 records in
`blood/conform/rooting/expected/`; one of the first group comes out when its fault is fixed.

### Three answers 0.4.1 got wrong

What changed: 0.5.0 gives the specified answer where 0.4.1 did not:
- `new Date(2020, 0, 86400000)`, a date about 236,000 years out: 0.4.1 is an hour off, even with `TZ=UTC`;
- `sort` on an array-like whose elements have setters writes the sorted values back through them; 0.4.1 skipped them;
- `'a'.localeCompare('B')` (see "Locale functions use locale order for ASCII and UTC, and ignore their options").

Why: 0.5.0 follows the specification here.

What an agent writes now: nothing different.

Corpus note: `script/rooting/Date.ctor.fields.arg2.*` and `script/rooting/Array.sort.arraylike.getters` match Node's
answers in `blood/conform/rooting/reference/`.

### Buffer, URL, URLSearchParams, Headers, structuredClone and crypto are available

What changed: these globals, absent in 0.4.1 (where using one is a `ReferenceError`), exist:
- `Buffer`, Node's byte buffer (`Buffer.from`, `alloc`, `concat`, `read*`/`write*`, `toString(encoding)`);
- `URL` (with `URL.canParse` and `URL.parse`), `URLSearchParams` and `Headers`, as in the WHATWG specs;
- `structuredClone`;
- `crypto.getRandomValues` and `crypto.randomUUID`.

`TextEncoder.prototype.encodeInto` exists too (0.4.1 had `encode` only).

Why: Psychoscript provides them; none reaches the network or the file system.

What an agent writes now: the same code as in Node or a browser, for these.

Corpus note: the `script/rooting/` cases of these globals are compared with Node's answers; those that differ are
listed under "Values the engine reads wrongly" and have their records in `blood/conform/rooting/expected/`.

### Locale functions use locale order for ASCII and UTC, and ignore their options

What changed:
- `localeCompare` puts ASCII letters in locale order: case-insensitive first, then lowercase before uppercase.
  0.4.1 compared code units, so `'a'` came after `'B'`. Other characters compare by code point
  (`'é'.localeCompare('f')` is `1`, not `-1`), and `sensitivity` is ignored.
- `toLocaleString`, `toLocaleDateString` and `toLocaleTimeString` format in UTC whatever the host zone or `timeZone`,
  in en-US form (`1/1/1970`, `12:00:00 AM`). 0.4.1 formatted in the host's zone and padded (`01/01/1970`).
- The locale argument is ignored: `toLocaleDateString('de-DE')` is en-US too.

| Expression | 0.4.1 | 0.5.0 | Correct |
|---|---|---|---|
| `new Date(0).toLocaleDateString('en-US', {timeZone: 'UTC'})` | `01/01/1970` with TZ=UTC, `12/31/1969` in Toronto | `1/1/1970` | `1/1/1970` |
| `new Date(0).toLocaleTimeString('en-US', {timeZone: 'Asia/Tokyo'})` | `12:00:00 AM` with TZ=UTC, `07:00:00 PM` in Toronto | `12:00:00 AM` | `9:00:00 AM` |
| `new Date(Date.UTC(2020, 0, 1, 20)).toLocaleDateString('en-US', {timeZone: 'Asia/Tokyo'})` | `01/01/2020` | `1/1/2020` | `1/2/2020` |
| `'a'.localeCompare('B', 'en', {sensitivity: 'base'})` | `1` | `-1` | `-1` |
| `'a'.localeCompare('A', 'en', {sensitivity: 'base'})` | `1` | `-1` | `0` |
| `'a'.localeCompare('B')` | `1` | `-1` | `-1` |

Why: Psychoscript has no time zone database or collation tables; its locale functions are en-US in UTC.

What an agent writes now: format dates from `getUTC*` with the offset added when the zone matters; compare with
`toLowerCase()` first when case must not count.

Corpus note: `script/locale/*` run with `TZ=UTC`, since 0.4.1's dates follow the host zone.
The Tokyo time row is the same on both in UTC; the other five have their 0.5.0 records in `blood/conform/expected/`.

### A sort without a comparator is numeric for numbers

What changed: `sort()` and `toSorted()` without a comparator compare by value when every element other than
`undefined` and holes is a number or a BigInt: `[10, 9, 1].sort()` is `[1, 9, 10]`, where 0.4.1, as JavaScript says,
gave `[1, 10, 9]`. `NaN` goes last, `-0` and `0` keep their order, and BigInts and numbers mix by value
(`[10n, 9, 1n, 2.5]` gives `[1n, 2.5, 9, 10n]`). One element of any other kind makes the whole sort compare strings,
as in 0.4.1: a string, even a numeric one (`[10, '9', 1]` gives `[1, 10, '9']`, `['10', '9', '1']` gives
`['1', '10', '9']`), `null`, a boolean, an array, a Date. `undefined` and holes go last, as before (`toSorted` turns
holes into `undefined`), and typed arrays sort by value, as before. Without a comparator, an array holding a plain
object, a Map, a Set or a function throws `TypeError`, where 0.4.1 compared their strings (`"[object Object]"`);
arrays, Dates, RegExps, URLs, URLSearchParams, Errors and Uint8Arrays are still compared by their strings.

Why: Psychoscript's design (`bi_arr_sort_vec` in its `src/builtin/array.blood`): a script that sorts numbers wants
them in numeric order, and sorting objects by `"[object Object]"` is a mistake.

What an agent writes now: pass a comparator whenever the order matters, as in any JavaScript: `(a, b) => a - b` for
numbers, `(a, b) => a.localeCompare(b)` for text, a key for objects.

Corpus note: `script/arrays/a_sort_without_a_comparator` 1 in `expected/`.

### Calls take more than 65,535 arguments

What changed: a call or a `new` with more than 65,535 arguments (`Array.of(...a)`, `Math.max(...a)`,
`Math.max.apply(null, a)`, `push(...a)`) runs, where 0.4.1 threw `RangeError: too many arguments in function call
(only 65535 allowed)`.

Why: Psychoscript has no argument limit; the heap and array limits still apply.

What an agent writes now: nothing; code that worked still works.

Corpus note: `script/arrays/calls_with_more_than_65535_arguments` 1 in `expected/`.

### Module errors

What changed: a static import of a file that does not exist is `NOT_FOUND` naming the module (0.4.1 said
`SyntaxError: expecting ';'`); imports 0.4.1 refused as a syntax error (`import a, {b as c} from …` on one line
followed by another import) work; a module that does not parse is an error naming the file; a named import that the
module does not export is `undefined`, not a `SyntaxError` (a gap, listed as a fault).

Why: sumi lowers ES modules itself and checks paths before the engine sees them; it does not check exports.

What an agent writes now: check that the names you import exist in the module.

Corpus note: `static_import_from_root_works_with_return` 2; `hoists_named_default_namespace_and_bare_side_effect` 2, 3;
`syntax_error_in_module_is_a_script_error` 1; `missing_export_and_missing_file` 1;
`leaves_dynamic_meta_nested_and_quoted` 2, 7 (messages).

### A session answers while a round runs

What changed: 0.4.1 answered `session.ping` in turn, after the round before it. Now the daemon's connections are
served beside the round: `session.ping` is answered at once, and while a round runs it adds `busy: {cmd, ms}`, the
command and how long it has run (absent when idle). Other requests, `session.info` and document reads included, wait
for the round and see its result, as in 0.4.1. Waiting clients get a keepalive every 250 ms
also while the daemon works without pausing (a large `image.compare`), and there is no limit of 15 connections any more
(1024).

Why: a client can tell a busy session from a stuck one, and a long round no longer makes other clients give up.

What an agent writes now: nothing different; `busy` in `session.ping` says a round is under way.

Corpus note: `texts/describe/session.ping` lists `busy` (expected record); the corpus sends one call at a time
otherwise. An end-to-end test pings a session during a long round and gets `busy` at once, and keeps a waiting client
alive through a long native step (`e2e.conc_pings_answer_with_busy_during_a_long_round_and_reads_queue_behind_it`,
`e2e.conc_cli_ping_shows_busy_during_a_round_and_session_info_waits_for_it`,
`e2e.conc_cli_answer_arrives_after_a_native_step_longer_than_the_keepalive_period`,
`e2e.conc_keepalives_flow_during_a_native_step_that_never_yields`).

### session.cancel

What changed: new command `session.cancel {id?}` (CLI, MCP tool `session_cancel`, and the daemon request `sumi mcp`
sends for `notifications/cancelled`). It is answered at once, also while a round runs. The running round (or, with
`id`, only the request of that id, which does not run if it still waits its turn) ends: a script round fails `CANCELLED` and is rolled back as any failed round is (the
document and the files it wrote as before it); a host step that does not end within 300 ms has its host processes
stopped, and the session recovers as after a crash, again answered `CANCELLED` (`details.was` is the code it ended
with). The session stays open. The answer is `{cancelled: true, cmd, ms, id}`, and that round then answers `CANCELLED`; with nothing
running, a round already committing (it answers as it would have, its changes kept), or a session whose daemon is not
running, it is `{cancelled: false}`, not an error. `session.new` and `session.open` cannot be cancelled once the host has
begun loading (it has dropped the old document by then): a cancel answers `cancelled: false` with `reason: "loading"`,
`message` and `fix_hint`, and the call lands; `session.close` or `session.stop_all` stops it (`CANCELLED`, saying the
session is closed and the call did not land; `session.open` of the last saved file brings the document back). Scripts cannot call it.

Why: a person at a terminal, or a second agent or another client, stops a mistaken round
without closing the session; an agent cannot cancel its own blocked call. A client that gives up on a round frees its
session at once instead of waiting it out.

What an agent writes now: `sumi --session NAME session.cancel` from another shell; a `CANCELLED` round is not an error
of the script, so run it again if it is still wanted.

Corpus note: `commands/session.cancel/{idle,invalid,not-running}` and `texts/{describe,help}/session.cancel` are
expected records (0.4.1: `UNKNOWN_COMMAND`); `texts/help` and `mcp/tools/list` list the command. A running round
cannot be held open by the corpus, so end-to-end tests cover it: a second CLI process cancels a 20 s script 1.5 s in;
it ends as `CANCELLED`, rolled back, and the session still answers
(`e2e.conc_cli_session_cancel_from_a_second_process_ends_a_long_round_and_keeps_the_session`); on one `sumi mcp`, `session_cancel` is answered at once beside a `script_run` of the same session that is
still blocked (MCP calls to one session otherwise wait their turn; `session_cancel` and `session_ping` do not)
(`e2e.mcp_session_cancel_beside_a_blocked_script_run_ends_it_and_keeps_the_session`); a 30 s script cancelled
1 s in ends within 500 ms with the document and the files it wrote as before
(`e2e.conc_cancel_one_second_into_a_long_round_ends_it_within_500_ms_and_restores_it`).

### session.close, stop_all and SIGTERM cancel a running round

What changed: in 0.4.1 a close (also from `session.stop_all`) or SIGTERM waited until the running round had finished.
Now it cancels that round first, as `session.cancel` does, then closes or parks; `session.close {save: true}` saves the
state before the cancelled round.

Why: closing a session should not take as long as the longest round in it.

What an agent writes now: close a session only when its round's result is no longer wanted.

Corpus note: none. An end-to-end test runs `session.stop_all` 1 s into a 30 s script: the round ends within 500 ms,
its files are restored and the session is closed
(`e2e.conc_stop_all_one_second_into_a_long_round_ends_it_within_500_ms_and_closes_the_session`).

### died means the daemon ended on its own, in session.list and session.watch

What changed: one rule in both. `died` is a daemon that ended without a close or a park (killed, crashed, or the
machine stopped); `stopped` (`closed` in the watch stream) is a session sumi closed or stopped; `recoverable` says
separately whether its document can resume. In 0.4.1, `session.list` said `stopped` for a killed daemon, and
`session.watch` said `died` for a session sumi had stopped while it could still resume (a park whose last checkpoint
failed). Now the list says `died` for the first, and the watch says `closed` for the second; it is shown in the watch
stream even before it has changes, since it can resume. `recoverable`, `document` and `pid` (null) are as before, and a
died session is listed without `all`. The live card (`session_card`) uses the same words, and its answer gains
`recoverable`: its page keeps polling a `closed` session while that is true, as it did when the card said `died`.

Why: one word for one thing: `stopped` read as a clean close, and `died` as a crash.

What an agent writes now: treat `died` as a session that ended unexpectedly, and either state with `recoverable: true`
as one that wakes with its document on its next command.

Corpus note: none (no case kills a daemon or fails a checkpoint). End-to-end tests kill a daemon and read `died` in the
list (`e2e.the_swap_file_of_a_killed_daemon_goes_when_anybody_comes_by`), and stop a parked session's manifest as a
failed checkpoint leaves it and read `closed` in the watch, `stopped` with `recoverable` in the list, and the document
back on the next command (`e2e.a_session_sumi_stopped_is_closed_in_the_watch_even_when_it_can_resume`). The card's
own test (`blood/sumi/tests/card_view.mjs`) checks that its page stops on `closed` only without `recoverable`; the corpus's
`mcp/tools/session_card` and `mcp/resources` carry the new field and page (expected records).

### sumi mcp ends quietly when nobody reads its answers

What changed: when the reader of its stdout is gone, `sumi mcp` exits with status 0 and prints nothing. 0.4.1 exited
with 1 and `IO_ERROR: writing the answer: Broken pipe` on stderr. Calls that run then finish in their sessions.

Why: a client that leaves is the ordinary end of an MCP server, as when it closes stdin, not a failure.

What an agent writes now: nothing different.

Corpus note: none (`e2e.pipe_every_front_end_ends_quietly_when_nobody_reads_its_output`).

### SUMI_SESSION_BASE

What changed: `SUMI_SESSION_BASE` names the directory where sumi sessions on one machine register to share memory
(`sumi-sessions`) and keep their short socket links (`sumi-sock`). Sessions with different bases do not see each other.
The default is unchanged: `$XDG_RUNTIME_DIR`, else `/tmp/sumi-<uid>`. A socket link is made only by the program that
listens on the socket and goes with it; 0.4.1 also made one whenever a client connected, and never removed it.

Why: sessions under the same base share one memory room: each one's GIMP tile cache is a share of it, and under
pressure one victim is chosen among all of them. Sessions that should not affect each other, such as a test run's and
the user's own, need separate bases, and `XDG_RUNTIME_DIR` cannot be moved for that: `systemd-run --user` finds the
user's manager there.

What an agent writes now: nothing different. Set `SUMI_SESSION_BASE` to a private directory (mode 0700) to keep a set
of sessions apart from the others on the machine. It must exist and its absolute path take at most 65 bytes, so that
socket addresses fit under it; otherwise a session does not start and `VALIDATION_ERROR` says so.

Corpus note: none. The corpus and end-to-end tests run with their own base; `e2e.deep_runtime_dirs_work_for_both_backends`
checks that asking a session that is not running makes no link and that the links go with their sessions.

### image.compare resizes b with Blood's bilinear filter

What changed: when `b` is not `a`'s size, `image.compare` (and `render.preview` with a reference) resizes it with
pkg/image's bilinear resample (Pillow's rule: premultiplied, rounded between passes) instead of image-rs's Triangle
filter, so `rmse`, `psnr` and `changed_pct` differ slightly from 0.4.1 for resized comparisons. Same-size comparisons are
unchanged.

Why: sumi uses Blood's image library instead of keeping a port of another library's filter.

What an agent writes now: nothing different; compare same-size pictures when exact numbers matter.

Corpus note: `inkscape-cmd/render.preview/reference` (corpus 22) is the one case that resizes; its expected record
comes with corpus 22's next recording. The corpus's image.compare cases are same-size and match.

### A round that does not stop ends its daemon

What changed: when a round is still running 5 s after session.cancel, a close, `session.stop_all`, the memory guard's
stop or SIGTERM, or 5 s past its script's `timeout_ms`, the daemon ends itself, and the next command brings the
document back from its checkpoint without that round. After the guard's stop its caller gets the guard's
`RESOURCE_LIMIT`, past the deadline the script's `TIMEOUT`, as when the engine stops in time, with `details.executed`
and `details.lost_rounds` added; otherwise `HOST_CRASHED` with `details.reason` `daemon`, as when the daemon is killed.
In 0.4.1 such a round ran on until it ended by itself.

Why: a stop is a promise, and a long step inside the engine or a library cannot always hear it.

What an agent writes now: nothing different; run the round again if it is still wanted.

Corpus note: none (the conform corpus has no round that ignores a stop).

### A stop ends helper programs

What changed: a stop (session.cancel, a close, `session.stop_all`, SIGTERM, the memory guard) ends `fc-list`,
`fc-match` and potrace at once, without stopping Inkscape, and the round fails as any stopped round does. Their time
limits are 0.4.1's: `fc-list` 20 s, `fc-match` 5 s, `sumi doctor`'s `--version` checks 20 s; the `--version` checks of
Inkscape and potrace when a session starts, which had none, have 10 s. When `fc-list` does not answer in time, the
command that needed it fails with `HOST_UNAVAILABLE` ("fontconfig's fc-list is not usable: it did not answer within
20 s"); when `fc-match` does not, the `missing_font` warning still says the substitute "could not be found out", as
before.

Why: no helper may hold a round past a stop.

What an agent writes now: nothing different; `sumi doctor` reports a helper that does not answer.

Corpus note: none (the corpus has no slow helper). End-to-end tests check that a stand-in `fc-match` that sleeps 60 s
ends within 500 ms of a cancel without stopping Inkscape, and after 5 s otherwise; that a cancel or SIGTERM 1 s into a
heavy trace ends it within 500 ms as `CANCELLED`, files restored and no potrace left; and that a trace past
`SUMI_MEMORY` answers as a guard-stopped Inkscape step
(`e2e.conc_a_hung_fc_match_during_a_font_check_ends_on_cancel_within_500_ms_or_by_its_timeout`,
`e2e.conc_cancel_one_second_into_a_heavy_trace_ends_it_within_500_ms`,
`e2e.conc_sigterm_one_second_into_a_heavy_trace_ends_it_within_500_ms_and_parks_the_session`,
`e2e.conc_a_heavy_trace_under_sumi_memory_is_stopped_by_the_memory_guard`).

### inkscape.trace: messages for images that do not decode

What changed: when a file cannot be decoded, `inkscape.trace`'s VALIDATION_ERROR says "it is not a readable PNG or
JPEG file" or "its image data cannot be decoded" instead of quoting image-rs's decoder error.

Why: sumi decodes with Blood's image library, whose errors do not carry image-rs's text.

What an agent writes now: nothing different.

Corpus note: none; corpus 22's trace cases and `cli_trace` match.

### Editable filters

What changed: six commands are new, `gimp.filter.add`, `stack`, `set`, `move`, `delete` and `merge`, for filters that stay on
a layer. `doc.inspect` gives a layer that has any a `filters` list; other layers look as before. An 8-bit `.xcf` file
whose filters cover a soft-edged selection looks the same after sumi saves it and opens it again.

Why: `gimp.filter.apply` merges, so changing a filter later meant undoing everything after it.

What an agent writes now: `gimp.filter.add` in place of `apply` for a filter it may want to change.

Corpus note: expected records for the help, the guide and the texts of `doc.inspect`.

### Path effects

What changed: six commands are new, `inkscape.effect.list`, `stack`, `add`, `set`, `delete` and `flatten`, for Inkscape's live path
effects.

Why: rounding, offsetting or repeating a shape meant computing its path by hand, and doing it again for every change.

What an agent writes now: `inkscape.effect.add` where Inkscape has the effect; nothing else changes.

Corpus note: expected records for the help and the guide.

### Pictures for watchers

The quiet before a watcher's picture counts the agent's rounds by the median of the last nine that changed the document (0.4.1: a running average) and is at most 60 s, and a picture still owed is drawn when a watched session parks or closes.

### image.compare has a pixel limit

What changed: `image.compare` refuses an `a` of more than 22369621 pixels (a third of the 67108864 any picture here
may have) with `RESOURCE_LIMIT`, `details.pixels` and `details.max_pixels`, and a hint to compare smaller copies or
crops, before anything is decoded. 0.4.1 had no limit but memory.

Why: the side-by-side picture is three times as wide as `a`, and sumi cannot encode one past the limit; without the
check such a compare failed late, as an IO_ERROR that blamed the path.

What an agent writes now: compare crops or smaller copies of very large images.

Corpus note: none (the corpus has no image that large); a unit test in `imaging_tests.blood` checks a 25 Mpx header.

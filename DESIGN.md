# sumi — design

sumi is a warm, headless GIMP and Inkscape for AI agents, modelled on Baku, which does this for Blender: named sessions that stay
alive, a confined scripting language, exact rollback and snapshots, cheap previews an agent can look at every round, and one
command registry exposed identically through a CLI (`sumi`), an MCP server (`sumi mcp`) and inside scripts.

---

## 1. Decisions in one page

| Question | Decision | Why |
|---|---|---|
| Stack | A Blood workspace (`blood/`), one `sumi` binary for Linux x86_64; Python only inside GIMP | A real sandbox through Psychoscript, a JavaScript engine written in Blood, and one self-contained binary |
| Keep GIMP warm | `gimp-console -i` runs our Python bridge via `--batch-interpreter=python-fu-eval`; the bridge connects back to the daemon over a Unix socket and serves JSON lines | A start takes 1.3–1.8 s, a round trip well under 1 ms |
| Keep Inkscape warm | An `inkscape --shell` process; the **SVG text lives in sumi** and is synced into Inkscape (close and open, ~8 ms) only when an Inkscape-only operation or render needs it | An Inkscape crash loses nothing |
| What agents write | JavaScript in Psychoscript inside the daemon. Every registry command is a synchronous JS function. Inkscape sessions get a W3C DOM (`doc`) whose tree the daemon holds (`blood/svgdom`) | No ambient files, network or processes; time and memory limits both recover |
| Confinement | The JS sandbox and a fixed op table. Paths are confined to a script root; PDB procedures and Inkscape actions are allowlisted; SVG external references are refused | Python inside GIMP is unconfined (`subprocess` works), so agent code never reaches it |
| Rollback | Every mutating round takes an exact snapshot first and restores it on failure. GIMP: `Image.duplicate()`. Inkscape: the SVG text | GIMP's PDB can group undo steps but not perform an undo |
| Undo | A ring of pre-round snapshots (default 20); `snapshot.undo {steps}` | same |
| Previews | GIMP up to 1024 px: `Image.get_thumbnail`. Larger or a region: duplicate, crop, scale, PNG. Inkscape: `export-do` at the requested width. Stats and diffs are computed in sumi with Blood's `image` package | 2–23 ms, always current |
| Layer handles | GIMP layers are addressed by **name** | GIMP keeps names unique in an image and they survive a duplicate; item ids do not |
| Sessions | One daemon process per named session, Unix socket, length-prefixed JSON, idle parking (10 min) to a checkpoint in the native format | A crash or a slow command touches one session |
| Host containment | None: GIMP and Inkscape run as the user. Agent code is confined (above), the host processes are not | They get the trust they have on the desktop (§6.6) |
| Versions | GIMP 3.2.x and Inkscape 1.4.x only | The current stable line of each |

## 2. What the code relies on

Behaviour of the hosts and libraries that the code depends on, seen with GIMP 3.2.8, Inkscape 1.4.4, Blood 0.0.22 and Psychoscript
02a9545 with the patch in `blood/patches/psychoscript/`.

**GIMP**
- A batch command that never returns keeps `gimp-console` alive and serving. When the daemon dies the bridge reads the end of its
  socket, returns, and `--quit` ends GIMP.
- A fresh `GIMP3_DIRECTORY` costs about 5 s, because GIMP builds `pluginrc`; a copied warm profile does not. Hence the seed profile (§10).
- `Image.duplicate()` is copy-on-write (3 ms at 4000 × 3000) and keeps layers, modes, offsets, selection, paths, parasites, guides,
  resolution and text layers. Item ids change.
- `Image.get_thumbnail` returns nothing above 1024 px and scales small images **up**, so the bridge caps the size at the image's.
- Inserting a layer under a taken name renames it (`L #1`).
- `Gegl.list_operations()` is empty in a plug-in until `Gegl.init(None)`. Not every op works as a layer filter (146 of 243 do):
  `gimp.filter.list` probes them once per process, and the others are refused by name.
- PyGObject's cyclic GC crashes the bridge when enum classes or `Gegl.Operation.list_properties()` lists are created and freed
  repeatedly: the bridge caches enum classes per GType and keeps the lists alive.
- Gradient endpoints are relative to the layer, paint strokes to the image.
- `gimp-drawable-merge-filters` merges the visible filters and leaves the hidden ones. A filter keeps the area it was made with
  when the selection changes, and the area stays in place when the layer moves.
- A GEGL filter in `normal` mode composites over the original, so the bridge maps it to `replace` (colour-to-alpha needs it).
- `Gegl.Color.new` returns a sentinel for text it cannot read: `util.color` checks CSS colours itself.
- A TIFF thumbnail comes back as an extra layer when the file is opened, so the export leaves it out.
- Opening a checkpoint would make it the document's path: the path is kept in the daemon.
- An empty selection means "everything" to GIMP. After a `gimp.select.*` call that selected nothing, commands that work within the
  selection are refused until something is selected or `gimp.select.set` is called.

**Inkscape**
- The shell prints a `> ` prompt after each line and echoes the line. Results go to stdout and diagnostics to stderr; unknown actions and
  missing ids only print there, and the shell goes on.
- Opening the same path again loads what was written to it since. `file-rebase` does not work headless, hence close and open.
- `export-*` options stay set between `export-do` calls and `export-area-*` cannot be unset: every export starts with a reset line and
  an explicit area in CSS px.
- `export-type:svg` (not plain) keeps the inkscape and sodipodi namespaces.
- Geometry commands drop presentation attributes on their results: sumi folds them into `style` before and restores them afterwards.
- Inkscape 1.4 reads `#rrggbb`, `#rgb`, names, and `rgb()` and `hsl()` with commas. Every other colour is black, and conversions delete it, as
  they delete variables. The copy it draws gets `#rrggbb` and an opacity (`inkcolors.blood`). A copy it writes back gets a colour of its
  own for each such value, one the document does not have, and `solid-color`, which it keeps and never draws, for the variables that
  reach an element. Both turn back into the original text wherever Inkscape moved them, so no ids are needed.
  If a colour comes back that neither the document nor the command had, it may have been made of such a stand-in: the command fails
  and the document stays as it was. None of the allowed actions does that; a new one has to be tried for it.
- A copy that is only drawn or measured has the values of variables (`inkvars.blood`); one that comes back never has, so a command whose
  result needs a value is refused. `PASSES` lists what each kind of command was seen to get right without it; the rest is refused.
- Importing a PDF, Inkscape exits with 0 whatever happened, opens page 1 for a page that is not there, and drops or changes gradients,
  Type 3 fonts and blended pictures without a word. Its shell ignores `--pdf-font-strategy`, and an open there would replace the document: each
  import is a process of its own. `--pdf-poppler` draws every page right but keeps no text, so it is what `pdfopen.blood` compares with.
  It paints a gradient only into a clip, which cairo leaves out: `pdfclip.blood` adds it in a copy, or the file is opened as it is.
- `object-trace` segfaults headless: `inkscape.trace` runs `potrace` instead (§10.1).

**Scripts and the DOM**
- Psychoscript reads the deadline and the stop flag between instructions and within long built-ins and string joins, so a
  script ends within a fraction of a second of either. Its own limits (array length, string length, pending promises) throw a
  `RangeError` before sumi's heap limit is reached.
- The DOM's tree lives in the daemon (`blood/svgdom/src/dom.blood`); scripts hold handles into it (`blood/svgdom/js/`; `members.tsv` lists the
  members kept and where each is used). When a
  command replaces the document, handles to nodes of the old one throw `stale element`.
- `inkscape.query` may assign ids, so it is marked as mutating; a round counts as one only if the SVG text changed.
- Committing new SVG text refuses text that repeats an id its predecessor did not repeat: Inkscape resolves such references to
  the wrong element. Files opened with duplicates stay editable.

**Processes and clients**
- Hosts die with the daemon: they run in a systemd scope under `sumi.slice` when the user manager can make one, else through
  `setpriv --pdeathsig KILL`. GIMP is not tied like that: it may have the last round to write first (§7), and a thread of its bridge
  kills it 70 s after the daemon went if it hangs.
- Blood cannot catch a trap in a program: the process prints `blood trap: CODE in FUNCTION at FILE:LINE` and exits 101; a stack overflow is
  a SIGSEGV. A kernel that hands core dumps to a program does so before anybody sees the process end (20 s for a stack
  overflow), except with `RLIMIT_CORE` 1, which the daemon and `sumi mcp-call` set and their hosts inherit.
- `std.sys.Fs.write` calls `fsync` for the file and its directory, about 1 to 6 ms each: `write_quick` is for records every round writes.
- Unix socket paths over 100 bytes go through `socket_address` (`blood/sumi/src/host.blood`): a private directory (`<base>/sumi-sock`
  or `/tmp/sumi-sock-<uid>`, mode 0700) with a symlink to the session's, named by a hash. Only the side that listens makes
  the link, and removes it with its socket; clients only follow an existing one. Making a link also sweeps links whose
  directory is gone.
- The session base, `SUMI_SESSION_BASE` else `$XDG_RUNTIME_DIR` (`session_base_setting`, `blood/sumi/src/sys.blood`), is where
  sumi sessions on one machine register to share memory and keep their short socket links; sessions with different bases
  do not see each other. It is not `XDG_RUNTIME_DIR` itself because `systemd-run --user` needs the real one.
- A client waits for a stopping daemon to release `daemon.lock` before it starts a new one.
- Fonts the user supplies (`blood/sumi/src/fonts.blood`) lie in the session's directory, with a fontconfig file that includes the machine's,
  hides installed files of the same families and puts the cache in the session. Every host starts with it, since GIMP reads the same file again when a
  font is added. Inkscape is restarted. Each call gets a directory of its own that never changes, because fontconfig sees changes by the second.
  So a `session.open` or `session.new` that fails can put the earlier list back, which happens before the old document is loaded again.
  sumi checks a font's tables itself: fontconfig accepts a file cut short, which then draws nothing.
- `session.ping` does not count as activity, so `session.list` never postpones parking.
- Catalogue commands (`gimp.filter.list`, `gimp.filter.describe`, `gimp.font.list`, `gimp.brush.list`, `gimp.pdb.search`, `gimp.pdb.describe`,
  `inkscape.action.list`) run without a document.
- Strict MCP clients drop tools whose `outputSchema` is not an object and reject a list as `type`: the catalogue leaves the first out and writes
  the second as `anyOf`. Errors carry no `structuredContent`, which would not match the schema.
- `scratch/` is swept when a daemon starts: files older than the session's last use, script results after an hour.

## 3. Architecture

```
 agent ──CLI──► sumi <cmd> ─┐                       one process per session
 agent ──MCP──► sumi mcp ───┼─ Unix socket ───► sumi daemon --session NAME
                            │  4-byte BE length    ├─ round task (one request at a time)
                            │  + JSON frames       │   ├─ registry dispatch + validation + path confinement
                            │                      │   ├─ rounds: pre-snapshot, commit/restore, undo ring
                            │                      │   ├─ script engine (Psychoscript; the SVG DOM held in the daemon)
                            │                      │   └─ Backend (one of):
                            │                      │        GimpBackend ── Unix socket, JSON lines ──► gimp-console
                            │                      │                         (sumi_bridge Python, fixed op table)
                            │                      │        InkscapeBackend ── stdin/stdout ──► inkscape --shell
                            │                      │                         (SVG text held in sumi)
                            │                      └─ I/O task: connections, keepalives, ping, cancel, the memory guard
                            └─ spawns the daemon on first use (flock on daemon.lock)
```

Packages (`blood/`, one Blood workspace):

| Package | Role | Where |
|---|---|---|
| sumi | the `sumi` binary: CLI, MCP server, daemon, registry, GIMP and Inkscape backends, scripts, memory guard | `sumi/src/` |
| svgdom | the SVG document and the `doc` DOM scripts see | `svgdom/src/`, `svgdom/js/` |
| refs | the SVG reference sanitizer | `refs/src/` |
| conform | records two builds' answers to a corpus of requests and compares them | `conform/` |
| e2e | end-to-end tests against real hosts | `e2e/src/` |
| psychoscript | the JavaScript engine, vendored with sumi's patch | `vendor/psychoscript/`, `patches/` |

The GIMP bridge is Python, in `sumi/bridge/`, and is embedded in the binary (`sumi/src/bridge_data.blood`, by
`sumi/gen_bridge.py`). The guide and the error list are `sumi/texts/` (embedded by `sumi/gen_texts.py`). The built-in printer
profile is `sumi/src/profile_data.blood` (by `sumi/gen_profile.py`). The conform corpus is
recorded with the last release and the new build on the same machine and the two compared (`scripts/conform-pair.sh`).

## 4. Command surface

The registry (`blood/sumi/src/spec_data.blood`, the specs as data, and `spec_ext.blood`) is the source of truth (params/result schemas,
examples, flags).

Spec flags: `scope` (session | gimp | inkscape | local), `effect` (read | mutate | control),
`script` (allowed | refused), `doc_access` (none | read | write, for the SVG DOM cache),
`returns_image`, `mcp_tool`. Path params carry `"x-sumi-path": "read"|"write"`.

**Both backends** — session.new, session.open, session.info, session.save, session.close,
session.ping · script.run · snapshot.save, snapshot.restore, snapshot.list, snapshot.delete,
snapshot.undo · font.add · ext.run (§6.7) · render.preview · doc.export (GIMP: raster formats and PSD; PDF, SVG, EPS and PS come from Inkscape), doc.inspect · image.stats, image.compare.

**GIMP** (`gimp.*`, coordinates in pixels, layers by unique name; drawing ops respect a non-empty
selection; an empty one left by a select call is refused) — image: resize_canvas, scale, crop, flip, rotate, flatten, convert · layer: new,
new_group, from_file, set, duplicate, delete, move, offset, merge_down, scale, resize, transform, mask ·
text: text.new, text.set, font.list · select: rect, ellipse, polygon, by_color, fuzzy, alpha, set,
modify, from_path, bounds · path: new (from SVG `d`), delete, stroke · draw: fill, clear,
gradient, stroke_selection, paint, clone, brush.list · filter: apply (GEGL ops GIMP accepts as layer filters, merged), add, stack,
set, move, delete, merge (the same as editable filters that stay on the layer, §4.1), list, describe · color:
adjust, levels, curves, desaturate, invert · pixels: read, write (≤65536 px, base64 RGBA8),
sample, histogram · pdb: search, describe, run (allowlisted escape hatch).

**Inkscape** (`inkscape.*`, only what needs Inkscape's geometry; plain editing is DOM work in
script.run) — query (visual bboxes), text.measure, font.list, path.boolean (union/difference/intersection/exclusion/
division/cut/combine), path.break_apart, path.simplify, path.stroke_to_path, object.to_path,
object.align, object.distribute, effect: list, stack, add, set, delete, flatten (live path effects, §4.2), trace (PNG/JPEG → filled paths with `potrace`, §10.1), action.run (allowlisted escape hatch), action.list.

**Local** (CLI/MCP process, no daemon) — guide, describe, search, session.list,
session.stop_all, session.watch (CLI only), session.history, doctor · ext.list, ext.describe (also in scripts), and for the user
alone, on the command line: ext.install, ext.grant, ext.enable, ext.disable, ext.remove, ext.verify (§6.7).

**Search** (`search` in `blood/sumi/src/texts.blood`) reads the specs and `blood/sumi/texts/words.txt`: whole words without their
endings, no filler words, the place with the most weight (name, then summary and words.txt, then the rest) times how few commands have the
word. The end of a name that three or more commands share, such as `list`, weighs like the summary. A query that is in a summary, an example's
title or words.txt as typed counts like a name. At most 8 commands, none with less than a quarter of the first one's score, and
one line that counts the others.

**A new command brings its words**: a line in words.txt with what people call its job who know neither sumi nor the program (the everyday
word, other programs' names for it, the result, the opposite), only for what it really does. Nothing but search reads them, so they cost an agent
nothing. When a search misses, a word is missing there; do not tune the weights for it. `search_tests.blood` holds searches that must work.

Why this split: GIMP state lives in GIMP, so every raster operation is a command. SVG state lives in
sumi as text, so the agent edits it with the DOM it already knows, and commands exist only for
things a DOM cannot do (geometry, text metrics, rendering).

### 4.1 Editable filters

`gimp.filter.add` appends a `Gimp.DrawableFilter` to a layer or group; `stack` lists them top first, and `set`, `move`, `delete`
and `merge` address one by name or position. GIMP holds them in the image, so nothing of sumi's own describes them:
undo, snapshots and rollback carry them because they are copies of the image (`duplicate()`), saves, checkpoints and
recovery because an XCF file holds them. `doc.inspect` names those of each layer that has any.

- **Order.** GIMP can only append. A move makes the filters that belong above again, in the wanted order.
- **Area.** A filter covers the selection it was made with, and GIMP has no call to read that. It is taken from an XCF file of
  the layer, its pixels blanked: a filter's area is stored there as a channel, and GIMP loads it as one of the image's once the file's channel
  list points at it (`ops_live._areas`).
- **Soft edges.** In 8-bit images GIMP reads areas from a file as sRGB and those made in a new image as linear. sumi keeps
  them linear: it converts them when it opens an XCF file and when it writes one, and GIMP shows them so too. The file
  holds a soft edge in 256 steps, so after a save and reopening the picture can differ there by up to 12 of 255 levels, most in dark areas; further saves change nothing.
  The selection has the same two forms in an 8-bit image, and a file takes its bytes as they are. sumi gives it its bytes and
  form back after each copy and merge it makes for filters (`util.give_selection`), so it does not shrink from save to save.
- **Selection.** GIMP crops what an operation reads to the selection of the image at the moment a filter is added or copied,
  and starts its pattern there, whatever the filter's own area is. sumi copies filters only while nothing is selected
  (`util.copy_image`), and puts such a copy in place of the document after a command that added or copied some
  (`settle_filters`). So the operation always sees the whole layer, and neither a later selection nor a merge changes the
  picture. GIMP itself, opening the file, starts patterns at the area again (§12).
- **Snapshots.** A canvas shrunk for a snapshot makes GIMP set the `width` and `height` some patterns are drawn for to those of
  the layer; the snapshot keeps the values and gets them back.
- **Refused:** ops with a second input (`aux` pad: `gegl:bump-map`, `displace`, `gaussian-blur-selective`, `lens-blur`,
  `negative-darkroom`, `oilify`, `voronoi-diagram`), which GIMP does not keep on a layer; ops GIMP draws
  differently from one time to the next (`gegl:alpha-inpaint`, `c2g`, `fattal02`, `shuffle-search`, `stress`); layer masks; merging on a group; and
  a move that would remake a filter whose blending space or clipping was set in GIMP's window, which no call can set again.

### 4.2 Path effects

`inkscape.effect.*` keeps Inkscape's live path effects in the document as Inkscape itself does: a `<inkscape:path-effect>` in
`defs`, its reference and `inkscape:original-d` on the object, and the computed `d`. A file therefore opens in Inkscape with
its effects, and undo, snapshots, checkpoints and saves carry them because they carry the text.

- **Computing.** Inkscape computes an effect when the object is moved, by nothing too (`transform-translate:0,0`), but not when a
  file is opened or exported. sumi writes a scratch document with only the object, its originals and its effects, moves it,
  and takes just the shapes' `d` from the result. The rest of the document is not rewritten, so effects sumi does not know stay
  as they are; an object that has one takes no other change than flattening or deleting that effect.
- **The table** (`blood/sumi/texts/effects.json`): Inkscape cannot list its effects or their parameters, and wrong values make it
  crash, hang or say nothing. Each parameter in the table was seen to change the result in a headless Inkscape 1.4.4. All
  values are checked against it first, and computing ends after 20 s.
- **Refused:** `simplify` (hangs), `measure_segments` (adds objects), `bspline` (no parameter has an effect headless).
- **Giving back** a rect, circle or ellipse is sumi's work: Inkscape leaves a `<path>` without `d` where a rect was.
- **Definitions** used by several objects are copied before a change and removed once nothing refers to them.

## 5. Protocols

### 5.1 Client ↔ daemon (`blood/sumi/src/protocol.blood`)

- Socket `<runtime>/sessions/<name>/daemon.sock`. Frame = u32 big-endian length + UTF-8 JSON,
  max 32 MiB.
- Request `{"id"?: str, "cmd": str, "params": object, "protocol": 1}`. Response
  `{"id"?, "ok": bool, "ms": f64, "result"? | "error"?: SumiError, "build"?}`.
- While working the daemon writes `{"keepalive":true}` every 250 ms on every connection whose
  request is queued or running, and may write `{"progress":{...}}`. Clients give up after 30 s of
  silence. One request per connection at a time; a connection may send many sequentially.
- The I/O task answers `session.ping` at once, with `busy: {cmd, ms}` during a round, and `session.cancel {id?}`, which tells
  the running round to stop (§9) or, with the `id` of a waiting request, takes that one out of the queue and answers it `CANCELLED`. Every other request waits for the round.
- A request with another `protocol` → `PROTOCOL_MISMATCH` before anything runs.
- SumiError `{code, message, fix_hint?, retryable, details?}`. Codes and exit statuses:
  `blood/sumi/src/error.blood` (`sumi describe --errors` prints them).

### 5.2 CLI conventions

`sumi [--session NAME] [--runtime-dir DIR] [--no-spawn] [--pretty] <command> [--key value ...]
[--json '{...}']`. Session from `--session`, else `SUMI_SESSION`, else `default`. `--key value`
parses value as JSON when the schema type is not string (so `--width 640`, `--points
'[[0,0],[5,5]]'`), as a string otherwise; a bare `--flag` is `true`; `--json` merges an object.
Relative `x-sumi-path` params (and `script.run` `root`, `module_paths`) are absolutized against
the cwd. `sumi script FILE|- [--root DIR] [--params JSON] [--timeout_ms N] [--rollback]` is
`script.run`. stdout is exactly one JSON value (the result, or `{"ok":false,"error":...}`);
`guide`/`describe`/`search`/`--help` print text. Exit status: `exit_code_of` in `error.blood`; a `SCRIPT_ERROR` exits 1
whatever failed inside it.

### 5.3 Daemon ↔ GIMP bridge (`blood/sumi/src/host.blood`, `blood/sumi/bridge/sumi_bridge/server.py`)

- The daemon listens on `<session>/bridge.sock`, starts
  `gimp-console` with `GIMP3_DIRECTORY=<session>/gimp-profile` and `SUMI_BRIDGE_SOCK`, in its own process group, dying with
  the daemon (§2), and accepts
  one connection within `startup_timeout`.
- Newline-delimited JSON. First line from the bridge: `BridgeHello {bridge, protocol, gimp_version,
  python_version, ops[]}` (+ `load_errors` if an ops module failed to import: the backend refuses
  to start and reports them).
- Then `{"id":n,"op":str,"params":{}}` → `{"id":n,"ok":true,"result":{}}` |
  `{"id":n,"ok":false,"error":{"code":ErrorCode,"message","details"}}`. Unknown codes from the bridge
  map to HOST_ERROR. Python exceptions → HOST_ERROR with `details.host_message`, `details.traceback`.
- The bridge pushes/pops the GIMP context around each op (handlers may change colours, brushes).
- `op` is either a public command name (`gimp.layer.new`, params = validated command params,
  result = the command's result schema) or an internal op:

| op | params | result |
|---|---|---|
| `_ping` | {} | {gimp_version} |
| `_doc.new` | NewDocument fields | DocInfo |
| `_doc.open` | {path} | DocInfo (path set) |
| `_doc.info` | {} | DocInfo |
| `_doc.save` | {path} (.xcf / .xcf.gz) | {path, bytes}; path becomes the doc path; image marked clean |
| `_doc.export` | {path, format, options} | {path, bytes, width, height}; works on a flattened duplicate |
| `_doc.export_psd` | {path} | {path, bytes, width, height, layers, groups, warnings}; a duplicate in older blend modes, or the perceptual blend and composite space, blends in gamma as other programs do |
| `_doc.export_size` | {options} | {width, height} the export would have by itself |
| `_doc.preview` | {path, max_size, region?, background?} | {path, width, height}; thumbnail path when no region and max_size ≤ 1024, capped at image size; else duplicate→crop→flatten(bg)→scale→PNG |
| `_doc.inspect` | doc.inspect params | doc.inspect result |
| `_snapshot.take` | {id} | {} (replaces an existing id) |
| `_snapshot.restore` | {id} | DocInfo (keeps the doc path; snapshot stays) |
| `_snapshot.drop` | {id} | {} |
| `_shutdown` | {} | {} then the bridge returns and GIMP quits |

| `_debug.layers` | {} | {layers: [{name, kind, parent, x, y, width, height, opacity, mode, visible, has_alpha, has_mask}], paths} |
| `_debug.pixel` | {x, y, layer?} | {rgba} 0-255, composite when layer omitted |
| `_debug.sleep` | {ms} | {} (timeout tests) |

`_ping`, `_doc.new`, `_doc.info`, `_snapshot.*`, `_debug.*` are implemented and tested
(`blood/sumi/bridge/tests/test_core.py`). `_debug.*` exist so bridge packages can test independently.

### 5.4 Daemon ↔ Inkscape (private)

`inkscape --shell` with `INKSCAPE_PROFILE_DIR=<session>/inkscape-profile`, own process group,
dying with the daemon. Write one line of `;`-separated actions; read stdout until it ends with `> `; the
first stdout line is the echo; stderr lines are warnings. Per-call timeout (default 60 s) → kill +
restart (text is in sumi, so recovery is exact). Sync: if Inkscape's loaded generation ≠ the
document's, sanitize references, write `<scratch>/sync-<gen>.svg`, `file-close`, `file-open`.
Write commands export `export-type:svg` to scratch afterwards and replace the text. Paths given to
actions never contain `;` or `,` (scratch names are generated).

## 6. Scripting and confinement

### 6.1 Engine

Psychoscript runs inside the daemon, with fresh built-ins for each run. Each run: set the heap limit (`max_heap_mb`, live
data only), the deadline (`timeout_ms`) and the stop flag, install globals,
wrap the code in an async function, drive the job queue until the promise settles,
convert the value with `JSON.stringify` semantics (`undefined` → null, functions dropped, a
cycle → SCRIPT_ERROR). Result over 1 MiB → `result: null` + `result_file` in session scratch
(the daemon writes it); over 64 MiB → RESOURCE_LIMIT. `path` scripts may be `.js` or `.mjs`;
ES module `import` of relative specifiers resolves against the importing file's directory, then
root, then `module_paths` (read-only); sumi lowers the modules itself before the engine sees them. Bare specifiers (package
names) are refused. `eval` and `Function` of strings are not available.

### 6.2 Globals

| Global | Sessions | Meaning |
|---|---|---|
| `sumi` | all | `sumi.<group>.<name>(params)` for every non-local command, e.g. `sumi.render.preview({})`, `sumi.snapshot.save({name})`, `sumi.gimp.layer.new({...})` |
| `gimp` | GIMP | alias of `sumi.gimp` |
| `inkscape` | Inkscape | alias of `sumi.inkscape` |
| `doc` | Inkscape | the SVG as an `XMLDocument` whose tree the daemon holds (rebound after any `doc_access: write` command) |
| `svg` | Inkscape | helpers, §6.4 |
| `params` | all | `script.run` params |
| `console` | all | log/info/warn/error → `logs` (max 1 MiB, then `logs_truncated`) |
| `fs` | all | §6.5; every method throws PERMISSION_DENIED without `root` |
| `TextEncoder`, `TextDecoder` | all | UTF-8 only (byte lengths, decoding `fs.read_bytes`) |
| `DOMParser` | Inkscape | a parser for detached documents (checking an SVG read with `fs.read`) |
| `atob`, `btoa` | all | base64 (pixel data for `gimp.pixels.*`) |

Command functions are synchronous and return the command's result object. `await` is allowed and
harmless. A failed command throws an `Error` whose `code`, `fix_hint`, `details` mirror the
SumiError; uncaught → SCRIPT_ERROR with `details.cause`.

### 6.3 Dispatch from scripts

Inside a run the daemon dispatches like a top-level request with these differences: path params
are confined to `root` and `module_paths` (or refused without root); `script: refused` commands →
UNSUPPORTED; no per-command rounds (the run is one round); in `rollback:true` runs
`session.save`, `doc.export`, `snapshot.save|restore|delete` are UNSUPPORTED. DOM cache rule for
Inkscape: before a command with `doc_access` read/write the daemon writes the DOM's edits into the SVG text if there are any;
after a write command it re-reads the tree if the generation changed. At the end of a successful run it flushes once more. Element references held across a write
command are stale (they belong to the old document): re-query by id.

### 6.4 `svg` helpers (`blood/svgdom/js/svg_prelude.js`)

```
svg.root                       // doc.documentElement
svg.byId(id) / svg.$(css) / svg.$$(css) -> Element | null | Element[]
svg.el(tag, attrs = {}, parent = svg.root) -> Element   // SVG namespace, id auto-assigned if absent
svg.text(content, attrs = {}, parent)  svg.path(d, attrs = {}, parent)
svg.uid(prefix = "e") -> unique id
svg.layer(label, {create = true} = {}) -> <g inkscape:groupmode="layer" inkscape:label=label>
svg.layers() -> Element[]
svg.style(el, {prop: value | null}) -> el     // merge into style=""; null removes
svg.bbox(elOrId) -> {x, y, width, height}      // inkscape.query; assigns an id if needed
svg.size() -> {width, height, viewBox: [x, y, w, h]}
svg.toString() -> string
```

### 6.5 `fs`

`read(path) -> string`, `read_bytes(path, {offset, length}) -> Uint8Array`, `write(path, string)`,
`write_bytes(path, Uint8Array|ArrayBuffer)`, `list(dir) -> [{name, kind, bytes}]`,
`exists(path)`, `stat(path) -> {kind, bytes, mtime_ms}`, `mkdir(path)`, `remove(path)`. Writes
create parents. `read` decodes UTF-8 into a JavaScript string, so `.length` counts UTF-16 units,
not bytes: sizes come from `stat().bytes` or `new TextEncoder().encode(s).length`. All paths are confined to the root. Journal: before the first write or remove
of a path in a run, keep its prior bytes (or "absent"); on failure or probe, restore in reverse
order and report `details.files_restored`. Limits: 256 MiB per file read, 1 GiB journal.

### 6.6 The honest boundary

Confined: agent JavaScript (no fs outside root, no network, no processes, no native code, no host
Python, no Inkscape extensions); the commands it can call; the files those commands can touch.
Not confined: GIMP and Inkscape themselves run as the user with
full access — a malicious image or SVG that exploits a GIMP loader or Inkscape parser escapes (`potrace`, run
by `inkscape.trace`, is a third such program, but it only parses a bitmap sumi wrote and runs with a scrubbed
environment and resource limits, §10.1);
`gimp.pdb.run` and `inkscape.action.run` are only as safe as their allowlists; top-level CLI/MCP
requests may name any absolute path (the caller already has a shell). TOCTOU races on paths with
concurrent local processes are out of scope.

SVG references may point under the document's directory, under any `script.run` root used in the
session (each rooted run adds its root),
or under `SUMI_SVG_ALLOWED_DIRS`. In an unsaved document relative references are refused; use
absolute paths under the script root. The check also runs when a script's DOM edits are committed
(when the new SVG text is committed), so a round that adds a forbidden reference fails and rolls back in
that round; a file opened from disk with one opens, but render, export and `inkscape.*` refuse it.

Refusals: PDB procedures matching file I/O, interpreters, plug-in/extension management, GUI,
help, quit and gimprc (a test lists every allowed procedure);
GEGL ops that load or save (`gegl:load`, `*-load`, `*-save`, `gegl:ff-*`); Inkscape actions
`file-*`, `export-*`, `window-*`, `dialog-*`, `quit*`, `app-*`, preferences; SVG references to
anything but `#fragment`, `data:` and files under the document directory or script root
(including CSS `url()`/`@import` and DOCTYPE external entities). A DOCTYPE may declare only entities of plain text: an
attribute default could add an `href` to every element. A reference that does not decode exactly (`%zz`, broken base64) is
refused, as Inkscape could read it otherwise than the check did.

### 6.7 Extensions (`blood/sumi/src/ext_*.blood`)

An extension is a package of JavaScript whose operations behave like commands: JSON in, JSON out, one call. The user installs
it; agents find it (`ext.list`), read about it (`ext.describe`) and run it (`ext.run`). How to write and install one is in
`docs/extensions.md`.

**A run inside a run.** An operation runs in a script run of its own, inside the host call of the script that called it: fresh
globals, the caller's session, round, root and file journal, the time it has left and the heap it does not hold (the
engine tells the host call how much that is). A heap limit or a deep recursion ends only the operation and the caller gets the error; the
deadline and `session.cancel` end both. As a request of its own, `ext.run` is a round whose script is that one call. What a failed
operation changed goes back with the round, not before, as with a function of the script's own. `svg` and `doc` handles
the caller held have to be looked up again if the operation changed the document, as after any command that writes it.

**Permissions.** `document` (change it), `files_read` and `files_write` (under the caller's root). An operation may do what its
manifest **declares**, the user **granted** and the **caller** may do itself; without a root no file effect works. With none of them it computes, reads the
document and reads its own package (`pkg.read`, `pkg.read_bytes`). The daemon checks this where a script calls into it, never in
JavaScript: before each command by its effect, in the path confinement for every file, and after each command and DOM commit
by looking at what the document became. That last check also refuses a new reference to a file without `files_read`, because Inkscape
would read it. A refusal is PERMISSION_DENIED with `details.effect` and `details.reason` (`not_declared`, `not_granted`,
`not_callers`), and the document is as it was before that call. An operation cannot call `ext.*`.

**Installing** asks on the terminal, as does granting; there is no flag to skip it, and over MCP and in scripts both are refused. A package
is checked whole before anything is stored: plain files only (no links), names inside the package, at most 16 MiB and 1,000 files (fixed: a package
is code and small data), a manifest in which every key and schema keyword is known, and no file that is neither reached from
an operation's module nor under `data/`.

**On disk**, under the runtime directory: `extensions/lock.json` (id, version, enabled, granted, source, SHA-256 of every file and of
the package) and `extensions/store/<package hash>/`. A round reads an extension once, hashes every file against the lock,
refuses it on a mismatch, and keeps that copy whatever is installed meanwhile. The change it makes names it (`extensions` in `session.history`).

**Package text is data.** What the author wrote comes back only under `package`, beside a fixed notice that it is not instructions;
control and invisible characters are refused at install and lengths are limited. It is never in the guide, the MCP
server's instructions or a tool's description.

The permissions confine the package, not an agent with a shell, which can write to the runtime directory itself. The question on the terminal
stops an agent from installing by habit, not one determined to.

## 7. Rounds, undo and snapshots

- A **round** is one top-level request with `effect: mutate` (a backend command or `script.run`)
  or a `snapshot.restore`. Before it the daemon takes snapshot `pre` (new `SnapshotId`). On error
  it calls `snapshot_restore(pre)`, drops it, and adds `details.rolled_back: true`. On success, if
  the round mutated (any mutating command ran, or the SVG generation changed) it pushes `pre` onto
  the undo ring, clears nothing else, increments `round`, sets `dirty`; otherwise drops `pre`.
- Files (`blood/sumi/src/files.blood`): everything written for the user goes to `.sumi-part-*` beside the target and is renamed when
  complete. What a script replaces or removes is kept first, as a second name of the same file in `.sumi-undo-*` (a copy where
  links do not work), and recorded in `<session>/files.journal` before it happens. Rollback puts it back; so does the next
  daemon when this one is killed, unless the manifest says the request had finished (`done`), and so does any daemon or
  `session.close` of the same runtime that finds the dead session's lock free, so a session nobody wakes leaves nothing
  beside the user's files. Parts stay beside the target, not in the runtime, because an SVG written elsewhere could carry
  links relative to there. A rollback puts the document's path back with the files. Previews are kept, they explain
  the failure.
- `rollback:true` script runs always restore `pre` and drop it.
- The undo ring holds `undo_depth` (default 20, `SUMI_UNDO_DEPTH`) ids and at most `SUMI_UNDO_LIMIT` bytes (§10.2); the
  oldest is dropped, the newest never. `snapshot.undo
  {steps:k}` restores the k-th newest entry, drops it and the newer ones, `round -= k`. No redo.
- Named snapshots map name → SnapshotId; ids share one counter with round snapshots. They are weighed: when an undo step goes,
  the pixels it shared with the nearest named snapshot are booked on that one, up to the size of its document. Ring and named
  snapshots share `SUMI_UNDO_LIMIT`; the ring gives way, named ones are never dropped, `snapshot.save` warns at half and
  is refused (`RESOURCE_LIMIT`) when they alone reach it.
- `session.open` / `session.new` clear all snapshots and the ring; `session.save` clears `dirty`.
  `session.open` over a document that holds more than a quarter of GIMP's tile cache checkpoints it and restarts GIMP first, as old and
  new together may not fit; if the file does not open, the old document comes back without its history.
- Checkpoints: after a commit, once the daemon has been idle for 2 s, it writes
  `checkpoint_write(<session>/checkpoint.<xcf|svg>)` and updates the manifest; a session that is never idle gets one between
  requests every 2 s or 20 times the last one's duration, whichever is longer; also on park. Before a GIMP round starts, finished rounds
  no checkpoint holds are written to one, unless that takes over 250 ms and more than half the time those rounds took: so a
  timeout or crash costs at most twice the time a checkpoint takes. A round after which the document is more than 1.25 times the
  size of its last checkpoint writes one before it is answered: writing a grown document is what most often takes GIMP down, and
  then the round that grew it fails itself (`executed: true`, "was done, but then") instead of answering ok and leaving it to the
  next command. Crash recovery restores the
  last checkpoint, or the file last opened or saved if that holds a later state and nobody changed it, or the document as created.
- **Never silently older.** `rev` counts every state of the document (rounds, undos, new documents) and is in the manifest before
  each answer goes out; the checkpoint, the file last opened or saved and the document as created carry the `rev` they hold. Whoever
  restores (the daemon after a host death, a new daemon after a killed one) takes the highest and compares. If it is
  lower than `rev`, or named snapshots are gone, that becomes the `notice`: kept in the manifest, returned once by the next command
  instead of running it (`session.info` shows it as `notice` and leaves it), and cleared only when a reply carrying its text was
  written to a client; a stop that turns that reply into `CANCELLED` leaves it for the next command (`run_job`). A loss found while a call is carried out is that call's answer. An error that reached nobody
  is thus given again. A checkpoint is traded for something older only when it is damaged (below), and the loss is then told.
- The manifest announces a checkpoint (inode, time, `rev`) before the rename that puts it in place, so it is known whichever
  side of it the daemon dies on. A new daemon keeps everything its predecessor recorded until the document is loaded,
  and sets aside checkpoints no record mentions. Files are deleted only after the manifest stopped referring to them.
- A daemon that dies takes an Inkscape document with it, so that is written out before each answer (not measurable beside the round, up to 45 MiB).
- An undo goes back before what a checkpoint may hold; one that holds undone rounds is written anew before the undo is answered. The manifest
  keeps the undos since the checkpoint (`undos`), so `lost_rounds` counts rounds that are missing and not revs (`loss_since`).
- **A GIMP whose daemon died writes the last finished round** (`bridge/sumi_bridge/rescue.py`). The daemon tells the bridge which `rev` the
  document is at, before the manifest names it; each snapshot keeps the rev it was taken at. When the connection ends without
  `_shutdown`, the bridge writes the image or snapshot that holds the manifest's `rev`, if the checkpoint is older, to
  `rescue-PID.part.xcf` and renames it to `rescue-PID.REV.xcf`: a file with that name is whole. The dead daemon's caller and the next daemon
  wait while GIMP holds the lock on `rescue-PID.lock`: at most 5 s for it to begin and 60 s to finish. The daemon then puts
  the file in the checkpoint's place. When that fails, as on a full disk (the side file or the manifest cannot be written), nothing is put in
  place: the file is renamed to `unrestored-N`, which no later start takes over, sweeps or overwrites, the checkpoint is loaded, and the notice counts
  the rounds against it and names the file and the reason. If even the rename fails, the file keeps its name and is not swept. A GIMP that is gone holds no lock and costs no wait; the checkpoint and its count remain.
- What a power cut leaves empty or cut short is said once and never passes for whole: an unreadable manifest leaves the session without a
  document, and a damaged checkpoint is not loaded.
- **Damaged or only unlucky.** The manifest holds the length and CRC-32 of the finished checkpoint (`checkpoint_bytes`, `checkpoint_crc`),
  announced together before the rename, beside those of the file it replaces. Both are compared before a host sees the file: GIMP would load the layers that are whole and not
  mention the others, or fill memory on a damaged size. One that differs is kept as `unrestored-N`, the session goes back to the saved or
  blank document, and the next command says so once with the rounds lost. One that is as written, or that cannot be read, is never set aside by sumi,
  whatever a host does with it: a refusal, a crash or a kill can each come from a lack of memory or disk, and only the words of a message, in any
  language, would tell. Each command tries it again and says what the host answered, until `session.open`, `new` or `close` moves it away and
  names it. A manifest without a checksum (0.6.0's) goes by the length alone.
- **Named snapshots are files too.** Before `snapshot.save` answers, `named-N` is whole and the manifest names it; what it replaces is deleted
  after that, and a file no manifest names is swept at the next start. Outside a round the file is a second name (hard link) of the checkpoint,
  which is written first when it is not current: checkpoints are only ever replaced by a rename, never written into, so nothing reaches a
  snapshot through it. Where links do not work, and inside a round, whose state no checkpoint holds, the host writes one. A round's replaced and deleted
  snapshots stay in the manifest until it lands (`before_round`), so one that fails gives them back; new names it saved stay. After a host
  or daemon death they load from their files like after parking. They get to disk (`fsync`) with the checkpoint.
- **Damaged named snapshots go by the same rule** (`look_at`; `file_bytes` and `crc` in their manifest entries, which 0.6.1 did not write). One that is
  damaged, that did not load, or that waits for a document that did not, is `apart`: listed with its `problem`, its file untouched. It is told once,
  when it is found. A start does not try one again that failed to load, as GIMP may have died of it; `snapshot.restore` does. Deleting or replacing it by
  name removes the file; a new document or a close renames it to `unrestored-N` and names it (`unrestored_snapshots`). One
  that cannot be renamed is named where it is, and the manifest keeps it on the list, so that nothing sweeps it.
- **Faults.** Whoever waited for a daemon that died reads the runtime's last line from its log (`fault.blood`), waits for GIMP's file, puts the
  round's files back and answers `INTERNAL_ERROR` with `reason: fault`, not retryable. `scripts/trap-build.sh` builds a sumi that faults on
  demand, for `blood/e2e/src/trap_tests.blood`, and that waits at a place of a round, for `cancel_tests.blood`.
- Host crash (HOST_CRASHED from any backend call): the daemon calls `recover(checkpoint)`,
  clears the ring, loads the named snapshots from their files, returns the original error with `details.recovered: bool`,
  `details.recovered_round` and `details.lost_rounds`, and session.info carries `recovery`. Inkscape's document and history are in
  the daemon, so its crash loses nothing. A whole checkpoint that does not load stays (`unrestored`): each
  following command tries again, and `session.new`/`open`/`close` move it to `unrestored-N.*` in the session directory, which
  nothing deletes, and name it in their reply (`unrestored`). Before those three run, the host is asked for the
  document (a killed process counts as running until its last thread has ended), and one that died unseen is
  recovered and a daemon that died with a document is woken, so their first call is refused with the loss and only a
  repeat discards. An open into the other program starts that host beside the old one and drops the old one only once
  the file has loaded. Requests carry an optional `client` (`SUMI_CLIENT`; each `sumi mcp` names itself); the manifest keeps
  which client made each round since the last checkpoint, and a loss is owed once to every client that made a lost round
  (`owed`), besides the notice the first caller gets.

## 8. Previews and MCP

`render.preview`: the daemon picks `path` (default `<session>/previews/NNNN.png`, NNNN
increasing), asks the backend for the PNG, then computes its stats; with `reference` it compares the two (resizing `b` with Blood's
bilinear filter when the sizes differ), writing `<stem>.diff.png` and `<stem>.cmp.png`. `post.preview` in
script.run does the same after commit and lists every preview in `previews`.

**Print colours** (`cmyk`, `printview.blood`, `icc.blood`). The finished PNG goes through the printer profile and back. A GIMP image is
all picture. In an Inkscape document, text and areas print greys with black ink alone, pictures and filtered parts with four inks. A
second drawing without pictures, filtered parts and coloured gradients, which have four inks throughout, tells which pixels are which.
Where both drawings are the same, as in a photo's black on a black area, the pixel counts as drawn. Opaque black text and see-through
black leave the inks below as they are, so the document is drawn once more without both (`without_black`).

`doc.export {cmyk}` (`pdfcmyk.blood`) takes its inks from the same functions. It reads the PDF cairo wrote, replaces the colours in its
operators, gradients (8 steps between two stops) and pictures, and writes a new file, as an update would keep the RGB pictures.
Transparency masks stay as they are. Anything cairo is not known to write is an error, so RGB never stays behind unnoticed.

- **Black:** opaque black text overprints (`/over gs`). See-through black, also as a group or picture, has the blend mode Multiply
  (`/dark gs`).
- **Half-transparent colours** mix in ink there and in RGB in the preview: at most 8 (CIE94) apart in seven strong colours.
- **Pictures:** what was a JPEG becomes a CMYK JPEG (`jpegcmyk.blood`: quality 90, inverted, with Adobe's marker and `/Decode`), others
  stay exact. JPEG losses can lift single pixels over `max_ink`: by 5 points or more for at most 0.3 % of them in three photos, by 19
  at worst.
- **Spot inks** (`spots.blood`): in the copy Inkscape draws, each fill or stroke in a spot colour gets a colour of its own. The converter turns it
  into a `/Separation` and must find every one opaque on the page, or the export fails with the ids. Cutting lines are left out
  where they stand and painted again at the end of the page (`/over gs`), with the state operators Inkscape wrote for them.
- **PDF/X-4:** links and the structure tree go. The title is the document's `<title>` or "Untitled".

**Black from a CMYK PDF** (`pdfblack.blood`). Without a profile Inkscape shows black ink alone on a line from white to `#231f20`, which
would print in four inks again. At the end of `import_pdf` colours on that line become the grey that prints with as much black ink. This
comes after the picture check, which compares with the PDF as Inkscape shows it. Black with a profile inside the PDF is not on the line
and stays as it came. `data-sumi-inks` on the drawing remembers all this for `print_colors_new`, also when it is saved or placed.

**Motion** (`time`, `times`, `frames`; Inkscape only). Inkscape knows no CSS animation, so sumi works out each moment
(`animation.blood`: rules through `placecss.blood`, `@media` in `cssmedia.blood`, easing and mixing in `motion.blood`) and has Inkscape draw a
copy of the document with the values written in. The session's text, undo history and checkpoint are not touched; the next command
loads the document again. Frames are drawn one after the other and pasted into the strip (`strip.blood`), so ids never meet and memory is
that of one frame and the strip. What cannot be worked out stands still and is named, never guessed. `motion_browser_tests.blood` holds the
values Chromium computes for every property and easing.
Inkscape also loses pieces of a dash that runs over a corner, so stills carry the dashes as cut paths (`outline.blood`); ordinary previews and
PNG exports do so only for the shapes it gets wrong. PDF, EPS and PS are as Inkscape writes them.
A JPG or WebP from Inkscape (`export_still`) is the PNG of the same options, written anew: the JPG by Blood's `image` package on white, 4:4:4 because
4:2:0 blurs coloured text, the WebP by a GIMP as below, because Blood writes no lossy ones.
`doc.export` with `animate: true` (`movie.blood`) draws the frames the same way into the session's scratch directory, then starts a GIMP of
its own that writes the file (`_movie.write`) and is killed afterwards, whatever happened. It is the daemon's child like any host, so the memory
guard counts it, and unlike a session's GIMP it is killed at once on a cancel: it holds no document. Times are rounded from the start of the
animation, not frame by frame, so the whole keeps its length; the answer's times are read back from the file.

**Icons and grids** (`icons`, `pixel_grid`, `grid`; Inkscape only, `icons.blood`). Inkscape draws every icon at its real size, placed by
`fit.blood`, and sumi enlarges it by a whole number, so the pixels are those of the file. The sheet stays within 768 px, the most MCP attaches
unscaled, unless `max_size` allows more. Edges between pixels are read from the shapes (`edges.blood`), because a picture cannot tell a blurred
edge from a curve: only straight upright or level edges on the box of a shape count, whether or not another shape covers them.

**A picture of another shape** (`fit.blood`). One function says where a drawing sits in N by M pixels, for stills, icons and animations and in
both kinds of session: one scale, centred, its first pixel whole so that centring blurs nothing. A size that differs only by rounding is the
drawing's own shape and is filled. Inkscape renders the page with the room around it in one go; it then also draws what lies outside the page,
so the room is cleared afterwards. GIMP scales, then enlarges the canvas. `sizes` (`iconexport.blood`) is a loop above both hosts: every size is
drawn into a part file, then all are put in place. An `.ico` holds RGBA PNGs, the only kind Windows reads there, in sRGB, as it has no
place for a profile.

MCP (`sumi mcp`, stdio JSON-RPC 2.0, newline-delimited): `initialize` (server info, short
instructions from the guide's Model section), `tools/list`, `tools/call`, `ping`. Tools: every spec
with `mcp_tool: true` (name with `_`), plus `sumi_exec {session?, command, params}` for any other
daemon command and `sumi_describe {command?, full?, topic?, query?}`. Each daemon tool's
inputSchema is the command's params plus an optional `session` string (default from `sumi mcp
--session`, else required). Results: `structuredContent` = result, `content` = [JSON text, then
images]. For `returns_image` results the PNG at `path` (or the last of `previews`) is downscaled to
≤ 768 px (`attach: "full"`: 2000 px, or less if the PNG would exceed 3.7 MB) and attached as `{"type":"image","mimeType":"image/png","data":<base64>}`; `attach:
"full"` also attaches the side-by-side comparison; `"none"` attaches nothing. Errors: `isError:
true`, text `CODE: message\nfix: hint`, `structuredContent: {error}`. Relative paths resolve
against the server's cwd. Daemons are spawned on demand. One tool call per core (at least 8, at most 64) runs at once; calls to one session run in the
order sent, and answers are matched by id. `notifications/cancelled` cancels its call wherever it is.
A call's process asks the server before its request goes out (`may_send`, after connecting, so also after a daemon it had to start);
a call cancelled by then does not run. Later the server sends `session.cancel` with the request's id and `coming: true`: the
daemon stops the round, takes the request out of its queue, or remembers the id and refuses the request when it arrives.
Each `tools/call` runs in a process of its own (`sumi mcp-call`, `mcp_apart.blood`; about 3 ms), so a fault costs that call only; the
server keeps the connection, the order of calls, the cards and the request ids that cancelling needs. When nobody reads its answers any
more it exits with status 0: a client that leaves is the ordinary end of a server.

## 9. Session lifecycle

- Spawn: the client tries the socket; on failure takes `daemon.lock` (flock),
  re-tries, else runs `<exe> daemon --session NAME --runtime-dir DIR` detached (setsid, stdin
  null, stdout/stderr → daemon.log) and waits ≤ 10 s for the socket.
- The daemon holds an exclusive flock on `daemon.lock` for its lifetime (a second daemon exits
  with INVALID_STATE), writes `daemon.pid` and `manifest.json` (state running), and serves until
  `session.close`, idle timeout, or SIGTERM (treated like park).
- Stopping a round: `session.cancel`, `session.close`, `session.stop_all` and SIGTERM set the stop flag (`Tick.stop` in
  `blood/sumi/src/host.blood`), as the memory guard does. Script code, DOM work, potrace and the helper programs (`fc-list`,
  `fc-match`, `--version` checks, in `helper.blood`), and a round's picture encodes and writes (every 4 MiB) look at it and end
  the round as `CANCELLED`, rolled back. A round commits by taking the same flag (`Session.commits`): a stop that comes later
  does not reach it, and `session.cancel` answers `cancelled: false` with a `reason`, so a cancel it acknowledged always ends
  `CANCELLED`. A command that changes the document or the session outside a round of the document (`session.save`, `close`,
  `snapshot.save`, `delete`, `undo`) commits before the first change it could not put back. A round begins and ends for stops in
  one step under the hub's lock (`hub_next_job`, `hub_end_round`), where stops are also given, so none is lost or reaches the next.
  `session.new` and `session.open` commit before the host begins loading, so `session.cancel` cannot stop them once it has
  (`cancelled: false`, reason `loading`); a close or SIGTERM still stops the host, and the load answers `CANCELLED`. A host step that
  has not ended 300 ms after a cancel has its host processes stopped, and the session recovers as after a crash. A round still
  running 5 s after any stop ends the daemon (`HOST_CRASHED`, `details.reason` `daemon`); the next command brings the
  document back from its checkpoint.
- Backends start lazily on `session.new`/`session.open`; opening the other kind of file starts that host beside the old one and
  shuts the old one down once the file has opened.
- Idle (default 600 s, `SUMI_IDLE_TIMEOUT_SECS`, 0 = never): with a document, write checkpoint,
  manifest state `parked` (doc_path, dirty, round), exit. Without one, state `stopped`, exit.
- Wake: a new daemon finding `parked` restores the checkpoint via `recover`, keeps `dirty`/`round`,
  sets `recovery: {from: "parked", checkpoint, round}`; named snapshots come back from their files, the undo
  history is gone.
- Watching ([docs/watch.md](docs/watch.md)): the round task appends each committed change to `history/changes.jsonl` after the answer is out
  (`Session.publish`), and `session.watch` is served from there. The states are numbered by `seq`, not `rev`:
  `rev` is used again after a crash. A picture for observers is drawn only while somebody watches and after at least a second and 20 times its
  own duration of quiet; a request can then meet one, but too rarely to add 1 % (`blood/e2e/src/watching_tests.blood` measures it).
- `session.list` reads manifests and pings sockets (never spawns). `session.stop_all` closes each. It and every daemon that
  starts delete the swap files of sessions whose daemon was killed.

## 10. Host processes

GIMP: binary `SUMI_GIMP_BINARY` or `/usr/bin/gimp-console`. Seed profile
`<runtime>/gimp-profile-seed` once (under a lock) by starting the bridge with that directory and
shutting down; copy it to `<session>/gimp-profile` for each session. Bridge files are written to
`<runtime>/bridge/<hash of BRIDGE_FILES>/`. Startup budget 60 s; op budget 300 s or the script
deadline; on budget overrun kill the process group and return HOST_CRASHED with
`details.reason: "timeout"` (the daemon then recovers like any crash). Check the hello: GIMP major.minor
3.2 (warn otherwise), all `gimp.*` registry names present in `ops` (missing ones are logged to
daemon.log and answer UNSUPPORTED "bridge has no handler for <op>").

Inkscape: binary `SUMI_INKSCAPE_BINARY` or `/usr/bin/inkscape`; version from `--version`
(1.4 expected); action list from `--action-list` at start. Every Inkscape process gets
`DBUS_SESSION_BUS_ADDRESS=disabled:` (concurrent instances crash registering on the session bus,
and a desktop Inkscape must never receive our actions), its own `INKSCAPE_PROFILE_DIR`, and
`SOURCE_DATE_EPOCH` (the user's, or 1767268800 = 2026-01-01 12:00 UTC; cairo ignores 0).

Reproducible output: the same document exports to the same bytes in every format. GIMP PNGs omit
the `tIME` chunk and every GIMP export drops thumbnails and comments, and Exif, XMP and IPTC unless `metadata: true` (then sumi writes
the document's own tags, because GIMP's export adds timestamps and random ids); Inkscape PDFs
are dated from `SOURCE_DATE_EPOCH`; PS/EPS lose cairo's wall-clock `%%CreationDate` comment (cairo
ignores the variable there). Tests export every format twice across a clock second.

Never leave a host running: process groups, dying with the daemon, kill after 5 s (GIMP) or 2 s (Inkscape) on shutdown,
and every test uses timeouts. Inkscape's shell ends on `quit` or the end of its input, not on the action `quit-immediate`; the
`shell.history` it writes then is deleted.

### 10.1 potrace (`inkscape.trace`)

The only external program sumi runs besides the two hosts, and the only one that parses a file whose
content an agent chose, so it is treated as a security boundary. Binary: `SUMI_POTRACE_BINARY` or
`/usr/bin/potrace` (read once when the daemon builds the backend); it must be an
absolute path to an executable file answering `potrace 1.x` to `--version` within 10 s, else `HOST_UNAVAILABLE` with the
install hint. `sumi doctor` reports it as an optional check (its absence does not fail `doctor`). Nothing else
in sumi touches it.

- The image path is an `x-sumi-path: read` parameter like any other (confined to the script root in scripts).
  It is opened `O_NONBLOCK` and must be a regular file (a FIFO or `/dev/zero` is refused, not read).
  sumi decodes it with Blood's `image` package (PNG and JPEG only, by content), refuses from the header, before allocating, what would
  need more than a quarter of the machine's memory, and holds the result as one byte per pixel.
- potrace never sees the agent's file: sumi thresholds the pixels (Rec. 709 luma on white, or alpha) into a 1-bit
  PBM it writes itself and pipes that to potrace's **stdin**; the SVG comes back on **stdout**. No path, id or
  colour reaches the command line, which is fixed apart from validated numbers
  (`-b svg --flat -u 100 -t N -a X -O Y [-n] -o -`; `-k` is not needed because sumi does the thresholding).
- The child runs with a cleared environment (`LC_ALL=C` only), its own process group, in the host's scope or dying with the
  daemon, and, where util-linux's `prlimit` is installed, under CPU-time and address-space limits (the machine's memory) as a
  backstop. A 60 s wall budget is shared by all levels (the script deadline if sooner), and at most 48 MiB of stdout and
  16 KiB of stderr are kept. It is a host like GIMP and Inkscape: the memory guard counts it in the session, and a stop
  (§9) or the budget ends it within one look at the flag (about 40 ms); on any of these, on runaway output and after it
  exits, its whole group is killed, so a descendant left holding the pipes dies too. A trace the guard stops answers as a
  guard-stopped Inkscape step (`HOST_CRASHED`, `reason: memory`), since the guard ends every process of the session. The
  document is only changed after every level succeeded.
- potrace's answer is not inserted: the SVG is parsed, its viewBox, `translate scale` transform and single `<path>`
  are checked against the bitmap, and only the path data is kept, re-emitted by a strict tokenizer (`M L C Z`)
  as relative coordinates rounded once per absolute position inside the target box. Anything else in the output
  (elements, attributes, metadata) is dropped unread; malformed data is `HOST_ERROR`.
- Result: one `<path id fill [fill-opacity] d>` per level appended to `parent`, no group, no transform, ids
  checked against the document first. With `levels`, paths are stacked by ink area (largest first) with default
  opacities 1/(n−rank) so the tones step evenly. Inkscape is not involved, so a trace needs no host round trip.
  A level whose shapes are all below `turdsize` (potrace answers `d=""`) is reported in `skipped`. Coordinates
  are written to 1/20 of an image pixel. The result reports `coverage` per level and `image.tones`.
- Binary choice: the environment override stays. It is the same trust as `SUMI_GIMP_BINARY` and
  `SUMI_INKSCAPE_BINARY`, which run every agent script: "fixed" means fixed for the daemon's lifetime and never
  chosen by a parameter. Only whoever starts the daemon sets it (the user's shell or MCP client config; an MCP
  client that does not forward its environment simply gets the default), and an agent that can set a daemon's
  environment already has a shell. No `PATH` search: an absolute default with an override is predictable, and
  the distributions sumi targets install potrace at `/usr/bin/potrace`; elsewhere set the variable.
- With `colors` (`colortrace.blood`) sumi separates the picture itself and potrace outlines one bitmap per colour, without `--flat`, so
  each shape is a path of its own. Similar neighbours are averaged (grain, JPEG noise); the palette is the frequent colours
  of the calm pixels in OKLab, without blends of two others that fill no area; pixels on edges get the nearest colour beside them. The largest
  colour is at the bottom, holes holding only higher colours are filled, and each reaches 5 px under higher ones, but never next to a lower
  one, where it would show. Areas up to `turdsize` join their neighbour. Shapes are counted before potrace runs and refused above
  `max_shapes`. The 60 s cover all of it, and a stop is looked for in every row.
- Not covered: real gradients, partial opacity and strokes in colour tracing, potrace's turn policy, JPEG EXIF orientation, 16-bit PNG precision (reduced to
  8 bits before thresholding); only potrace 1.16 has been run.

### 10.2 Memory

Two separate things: not wasting memory, and not taking the machine down when a step needs more than there is.

**Not wasting memory:**

- babl builds lookup tables of 256 MiB per thread and conversion for colour spaces with alpha: hosts run with `BABL_LUT=0`.
  `BABL_PATH_LENGTH=2`: 1 makes curves up to 4 times slower, more gains nothing. `BABL_LUT=1` in the environment brings the tables back
  where memory is plentiful; GIMP can then run out of it with layers that have a composite space of their own.
- GIMP's own undo is disabled on every image: sumi's ring replaces it.
- Snapshots are kept with a 1x1 canvas, or GIMP would render a projection for each. A layer group still costs about
  2.4 bytes per pixel of its size in each snapshot; hiding the group or the layers in it does not avoid it.
- GIMP would size its tile cache as half of the RAM for each process: sumi gives each host half of the memory that is
  free above the reserve, divided by the open sessions, at least 128 MiB. GIMP reads it only at start. Swap and temporary files go to disk
  (`SUMI_SCRATCH_DIR`, else the runtime dir, else `/var/tmp` if that is RAM-backed; `doctor` warns when all are).
- Undo steps of an Inkscape session share content-defined pieces (`blood/sumi/src/inkhistory.blood`).

**The guard** (`blood/sumi/src/memory.blood`): the daemon's I/O task samples the machine's `MemAvailable` and every cgroup limit
above it, every 400 ms down to 15 ms as headroom shrinks, also while a round runs. Below the reserve, the daemons agree through locked files in
`<base>/sumi-sessions` (the session base above, else `/tmp/sumi-<uid>`) on one victim: the running command that grew most, else the largest session. A script that holds the
memory is stopped before its host. The victim is killed with its cause recorded, and nothing else is decided until the memory is back.

A cgroup's `memory.stat` can lag behind `memory.current` by hundreds of MiB while files are written, which makes new file cache
look like use. Below a quarter of the limit the guard therefore also counts what the cgroup's processes hold, and believes the
larger estimate of what is left.

- Reserve: `min(RAM/16 + 256 MiB, RAM/5)`: 0.8 GiB of 8, 1.3 of 16, 8.3 of 128. It covers what a host can allocate between two samples.
  What the daemon's own script can add before a stop takes hold (one look at the quickest pace, 15 ms, plus the engine's
  largest single copy, 64 MiB) is about 248 MiB at the planning rate of 12 GiB/s, covered from a limit of about 1.21 GiB up, and
  about 118 MiB at a measured 3.5 GiB/s, covered from about 0.6 GiB up. A smaller limit keeps a fifth, which may not cover it.
  `SUMI_MEMORY_RESERVE` changes it or turns the guard off.
- There is no budget per session (`SUMI_MEMORY` sets one if wanted): one session may use all that is above the reserve.
- Undo: `SUMI_UNDO_DEPTH` steps (20) and `SUMI_UNDO_LIMIT` bytes: half of the memory for GIMP, which swaps them out, an eighth for
  Inkscape or when swap is RAM-backed. When older steps
  are dropped for it, `session.info` says how many and why, and one undo always works.
- A new or opened document is refused only if it could not exist in half of the RAM plus the free disk; a script's heap is
  `max_heap_mb` (default: an eighth of the headroom, at least 512 MiB), or three quarters of the headroom if that is less.
- The daemon has no ceiling of its own: like a host it is bounded by the guard, and its scope gets a `MemoryMax` only
  from `SUMI_MEMORY` (5/4 of it, as a host's).
- sumi's own daemon cannot be stopped halfway, it holds the session: an SVG or image is refused by what reading it will take
  (measured per byte, element and pixel) before it is read.
- If the guard is too slow or its daemon is gone, the kernel still picks a host and not the desktop: hosts run in scopes under `sumi.slice`
  (`memory.max` follows the reserve, `OOMPolicy=kill`) where systemd is available, and with `oom_score_adj` 900.
- `RLIMIT_DATA` was tried and dropped: a refused allocation crashes GIMP in ways that look like a bug.

**Disk**: a bounded tile cache in memory and the rest in a swap file is how GIMP works, so sumi sets the cache
size and the swap directory (above) and leaves it at that.

- Before a round, an export or an `fs.write`, the volume has to have a sixteenth of its size free, at most 1 GiB
  (`SUMI_DISK_RESERVE`), else RESOURCE_LIMIT with
  `details.reason: "disk"`. Nothing is sampled after that. `session.save`, previews and undo are exempt: they are the way out.
- GEGL does not fail when its swap file cannot grow: it loses the tiles and prints a warning. The GIMP backend reads the new part of the
  host's log after each request; on such a warning the host is dropped as if it had died, and the document comes back from its checkpoint.
- Other failures next to a full disk get the same `reason` and say which disk.

Failures are provoked in `blood/e2e/src/memory_tests.blood`, inside small capped slices, and in `disk_tests.blood` on small, full
volumes.

### 10.3 Bounds follow the machine

sumi adapts to the resources it has. `blood/sumi/src/resources.blood` works out what it may use (memory from the machine or
its cgroup, cores from its affinity and any `cpu.max` quota, disk from the volume written to) and every bound that depends on
size asks it, and still works on a small machine: the guard's reserve, the default script heap, the array length
cap (a sixteenth of the heap, up to the engine's 2^30), the MCP calls served at once (one per core, 8 to 64) and the disk
reserve. `session.info` and `doctor` say the default heap and where it came from. The rest is fixed, for reasons unrelated
to machine size: protocol and format limits (32 MiB frames, 64 MiB results, the engine's 16 Mi-unit strings, PNG sides),
times a person waits (`timeout_ms` 60 s, the 60 s quiet cap of watchers, helper timeouts), and counts that are not resources
(8 watchers per session, 20 undo steps). Also fixed: the `image.compare` pixel limit (a third of the raster limit) and
the buffer and piece sizes (host lines 256 MiB, Inkscape history pieces 128 KiB), which bound one item rather than the total.

## 11. Out of scope

- GIMP GUI or Inkscape GUI attachment, live viewing of an open desktop window.
- Containing the host processes (bubblewrap/landlock/seccomp): they run with the user's rights (§6.6).
- Multiple open documents per session (use more sessions).
- Redo.
- SMIL animation, spot colours, color management settings.
- Script-Fu, Python-Fu or Inkscape Python extensions exposed to agents.
- GPU, remote/farm execution. This build is for Linux.
- Concurrent requests within one session (they queue).
- For sumi's extensions (§6.7): a registry, fetching over the network, updates, signatures, extensions that come with sumi, extensions
  of a project, extensions that call others, and functions or live elements passed between an operation and its caller. GIMP and Inkscape plug-ins stay blocked.

## 12. Known limits

What a user meets first is in the [README](README.md#limits). Further, by area:

**Containment**
- GIMP and Inkscape are not sandboxed: an image or SVG that exploits one of their parsers is not contained. Agent code is (§6).
  Commands called from the CLI or MCP, outside a script, may name any path the user can read or write.
- An SVG may reference images anywhere below the directory it is saved in; one saved in `$HOME` can reference all of it.
- A GIMP or Inkscape step does not look at the script's `timeout_ms` or a stop: past them its host is stopped, and the
  session recovers as after a crash.

**State and recovery**
- Manifest and checkpoint are forced to disk (`fsync`) when a session has been quiet for 2 s, and after an answer when the last time was 10 s
  ago. A power cut can thus cost the rounds and named snapshots answered in the last 10 s before it, or before the round that was running, and sumi may not
  notice. GIMP dies too and writes nothing then: its rounds since the last checkpoint go as well (§7), which are counted if the
  manifest that names them got to disk.
- A disk that is completely full when the daemon is killed can lose the last rounds unnoticed as well; the answer before that carries `record_warning`.
- GIMP continues without the pixels it could not swap to a full disk. sumi notices after the step, sometimes one round late.
- The memory guard samples: a single allocation larger than the reserve within 15 ms reaches the kernel's OOM killer first.
- Several unnamed callers in one session: only the first to call hears of a loss. Name them with `SUMI_CLIENT`; MCP connections are named.
- A daemon that dies while GIMP is gone, busy with one step for over 5 s, or out of disk or memory loses the GIMP rounds since the last
  checkpoint; so does a crash of GIMP itself. They are counted.
- A fault in `sumi mcp` outside a tool call (reading a message, the cards) still ends the connection.
- A daemon killed during an export can leave a `.sumi-part-*` or `.sumi-undo-*` beside the file until any session starts.

**GIMP**
- Heal and clone need pixels on the target layer (no sample-merged). There is no object, luminance or foreground selection.
- Levels, curves and brightness/contrast work in linear light. Curve, path, format and object properties of GEGL filters cannot be set.
- The area of an editable filter cannot be changed, and does not follow the layer: delete the filter and add it again.
- GIMP itself draws an editable filter made under a selection differently if its pattern depends on the position (`gegl:grid`,
  `checkerboard`, `waves`, `pixelize`, `noise-rgb`): it starts at the selection's corner, not the layer's. Blurs look the same.
  `gimp.filter.merge` before handing the `.xcf` over avoids it.
- `text_overflow` is not checked for vertical text, nor for text drawn with fonts that are missing here.
- `gimp.pdb.run` refuses procedures with file, parasite, display or callback arguments.
- Each round costs about 0.3 s at 1,000 layers and 0.7 s at 2,000. A very large animated WebP can hit the 300 s limit.
- Rebuilding a document can differ by a few levels in some pixels unless the session is `reproducible` (about 4 times slower);
  brushes listed as `random` never repeat.
- `image.compare` and `image.stats` ignore EXIF orientation.

**Inkscape**
- Geometry commands reformat the whole file and invalidate element references a script holds.
- `inkscape.trace` reads PNG and JPEG, traces up to 8 tones or 32 flat colours (gradients become bands), and ignores EXIF orientation. Only potrace 1.16 was tried.
- `inkscape.path.simplify` rounds small corners.
- Path effects: 15 of Inkscape's, computed as Inkscape 1.4.4 does. An object with a clip-path or mask, and effects both on a
  group and on an object in it, are refused. An edited `d` is lost when its effects are computed again.
- `shape-inside` text is drawn by Inkscape only; use `text_to_path` for other programs. Text on a path, right-to-left, Indic and
  letter-spaced text looks right in a PDF but is extracted from it in pieces.
- SVG documents are limited to 256 MiB and 500 levels.

**Clients**
- MCP is tested with sumi's own driver (the conform corpus and `blood/sumi/tests/mcp_concurrency.py`). Clients that start servers without their environment need
  `sumi mcp --runtime-dir DIR`.
- The live card ([docs/live-card.md](docs/live-card.md)) is drawn by Claude Desktop and by OpenCode's desktop application behind
  `experimental.mcp_apps`; other MCP Apps clients are untried. Where a client asks before each tool call, the card stops at the first
  refusal and offers to go on.

## 13. The logo

`assets/logo/` holds the identity: marbling mark, lockups, one-ink marks, 512 and 64 px renders, authored 16 and 32 px icons and the
social preview. It was made with sumi.

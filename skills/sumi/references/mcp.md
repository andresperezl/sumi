# MCP reference

`sumi mcp` is a stdio MCP server (newline-delimited JSON-RPC 2.0) over the same daemons as the CLI. Register it with

```json
{"mcpServers": {"sumi": {"command": "sumi", "args": ["mcp"]}}}
```

or, in OpenCode, `{"mcp": {"servers": {"sumi": {"type": "local", "command": ["sumi", "mcp"]}}}}`. `sumi mcp --session NAME`
sets the default session for every call; without it each call must pass `session`. `sumi mcp --runtime-dir DIR` selects the
runtime root; prefer it to `SUMI_RUNTIME_DIR` because some clients start servers without their own environment. Daemons start on demand on the first tool call. Relative paths resolve against the server's working directory,
so pass absolute paths.

`session_new {reproducible: true}` gives byte-identical GIMP rebuilds without access to the server's environment, at 1.3 to 5 times the build time
(`references/gimp.md` says when it is worth it). Variables that
matter to sumi can also be set where the server is registered: `{"command": "sumi", "args": ["mcp"], "env": {"SUMI_MEMORY": "4G"}}`.

## The 16 tools

Every daemon tool takes the command's own parameters plus an optional `session` string.

| Tool | Command |
|---|---|
| `session_new`, `session_open`, `session_info`, `session_save`, `session_close` | `session.*` |
| `script_run` | `script.run` (attaches the last preview) |
| `snapshot_save`, `snapshot_restore`, `snapshot_list`, `snapshot_undo` | `snapshot.*` |
| `render_preview` | `render.preview` (attaches the image) |
| `doc_export`, `doc_inspect` | `doc.*` |
| `sumi_exec {command: "session.history"}` | what happened to the document so far, with paths of small pictures; also for a parked or closed session. The last call's change is written just after its answer, so it may be missing if read at once |
| `session_list` | lists running, parked and recoverable sessions in this runtime root (`all: true` adds closed ones; no daemon needed). `died`: the daemon was killed; with `recoverable` the next call brings the document back |
| `session_cancel {session?}` | `session.cancel`: stops that session's running round, which answers `CANCELLED` and is rolled back; the session stays open. `cancelled: false` with a `reason` means it came too late and the round answers as usual. Answered at once, beside the blocked call; for another agent on the same server, since a call cannot cancel itself |
| `sumi_exec {session?, command, params}` | any other command, e.g. `gimp.layer.new`, `image.stats`, `inkscape.query`, `session.stop_all` |
| `sumi_describe {command?, full?, topic?, query?}` | `{command}` short signature, `{command, full: true}` schema and examples, `{topic}` a guide section, `{query}` a search |

## The card

In clients that draw MCP Apps (Claude Desktop; OpenCode's desktop app with `experimental.mcp_apps`), `session_new` and
`session_open` show a card under the call: the session's picture, its document and round, and a strip to step back through earlier
changes. It follows the work by itself, reads only the session's history and never runs a command in it. There is nothing to do for
it: the tool session_card is the card's own, hidden from you; do not call it. The card is for the person watching, in clients
with nothing better; a viewer on `session.watch` (as a panel in OpenCode can be) shows more. `sumi mcp --no-card` turns it off.

## The loop over MCP

Open once, then one `script_run` per round with a preview in `post`; the image comes back as a content block after the JSON
text block: at most 768 px, as JPEG when the view is opaque and JPEG is less than half the size (photographs, about a quarter
of the PNG), else PNG; `attach: "full"` sends the view at its own size, up to 2000 px, always PNG. The file on disk
(`previews[]`) is always the full PNG: a client on the same machine can read it there and pass `attach: "none"`.

```json
{"name": "session_open", "arguments": {"session": "edit1", "path": "/work/photo.png"}}
```

```json
{"name": "script_run", "arguments": {
  "session": "edit1",
  "code": "gimp.text.new({text: 'Hello', x: 20, y: 20, size: 48, color: '#ffffff'}); return sumi.doc.inspect({}).layers.map(l => l.name)",
  "post": {"preview": {"max_size": 512}}
}}
```

`post` also takes `snapshot` (a name to save the round under) and `export`. `post.preview` takes `attach` like `render_preview`
(below): `{"post": {"preview": {"attach": "none"}}}` returns about 1 KB and no image. `fail_on: ["text_overflow", ...]` (or `["all"]`) rolls the round back as an error instead of committing it with those warnings.

Result: `structuredContent` is the `script.run` result (`result`, `logs`, `round`, `mutated`, `previews[]`, `post`); `content` is
`[JSON text, image]`. Pass `root` (an absolute directory) to let the program use `fs` and read or write files there.

```json
{"name": "sumi_exec", "arguments": {"session": "edit1", "command": "gimp.layer.set", "params": {"layer": "Hello", "opacity": 80}}}
```

```json
{"name": "render_preview", "arguments": {"session": "edit1", "max_size": 400, "attach": "small"}}
```

`attach` is `"small"` (the new view, default), `"full"` (the view at its own size, up to 2000 px, to judge detail; plus the side-by-side with `reference` if given) or `"none"`.

## After a disconnect, or retrying a call

A round is real only once its call has answered. A call that was interrupted or timed out by the client was cancelled:
its round did not run or was rolled back, unless it had already committed. A call whose answer never came because the server or the connection died may still have run:
without a cancel the round commits in the daemon whether or not anyone is left to hear the reply. Do not send it again blind; ask `session_info` first and compare `round` with the
`round` of the last answer you did get:

- one higher: the call committed; do not repeat it;
- the same: it did not change the document (it failed, was rolled back or changed nothing); send it again;
- lower: an undo ran, or rounds were lost in a crash: `recovery` in `session_info` says so, and the next other call does not run
  but names them (below).

`session_info` waits for a call still running in that session, so the answer counts it. `round` counts committed rounds that
changed the document; `snapshot_undo` lowers it, `session_open` and `session_new` set it to 0. It holds as long as no other
client uses the session meanwhile. Each `sumi mcp` is a client of its own: when several share a session, each that made a
lost round is told once, on its next call.

When a daemon, GIMP or Inkscape dies, sumi brings the document back from its checkpoint. If that is what you last saw, nothing
is said: silence means nothing was lost. If rounds were lost, the next call does not run and says so first (`HOST_CRASHED`,
`details.executed: false`, `details.lost_rounds`); `recovery` in `session_info` says where the document came from.

Each tool call runs in a process of its own. A fault inside sumi (`INTERNAL_ERROR`, `details.reason` `fault`) therefore never ends the
connection or the calls beside it. If the fault was in the session's daemon, the round, the undo history and the named snapshots
are gone and the document is as before the round; in the call's own process it costs that call only.

## Lookups need no session

Catalogue lookups (`gimp.filter.list`, `gimp.filter.describe`, `gimp.font.list`, `gimp.brush.list`, `gimp.pdb.search`,
`gimp.pdb.describe`, `inkscape.action.list`, `inkscape.font.list`) work without `session`: they then run in a session of their
own, `lookup-gimp` or `lookup-inkscape`, that holds no document. `sumi_describe {query}` searches sumi's commands, not GEGL
filters: for those ask `gimp.filter.list {query}`.

## Reading the guide

```json
{"name": "sumi_describe", "arguments": {"topic": "GIMP"}}
```

Topics: Model, Sessions, Scripts, GIMP, Inkscape, Snapshots and undo, Previews, Memory, Extensions, Errors, Containment. `{"query": "round corners"}`
finds the command for what you want to do, best first; `{"command": "gimp.filter.apply", "full": true}` gives parameters, results and examples.

## Errors

A failing call returns `isError: true` with two text blocks: `CODE: message` plus `fix: hint`, then the full error JSON
(`code`, `message`, `fix_hint`, `retryable`, `details`). There is no `structuredContent` on errors. Codes, `details.rolled_back`,
`details.cause.code` and `SCRIPT_ERROR` behave as on the CLI (`sumi_describe {topic: "Errors"}`); there are no exit statuses.

## Sessions and shutdown

Use a unique session name per task (`session_list` shows what exists); close only your own with `session_close`, or call
`sumi_exec {command: "session.stop_all"}` when you own the runtime. One request runs at a time per session; use another session for
parallel work. One `sumi mcp` runs calls to different sessions at once (one per core, 8 to 64) and answers each when it finishes, so answers can
come in another order; calls to one session run in the order sent. Cancelling a call (`notifications/cancelled`, sent when the user interrupts a turn or the client times the call out)
keeps it from running while it waits its turn or its session starts, and rolls its round back once it runs; the call gets no answer.
A round that has already committed, a document that is loading and a `session_close` already sent are not stopped. A client that goes away without cancelling
does not stop the round: it finishes and lands. A session parks after 10 idle minutes and wakes on its next call with its document and named snapshots; undo is
cleared. Client timeouts: rounds that run long (large filters) can take seconds; set `timeout_ms` in `script_run` for them.

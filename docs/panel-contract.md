# The OpenCode panel's contract

The OpenCode panel shows sumi sessions beside the chat. It reads only what is listed here; everything else in these
outputs may change without breaking it. `blood/conform/corpus/33-panel-contract.json` checks this contract.

## Finding sumi

The plugin's `command` option, else `sumi` on `PATH`, then `~/.local/bin/sumi`.

## `sumi --version`

Prints `sumi X.Y.Z` on stdout and exits 0. The panel takes the first `\d+\.\d+\.\d+\S*` as the version, so nothing
three-part may come before it; a note after it, such as `(blood 0.0.22)`, is fine. Major 0 with minor below 2 is too
old. A `--version` that fails or prints no `X.Y.Z` stops the lookup: the next candidate is not tried. The panel
restarts its watch when the string changes.

## `sumi session.watch --all`

One flushed JSON object per line.

- Every line: `watch` (1 is processed; any other number stops the watch as newer), `session` (lines without it, such
  as `alive`, are skipped) and `type`.
- `session` lines: `state` (the panel acts on `running`, `parked`, `closed`, `died` and `unsupported`), `name`,
  `at_ms`, `seq` (a smaller non-zero `seq` means a new session reusing the name), `origin` (only the keys
  `ai.opencode/sessionID` and `OPENCODE_SESSION_ID` are read) and `frame`, with `seq`, `path`, `width` and `height`.
  A `frame` that is null or absent leaves the previous picture showing.
- `change` lines: `seq`, `at_ms` and `origin`.
- `frame` lines: `seq`, `path` (absolute and readable from disk), `width` and `height`.
- `error` lines: `error.code == "RESOURCE_LIMIT"` and `session`.

Not read: `backend`, and on change lines `doc`, `kind`, `round`, `cmd`, `client`, `width`, `height` and `same_as`.

The process may exit at any time; the panel shows the last 400 characters of stderr and does not read the exit
status.

## `sumi session.history --session NAME --limit N [--before SEQ]`

Called with `--limit 10000`, `--limit 1000`, and `--before SEQ+1 --limit 1`, which relies on `--before` being
exclusive.

- stdout is one JSON object whose `changes` come oldest first.
- Each change: `seq`, `doc`, `kind`, `round`, `origin`, `at_ms`, `same_as`, `lost_rounds` (for `recovered`) and
  `frame`, either `{path, width, height}` or null.
- The kinds with titles are `new`, `open`, `undo`, `restore` and `recovered`.
- The top-level `seq` and `more` are not read.
- An error is a non-zero exit with `{"error": {"code", "message"}}` on stdout; only `NOT_FOUND` is acted on.

## Origin

A change's `origin` records the MCP request's `_meta` (`ai.opencode/sessionID`) and the variables `SUMI_ORIGIN_ENV`
names (such as `OPENCODE_SESSION_ID`).

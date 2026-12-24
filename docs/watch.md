# Watching a session

Anyone may follow a session from outside: a terminal user, a web page, another agent. An observer reads. It never creates, wakes,
recovers, changes or keeps alive a session, and never issues a command in it.

## The contract

An observer runs the `sumi` binary on the same machine, as the same user, with the same `SUMI_RUNTIME_DIR`. It needs two commands and
no knowledge of sockets or of sumi's files.

### `sumi session.watch --all` (or `--session NAME`)

Runs until it is stopped and writes one JSON object per line, flushed. It finds sessions by itself, including ones that start later,
stays through parking and daemon restarts, and attaches again without waking anything. `--all` begins with every session that is open or
parked, and with the closed ones that have a history. What happened before it started is for `session.history` to tell.

```json
{"watch":1,"session":"poster","type":"session","state":"running","backend":"gimp","name":"poster.xcf","seq":41,"at_ms":1797999990000,"frame":{"seq":41,"path":"/home/me/.sumi/sessions/poster/history/000041.png","width":724,"height":1024},"origin":{"com.example/chat":"c-17"}}
{"watch":1,"session":"poster","type":"change","seq":42,"doc":3,"kind":"round","round":7,"cmd":"script.run","client":"mcp-81","origin":{"com.example/chat":"c-17"},"at_ms":1798000000000,"width":2480,"height":3508,"same_as":null}
{"watch":1,"session":"poster","type":"frame","seq":42,"path":"/home/me/.sumi/sessions/poster/history/000042.png","width":724,"height":1024}
{"watch":1,"session":"poster","type":"change","seq":43,"doc":3,"kind":"undo","round":6,"cmd":"snapshot.undo","client":"mcp-81","origin":{"com.example/chat":"c-17"},"at_ms":1798000004000,"width":2480,"height":3508,"same_as":41}
{"watch":1,"session":"poster","type":"session","state":"parked","backend":"gimp","name":"poster.xcf","seq":43,"at_ms":1798000004000,"frame":{"seq":43,"path":"/home/me/.sumi/sessions/poster/history/000041.png","width":724,"height":1024},"origin":{"com.example/chat":"c-17"}}
{"watch":1,"type":"alive","at_ms":1798000019000}
```

| Line | When | Fields |
|---|---|---|
| `session` | first for each session, then whenever `state` or `name` changes | `state`: `running`, `parked`, `closed` (sumi closed it, or stopped it without a fresh checkpoint: it may still wake with its document), `died` (its daemon ended without a close or a park: killed, crashed, or the machine stopped), `unsupported` (its daemon is older than this). `name`: the document's file name without its directory, null before it has one. `backend`: null without a document. `seq`, `at_ms`: its latest change, 0 and null if none. `frame`: the newest picture there is, `{seq, path, width, height}` or null; `origin`: that of the latest change that has one, or null |
| `change` | the document is now in another committed state | `kind`: `new`, `open`, `round`, `undo`, `restore` (a named snapshot), `recovered` (brought back after a crash, with `lost_rounds`) |
| `frame` | a picture of the state after change `seq` is ready | `path`, `width`, `height` |
| `error` | this session cannot be watched for now, because it has 8 observers already. Said once; the command goes on trying | `error`: `{code, message, fix_hint, …}` |
| `alive` | after 15 s without another line; belongs to no session | `at_ms` |

- **`seq` is the identity of a state.** It only grows, for as long as the session's directory exists, across restarts and documents.
  `round` is a label: it goes back on undo, starts again with each document, and repeats.
- `doc` grows with every `new` and `open`: it separates one document's story from the next.
- `same_as` is the earlier `seq` whose state is back after an undo, restore or recovery, or null when that is not known. The changes in
  between happened and stay in the history, but are no longer part of the document.
- `extensions` lists the extensions a round used, as `id@version`; it is absent when there were none.
- `client` is the connection or program, null without a name. `origin` is on whose behalf it acted, in the caller's own words (below), null
  if it said nothing. Both, and `cmd`, are null for `recovered`, which nobody asked for.
- `width` and `height` are the document's, in its own units: pixels in GIMP, units of the viewBox in Inkscape.
- `alive` lets the command notice that its reader is gone: the write fails, it ends, and its place is free. Readers can ignore it.
- A new picture or origin alone brings no `session` line: `frame` and `change` lines tell of those.
- Readers ignore fields, kinds and line types they do not know. `watch` rises only if an existing one changes meaning.

### Whose change it is

sumi passes on labels it does not interpret, as an object of strings:

- **MCP:** the string entries of the `_meta` that came with the tool call, under their own names. Nothing to configure.
- **Command line:** the variables named in `SUMI_ORIGIN_ENV` (`SUMI_ORIGIN_ENV=CHAT_ID,TASK_ID`), under their own names. Only variables
  named there are read. The list is constant, so it is set once, wherever the program that runs the commands gets its environment.

The viewer knows which name it looks for; sumi knows none. MCP's own entries (`progressToken`, `io.modelcontextprotocol/…`) are left out, as
is anything beyond 16 entries or 256 bytes per value. A label is a claim, not proof: good for sorting, not for permissions. It is separate
from `client`, which decides who is told of lost rounds.

### `sumi session.history --session NAME [--limit N] [--before SEQ] [--after SEQ]`

What happened so far, from disk, also for a parked or closed session: `{"seq":43,"changes":[…],"more":true}`, each change as above plus `frame`
(`{path,width,height}` or null). It returns the **newest** N (default 50) of those before and after the given `seq`, oldest first; `more` says
that older ones were left out, to be had with `--before` the first one returned. To miss nothing, start `session.watch` first, then read the history, and drop what has a `seq`
already seen. After a reconnect the same, with `--after` the last one seen. The change a call made is written just after its answer, so a history read at once may not have it yet; the answer itself says what the call did, and `session.watch` is the way to know what is newest.

### Pictures

PNG, the whole canvas, longest side at most 1024 px and never enlarged, transparency kept. A file is complete when it is announced
and never changes. It may be deleted later to save space: a missing file means just that.

### Guaranteed

- A round that failed, was rolled back or only probed (`rollback: true`) never appears, nor does a state in the middle of a round.
- Changes arrive in order, each once per `session.watch`, and only after the agent's own answer was sent.
- While somebody watches, the latest state gets a picture once the session is quiet.
- Watching does not count as activity: a watched session parks when an unwatched one would.
- A slow or stuck observer delays nobody.

### Not guaranteed

- A picture for every change. Rounds in quick succession share the last one's.
- The last change before a daemon is killed may be missing. The next daemon then reports the state it brought back.
- Pictures of rounds made while nobody watched, unless the agent previewed them itself.
- That a round is running, or how far it is; there is no line for it.
- More than 8 observers of one session at once (as in Baku): a ninth gets an `error` line and the first place that is given up.

## How it works

- **Learning of changes.** After the answer to a request has gone out, the executor compares the document's state with the one before and
  appends one line to `<session>/history/changes.jsonl`. This is the one place where rounds, undo, restore, new documents and recovery all
  pass, so nothing is added to the round itself. It happens whether or not anybody watches.
- **Reaching observers.** `session.watch` is one long request on the daemon's socket, answered by its connection thread and never queued for
  the executor. The thread holds a position (`seq`) and reads on from there when it is woken, so there is no queue that a slow observer
  could fill. Lines travel as the protocol's existing `progress` frames between keepalives. The only addition to the wire format is an optional
  `origin` on a request, which an older daemon ignores.
- **Between daemons** the command reads the manifests of the runtime directory twice a second and connects only to a socket that is there.
  A closed session is known by its `history/`, where its last name is kept.
- **Pictures** are the executor's lowest priority: drawn when somebody watches, the answer is out and the session has been quiet for 20
  times as long as the document's last picture took, one second at least and 2 s when that is not known. Where a picture takes more than 1.5
  times as long as the agent's own rounds, the quiet grows by as much. The agent's rounds count by the median of the last nine
  that changed the document, the quiet is 60 s at most, and a picture still owed is drawn when a watched session parks or closes. One is drawn for the latest state only,
  and none without a change. None is drawn when memory or disk is short; one that fails is not tried again before the next change.
- **For nothing:** a whole-canvas preview the agent asked for after a round (`render.preview`, `post.preview`, at least 512 px or the
  document's size) becomes that change's picture, watched or not; a larger one is made small on a thread of its own. A state named by `same_as` uses the picture it already has.
- **GIMP** draws the thumbnail of a duplicate, which shares its pixels: an image that was drawn itself makes every later edit a little slower. Before drawing, finished rounds are checkpointed by the rule that applies
  before a round, so a GIMP that dies while drawing loses no more than one that dies in the next round. **Inkscape** loses nothing in a crash,
  and drawing leaves the document loaded for the next command.

**What an agent can feel.** A viewer may watch all day, so this has to hold for every round, not now and then. A request that arrives while a
picture is being drawn waits for the rest of that one picture: up to about 30 ms in GIMP and 20 ms in Inkscape on small documents, 0.6 s and 0.7 s on the
very large ones measured. Those are drawn accordingly later: after 20 s of quiet if a picture takes 1 s, and more if the rounds are quicker
than that. An agent that works without pauses never meets one.
That, and the remote chance of a crash while drawing, are the only ways in which watching is not free.

**Checked before release:** the same series of rounds with and without a watcher, on a small and a very large document, in both backends, with
no pauses and with pauses of random length. Total waiting may grow by at most 1 %, and no request may wait for more than one picture. If that
fails, pictures become something an observer has to ask for; the rest of the contract stands without them.

## What it keeps on disk

`<session>/history/`: about 300 bytes per change, and the pictures. At 200 MiB of pictures per session (`SUMI_HISTORY_LIMIT`: a size, or `off`)
a tenth of them goes, from the older half, those closest to their neighbours first, so that the beginning of a design stays visible, only
more coarsely. Of more than 10,000 changes the oldest are dropped. A history outlives `session.close`, because looking back is mostly done afterwards; it is deleted 30 days after the
session was last used, when any daemon starts; only the last `seq` stays, so that none is used twice. `previews/` belongs to the agent and is left as it is.

## Compared with Baku

The same: one long request per observer, a lower priority than any command, no hold on the idle timer, never creating or waking a document, at
most 8 observers, changes that may be merged. Different, and why:

- **A command instead of a socket protocol.** Baku documents its sockets because its viewers run on other machines. Ours are local, and a
  process that prints lines works the same from any language and on every system.
- **Paths instead of image bytes**, for the same reason.
- **A history.** Baku's watch starts at the present. Looking back is half of what was asked for here.
- **Not carried over:** tokens, remote peers, binary frames, previews on request with chosen settings.

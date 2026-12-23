# The live card

A picture of the session inside the conversation, in clients that draw MCP Apps (`io.modelcontextprotocol/ui`). `sumi mcp` serves it;
nothing else is installed. It is one more observer under the contract in [watch.md](watch.md) and is built on it.

## What the user sees

When the agent opens or creates a document, a card appears under that call: the picture, the session and document name, the round, and
"running", "parked" or "closed". It follows the work for as long as it is on screen. Under the picture is a strip to step back through
earlier changes; stepping back stops following until "Live" is clicked. Where the client offers it, "Keep in view" asks for
picture-in-picture and "Full size" for the whole window (`ui/request-display-mode`); where it does not, the button is not shown. Nothing in
the card changes the document or writes to the conversation.

**What it does not give.** It exists only after the agent opened a document in this conversation: a session continued in a new conversation
has no card. It scrolls away with its message unless the client can move it. It shows one session. It is late by up to its polling interval.
Where a viewer following `session.watch` can sit beside the conversation, as a panel in OpenCode can, that viewer has none of these limits.

## Clients

`sumi mcp` is a local program that speaks stdio, so the client has to run local servers.

| Client | Card |
|---|---|
| Claude Desktop | drawn; restart it after adding sumi to its configuration; offers "Full size" |
| OpenCode desktop | drawn behind `experimental.mcp_apps`; offers neither display mode |
| OpenCode's web client | not drawn: it does not draw MCP Apps |
| Other clients that implement MCP Apps and run local servers | should draw it; untried |
| Clients that only reach servers over the internet | no: sumi runs on the user's machine |
| Terminal agents | no card; nothing changes for them |

## The protocol

Everything below applies **only if the client declared the extension**; for every other client each answer stays byte for byte what it
was, and `sumi mcp --no-card` makes that so for all clients.

**Negotiation.** The client's `initialize` carries the first of these, and the answer has the second:

```json
{"capabilities":{"extensions":{"io.modelcontextprotocol/ui":{"mimeTypes":["text/html;profile=mcp-app"]}}}}
{"capabilities":{"tools":{"listChanged":false},"resources":{},"extensions":{"io.modelcontextprotocol/ui":{}}}}
```

`resources` is declared because some clients show an error in place of the card without it.

**The view, named on two tools** (`session_new` and `session_open`), and one more tool in `tools/list`:

```json
{"name":"session_open","_meta":{"ui":{"resourceUri":"ui://sumi/card.html"}}}
{"name":"session_card","description":"State, changes and picture of a session, for sumi's own card","annotations":{"readOnlyHint":true},
 "inputSchema":{"type":"object","required":["session"],"properties":{"session":{"type":"string"},"card":{"type":"integer"},
  "after":{"type":"integer"},"before":{"type":"integer"},"frame":{"type":"integer"},"shown":{"type":"integer"}}},
 "_meta":{"ui":{"visibility":["app"]}}}
```

**`resources/read`** of `ui://sumi/card.html`:

```json
{"contents":[{"uri":"ui://sumi/card.html","mimeType":"text/html;profile=mcp-app","text":"<!doctype html>…",
 "_meta":{"ui":{"prefersBorder":true}}}]}
```

No origins are declared, so the client applies its strictest policy: no network at all, pictures only as `data:` URLs.

**The card's identity**, on the result of those two tools. `_meta` goes to the view and is not meant for the model:

```json
{"_meta":{"io.github.andresperezl.sumi/card":{"session":"poster","card":3}}}
```

Between view and client, by `postMessage`: the view sends `ui/initialize`, `ui/notifications/initialized`,
`ui/notifications/size-changed` (its own height), `tools/call` and, on a click, `ui/request-display-mode`. It understands
`ui/notifications/tool-input`, `tool-result`, `tool-cancelled` and `host-context-changed`, and answers `ping` and `ui/resource-teardown`.

A client that speaks the 2026-07-28 core protocol tries `server/discover` first and falls back to `initialize` on the "method not found"
that sumi returns.

## Tools and who sees them

- **The card hangs on `session_new` and `session_open`, not on `script_run`.** A card belongs to one call, and some clients keep old
  cards running: fifty rounds would make fifty live cards. Tying it to opening also means that the agent needs no instruction and the model
  sees no extra tool.
- **`session_card` is the only added tool.** `visibility: ["app"]` obliges the client to hide it from the model. One tool and not two,
  because clients may ask the user for permission per tool.
- One call answers everything: the state, the changes after `after` (or the newest 50 before `before`), and as an image block the picture of
  `frame` (or of the newest change before it in the same document that has one), else the newest picture if the card shows another (`shown`). `shown` is apart
  from `after` because a picture is often drawn after its change was told, once the session is quiet. Changes come without paths or sizes.
- **Picture size.** Clients limit what a tool result or a message between view and client may carry. The picture is sent at up to 768 px
  as JPEG and made smaller until it is under 100,000 characters of base64.

## What the view is made of

One HTML file with its script and style inside, compiled into the binary with `include_str!`. No build step and no dependency: the
extension's SDK is optional. A test keeps it under 24 KB. It uses the client's colours and fonts where given, and reports its own height,
so it shrinks back after "Full size".

## Keeping the watch contract

- **The agent does not wait for the card, nor the card for the agent.** The agent's messages are handled in their order on one thread of
  their own, and each `session_card` on a thread of its own; the reader only sorts them. Answers are written as whole lines.
- **It never reaches the session as a command.** `session_card` reads `history/` and the session's manifest, and tells "running" from the
  daemon's lock, as `session.watch` does. `sumi mcp` holds one `session.watch` per session shown, however many cards there are. That wakes
  nothing, does not count as activity, and takes one of the eight places.
- **It counts as watching only while somebody can see it.** The view polls every 2 s, and every 10 s after a minute without a change. It
  stops when hidden, when the session is closed and cannot resume (`recoverable` false), and after 30 minutes without a change ("Go on" resumes). `sumi mcp` drops the watch 30 s
  after the last poll, and from then on no pictures are drawn for it. Clients differ in whether a card scrolled out of view counts as
  hidden.
- **A poll costs little.** A poll that finds the history unchanged by its size and time does not read it again: well under a millisecond
  and a few hundred bytes, however long the history.
- **Old cards stop by themselves.** `card` counts up per process. A card that is told of a newer one for its session keeps its last picture
  and stops polling. sumi decides this, because cards cannot see each other in every client.
- **Refusals.** A client may put each call from a card through the same permission check as the model's. Where that is set to ask, polling
  would ask again and again, so the view stops at the first refusal, says so, and offers "Go on". It never has two calls open.

## Tests

In the MCP crate, against a real daemon with the pretended backend: the messages, unchanged for clients without the extension and with
`--no-card`; following, stepping back and paging; a newer card superseding an older one; no backend call from any poll; a 3000×2000
photograph sent under 100,000 characters; and the card answered within a round of 2 s, over the real stdio loop. The view's script
runs in node against a pretended host (`tests/card_view.mjs`, where node is found): a click or poll asked for while a call is out waits
its turn rather than being lost, and never are two calls out at once.

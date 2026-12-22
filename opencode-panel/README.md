# sumi panel for OpenCode

A panel beside the conversation in OpenCode's desktop application that follows sumi.

- It shows the sumi sessions this conversation, or one of its subagents, has changed, opens on the latest, and updates as each round finishes. A switch in the header lists every sumi session on the machine instead; it is remembered with the app.
- It looks back through how a design came to be: a strip of earlier pictures, arrow keys, and states that were later undone marked as such.
- A picture opens full size on a click. Other sessions are one menu away.

It reads sumi through `sumi session.watch` and `sumi session.history` ([docs/watch.md](../docs/watch.md)) and changes nothing.

## Use

Add the directory to `plugins` in `opencode.json` or `opencode.jsonc`, then open the panel with `/sumi` or `Mod+Shift+U`. The path must be absolute. In a sumi release the plugin sits next to the skill, in `opencode-panel`:

```jsonc
// Linux and macOS
{ "plugins": ["{env:HOME}/.local/share/sumi/current/opencode-panel"] }
// Windows
{ "plugins": ["{env:LOCALAPPDATA}/sumi/current/opencode-panel"] }
```

`current` is the link the installer keeps to the newest version. Use your own prefix if you installed sumi with `SUMI_PREFIX`.

OpenCode takes the entry when the file is saved and asks "Enable plugin "sumi"?". The panel needs one permission, `server-rpc`: calling its own server half. OpenCode asks again whenever an update changes the panel's files.

The plugin needs sumi 0.2.0 or newer on the machine that runs OpenCode's server. Without it, or with an older one, the panel says so, and notices an install or update within about fifteen seconds. It looks for `sumi` on `PATH`, then in `~/.local/bin`.

### Options

```jsonc
{ "package": "/path/to/opencode-panel", "options": { "command": "/opt/sumi/bin/sumi", "runtimeDir": "/data/sumi" } }
```

- `command`: the sumi to run, as a string or an array. Default: `sumi` on `PATH`, else `~/.local/bin/sumi`.
- `runtimeDir`: sumi's `SUMI_RUNTIME_DIR`, if your agents do not use the default.

### After updating sumi

- The watch restarts on its own, within about fifteen seconds, when the `sumi` it runs is replaced.
- The panel and the plugin's server half keep running the version OpenCode loaded. Restart OpenCode, and its background service if you run one, to load the new one.
- OpenCode loads the plugin from the real directory behind `current`. The installer keeps the previous version until the next update. When it removes the version OpenCode loaded, the plugin stops and the panel goes blank until OpenCode restarts.

## Which sessions are this conversation's

sumi records, for each change, the `origin` its caller gave: OpenCode's session id, from the MCP tool call or from the shell tool's environment. A sumi session is this conversation's when that conversation, or a subagent below it, made a change in it. The panel reads every session's owners from `sumi session.history`, and subagents are tied to their parent through OpenCode's session records.

Sessions it cannot attribute are hidden unless the switch is on, and are never guessed:

- a session opened or driven from a terminal, or by a client that sends no origin;
- a session only read, or changed without an origin, by this conversation;
- changes older than the history sumi keeps: the newest 10,000, for 30 days after the session was last used.

A session two conversations changed belongs to both. While owners are being read after a restart, the panel says it is looking.

## How it works

- `src/` is the server half. It runs one `sumi session.watch --all` per OpenCode server, reads `sumi session.history`, and serves the panel through OpenCode's plugin RPC. It never issues a command in a session.
- It adds `OPENCODE_SESSION_ID` to `SUMI_ORIGIN_ENV` in the agent's shell, so that sumi records which conversation made each change. Over MCP sumi records that by itself.
- `gui/` is the panel.
- While the server runs, sumi has an observer, so it draws a picture when a session goes quiet whether or not a panel is open. A picture arrives a second or two after the agent pauses, later on very large documents; the panel says "Picture pending" until then.
- With eight other observers on a session, the panel reads the history every few seconds instead.

## Notes on OpenCode

Written for the desktop application of OpenCode 2.6, on Linux; the GUI plugin contract it uses (1.22) is experimental and may change. The web client, macOS and Windows have not been tried: the paths above for macOS and Windows follow sumi's installers.

- Each directory gets its own copy of a plugin module, so process-wide state lives on `globalThis`.
- The first RPC into a directory that has not loaded yet fails with `rpc.unavailable`; the panel retries.
- `Images.Load` of a data URL decodes, up to 2^24 characters. `Images.FromEncoded` does not decode base64.
- OpenCode drops loaded images it has not drawn lately, and the same source then fails with "no such image". The panel checks each image on every draw and loads it again.
- A plugin entry is a local plugin only when it is an absolute path. `{env:NAME}` is filled in before that. Anything else is handed to npm as a package spec.
- Approval follows the files of `gui/`, not their path or the server half.
- A package install brings in every dependency, and this plugin's only one, `@opencode/plugin`, is provided by OpenCode, so it is a development dependency.

## Develop

`bun test`. The tests need Bun and nothing installed; sumi is replaced by `test/fake-sumi.mjs`. They write only to the system's temporary directory.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/sumi-dark.svg">
    <img src="assets/logo/sumi-light.svg" alt="sumi" width="440">
  </picture>
</p>

GIMP and Inkscape for AI agents.

Both run warm and headless. No plug-ins, no arbitrary Python: agents write confined JavaScript, every round commits whole or rolls
back exactly, and a cheap preview shows the result. Use it from the command line (`sumi`) or over MCP (`sumi mcp`).

Runs on Linux x86_64 with glibc 2.36 or newer, macOS on Apple silicon (11 or newer) and 64-bit Windows 11. Needs GIMP 3.2 and
Inkscape 1.4, which it does not install.

## Install

On Linux or macOS:

```sh
curl -fsSL https://raw.githubusercontent.com/andresperezl/sumi/main/install.sh | sh
```

On Windows, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/andresperezl/sumi/main/install.ps1 | iex
```

On Linux and macOS this puts the latest [release](https://github.com/andresperezl/sumi/releases) in `~/.local/share/sumi` and
links `~/.local/bin/sumi` to it; on Windows it puts it in `%LOCALAPPDATA%\sumi` and adds its `bin` to your user PATH, which
uninstalling takes out again. Each says whether GIMP and Inkscape were found. The download is checked against the release's
`SHA256SUMS`, which comes from GitHub too. Run it again to update. For one version, or to remove sumi:

```sh
curl -fsSL https://raw.githubusercontent.com/andresperezl/sumi/main/install.sh | sh -s -- --version 0.4.0
curl -fsSL https://raw.githubusercontent.com/andresperezl/sumi/main/install.sh | sh -s -- uninstall
```

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/andresperezl/sumi/main/install.ps1))) -Version 0.4.0
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/andresperezl/sumi/main/install.ps1))) uninstall
```

Releases are not signed. Installed this way, the files are not marked as downloaded (the install tests check this); on macOS sumi
carries only the ad-hoc signature every Apple silicon program has. An archive fetched with a browser
is marked: macOS may then refuse to open it (`xattr -d com.apple.quarantine` removes the mark) and Windows SmartScreen may warn
(`Unblock-File` removes it).

sumi looks for GIMP and Inkscape in `/usr/bin` on Linux, in `/Applications` on macOS, and under `Program Files` or
`%LOCALAPPDATA%\Programs` on Windows; `SUMI_GIMP_BINARY` and `SUMI_INKSCAPE_BINARY` point it elsewhere. `potrace` 1.16 is
optional, for tracing pictures into paths; on Windows it is found on PATH or through `SUMI_POTRACE_BINARY`. Sessions live in `~/.sumi` (or `SUMI_RUNTIME_DIR`; on a
memory-backed directory such as tmpfs, their checkpoints count as memory in use); on Windows that is `%USERPROFILE%\.sumi`. The
first GIMP session takes about 6 s on Linux, later ones about 1.5 s; on macOS and Windows the first one after installing GIMP can
take up to a minute.

GIMP and Inkscape run with a profile and a data directory of sumi's own, in that directory: your preferences, plug-ins, extensions
and list of recently used files are neither read nor changed, and your own fonts are seen through a link. What they leave in your
home are the caches of fontconfig, babl and GEGL in `~/.cache` (on macOS, GIMP's fontconfig cache in `~/Library/Caches/GIMP`), as any program using those libraries does.

On macOS the Inkscape app bundle moves its data, configuration and cache under `~/Library` whatever the environment says, so sumi
also gives Inkscape a home directory of its own. Inkscape reads the profile sumi gives it first and the bundle leaves it alone, so
that home hides only what Inkscape finds through `HOME` outside the profile: your font folders, which are linked, and GTK's own files.

## Set up your agent

Paste this to your agent:

```text
Set up sumi: GIMP and Inkscape for AI agents
(https://github.com/andresperezl/sumi):
1. Install it. Linux or macOS:
   curl -fsSL https://raw.githubusercontent.com/andresperezl/sumi/main/install.sh | sh
   Windows (PowerShell):
   irm https://raw.githubusercontent.com/andresperezl/sumi/main/install.ps1 | iex
   Then run: ~/.local/bin/sumi doctor
   "ok": true at the top means it is ready. If gimp or inkscape is
   not ok, sumi needs GIMP 3.2 and Inkscape 1.4: tell the user which
   one is missing and how to get it on this system. The remaining
   steps work without them; only drawing does not.
   If "sumi" is not found by name, ~/.local/bin is not on your PATH:
   use the full path /home/<user>/.local/bin/sumi below.
2. Add the skill: copy the folder ~/.local/share/sumi/current/skills/sumi
   into your skills folder (OpenCode: ~/.config/opencode/skills/sumi,
   Claude Code: ~/.claude/skills/sumi), replacing an older copy. Check
   that "sumi" is listed. If it is missing, refresh the skill list or
   ask the user to restart you.
3. Connect it. If you have a shell, the sumi command is enough. To use
   MCP instead, add a server named "sumi" with the command: sumi mcp
   OpenCode, in ~/.config/opencode/opencode.json, as mcp.servers.sumi:
   {"type":"local","command":["sumi","mcp"]}
   Claude Code: claude mcp add --scope user sumi -- sumi mcp
   Other clients: {"mcpServers":{"sumi":{"command":"sumi","args":["mcp"]}}}
   Keep the servers already configured. Over MCP, give every call a
   session name of your own.
4. Check it: sumi --session setup session.ping
   then: sumi --session setup session.close
5. Learn it from the tool: sumi guide, sumi describe <command>, or over
   MCP sumi_describe. Read the skill before the first drawing.
```

## Use

```sh
sumi --session photo session.open --path photo.jpg            # GIMP session, document opened once
sumi --session photo doc.inspect                              # layers, sizes
sumi --session photo script round.js --root . --json '{"post":{"preview":{"max_size":512}}}'
sumi --session photo snapshot.undo                            # step back a round
sumi --session photo doc.export --path out.png
sumi session.stop_all
```

An SVG session works the same way: `session.open --path logo.svg`, then rounds that edit the DOM (`svg.el(...)`) and
call `inkscape.*` for geometry, or `inkscape.trace` to turn a PNG painted in GIMP into paths. Exports are reproducible: the same
document exports to the same bytes, so a scripted build can be checked by rebuilding it.

## Watch it work

```sh
sumi session.watch --all                                      # a JSON line per change, with a small picture, until you stop it
sumi --session photo session.history                          # what happened so far, also after session.close
```

Watching never starts, wakes or changes a session. The lines are a stable format for viewers: [docs/watch.md](docs/watch.md).

### The card

In a desktop client that draws [MCP Apps](https://modelcontextprotocol.io/extensions/apps) and runs local servers, `sumi mcp` puts a
card under the call that opens or creates a document. It shows the picture, the document, the round and whether the session runs,
follows the work while it is on screen, and steps back through earlier changes. Where the client offers them, "Full size" and
"Keep in view" ask it to show the card larger or float it. It changes nothing and writes nothing to the conversation.

Claude Desktop draws it; restart Claude Desktop after adding sumi to its configuration. OpenCode's desktop application draws it behind
`experimental.mcp_apps`; OpenCode's web client does not draw MCP Apps. Other clients that implement MCP Apps should draw it, but are
untried.

It is for clients without anything better. It exists only for documents opened in that conversation, scrolls away with its message,
shows one session and is up to its polling interval late (2 s, 10 s after a quiet minute). In OpenCode, a panel beside the
conversation that follows `session.watch` has none of these limits, and is the better tool there: the panel below. `sumi mcp
--no-card` turns the card off: [docs/live-card.md](docs/live-card.md).

### The OpenCode panel

`opencode-panel/` in a sumi release is a plugin for OpenCode's desktop app. It shows the pictures sumi draws for the sessions the
current conversation or its subagents changed, with a strip of earlier states; a session that was only read appears under all
sessions, which a switch in the panel lists. Add it to `plugins` in `opencode.json`:

```json
{ "plugins": ["{env:HOME}/.local/share/sumi/current/opencode-panel"] }
```

On Windows the path is `{env:LOCALAPPDATA}/sumi/current/opencode-panel`. OpenCode asks once to enable it and asks again when an
update changes the panel. Restart OpenCode after updating sumi: OpenCode keeps the version it loaded, and the installer keeps the
previous version but removes older ones. It needs sumi 0.2.0 or newer, and OpenCode's plugin interface for panels is still
experimental. It has been run on Linux; on macOS and Windows, and in OpenCode's web client, it is untested. More in
[opencode-panel/README.md](opencode-panel/README.md).

## For agents

[`skills/sumi/SKILL.md`](skills/sumi/SKILL.md) is the agent skill: the loop, rollback semantics, the GIMP and SVG traps.
`references/gimp.md`, `references/svg.md` and `references/mcp.md` go deeper. `sumi guide [topic]`, `sumi describe <command> --full` and
`sumi search <words>` print the same material from the binary.

## Containment

Agent code is confined (QuickJS, `fs` under the script root, allowlisted GIMP procedures and Inkscape actions, a sanitizer for SVG
references). GIMP and Inkscape themselves run as the user and are not sandboxed, like Baku's local Blender editor.

## Limits

- **Only `session.save` keeps work for good.** Undo (20 steps, no redo) lives in memory and ends with a crash or ten idle minutes; the
  document itself comes back.
- If GIMP crashes, the last round or rounds can be lost; Inkscape crashes lose nothing. sumi says what was lost, except after a power cut.
- One document per session and one request at a time. Use more sessions for more documents.
- GIMP has no adjustment layers, and sumi cannot find objects in photos or fill in missing content.
- RGB only: no CMYK, PDF/X or print marks. GIMP sessions export raster formats; PDF, SVG, EPS and PS come from Inkscape sessions.
- GIMP 3.2 and Inkscape 1.4 only.
- On macOS and Windows sumi promises less than on Linux. Memory is guarded by sampling, without the kernel limit behind it, so
  a very fast jump can get past the guard. On macOS a host ends within about 100 ms of a killed daemon, but a GIMP busy in one
  operation ends only after it if its watcher is killed too. The tracer's memory is not limited on macOS, and its limits are
  not tested on Windows. Results are equal to the byte on one machine, not across systems: fonts and builds differ.

[DESIGN.md](DESIGN.md#12-known-limits) lists the finer ones.

## Development

Building needs a current stable Rust (made with 1.100):

```sh
cargo install --locked --path crates/sumi-cli                       # installs ~/.cargo/bin/sumi
```

To check a change, run the first block; if it touches GIMP or Inkscape, also the second, which needs both programs:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
scripts/check-docs.sh                                               # every example in the skill and guide; needs both programs

SUMI_HOST_TESTS=1 cargo test --workspace -- --test-threads=1
python3 -m unittest discover -s crates/sumi-gimp/bridge/tests
```

Tests that start GIMP or Inkscape, or need a program, a font or a kind of machine that is not there, are listed as ignored with what
they need: the first block ends with about 140 of them, the second with one (the half-hour check in `watching.rs`) where every program
and font is installed. `SUMI_HOST_TESTS=1` runs the end-to-end tests too.

Try things by hand with a temporary `SUMI_RUNTIME_DIR`, and end with `sumi session.stop_all`. [DESIGN.md](DESIGN.md) is the design.

A release is a tag: set `version` in `Cargo.toml`, run `cargo check` so `Cargo.lock` follows, commit, then
`git tag v0.4.0 && git push origin main v0.4.0`. GitHub Actions builds it, tests the installer with it and publishes it. To do the
same by hand, with Docker: `scripts/build-release.sh dist && scripts/test-install.sh dist`.

## Credits

sumi is modelled on [Baku](https://github.com/anomalyco/Baku), which does this for Blender.

The logo was made with sumi: a marbling disc computed in a sumi script and drawn through Inkscape and GIMP sessions.
[`assets/logo/`](assets/logo/README.md) has the files and how to use them.

MIT licensed ([LICENSE](LICENSE)).

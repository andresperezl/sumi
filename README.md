<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/sumi-dark.svg">
    <img src="assets/logo/sumi-light.svg" alt="sumi" width="440">
  </picture>
</p>

GIMP and Inkscape for AI agents. sumi gives an agent a graphic designer's tools, for logos, icons, illustrations, posters, type and
animation. It can edit photos too.

Both run warm and headless. No plug-ins, no arbitrary Python: agents write confined JavaScript, every round commits whole or rolls
back exactly, and a cheap preview shows the result. Use it from the command line (`sumi`) or over MCP (`sumi mcp`).

sumi runs on Linux; 0.4.1 is the last version for macOS and Windows until further notice.

It needs x86_64 with glibc 2.36 or newer, a CPU with AVX2 (x86-64-v3: Intel Haswell, AMD Excavator and later), and GIMP 3.2
and Inkscape 1.4, which it does not install. On a CPU without AVX2, 0.4.1 is the last version: see [CHANGELOG.md](CHANGELOG.md).

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/andresperezl/sumi/main/install.sh | sh
```

This puts the latest [release](https://github.com/andresperezl/sumi/releases) in `~/.local/share/sumi` and links
`~/.local/bin/sumi` to it, and says whether GIMP and Inkscape were found. The download is checked against the release's
`SHA256SUMS`, which comes from GitHub too. Run it again to update. For one version, or to remove sumi:

```sh
curl -fsSL https://raw.githubusercontent.com/andresperezl/sumi/main/install.sh | sh -s -- --version 0.4.1
curl -fsSL https://raw.githubusercontent.com/andresperezl/sumi/main/install.sh | sh -s -- uninstall
```

Releases are not signed.

sumi runs `/usr/bin/gimp-console` and `/usr/bin/inkscape`; `SUMI_GIMP_BINARY` and `SUMI_INKSCAPE_BINARY` point it elsewhere.
`potrace` 1.16 is optional, for tracing pictures into paths (`/usr/bin/potrace`, or `SUMI_POTRACE_BINARY`), and so is
`prlimit` from util-linux, which puts potrace under CPU-time and memory limits as well. `woff2_decompress` (or
`SUMI_WOFF2_BINARY`) is needed only for `.woff2` fonts. Memory limits use the systemd user
manager when it runs. Sessions live in `~/.sumi` (or `SUMI_RUNTIME_DIR`; on a memory-backed directory such as tmpfs, their
checkpoints count as memory in use). The first GIMP session takes about 6 s, later ones about 1.5 s.

GIMP and Inkscape run with a profile and a data directory of sumi's own, in that directory: your preferences, plug-ins, extensions
and list of recently used files are neither read nor changed, and your own fonts are seen through a link. What they leave in your
home are the caches of fontconfig, babl and GEGL in `~/.cache`, as any program using those libraries does.

## Set up your agent

Paste this to your agent:

```text
Set up sumi: GIMP and Inkscape for AI agents
(https://github.com/andresperezl/sumi):
1. Install it (Linux x86_64):
   curl -fsSL https://raw.githubusercontent.com/andresperezl/sumi/main/install.sh | sh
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
sumi --session logo session.open --path logo.svg              # Inkscape session, document opened once
sumi --session logo doc.inspect                               # elements, sizes
sumi --session logo script round.js --root . --json '{"post":{"preview":{"max_size":512}}}'
sumi --session logo snapshot.undo                             # step back a round
sumi --session logo doc.export --path favicon.ico             # or out.svg, out.pdf, out.png
sumi session.stop_all
```

Rounds edit the DOM (`svg.el(...)`) and call `inkscape.*` for geometry, or `inkscape.trace` to turn a PNG painted in GIMP into
paths. A GIMP session works the same way, for a poster (`session.new --backend gimp --width 1200 --height 1600`) or a photo
(`session.open --path photo.jpg`): its rounds call `gimp.*` for layers, text and filters. Exports are reproducible: the same
document exports to the same bytes, so a scripted build can be checked by rebuilding it.

## Watch it work

```sh
sumi session.watch --all                                      # a JSON line per change, with a small picture, until you stop it
sumi --session logo session.history                           # what happened so far, also after session.close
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

OpenCode asks once to enable it and asks again when an
update changes the panel. Restart OpenCode after updating sumi: OpenCode keeps the version it loaded, and the installer keeps the
previous version but removes older ones. It needs sumi 0.2.0 or newer, and OpenCode's plugin interface for panels is still
experimental. It has not been tried in OpenCode's web client. What it reads from sumi is fixed in
[docs/panel-contract.md](docs/panel-contract.md); more in
[opencode-panel/README.md](opencode-panel/README.md).

## For agents

[`skills/sumi/SKILL.md`](skills/sumi/SKILL.md) is the agent skill: the loop, rollback semantics, the GIMP and SVG traps.
`references/javascript.md`, `references/gimp.md`, `references/svg.md` and `references/mcp.md` go deeper. `sumi guide [topic]`, `sumi describe <command> --full` and
`sumi search <words>` print the same material from the binary.
On `main` these files can already describe what the next version brings; the skill for the version you have is in `~/.local/share/sumi/current/skills/sumi`.
What changed for agents is in [CHANGELOG.md](CHANGELOG.md).

## Extensions

`sumi ext.install PATH` adds operations written by others or by you, which agents then run like any command. It shows what the package may do and
asks first; agents cannot install. [docs/extensions.md](docs/extensions.md) covers installing, permissions and writing one.

## Containment

Agent code is confined: scripts run in Psychoscript, a JavaScript engine with no network, processes or host modules; `fs`
reaches only the script root; GIMP procedures and Inkscape actions are allowlisted; and SVG references pass a sanitizer. GIMP and Inkscape themselves run as the user and are not sandboxed, like Baku's local Blender editor.

## Limits

- **Only `session.save` keeps work for good.** Undo (20 steps, no redo) lives in memory and ends with a crash or ten idle minutes; the
  document itself comes back.
- A fault inside sumi (a bug that ends its process for the session) costs the round it happens in and the undo history.
  Earlier rounds, the files and the session stay, unless GIMP dies or hangs with it: then its last rounds can be lost too.
- If GIMP crashes, the last round or rounds can be lost; Inkscape crashes lose no round. sumi says what was lost.
- A power cut can cost the rounds and named snapshots of the last 10 s, and in GIMP the rounds since its last checkpoint; sumi may not notice.
- One document per session and one round at a time; `session.ping` answers while a round runs, with what is running. Use
  more sessions for more documents.
- GIMP has no adjustment layers, and sumi cannot find objects in photos or fill in missing content.
- Colours are RGB. Only a PDF from an Inkscape session can be CMYK (`cmyk`, as PDF/X-4). Spot colours and cutting lines only there; no print shop has tried one yet. Crop marks are the only print marks.
- GIMP sessions export raster formats; PDF, SVG, EPS and PS come from Inkscape sessions.
- GIMP 3.2 and Inkscape 1.4 only.
- Results are equal to the byte on one machine, not across systems: fonts and builds differ.

[DESIGN.md](DESIGN.md#12-known-limits) lists the finer ones.

## Development

sumi is a [Blood](https://github.com/anomalyco/blood) workspace in `blood/`. Building needs Blood 0.0.22 and Clang 16 or
newer:

```sh
curl -fsSLO https://github.com/anomalyco/blood/raw/v0.0.22/tools/install/install.sh && sh install.sh --version 0.0.22
export PATH="$HOME/.blood/bin:$PATH"
```

Blood's own packages (`image`, `xml`, `regex` and the others) are fetched at the compiler's version and pinned by
`package.lock`. Psychoscript, the JavaScript engine, is in `blood/vendor/psychoscript` with sumi's patches from
`blood/patches/psychoscript`; its `VENDOR` note names the upstream commit.

From `blood/`:

```sh
blood pkg fetch                                                     # once, and after package.lock changes
blood build sumi.main -o ../target/sumi                             # the sumi binary
blood test sumi                                                     # unit tests
SUMI_BIN=$PWD/../target/sumi e2e/run                                # end-to-end tests; need GIMP, Inkscape, potrace and ImageMagick
SUMI_BIN=$PWD/../target/sumi ../scripts/check-docs.sh               # every example in the skill and guide
```

CI runs the build, the unit tests and the end-to-end tests. Run these by hand: the first once per release, before the
version is raised, the others after changing the engine or its patches.

```sh
blood build sumi.main --release -o ../target/sumi
blood build conform.main --release -o ../target/conform
../scripts/conform-pair.sh ../target/sumi ../target/conform         # answers against the last release's and Node's
../scripts/letters-sweep.py ../target/sumi                         # no text is cut inside a character; before a release, 3 minutes
python3 -I ../scripts/gen-rooting-corpus.py --check                 # the generated cases match their entries
../scripts/rooting-stress.sh ../target/sumi ../target/conform       # the generated cases, collecting at every allocation
```

`scripts/normalization-test.py` checks `normalize` against Unicode's conformance file, after a change to its tables.

The guide and the error list are `blood/sumi/texts/`; after editing them run `python3 blood/sumi/gen_texts.py`. What `doc` refuses
or does differently is `blood/svgdom/texts.json`; after editing it run `python3 blood/svgdom/gen_texts.py`. What scripts can and
cannot do is in `skills/sumi/references/javascript.md`. Try things by hand with a temporary `SUMI_RUNTIME_DIR`, and end with
`sumi session.stop_all`. [DESIGN.md](DESIGN.md) is the design.

Commit messages follow [Conventional Commits](https://www.conventionalcommits.org): `fix(inkscape): open without a locale
set`. Common scopes are `gimp`, `inkscape`, `script`, `mcp`, `cli`, `daemon`, `installer`, `panel` and `engine`. Mark a change
that agents or users must adapt to with `!` and a `BREAKING CHANGE:` footer.

## Credits

sumi is modelled on [Baku](https://github.com/anomalyco/Baku), which does this for Blender.

The logo was made with sumi: a marbling disc computed in a sumi script and drawn through Inkscape and GIMP sessions.
[`assets/logo/`](assets/logo/README.md) has the files and how to use them.

MIT licensed ([LICENSE](LICENSE)); the software and data built into sumi from others are in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

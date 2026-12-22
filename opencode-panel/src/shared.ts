// One watcher per server process: every directory loads its own copy of the plugin, and sumi
// allows only 8 observers per session.
import { createHash } from "node:crypto"
import { readFileSync } from "node:fs"
import type { Env } from "./sumi"
import { createWatcher, type Update, type Watcher } from "./watch"

type Entry = { watcher: Watcher; users: ((update: Update) => void)[] }

const slot = Symbol.for("opencode-sumi.watchers")
const shared: Map<string, Entry> = ((globalThis as { [slot]?: Map<string, Entry> })[slot] ??= new Map())

// Part of the key, so that a reload after an update starts a new watcher instead of keeping the old code.
const code = createHash("sha1")
for (const file of ["watch.ts", "sumi.ts", "timeline.ts", "shared.ts"]) code.update(readFileSync(new URL(file, import.meta.url)))
const version = code.digest("hex")

export function acquireWatcher(commands: string[][], env: Env, emit: (update: Update) => void) {
  const key = JSON.stringify([version, commands, env.SUMI_RUNTIME_DIR ?? null])
  let entry = shared.get(key)
  if (!entry) {
    const created: Entry = { watcher: createWatcher(commands, env), users: [] }
    // Clients receive RPC events from every directory, so one instance announces each update.
    created.watcher.listen((update) => created.users[0]?.(update))
    shared.set(key, (entry = created))
  }
  const held = entry
  held.users.push(emit)
  return {
    watcher: held.watcher,
    release() {
      const at = held.users.indexOf(emit)
      if (at >= 0) held.users.splice(at, 1)
      if (held.users.length > 0 || shared.get(key) !== held) return
      held.watcher.stop()
      shared.delete(key)
    },
  }
}

import { Plugin } from "@opencode/plugin"
import { readFile } from "node:fs/promises"
import { Sumi } from "./rpc"
import { lastChangeBy } from "./ownership"
import { acquireWatcher } from "./shared"
import { candidates } from "./sumi"
import { page } from "./timeline"

const ORIGIN = "OPENCODE_SESSION_ID"
// The panel's data URL is limited to 2^24 characters; sumi's pictures are at most about 4 MB.
const LARGEST = 11 << 20

export default Plugin.define({
  id: "sumi",
  async setup(ctx) {
    const env = { ...process.env }
    if (typeof ctx.options.runtimeDir === "string") env.SUMI_RUNTIME_DIR = ctx.options.runtimeDir

    // sumi copies only the variables named here into a change's origin; the shell tool sets the value.
    await ctx.shell.hook("create.before", (event) => {
      const names = (event.env.SUMI_ORIGIN_ENV ?? "").split(",").filter(Boolean)
      if (!names.includes(ORIGIN)) event.env.SUMI_ORIGIN_ENV = [...names, ORIGIN].join(",")
    })

    const parents = new Map<string, string | null>()
    async function parentOf(sessionID: string) {
      if (!parents.has(sessionID)) {
        const found: any = await ctx.session.get({ sessionID }).catch(() => undefined)
        // A conversation OpenCode cannot name yet may be found later: only an answer is kept.
        if (!found) return null
        parents.set(sessionID, found.parentID ?? found.data?.parentID ?? null)
      }
      return parents.get(sessionID)!
    }
    async function descends(sessionID: string, ancestor: string) {
      const seen = new Set<string>()
      for (let at: string | null = sessionID; at && !seen.has(at); at = await parentOf(at)) {
        if (at === ancestor) return true
        seen.add(at)
      }
      return false
    }

    let emit: ((update: object) => void) | undefined
    const { watcher, release } = acquireWatcher(candidates(ctx.options.command), env, (update) => emit?.(update))

    const registration = await ctx.rpc.register(Sumi, {
      state: async (input) => {
        const viewer = (input as { viewer?: string }).viewer
        const sessions = []
        let checking = 0
        for (const item of watcher.sessions.values()) {
          if (item.owned === "unread" || item.owned === "reading") checking++
          const mine = await lastChangeBy(item.owners, viewer, descends)
          const { session, epoch, state, backend, name, seq, atMs, full } = item
          sessions.push({ session, epoch, state, backend, name, seq, atMs, full, mine, picture: item.picture?.seq ?? null })
        }
        return { status: watcher.status(), sessions, checking }
      },
      history: async (input) => {
        const { session, limit } = input as { session: string; limit?: number }
        // sumi keeps at most this many changes.
        const reply = await watcher.history(session, { limit: 10_000 })
        if (!reply) return { missing: true }
        return page(reply.changes, limit ?? 200)
      },
      picture: async (input) => {
        const { session, seq } = input as { session: string; seq: number }
        const path = await watcher.picturePath(session, seq)
        // Right after a start, which is no reason to call the picture gone.
        if (path === "unknown") return { pending: true }
        const bytes =
          path &&
          (await readFile(path).catch((error: NodeJS.ErrnoException) => {
            if (error.code !== "ENOENT") throw error
          }))
        if (!bytes) return { missing: true }
        if (bytes.length > LARGEST) return { tooLarge: bytes.length }
        return { data: bytes.toString("base64") }
      },
    })
    emit = (update) => void Promise.resolve(registration.events.emit("changed", update)).catch(() => {})

    return async () => {
      release()
      await registration.dispose()
    }
  },
})

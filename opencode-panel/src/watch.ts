// One `sumi session.watch --all`, and what it has told so far (sumi's docs/watch.md).
import { type ChildProcess, spawn } from "node:child_process"
import { createInterface } from "node:readline"
import { type Env, Failure, type Probe, probe, run } from "./sumi"
import { type Owners, ownerOf } from "./ownership"
import type { Change } from "./timeline"

export type Status = { kind: "starting" } | { kind: "newer" } | Exclude<Probe, { kind: "ready" }> | { kind: "ready"; version: string }

export type Picture = { seq: number; path: string; width: number; height: number }

export type Session = {
  session: string
  // Tells a session from an earlier one of the same name, whose numbers it may repeat.
  epoch: number
  state: string
  backend: string | null
  name: string | null
  seq: number
  atMs: number
  picture: Picture | null
  owners: Owners
  // Whether every owner is known: `session` lines name only the latest, so the rest come from the history, once.
  owned: "unread" | "reading" | "done" | "failed"
  // Too many observers: history is polled until the watch gets a place.
  full: boolean
  paths: Map<number, string>
}

export type Update = { session?: string; seq?: number; type: string }

export type Timing = { recheck: number; restart: number; poll: number }

const HISTORY = 1000

export function createWatcher(commands: string[][], env: Env, timing: Timing = { recheck: 15_000, restart: 1000, poll: 5000 }) {
  const sessions = new Map<string, Session>()
  const listeners = new Set<(update: Update) => void>()
  let status: Status = { kind: "starting" }
  let command = commands[0]!
  let child: ChildProcess | undefined
  let timer: ReturnType<typeof setTimeout> | undefined
  let replaced: ReturnType<typeof setTimeout> | undefined
  let delay = timing.restart
  let stopped = false
  let epoch = Date.now()

  const tell = (update: Update) => {
    for (const listener of listeners) listener(update)
  }
  const changed = (item: Session, type: string) => tell({ session: item.session, seq: item.seq, type })
  function setStatus(next: Status) {
    if (JSON.stringify(next) === JSON.stringify(status)) return
    status = next
    tell({ type: "status" })
  }

  function fresh(id: string): Session {
    const item: Session = {
      session: id,
      epoch: ++epoch,
      state: "closed",
      backend: null,
      name: null,
      seq: 0,
      atMs: 0,
      picture: null,
      owners: new Map(),
      owned: "unread",
      full: false,
      paths: new Map(),
    }
    sessions.set(id, item)
    return item
  }

  function own(item: Session, origin: unknown, atMs: number) {
    const owner = ownerOf(origin)
    if (owner) item.owners.set(owner, Math.max(atMs, item.owners.get(owner) ?? 0))
  }

  function show(item: Session, picture: Picture) {
    item.paths.set(picture.seq, picture.path)
    if (!item.picture || picture.seq >= item.picture.seq) item.picture = picture
  }

  function apply(line: any) {
    if (line.watch !== 1) {
      if (typeof line.watch !== "number") return
      stop()
      return setStatus({ kind: "newer" })
    }
    if (!line.session) return
    let item = sessions.get(line.session) ?? fresh(line.session)
    if (line.type === "session") {
      // Numbers only grow while a session's directory lasts.
      if (line.seq < item.seq && line.seq > 0) item = fresh(line.session)
      item.state = line.state
      item.backend = line.backend ?? null
      item.name = line.name ?? null
      item.seq = Math.max(item.seq, line.seq ?? 0)
      item.atMs = Math.max(item.atMs, line.at_ms ?? 0)
      // While refused, none comes: one means the watch has a place.
      item.full = false
      own(item, line.origin, line.at_ms)
      if (line.frame) show(item, line.frame)
      // Nothing has happened in it, so nobody owns it yet.
      if (item.seq === 0 && item.owned === "unread") item.owned = "done"
      else void learnOwners(item)
    } else if (line.type === "change") {
      if (line.seq <= item.seq && line.at_ms > item.atMs)
        item = Object.assign(fresh(line.session), { state: item.state, name: item.name, backend: item.backend })
      item.full = false
      own(item, line.origin, line.at_ms)
      if (line.seq < item.seq) return
      item.seq = line.seq
      item.atMs = line.at_ms
    } else if (line.type === "frame") {
      item.full = false
      show(item, { seq: line.seq, path: line.path, width: line.width, height: line.height })
    } else if (line.type === "error") {
      if (line.error?.code !== "RESOURCE_LIMIT") return
      // Only a running session's daemon can refuse, and no `session` line comes with it.
      item.state = "running"
      item.full = true
      void backfill(item)
      void learnOwners(item)
      schedulePoll()
    } else return
    changed(item, line.type)
  }

  // At most two history reads at once.
  let reading = 0
  const waiting: (() => void)[] = []
  async function turn<T>(work: () => Promise<T>) {
    while (reading >= 2) await new Promise<void>((resolve) => waiting.push(resolve))
    reading++
    try {
      return await work()
    } finally {
      reading--
      waiting.shift()?.()
    }
  }

  /** The newest changes before `before`, or null when sumi no longer has the session. */
  async function history(id: string, options: { before?: number; limit?: number } = {}) {
    // Only names sumi itself has told reach its command line.
    if (!sessions.has(id)) return null
    const args = ["session.history", "--session", id, "--limit", String(options.limit ?? HISTORY)]
    if (options.before) args.push("--before", String(options.before))
    try {
      const reply = JSON.parse(await turn(() => run(command, args, env))) as { seq: number; changes: Change[]; more: boolean }
      const item = sessions.get(id)
      if (item)
        for (const change of reply.changes) {
          // `session` lines name only the latest owner; earlier ones turn up here.
          own(item, change.origin, change.at_ms)
          if (change.frame) item.paths.set(change.seq, change.frame.path)
        }
      return reply
    } catch (error) {
      if (!(error instanceof Failure && error.code === "NOT_FOUND")) throw error
      sessions.delete(id)
      tell({ session: id, type: "removed" })
      return null
    }
  }

  /** Where a change's picture is, null when it has none, "unknown" while sumi has not told of its session. */
  async function picturePath(id: string, seq: number) {
    const item = sessions.get(id)
    if (!item) return "unknown" as const
    if (!item.paths.has(seq)) await history(id, { before: seq + 1, limit: 1 })
    return sessions.get(id)?.paths.get(seq) ?? null
  }

  async function learnOwners(item: Session) {
    if (item.owned !== "unread") return
    item.owned = "reading"
    // sumi keeps at most this many changes, and `history` notes the owner of each.
    const reply = await history(item.session, { limit: 10_000 }).catch(() => undefined)
    if (sessions.get(item.session) !== item) return
    item.owned = reply ? "done" : "failed"
    changed(item, "owners")
  }

  // A refused watch is told nothing, so what it would have said comes from the history.
  async function backfill(item: Session) {
    const reply = await history(item.session).catch(() => undefined)
    if (!reply || sessions.get(item.session) !== item) return
    const before = `${item.seq}:${item.picture?.seq}`
    for (const change of reply.changes) if (change.frame) show(item, { seq: change.seq, ...change.frame })
    const last = reply.changes.at(-1)
    if (last && last.seq >= item.seq) {
      item.seq = last.seq
      item.atMs = last.at_ms
    }
    if (`${item.seq}:${item.picture?.seq}` !== before) changed(item, "history")
  }

  let polling: ReturnType<typeof setTimeout> | undefined
  function schedulePoll() {
    if (polling || stopped) return
    polling = setTimeout(async () => {
      polling = undefined
      const full = [...sessions.values()].filter((item) => item.full)
      for (const item of full) await backfill(item)
      if (full.length) schedulePoll()
    }, timing.poll)
  }

  function later(wait: number) {
    if (stopped) return
    timer = setTimeout(start, wait)
  }

  // A running `sumi session.watch` keeps the binary it started from, so an update is noticed by asking again.
  function watchForReplacement(proc: ChildProcess, version: string) {
    replaced = setTimeout(async () => {
      if (stopped || child !== proc) return
      const found = await probe(commands, env)
      if (stopped || child !== proc) return
      // A sumi that cannot be asked right now is no reason to drop a watch that works.
      if ((found.kind === "ready" || found.kind === "old") && found.version !== version) {
        child = undefined
        proc.kill()
        return void start()
      }
      watchForReplacement(proc, version)
    }, timing.recheck)
  }

  async function start() {
    const found = await probe(commands, env)
    if (stopped) return
    if (found.kind !== "ready") {
      setStatus(found)
      // Installing or upgrading sumi takes effect without a restart.
      return later(timing.recheck)
    }
    command = found.command
    const [program, ...args] = command
    const proc = spawn(program!, [...args, "session.watch", "--all"], { env, stdio: ["ignore", "pipe", "pipe"] })
    child = proc
    setStatus({ kind: "ready", version: found.version })
    for (const item of sessions.values()) if (item.owned === "failed") item.owned = "unread"
    watchForReplacement(proc, found.version)
    let complaint = ""
    proc.stderr!.on("data", (chunk) => (complaint = (complaint + chunk).slice(-400)))
    createInterface({ input: proc.stdout! }).on("line", (text) => {
      let line: unknown
      try {
        line = JSON.parse(text)
      } catch {
        return
      }
      delay = timing.restart
      apply(line)
    })
    let ended = false
    const end = (reason: string) => {
      if (ended || child !== proc) return
      ended = true
      child = undefined
      setStatus({ kind: "failed", message: complaint.trim() || reason })
      later(delay)
      delay = Math.min(delay * 2, 30_000)
    }
    proc.on("error", (failure) => end(failure.message))
    proc.on("close", (code) => end(`session.watch ended with ${code}`))
  }

  function stop() {
    stopped = true
    clearTimeout(timer)
    clearTimeout(replaced)
    clearTimeout(polling)
    const proc = child
    child = undefined
    proc?.kill()
  }

  void start()
  return {
    sessions,
    status: () => status,
    history,
    picturePath,
    listen(listener: (update: Update) => void) {
      listeners.add(listener)
      return () => void listeners.delete(listener)
    },
    stop,
  }
}

export type Watcher = ReturnType<typeof createWatcher>

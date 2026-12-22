import { afterEach, beforeEach, expect, test } from "bun:test"
import { appendFileSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { candidates, probe } from "../src/sumi"
import { createWatcher, type Watcher } from "../src/watch"

const fake = [process.execPath, join(import.meta.dir, "fake-sumi.mjs")]
const timing = { recheck: 30, restart: 30, poll: 30 }
let dir = ""
let watcher: Watcher | undefined

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "sumi-opencode-panel-test-"))
})
afterEach(() => {
  watcher?.stop()
  watcher = undefined
  rmSync(dir, { recursive: true, force: true })
})

const env = () => ({ ...process.env, FAKE_DIR: dir })
const start = () => (watcher = createWatcher([fake], env(), timing))
const say = (line: object) => appendFileSync(join(dir, "lines"), JSON.stringify({ watch: 1, ...line }) + "\n")
const story = (session: string, changes: object[]) => writeFileSync(join(dir, `${session}.json`), JSON.stringify(changes))
const change = (seq: number, extra: object = {}) => ({
  seq,
  doc: 1,
  kind: "round",
  round: seq,
  origin: null,
  at_ms: 1000 + seq,
  same_as: null,
  frame: { path: `/pictures/${seq}.png`, width: 4, height: 3 },
  ...extra,
})
const session = (name: string, seq: number, state = "running", extra: object = {}) => ({
  session: name,
  type: "session",
  state,
  backend: "gimp",
  name: `${name}.xcf`,
  seq,
  at_ms: seq ? 1000 + seq : null,
  frame: null,
  origin: null,
  ...extra,
})

async function until(what: () => unknown) {
  for (let tries = 0; tries < 300; tries++) {
    if (what()) return
    await Bun.sleep(10)
  }
  throw new Error(`never: ${what}`)
}

test("no sumi, an old sumi and a current one", async () => {
  expect(await probe([["/nowhere/sumi"]], env())).toEqual({ kind: "missing" })
  writeFileSync(join(dir, "version"), "0.1.0")
  expect(await probe([["/nowhere/sumi"], fake], env())).toEqual({ kind: "old", version: "0.1.0" })
  writeFileSync(join(dir, "version"), "0.2.0")
  expect(await probe([fake], env())).toMatchObject({ kind: "ready", version: "0.2.0" })
  expect(candidates(undefined)[1]![0]).toEndWith("/.local/bin/sumi")
})

test("an upgrade is picked up without a restart", async () => {
  writeFileSync(join(dir, "version"), "0.1.0")
  start()
  await until(() => watcher!.status().kind === "old")
  writeFileSync(join(dir, "version"), "0.2.0")
  await until(() => watcher!.status().kind === "ready")
})

test("a session line lists a session at once; every owner is read from its history", async () => {
  story("poster", [
    change(1, { origin: { "ai.opencode/sessionID": "ses_a" } }),
    change(2, { origin: { OPENCODE_SESSION_ID: "ses_b" } }),
    change(3, { frame: null }),
  ])
  const frame = { seq: 2, path: "/pictures/2.png", width: 4, height: 3 }
  say(session("poster", 3, "parked", { frame, origin: { OPENCODE_SESSION_ID: "ses_b" } }))
  writeFileSync(join(dir, "hold-history"), "")
  start()
  await until(() => watcher!.sessions.get("poster"))
  const poster = watcher!.sessions.get("poster")!
  expect(poster).toMatchObject({ state: "parked", name: "poster.xcf", seq: 3, picture: frame })
  expect([...poster.owners]).toEqual([["ses_b", 1003]])
  expect(poster.owned).not.toBe("done")
  rmSync(join(dir, "hold-history"))
  await until(() => poster.owned === "done")
  expect([...poster.owners.keys()].sort()).toEqual(["ses_a", "ses_b"])
})

test("a session nothing happened in has no owner to look for", async () => {
  say(session("blank", 0))
  start()
  await until(() => watcher!.sessions.get("blank")?.owned === "done")
  expect(existsSync(join(dir, "reads"))).toBe(false)
})

test("a read of owners that fails is tried again when the watch starts again", async () => {
  story("poster", [change(1, { origin: { OPENCODE_SESSION_ID: "ses_a" } })])
  writeFileSync(join(dir, "fail-history"), "")
  say(session("poster", 1, "closed"))
  start()
  await until(() => watcher!.sessions.get("poster")?.owned === "failed")
  rmSync(join(dir, "fail-history"))
  writeFileSync(join(dir, "die"), "")
  await until(() => watcher!.sessions.get("poster")?.owned === "done")
  expect([...watcher!.sessions.get("poster")!.owners.keys()]).toEqual(["ses_a"])
})

test("changes and pictures arrive live", async () => {
  story("poster", [])
  start()
  say(session("poster", 0))
  say({ session: "poster", type: "change", ...change(1, { origin: { "ai.opencode/sessionID": "ses_a" } }) })
  say({ session: "poster", type: "frame", seq: 1, path: "/pictures/1.png", width: 4, height: 3 })
  say({ session: "poster", type: "something-new", seq: 9 })
  await until(() => watcher!.sessions.get("poster")?.picture?.seq === 1)
  expect(watcher!.sessions.get("poster")).toMatchObject({ seq: 1, atMs: 1001 })
})

test("a session made again under the same name starts over", async () => {
  story("poster", [change(5)])
  say(session("poster", 5, "closed", { frame: { seq: 5, path: "/pictures/5.png", width: 4, height: 3 } }))
  start()
  await until(() => watcher!.sessions.get("poster")?.picture)
  const before = watcher!.sessions.get("poster")!.epoch
  say({ session: "poster", type: "change", ...change(1, { at_ms: 9000, kind: "new" }) })
  await until(() => watcher!.sessions.get("poster")?.seq === 1)
  expect(watcher!.sessions.get("poster")).toMatchObject({ picture: null })
  expect(watcher!.sessions.get("poster")!.epoch).toBeGreaterThan(before)
})

test("a session sumi no longer has is forgotten", async () => {
  say(session("gone", 4, "closed"))
  const seen: string[] = []
  start().listen((update) => seen.push(update.type))
  await until(() => watcher!.sessions.has("gone"))
  expect(await watcher!.history("gone")).toBeNull()
  expect(seen).toContain("removed")
  expect(watcher!.sessions.has("gone")).toBe(false)
})

test("at the observer limit the history is polled", async () => {
  story("poster", [change(1)])
  say({ session: "poster", type: "error", error: { code: "RESOURCE_LIMIT", message: "8 observers already watch this session" } })
  start()
  await until(() => watcher!.sessions.get("poster")?.full)
  expect(watcher!.sessions.get("poster")!.state).toBe("running")
  story("poster", [change(1), change(2)])
  await until(() => watcher!.sessions.get("poster")?.picture?.seq === 2)
  say(session("poster", 2))
  await until(() => !watcher!.sessions.get("poster")!.full)
})

test("a watch that ends is reported and started again", async () => {
  // The failure lasts only until the restart, so every status is kept as it is told.
  const told: object[] = []
  start().listen((update) => update.type === "status" && told.push(watcher!.status()))
  await until(() => watcher!.status().kind === "ready")
  writeFileSync(join(dir, "die"), "")
  await until(() => told.some((s: any) => s.kind === "failed"))
  expect(told.find((s: any) => s.kind === "failed")).toMatchObject({ message: "fake: told to die" })
  await until(() => readFileSync(join(dir, "watchers"), "utf8") === "start\nstart\n")
  await until(() => watcher!.status().kind === "ready")
})

test("a sumi that was replaced is watched again with the new one", async () => {
  writeFileSync(join(dir, "version"), "0.3.2")
  start()
  await until(() => watcher!.status().kind === "ready")
  await Bun.sleep(200)
  expect(readFileSync(join(dir, "watchers"), "utf8")).toBe("start\n")
  writeFileSync(join(dir, "version"), "0.4.0")
  await until(() => readFileSync(join(dir, "watchers"), "utf8") === "start\nstop\nstart\n")
  await until(() => JSON.stringify(watcher!.status()).includes("0.4.0"))
})

test("a sumi that cannot be asked right now does not end a working watch", async () => {
  start()
  await until(() => watcher!.status().kind === "ready")
  writeFileSync(join(dir, "version"), "garbled")
  await Bun.sleep(250)
  expect(watcher!.status().kind).toBe("ready")
  expect(readFileSync(join(dir, "watchers"), "utf8")).toBe("start\n")
})

test("a newer line format stops the watcher", async () => {
  start()
  appendFileSync(join(dir, "lines"), JSON.stringify({ watch: 2, type: "change" }) + "\n")
  await until(() => watcher!.status().kind === "newer")
})

test("a picture of a session not yet told of is not missing", async () => {
  story("poster", [change(1)])
  start()
  expect(await watcher!.picturePath("poster", 1)).toBe("unknown")
  say(session("poster", 1, "closed"))
  await until(() => watcher!.sessions.has("poster"))
  expect(await watcher!.picturePath("poster", 1)).toBe("/pictures/1.png")
  expect(await watcher!.picturePath("poster", 9)).toBeNull()
})

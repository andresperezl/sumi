import { beforeEach, expect, test } from "bun:test"
import { createModel } from "../gui/model"

const session = (name: string, extra: object = {}) => ({
  session: name,
  epoch: 1,
  state: "running",
  name: null,
  seq: 3,
  atMs: 1000,
  full: false,
  mine: null,
  picture: 3,
  ...extra,
})

let state: { sessions: object[]; checking?: number }
let showAll = false
const Server = {
  async RpcAsync(_id: string, method: string) {
    const output = method === "state" ? { status: { kind: "ready" }, ...state } : { moments: [], pending: 0, more: false }
    return { ok: true, json: { output } }
  },
}
Object.assign(globalThis, { task: { spawn: (work: () => void) => work(), wait: async () => {} } })

const settle = () => Bun.sleep(1)
async function open() {
  const model = createModel(Server, () => {}, "/project", "main", { all: () => showAll })
  model.refresh()
  await settle()
  return model
}

beforeEach(() => {
  showAll = false
  state = {
    sessions: [
      session("mine-old", { mine: 1000, atMs: 1000 }),
      session("someone-elses", { atMs: 9000 }),
      session("mine-new", { mine: 2000, atMs: 2000 }),
      session("from-a-terminal", { atMs: 8000 }),
    ],
  }
})

test("by default only this conversation's sessions are listed, and the newest is followed", async () => {
  const model = await open()
  expect(model.sessions().map((item) => item.session)).toEqual(["mine-old", "mine-new"])
  expect(model.current()?.session).toBe("mine-new")
  expect(model.hidden()).toBe(2)
})

test("with everything asked for, they are all listed, and this conversation's still comes first", async () => {
  showAll = true
  const model = await open()
  expect(model.sessions()).toHaveLength(4)
  expect(model.hidden()).toBe(0)
  expect(model.current()?.session).toBe("mine-new")
})

test("nothing of this conversation's: nothing is shown, not someone else's", async () => {
  state.sessions = [session("someone-elses")]
  const model = await open()
  expect(model.sessions()).toEqual([])
  expect(model.current()).toBeUndefined()
  showAll = true
  model.rescope()
  await settle()
  expect(model.current()?.session).toBe("someone-elses")
})

test("a session chosen from the others is let go when the list narrows", async () => {
  showAll = true
  const model = await open()
  model.choose("someone-elses")
  await settle()
  expect(model.current()?.session).toBe("someone-elses")
  showAll = false
  model.rescope()
  await settle()
  expect(model.current()?.session).toBe("mine-new")
  expect(model.chosen()).toBeNull()
})

test("a chosen session of this conversation survives the toggle", async () => {
  const model = await open()
  model.choose("mine-old")
  await settle()
  showAll = true
  model.rescope()
  await settle()
  expect(model.current()?.session).toBe("mine-old")
})

test("sessions sumi cannot watch stay hidden, and are counted; owners still being read are too", async () => {
  state = { sessions: [session("old", { state: "unsupported", seq: 0, picture: null })], checking: 2 }
  const model = await open()
  expect(model.sessions()).toEqual([])
  expect(model.unwatchable()).toBe(1)
  expect(model.checking()).toBe(2)
})

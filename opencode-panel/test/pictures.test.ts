import { beforeEach, expect, test } from "bun:test"
import { createPictures } from "../gui/pictures"

// The host's part: images shared by source, and dropped handle and all when it needs the room.
function fakeImages() {
  let next = 0
  const bySource = new Map<string, number>()
  const loaded = new Map<number, string>()
  return {
    Load(source: string) {
      let id = bySource.get(source)
      if (id === undefined) {
        bySource.set(source, (id = ++next))
        loaded.set(id, source.endsWith("broken") ? "failed" : "loaded")
      }
      return id
    },
    State: (id: number) => ({ status: loaded.get(id) ?? "failed" }),
    drop() {
      bySource.clear()
      loaded.clear()
    },
  }
}

let replies: Record<number, any>
let asked: number[]
const Server = {
  async RpcAsync(_id: string, _method: string, { seq }: { seq: number }) {
    asked.push(seq)
    const reply = replies[seq]
    return reply ? { ok: true, json: { output: reply } } : { ok: false }
  },
}
Object.assign(globalThis, { task: { spawn: (work: () => void) => work(), defer: (work: () => void) => queueMicrotask(work) } })

let images: ReturnType<typeof fakeImages>
let gone: number
let pictures: ReturnType<typeof createPictures>

beforeEach(() => {
  replies = { 1: { data: "one" }, 2: { data: "two" }, 3: { data: "broken" } }
  asked = []
  gone = 0
  images = fakeImages()
  pictures = createPictures(Server, images, () => {}, () => gone++)
})

const settle = () => Bun.sleep(1)
const get = (seq: number, size?: number) => pictures("/project", "poster", 1, { seq, key: `${seq}.png` }, size)

/** What drawing the panel a few times over leaves of a picture. */
async function drawn(seq: number) {
  for (let pass = 0; pass < 4; pass++) {
    get(seq)
    await settle()
  }
  return get(seq)
}

test("a picture the host dropped is fetched again", async () => {
  const first = await drawn(1)
  const thumb = await drawn(2)
  images.drop()
  for (const [seq, before] of [
    [1, first],
    [2, thumb],
  ] as const) {
    const after = await drawn(seq)
    expect(after.problem).toBeUndefined()
    expect(after.image).not.toBe(before.image)
    expect(images.State(after.image!).status).toBe("loaded")
  }
  expect(asked).toEqual([1, 2, 1, 2])
})

test("a picture that cannot be decoded says so, without asking forever", async () => {
  expect((await drawn(3)).problem).toBe("broken")
  await drawn(3)
  expect(asked).toEqual([3, 3])
})

test("a picture the server cannot name yet is not called gone", async () => {
  replies[1] = { pending: true }
  get(1)
  await settle()
  expect(get(1).problem).toBeUndefined()
  replies[1] = { data: "one" }
  expect((await drawn(1)).image).toBeDefined()
  expect(gone).toBe(0)
})

test("a gone picture has the history read again, and can be retried", async () => {
  replies[1] = { missing: true }
  const held = await drawn(1)
  expect(held.problem).toBe("missing")
  expect(gone).toBe(1)
  replies[1] = { data: "one" }
  pictures.retry(held)
  expect((await drawn(1)).image).toBeDefined()
})

test("an unanswered request is retried", async () => {
  delete replies[1]
  const held = await drawn(1)
  expect(held.problem).toBe("unreachable")
  replies[1] = { data: "one" }
  held.at = 0
  expect((await drawn(1)).image).toBeDefined()
})

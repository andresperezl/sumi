// Pictures by the key the server gives them; a picture's file never changes.
// The host owns the decoded images and drops the ones not drawn lately, so a handle is only as good as its last check.

export type Picture = { image?: number; problem?: "missing" | "large" | "broken" | "unreachable"; at?: number }

const RETRY = 10_000

export function createPictures(Server: any, Images: any, notify: () => void, gone: () => void) {
  const cache = new Map<string, Picture>()
  // The handle a key last failed with, which tells a dropped image from one that cannot be decoded.
  const failed = new Map<string, number>()
  const waiting: (() => Promise<void>)[] = []
  let running = 0

  function pump() {
    while (running < 3 && waiting.length) {
      running++
      const work = waiting.pop()!
      task.spawn(async () => {
        try {
          await work()
        } finally {
          running--
          pump()
        }
      })
    }
  }

  function usable(key: string, entry: Picture) {
    if (entry.problem) return entry.problem !== "unreachable" || Date.now() - entry.at! < RETRY
    if (entry.image === undefined || Images.State(entry.image).status !== "failed") return true
    failed.set(key, entry.image)
    return false
  }

  /** What there is of a picture now; asks for it when there is nothing usable. */
  function picture(directory: string, session: string, epoch: number, moment: { seq: number; key: string }, size?: number) {
    const key = `${session}:${epoch}:${moment.key}:${size ?? "full"}`
    const found = cache.get(key)
    if (found && usable(key, found)) return found
    const held: Picture = {}
    cache.set(key, held)
    waiting.push(async () => {
      const res = await Server.RpcAsync("sumi", "picture", { session, seq: moment.seq }, { directory })
      const reply = res.ok ? (res.json.output ?? res.json) : null
      // The server has not heard of the session yet: ask again the next time it is drawn.
      if (reply?.pending) return void cache.delete(key)
      if (!reply) Object.assign(held, { problem: "unreachable", at: Date.now() })
      else if (reply.data) {
        const image = Images.Load(`data:image/png;base64,${reply.data}`, size ? { maxSize: size } : undefined)
        held.image = image
        // The host hands a failed source the same handle again, and a dropped one a new handle.
        if (failed.get(key) === image) held.problem = "broken"
      } else {
        held.problem = reply.tooLarge ? "large" : "missing"
        if (held.problem === "missing") gone()
      }
      notify()
    })
    task.defer(pump)
    return held
  }

  picture.retry = (held: Picture) => {
    for (const [key, entry] of cache) {
      if (entry !== held) continue
      cache.delete(key)
      failed.delete(key)
    }
    notify()
  }

  return picture
}

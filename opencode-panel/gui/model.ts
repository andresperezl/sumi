// What the panel knows about one conversation, fetched from the plugin's server half.

export type Session = {
  session: string
  epoch: number
  state: string
  name: string | null
  seq: number
  atMs: number
  full: boolean
  mine: number | null
  picture: number | null
}

export type Moment = {
  seq: number
  atMs: number
  doc: number
  title: string
  dropped: boolean
  key: string
  width: number
  height: number
}

export type Story = {
  session: string
  epoch: number
  moments: Moment[]
  pending: number
  more: boolean
}

const PAGE = 200

export type Status = { kind: string; version?: string; message?: string }

/** Whether the panel lists every sumi session on the machine, or only the conversation's own. */
export type Scope = { all: () => boolean }

export function createModel(Server: any, notify: () => void, directory: string, viewer: string, scope: Scope) {
  let sessions: Session[] = []
  // Sessions whose owners the server has not read yet.
  let checking = 0
  let status: Status = { kind: "connecting" }
  let story: Story | null = null
  let storyKey = ""
  // Chosen from the menu; and a past picture being looked at, which holds its session still.
  let chosen: string | null = null
  let held: { session: string; seq: number } | null = null
  let busy = false
  let again = false
  // How far back has been asked for, by session.
  const depth = new Map<string, number>()

  async function call(method: string, input: object) {
    // A directory's first call can arrive before its plugins have loaded.
    for (const wait of [0.3, 1, 2, 4, 0]) {
      const res = await Server.RpcAsync("sumi", method, input, { directory })
      if (res.ok) return res.json.output ?? res.json
      const unloaded = res.json?.type === "rpc.unavailable"
      if (!unloaded || !wait) throw { kind: unloaded ? "unavailable" : "offline", message: res.error ?? res.text }
      await task.wait(wait)
    }
  }

  // A session nobody is known to have changed for this conversation stays out of sight unless everything is asked for.
  const shown = () => (scope.all() ? sessions : sessions.filter((item) => item.mine !== null))
  const has = (id: string | null) => shown().find((item) => item.session === id)

  /** The session held or chosen, else the one this conversation changed last, else the newest. */
  function current(): Session | undefined {
    const kept = has(held?.session ?? null) ?? has(chosen)
    if (kept) return kept
    const drawn = shown().filter((item) => item.seq > 0)
    const newest = (score: (item: Session) => number) => [...drawn].sort((a, b) => score(b) - score(a))[0]
    if (drawn.some((item) => item.mine !== null)) return newest((item) => item.mine ?? -1)
    return newest((item) => item.atMs)
  }

  // The key goes with the story, or the same one coming back would look already read.
  function forget() {
    story = null
    storyKey = ""
  }

  async function load() {
    const state = await call("state", { viewer })
    status = state.status
    sessions = state.sessions
    checking = state.checking ?? 0
    const item = current()
    if (!item) {
      forget()
      return
    }
    const limit = depth.get(item.session) ?? PAGE
    const key = `${item.session}:${item.epoch}:${item.seq}:${item.picture}:${limit}`
    if (key === storyKey) return
    const reply = await call("history", { session: item.session, limit })
    if (reply.missing) {
      forget()
      return
    }
    story = { session: item.session, epoch: item.epoch, ...reply }
    storyKey = key
  }

  // A burst of events becomes at most one request in flight and one more after it.
  function refresh() {
    if (busy) {
      again = true
      return
    }
    busy = true
    task.spawn(async () => {
      try {
        do {
          again = false
          await load().catch((failure: any) => {
            status = failure?.kind ? failure : { kind: "offline", message: String(failure) }
          })
          notify()
        } while (again)
      } finally {
        busy = false
      }
    })
  }

  function older() {
    if (!story?.more) return
    depth.set(story.session, story.moments.length + PAGE)
    refresh()
  }

  function index() {
    if (!story?.moments.length) return -1
    const last = story.moments.length - 1
    if (!held) return last
    const at = story.moments.findIndex((moment) => moment.seq >= held!.seq)
    return at < 0 ? last : at
  }

  /** The scope changed: what was held or chosen may no longer be listed. */
  function rescope() {
    held = null
    if (!has(chosen)) chosen = null
    forget()
    notify()
    refresh()
  }

  function latest() {
    held = null
    notify()
    refresh()
  }

  return {
    refresh,
    rescope,
    all: () => scope.all(),
    /** Sessions the scope keeps out of the list, and those among them sumi cannot watch. */
    hidden: () => sessions.length - shown().length,
    unwatchable: () => sessions.filter((item) => item.state === "unsupported" && !shown().includes(item)).length,
    checking: () => checking,
    /** Read the history again although nothing sumi told has changed. */
    reload() {
      storyKey = ""
      refresh()
    },
    older,
    index,
    latest,
    current,
    status: () => status,
    sessions: shown,
    story: () => (story && story.session === current()?.session ? story : null),
    following: () => held === null,
    chosen: () => chosen,
    /** Stay on a session, or null to follow this conversation again. */
    choose(session: string | null) {
      chosen = session
      latest()
    },
    show(at: number) {
      if (!story) return
      if (at >= story.moments.length - 1) return latest()
      held = { session: story.session, seq: story.moments[Math.max(0, at)]!.seq }
      notify()
    },
  }
}

export type Model = ReturnType<typeof createModel>

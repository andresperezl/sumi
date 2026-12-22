import { Rpc } from "@opencode/plugin/rpc"

const object = { type: "object" } as const
const forSession = (properties: Record<string, object>, required: string[]) => ({
  type: "object" as const,
  properties: { session: { type: "string" }, ...properties },
  required: ["session", ...required],
})

export const Sumi = Rpc.define({
  id: "sumi",
  methods: {
    // `mine` is when the viewing conversation, or a subagent of it, last changed each session, null if never.
    // `checking` counts the sessions whose owners are not known yet.
    state: { input: { type: "object", properties: { viewer: { type: "string" } } }, output: object },
    history: { input: forSession({ limit: { type: "number" } }, []), output: object },
    // Takes a change, never a path, so a client can only read pictures sumi announced.
    picture: { input: forSession({ seq: { type: "number" } }, ["seq"]), output: object },
  },
  events: {
    changed: { schema: object },
  },
})

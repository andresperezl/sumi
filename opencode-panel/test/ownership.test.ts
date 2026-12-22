import { expect, test } from "bun:test"
import { lastChangeBy, ownerOf } from "../src/ownership"

// conversation -> the one it was started from
const parents: Record<string, string | undefined> = { sub: "main", subsub: "sub", other: undefined, main: undefined, "other-sub": "other" }
const descends = async (id: string, ancestor: string) => {
  for (let at: string | undefined = id; at; at = parents[at]) if (at === ancestor) return true
  return false
}

test("origins name the conversation, from a tool call or from the shell", () => {
  expect(ownerOf({ "ai.opencode/sessionID": "ses_a" })).toBe("ses_a")
  expect(ownerOf({ OPENCODE_SESSION_ID: "ses_b" })).toBe("ses_b")
  expect(ownerOf({ "com.example/chat": "c-17" })).toBeUndefined()
  expect(ownerOf(null)).toBeUndefined()
})

test("a session belongs to the conversation that changed it and to the ones above it", async () => {
  const drawn = new Map([["sub", 5]])
  expect(await lastChangeBy(drawn, "main", descends)).toBe(5)
  expect(await lastChangeBy(drawn, "sub", descends)).toBe(5)
  expect(await lastChangeBy(new Map([["subsub", 7]]), "main", descends)).toBe(7)
})

test("not to a conversation beside it, below it, or to none", async () => {
  expect(await lastChangeBy(new Map([["main", 5]]), "sub", descends)).toBeNull()
  expect(await lastChangeBy(new Map([["other-sub", 5]]), "main", descends)).toBeNull()
  expect(await lastChangeBy(new Map(), "main", descends)).toBeNull()
  expect(await lastChangeBy(new Map([["main", 5]]), undefined, descends)).toBeNull()
})

test("a session two conversations changed belongs to both, as of their own last change", async () => {
  const shared = new Map([
    ["main", 3],
    ["other", 9],
  ])
  expect(await lastChangeBy(shared, "main", descends)).toBe(3)
  expect(await lastChangeBy(shared, "other", descends)).toBe(9)
})

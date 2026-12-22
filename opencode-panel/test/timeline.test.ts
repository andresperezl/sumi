import { expect, test } from "bun:test"
import { type Change, page, timeline } from "../src/timeline"

const change = (seq: number, round: number, extra: Partial<Change> = {}): Change => ({
  seq,
  doc: 1,
  kind: "round",
  round,
  origin: null,
  at_ms: seq,
  same_as: null,
  frame: { path: `/history/${seq}.png`, width: 4, height: 3 },
  ...extra,
})
const titles = (changes: Change[]) => timeline(changes).moments.map((moment) => moment.title)

test("rounds that share a picture are one moment", () => {
  const unpictured = { frame: null }
  const result = timeline([change(1, 0, { kind: "new", ...unpictured }), change(2, 1, unpictured), change(3, 2), change(4, 3, unpictured)])
  expect(result.moments).toMatchObject([{ seq: 3, title: "Rounds 1–2", key: "3.png", dropped: false }])
  expect(result.pending).toBe(1)
})

test("what an undo took back stays, marked", () => {
  const changes = [
    change(1, 1),
    change(2, 2),
    change(3, 3),
    change(4, 1, { kind: "undo", same_as: 1, frame: { path: "/history/1.png", width: 4, height: 3 } }),
    change(5, 2),
  ]
  expect(titles(changes)).toEqual(["Round 1", "Round 2", "Round 3", "Undone to round 1", "Round 2"])
  expect(timeline(changes).moments.map((moment) => moment.dropped)).toEqual([false, true, true, false, false])
  // The state that is back shares its picture.
  expect(timeline(changes).moments[3]!.key).toBe("1.png")
})

test("restore and recovery", () => {
  const changes = [
    change(1, 1),
    change(2, 2),
    change(3, 1, { kind: "restore", same_as: 1 }),
    change(4, 1, { kind: "recovered", lost_rounds: 1 }),
  ]
  expect(titles(changes).slice(2)).toEqual(["Snapshot restored, round 1", "Recovered, 1 round lost"])
})

test("another document does not inherit unpictured rounds", () => {
  const changes = [change(1, 1, { frame: null }), change(2, 0, { kind: "new", doc: 2, frame: null }), change(3, 1, { doc: 2 })]
  expect(titles(changes)).toEqual(["Round 1"])
})

test("a page knows about undos that are not on it", () => {
  const changes = [change(1, 1), change(2, 2), change(3, 3), change(4, 1, { kind: "undo", same_as: 1 }), change(5, 2)]
  const older = page(changes, 4)
  expect(older.more).toBe(true)
  expect(older.moments.map((moment) => [moment.seq, moment.dropped])).toEqual([
    [2, true],
    [3, true],
    [4, false],
    [5, false],
  ])
  expect(page(changes, 5).more).toBe(false)
})

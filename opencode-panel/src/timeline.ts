// Turns a session's changes into the pictured states a person can look back through.
import { basename } from "node:path"

export type Change = {
  seq: number
  doc: number
  kind: string
  round: number
  origin: Record<string, string> | null
  at_ms: number
  same_as: number | null
  lost_rounds?: number
  frame: { path: string; width: number; height: number } | null
}

export type Moment = {
  seq: number
  atMs: number
  doc: number
  title: string
  // Undone or restored away: it happened, but is no longer part of the document.
  dropped: boolean
  key: string
  width: number
  height: number
}

/** The changes whose states led to the latest one. */
function lineage(changes: Change[]) {
  const at = new Map(changes.map((change, index) => [change.seq, index]))
  const kept = new Set<number>()
  let index = changes.length - 1
  while (index >= 0) {
    let change = changes[index]!
    kept.add(change.seq)
    // Gone back to an earlier state: continue from the change that first left it.
    while (change.same_as !== null && change.same_as < change.seq) {
      const back = at.get(change.same_as)
      if (back === undefined) break
      index = back
      change = changes[index]!
      kept.add(change.seq)
    }
    index--
  }
  return kept
}

/** `group` is one pictured change and the ones before it that share its picture. */
function title(group: Change[]) {
  const last = group.at(-1)!
  if (last.kind === "new") return "New canvas"
  if (last.kind === "open") return "Opened"
  if (last.kind === "undo") return last.round ? `Undone to round ${last.round}` : "Undone to the start"
  if (last.kind === "restore") return last.round ? `Snapshot restored, round ${last.round}` : "Snapshot restored"
  if (last.kind === "recovered") {
    const lost = last.lost_rounds
    return lost ? `Recovered, ${lost} ${lost === 1 ? "round" : "rounds"} lost` : "Recovered"
  }
  const first = group.find((change) => change.kind === "round")?.round ?? last.round
  return first < last.round ? `Rounds ${first}–${last.round}` : `Round ${last.round}`
}

/** The newest `limit` moments. Built from all changes, so that pages agree about what was undone. */
export function page(changes: Change[], limit: number) {
  const { moments, pending } = timeline(changes)
  return { moments: moments.slice(-limit), pending, more: moments.length > limit }
}

export function timeline(changes: Change[]) {
  const kept = lineage(changes)
  const moments: Moment[] = []
  let group: Change[] = []
  for (const change of changes) {
    if (group.length && group[0]!.doc !== change.doc) group = []
    group.push(change)
    if (!change.frame) continue
    moments.push({
      seq: change.seq,
      atMs: change.at_ms,
      doc: change.doc,
      title: title(group),
      dropped: !kept.has(change.seq),
      key: basename(change.frame.path),
      width: change.frame.width,
      height: change.frame.height,
    })
    group = []
  }
  // `pending` changes have no picture yet.
  return { moments, pending: group.length }
}

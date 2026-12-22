// Which conversations a sumi session belongs to.
//
// sumi records, for every change, the `origin` its caller named: OpenCode's session id, from the MCP call's `_meta` or from the
// shell tool's environment. A session belongs to every conversation that changed it, and to the conversation above any
// subagent that did. Reading a session, or changing it without saying who asks, leaves no trace, so it belongs to nobody.

/** OpenCode session id to the time of its latest change. */
export type Owners = Map<string, number>

// sumi names origin keys after their source: MCP `_meta`, or the shell variable.
export const ownerOf = (origin: any): string | undefined => origin?.["ai.opencode/sessionID"] ?? origin?.OPENCODE_SESSION_ID

export type Descends = (sessionID: string, ancestor: string) => Promise<boolean>

/** When `viewer`, or a subagent below it, last changed the session; null when none did. */
export async function lastChangeBy(owners: Owners, viewer: string | undefined, descends: Descends) {
  if (!viewer) return null
  let latest: number | null = null
  for (const [owner, atMs] of owners) if ((latest === null || atMs > latest) && (await descends(owner, viewer))) latest = atMs
  return latest
}

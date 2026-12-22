// Finding the sumi binary and running its one-shot commands.
import { execFile } from "node:child_process"
import { homedir } from "node:os"
import { join } from "node:path"

export type Env = Record<string, string | undefined>

export type Probe =
  | { kind: "ready"; command: string[]; version: string }
  | { kind: "missing" }
  | { kind: "old"; version: string }
  | { kind: "failed"; message: string }

export function candidates(option: unknown): string[][] {
  if (Array.isArray(option) && option.length) return [option.map(String)]
  if (typeof option === "string" && option) return [[option]]
  // The installer links into ~/.local/bin, which a service's PATH may lack.
  return [["sumi"], [join(homedir(), ".local", "bin", "sumi")]]
}

export class Failure extends Error {
  constructor(
    message: string,
    readonly code?: string,
    readonly missing = false,
  ) {
    super(message)
  }
}

export function run(command: string[], args: string[], env: Env): Promise<string> {
  const [program, ...rest] = command
  return new Promise((resolve, reject) => {
    execFile(program!, [...rest, ...args], { env, timeout: 15_000, maxBuffer: 32 << 20 }, (error, stdout, stderr) => {
      if (!error) return resolve(stdout)
      if ((error as NodeJS.ErrnoException).code === "ENOENT") return reject(new Failure(`${program} not found`, undefined, true))
      // sumi reports failures as JSON on stdout.
      let reported: any
      try {
        reported = JSON.parse(stdout).error
      } catch {}
      reject(new Failure(reported?.message ?? (stderr.trim().slice(-300) || error.message), reported?.code))
    })
  })
}

export async function probe(commands: string[][], env: Env): Promise<Probe> {
  for (const command of commands) {
    try {
      const output = await run(command, ["--version"], env)
      const match = /(\d+)\.(\d+)\.\d+\S*/.exec(output)
      if (!match) return { kind: "failed", message: `unrecognised version: ${output.trim().slice(0, 80)}` }
      const [version, major, minor] = [match[0], Number(match[1]), Number(match[2])]
      if (major === 0 && minor < 2) return { kind: "old", version }
      return { kind: "ready", command, version }
    } catch (error) {
      if (!(error instanceof Failure && error.missing)) return { kind: "failed", message: String((error as Error).message) }
    }
  }
  return { kind: "missing" }
}

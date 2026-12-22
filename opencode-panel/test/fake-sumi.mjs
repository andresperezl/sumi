// Stands in for sumi in tests: what it says comes from files in $FAKE_DIR.
import { appendFileSync, existsSync, readFileSync, rmSync } from "node:fs"

const dir = process.env.FAKE_DIR
const read = (name, fallback) => (existsSync(`${dir}/${name}`) ? readFileSync(`${dir}/${name}`, "utf8") : fallback)
const [command, ...args] = process.argv.slice(2)
const option = (name) => (args.includes(name) ? args[args.indexOf(name) + 1] : undefined)
const fail = (code, message) => {
  process.stdout.write(JSON.stringify({ ok: false, error: { code, message } }) + "\n")
  process.exit(2)
}

if (command === "--version") console.log(`sumi ${read("version", "0.2.0").trim()}`)
else if (command === "session.history") {
  const session = option("--session")
  appendFileSync(`${dir}/reads`, `${session}\n`)
  // A test that looks at the state before the answer holds it back with this file.
  while (existsSync(`${dir}/hold-history`)) Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 10)
  if (existsSync(`${dir}/fail-history`)) fail("INTERNAL", "history cannot be read")
  if (!existsSync(`${dir}/${session}.json`)) fail("NOT_FOUND", `no session '${session}'`)
  const all = JSON.parse(read(`${session}.json`))
  const before = Number(option("--before") ?? Infinity)
  const asked = all.filter((change) => change.seq < before)
  const limit = Number(option("--limit") ?? 50)
  console.log(JSON.stringify({ seq: all.at(-1)?.seq ?? 0, changes: asked.slice(-limit), more: asked.length > limit }))
} else if (command === "session.watch") {
  appendFileSync(`${dir}/watchers`, "start\n")
  process.on("SIGTERM", () => {
    try {
      appendFileSync(`${dir}/watchers`, "stop\n")
    } catch {}
    process.exit(0)
  })
  let sent = 0
  setInterval(() => {
    const lines = read("lines", "").split("\n").filter(Boolean)
    for (; sent < lines.length; sent++) process.stdout.write(lines[sent] + "\n")
    if (existsSync(`${dir}/die`)) {
      rmSync(`${dir}/die`)
      process.stderr.write("fake: told to die\n")
      process.exit(1)
    }
  }, 10)
} else fail("UNKNOWN_COMMAND", `unknown command '${command}'`)

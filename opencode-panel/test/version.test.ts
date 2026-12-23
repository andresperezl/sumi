import { expect, test } from "bun:test"
import { existsSync, readFileSync } from "node:fs"
import { join } from "node:path"

const read = (file: string) => readFileSync(join(import.meta.dir, "..", file), "utf8")

// OpenCode shows the plugin's version in its approval prompt, so it should be sumi's.
test("the plugin has one version, and inside sumi's tree it is sumi's", () => {
  const manifest = /^version = "([^"]+)"/m.exec(read("gui/plugin.toml"))![1]
  expect(JSON.parse(read("package.json")).version).toBe(manifest)
  const protocol = join(import.meta.dir, "..", "..", "blood", "sumi", "src", "protocol.blood")
  if (!existsSync(protocol)) return
  const sumi = /build_id\(\) -> str \{ "sumi ([^"]+)" \}/.exec(readFileSync(protocol, "utf8"))?.[1]
  if (sumi) expect(manifest).toBe(sumi)
})

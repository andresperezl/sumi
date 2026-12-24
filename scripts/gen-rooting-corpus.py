#!/usr/bin/env python3
"""Writes blood/conform/corpus/54-script-rooting.json from blood/conform/rooting/entries.json: one case per place
user code runs inside a built-in, with CHURN() in its form replaced by a loop that makes a collection happen there.

Usage: scripts/gen-rooting-corpus.py [--check] [--churn N] [--entries FILE] [--out FILE] [--reference]
  --check      exit 1 if the committed file is not what this would write
  --churn      iterations per CHURN() (default 20000; scripts/rooting-stress.sh uses a few, since it collects at every
               allocation anyway)
  --reference  rewrite blood/conform/rooting/reference/ instead: every form's answer in Node (needs `node`), through
               the same encoder, as the records conform compare reads; an entry with `reference_from` keeps its record
"""
import argparse
import concurrent.futures
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile

REPO = pathlib.Path(__file__).resolve().parent.parent
ENTRIES = REPO / "blood/conform/rooting/entries.json"
OUT = REPO / "blood/conform/corpus/54-script-rooting.json"
REFERENCE = REPO / "blood/conform/rooting/reference"

# At default limits Psychoscript collects once live objects and strings grow by max(4096, half the last measured
# heap). With a GIMP session's own heap 5,000 iterations already collect every time; 20,000 keep that true while a
# case holds up to about 40,000 live objects, far more than any form does.
CHURN = 20000

# The result as JSON that keeps what plain JSON loses: undefined, NaN, -0, bigints, typed arrays, maps and sets.
# A throw is reported by its constructor's name only, since engines word their messages differently.
SHOW = r"""export const show = (v, d = 0) => {
  if (d > 6) return '…';
  if (v === undefined) return { undefined: true };
  if (typeof v === 'number') return Object.is(v, -0) ? { number: '-0' } : Number.isFinite(v) ? v : { number: String(v) };
  if (typeof v === 'bigint') return { bigint: String(v) };
  if (typeof v === 'symbol') return { symbol: String(v.description) };
  if (typeof v === 'function') return { function: v.name };
  if (v === null || typeof v !== 'object') return v;
  if (ArrayBuffer.isView(v) && !(v instanceof DataView)) return { [v.constructor.name]: Array.from(v, x => show(x, d + 1)) };
  if (v instanceof ArrayBuffer) return { ArrayBuffer: Array.from(new Uint8Array(v)) };
  if (v instanceof DataView) return { DataView: Array.from(new Uint8Array(v.buffer, v.byteOffset, v.byteLength)) };
  if (v instanceof Map) return { Map: Array.from(v, ([k, x]) => [show(k, d + 1), show(x, d + 1)]) };
  if (v instanceof Set) return { Set: Array.from(v, x => show(x, d + 1)) };
  if (v instanceof Date) return { Date: v.getTime() };
  if (v instanceof RegExp) return { RegExp: String(v) };
  if (v instanceof Error) return { Error: v.constructor.name };
  if (v instanceof Promise) return { Promise: true };
  if (Array.isArray(v)) return Array.from(v, x => show(x, d + 1));
  const o = {};
  for (const k of Object.keys(v)) o[k] = show(v[k], d + 1);
  return o;
};
export const threw = e => ({ threw: e && e.constructor ? e.constructor.name : typeof e });
export const run = async f => {
  let v;
  try { v = f(); } catch (e) { return threw(e); }
  if (v instanceof Promise) { try { return { settled: show(await v) }; } catch (e) { return { rejected: threw(e) }; } }
  return show(v);
};"""

# Date forms read local time, which 0.4.1 takes from the host's zone; CI's runner is UTC, so every case is.
ENV = ["TZ=UTC"]

# The first case writes the encoder once; every other case imports it from that case's directory beside its own.
ENCODER = "script/rooting/encoder"
ENCODER_DIR = "<ROOT>/../" + ENCODER.replace("/", "__")


def churn(n):
    return f"const CHURN = () => {{ for (let i = 0; i < {n}; i++) {{ const t = {{ i, s: 'x' + i }} }} }};"


def code(form, n, native):
    # `result.*` entries test the serializer of the round's own result, so their value is returned as it is.
    if native:
        return f"{churn(n)}\nreturn ({form});"
    # A form is an expression; its value is awaited when it is a promise, so async built-ins report what they settle to.
    return f"import {{ run }} from './rooting.js';\n{churn(n)}\nreturn run(() => ({form}));"


def cases(entries, n):
    out, seen = [{
        "name": ENCODER,
        "from": "the result encoder every case of this file imports (scripts/gen-rooting-corpus.py)",
        "session": "rooting-gimp",
        "setup": [["session.new", {"backend": "gimp", "width": 64, "height": 64}]],
        "files": {"rooting.js": SHOW + "\n"},
        "env": ENV,
        "cmd": "script.run",
        "params": {"code": "import { show, threw } from './rooting.js';\nreturn [show([undefined, -0, new Float64Array([1.5]), new Map([[1, 2]])]), threw(new TypeError('t'))]", "root": "<ROOT>"},
    }], set()
    for e in entries:
        ident = e["id"]
        if not re.fullmatch(r"[A-Za-z0-9_./-]+", ident) or ident in seen:
            sys.exit(f"gen-rooting-corpus: bad or repeated id {ident!r}")
        if "CHURN()" not in e["form"]:
            sys.exit(f"gen-rooting-corpus: {ident}: the form has no CHURN()")
        seen.add(ident)
        backend = e.get("backend", "gimp")
        # Every case has a root and the encoder's directory as a module path; an entry marked `root` needs the root too.
        native = e.get("native", False) or ident.startswith("result.")
        params = {"code": code(e["form"], n, native), "root": "<ROOT>", "module_paths": [ENCODER_DIR]}
        out.append({
            "name": f"script/rooting/{ident}",
            "from": f"rooting entry: {e['kind']}, {e['where']}",
            "session": f"rooting-{backend}",
            "setup": [["session.new", {"backend": backend, "width": 64, "height": 64}]],
            "env": ENV,
            "cmd": "script.run",
            "params": params,
        })
    return out


# Runs case ARGV[2] of ARGV[3] the way script.run does: a module body (strict, top-level await), its value awaited and
# encoded by `run`, or for `result.*` entries passed through JSON as the round's own result is.
NODE_DRIVER = r"""import { readFileSync } from 'node:fs';
import { show, threw, run } from './rooting.mjs';
const [body, native] = JSON.parse(readFileSync(process.argv[2], 'utf8'))[Number(process.argv[3])];
const AsyncFunction = (async () => {}).constructor;
let f;
try { f = new AsyncFunction('run', 'show', 'threw', '"use strict";\n' + body); } catch (e) { console.log(JSON.stringify({ compile: String(e) })); process.exit(0); }
let v;
try { v = await f(run, show, threw); } catch (e) { console.log(JSON.stringify({ uncaught: String(e) })); process.exit(0); }
console.log(JSON.stringify({ result: native ? JSON.parse(JSON.stringify(v ?? null)) : v }));
"""


def safe(name):
    return name.replace("/", "__").replace(" ", "_")


def node_body(c):
    # The case's code without its import: the driver passes `run` in.
    return re.sub(r"^import \{ (run|show, threw) \} from './rooting.js';\n", "", c["params"]["code"])


def reference(entries, n, out_dir):
    by = {f"script/rooting/{e['id']}": e for e in entries}
    todo = [c for c in cases(entries, n) if not by.get(c["name"], {}).get("reference_from")]
    for c in cases(entries, n):
        if by.get(c["name"], {}).get("reference_from") and not (out_dir / (safe(c["name"]) + ".json")).exists():
            sys.exit(f"gen-rooting-corpus: {c['name']} takes its reference from {by[c['name']]['reference_from']}, and it has no record")
    version = subprocess.run(["node", "--version"], capture_output=True, text=True, check=True).stdout.strip()
    with tempfile.TemporaryDirectory() as t:
        tp = pathlib.Path(t)
        (tp / "rooting.mjs").write_text(SHOW + "\n")
        (tp / "driver.mjs").write_text(NODE_DRIVER)
        bodies = []
        for c in todo:
            bodies.append([node_body(c), not c["params"]["code"].startswith("import ")])
        (tp / "cases.json").write_text(json.dumps(bodies))
        env = dict(os.environ, TZ="UTC")

        def one(i):
            r = subprocess.run(["node", "driver.mjs", "cases.json", str(i)], cwd=tp, env=env, capture_output=True, text=True, timeout=60)
            if r.returncode != 0 or not r.stdout.strip():
                return {"crash": (r.stderr or r.stdout)[-300:]}
            return json.loads(r.stdout.strip().splitlines()[-1])

        with concurrent.futures.ThreadPoolExecutor(os.cpu_count() or 4) as pool:
            got = list(pool.map(one, range(len(todo))))
    out_dir.mkdir(parents=True, exist_ok=True)
    for c, g in zip(todo, got):
        if "result" not in g:
            sys.exit(f"gen-rooting-corpus: {c['name']} does not run in Node: {g}")
        rec = {"name": c["name"], "from": c["from"], "result": {"exit": "0", "out": {"result": g["result"]}}}
        (out_dir / (safe(c["name"]) + ".json")).write_text(json.dumps(rec, ensure_ascii=False) + "\n")
    return version


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--churn", type=int, default=CHURN)
    ap.add_argument("--entries", type=pathlib.Path, default=ENTRIES)
    ap.add_argument("--out", type=pathlib.Path, default=OUT)
    ap.add_argument("--reference", action="store_true")
    a = ap.parse_args()
    if a.reference:
        print(f"gen-rooting-corpus: reference written with node {reference(json.loads(a.entries.read_text()), a.churn, REFERENCE)}")
        return
    # One case per line: the file stays well under a megabyte and a changed entry is a one-line diff.
    text = "[\n" + ",\n".join(json.dumps(c, ensure_ascii=False) for c in cases(json.loads(a.entries.read_text()), a.churn)) + "\n]\n"
    if a.check:
        if not a.out.exists() or a.out.read_text() != text:
            sys.exit(f"gen-rooting-corpus: {a.out} is stale; run scripts/gen-rooting-corpus.py")
        return
    a.out.write_text(text)


if __name__ == "__main__":
    main()

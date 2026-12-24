#!/usr/bin/env python3
"""Checks String.prototype.normalize in SUMI against the Unicode conformance file.

Usage: scripts/normalization-test.py SUMI UCD_DIR
It makes a private home for the run under ${TMPDIR:-/var/tmp} and removes it, and refuses one inside your own home.
UCD_DIR holds NormalizationTest.txt and UnicodeData.txt of the version named in
blood/vendor/psychoscript/src/builtin/normalize_data.blood. Every line's rules hold in all four forms, and every
assigned code point its Part 1 does not list keeps its text. Run it after regenerating the tables or changing the algorithm.
"""
import json
import os
import pwd
import subprocess
import sys
import tempfile

JS = """
const {rows, plain} = JSON.parse(fs.read('cases.json')), F = ['NFC', 'NFD', 'NFKC', 'NFKD'], bad = [];
let n = 0;
const is = (s, f, want) => { n++; const got = s.normalize(f); if (got !== want) bad.push([f, s, got, want].map(x => escape(x))); };
const escape = x => [...x].map(c => c.codePointAt(0).toString(16)).join(' ');
for (const [c1, c2, c3, c4, c5] of rows) {
  for (const s of [c1, c2, c3]) { is(s, 'NFC', c2); is(s, 'NFD', c3); }
  for (const s of [c4, c5]) { is(s, 'NFC', c4); is(s, 'NFD', c5); }
  for (const s of [c1, c2, c3, c4, c5]) { is(s, 'NFKC', c4); is(s, 'NFKD', c5); }
}
for (const [lo, hi] of plain) for (let c = lo; c <= hi; c++) { const s = String.fromCodePoint(c); for (const f of F) is(s, f, s); }
return {n, bad: bad.length, first: bad.slice(0, 10)};
"""


def private_env(d):
    """The environment sumi and GIMP run in: every directory they write to is under `d`."""
    env = {k: v for k, v in os.environ.items() if not k.startswith("SUMI_")}
    env.update(HOME=f"{d}/home", SUMI_RUNTIME_DIR=f"{d}/rt", SUMI_SESSION_BASE=f"{d}/base", XDG_RUNTIME_DIR=f"{d}/run")
    for name in ("CONFIG", "DATA", "CACHE", "STATE"):
        env[f"XDG_{name}_HOME"] = f"{d}/{name.lower()}"
    for var in ("HOME", "SUMI_RUNTIME_DIR", "SUMI_SESSION_BASE", *(v for v in env if v.startswith("XDG_") and env[v].startswith(d))):
        os.makedirs(env[var], mode=0o700, exist_ok=True)
    return env


def scratch_parent():
    """Where the private home goes; exits when that is inside the user's own home, whatever HOME says."""
    parent = os.path.realpath(os.environ.get("TMPDIR") or "/var/tmp")
    for home in {pwd.getpwuid(os.getuid()).pw_dir, os.environ.get("HOME") or "/nonexistent"}:
        home = os.path.realpath(home)
        if parent == home or parent.startswith(home + os.sep):
            sys.exit(f"normalization-test: {parent} is inside {home}: set TMPDIR to a directory outside your home")
    return parent


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    parent = scratch_parent()
    sumi, ucd = os.path.abspath(sys.argv[1]), sys.argv[2]
    rows, listed, part1 = [], set(), False
    for line in open(os.path.join(ucd, "NormalizationTest.txt"), encoding="utf-8"):
        if line.startswith("@Part"):
            part1 = line.startswith("@Part1")
        line = line.split("#")[0].strip()
        if not line or line.startswith("@"):
            continue
        row = ["".join(chr(int(x, 16)) for x in f.split()) for f in line.split(";")[:5]]
        rows.append(row)
        if part1:
            listed.add(ord(row[0]))
    plain, first = [], None
    for line in open(os.path.join(ucd, "UnicodeData.txt"), encoding="utf-8"):
        cp, name = line.split(";")[:2]
        cp = int(cp, 16)
        if name.endswith(", First>"):
            first = cp
            continue
        for c in range(first if first is not None else cp, cp + 1):
            if c in listed or 0xD800 <= c <= 0xDFFF:
                continue
            if plain and plain[-1][1] == c - 1:
                plain[-1][1] = c
            else:
                plain.append([c, c])
        first = None
    with tempfile.TemporaryDirectory(prefix="norm-", dir=parent) as d:
        env = private_env(d)
        json.dump({"rows": rows, "plain": plain}, open(os.path.join(d, "cases.json"), "w", encoding="utf-8"))
        js = os.path.join(d, "check.js")
        open(js, "w").write(JS)

        def run(*a):
            return subprocess.run([sumi, *a, "--session", "normalization"], capture_output=True, text=True, timeout=600, env=env)
        r = run("session.new", "--backend", "gimp", "--width", "8", "--height", "8")
        try:
            if r.returncode:
                sys.exit(r.stdout + r.stderr)
            r = run("script", js, "--root", d, "--timeout_ms", "300000")
        finally:
            run("session.stop")
    out = json.loads(r.stdout)
    if "result" not in out:
        sys.exit(r.stdout)
    print(json.dumps(out["result"]))
    sys.exit(1 if out["result"]["bad"] else 0)


if __name__ == "__main__":
    main()

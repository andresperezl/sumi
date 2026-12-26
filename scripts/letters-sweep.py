#!/usr/bin/env python3
"""Puts a character of two, three or four bytes at every position of a drawing and runs the main commands on each, to
find text cut in the middle of a character. Run it by hand before a release.

Usage: scripts/letters-sweep.py SUMI [--all]   (--all: all three characters at every position instead of one in turn)
Exits 0 when no command ends in INTERNAL_ERROR or without an answer.
"""
import collections
import concurrent.futures
import json
import os
import subprocess
import sys
import tempfile

HEAD = '<svg xmlns="http://www.w3.org/2000/svg" width="200" height="60" viewBox="0 0 200 60">'
BODY = '''<style>/* n */ @import url("q.css"); @property --p { syntax: "*"; initial-value: 3 } @media (min-width:9px) { :root { --ink: #112233; --u: url(#gr) } }
@media print { .ab { fill: url(#gr) red } } @keyframes mv { from { transform: translate(1px,2px) } 50% { fill: hsl(10 20% 30% / .5) } to { opacity: 0 } }
.ab, #r > .cd[class~="x"]:hover { fill: var(--ink, rgba(1,2,3,.5)); animation: mv 2s steps(3) infinite; font: 700 12px/1.2 "Open Sans", serif !important } .tu { transform : rotate(2deg) ; transform-origin: 1px 2px } <!-- .z{} --></style>
<defs><linearGradient id="gr"><stop offset="5%" stop-color="rgb(1 2 3)"/></linearGradient><filter id="fl"><feFlood flood-color="#11223344"/></filter></defs>
<g id="r" class="ab cd" transform="translate(3 4) rotate(5)" style="--w:calc(1px + 2px);fill:oklch(0.6 0.1 20 / .5);stroke:transparent"><rect id="k" width="9" height="9" fill="var(--u)" filter="url(#fl)"/>
<use href="#k" x="3" style="--ink:red"/><path d="M1 2h3v4z" stroke="var( --no , hsl(1,2%,3%) )" stroke-width="var(--w)" style="transform:scale(1.1) translate(1px, 2px);rotate:3deg"/></g><text id="n" class="tu" y="50" style="scale:1.2;fill:red">Ab c</text>
<text id="t" x="5mm" y="40" style="font-family:'Open Sans';letter-spacing:1px;fill:var(--ink)">No. #100 trabsparency (rgb(1,2)) <tspan dx="1 2" style="solid-color:#a1b2c3">b(3)</tspan></text>'''
COMMANDS = [
    ("session.open", {"path": "in.svg"}), ("render.preview", {"path": "a.png", "max_size": 64}),
    ("render.preview", {"path": "b.png", "max_size": 64, "time": 0.5}), ("doc.export", {"path": "c.pdf"}),
    ("doc.export", {"path": "d.svg", "clean": True}), ("doc.export", {"path": "e.svg", "format": "plain-svg"}),
    ("script.run", {"code": "return svg.text(svg.byId('t').textContent, {x: 5, y: 20, width: 60}).id"}),
    # Refused for its transform.
    ("script.run", {"code": "svg.measure('#n'); try { inkscape.object.to_path({ids: ['n']}) } catch (e) { if (e.code != 'VALIDATION_ERROR') throw e }"}),
    ("inkscape.object.to_path", {"ids": ["t", "k"]}), ("inkscape.place", {"path": "in.svg"})]


def sweep(sumi, work, name, places):
    """Counts of the answers by command, and the faults, for BODY with each (position, character) of `places`."""
    os.mkdir(f"{work}/{name}")
    seen, faults = collections.Counter(), []
    for at, letter in places:
        with open(f"{work}/{name}/in.svg", "w", encoding="utf-8") as f:
            f.write(HEAD + BODY[:at] + letter + BODY[at:] + "</svg>")
        for i, (command, params) in enumerate(COMMANDS):
            params = {k: f"{work}/{name}/{v}" if k == "path" else v for k, v in params.items()}
            if command in ("render.preview", "doc.export") and os.path.exists(params["path"]):
                os.remove(params["path"])
            r = subprocess.run([sumi, "--session", name, command, "--json", json.dumps(params)], capture_output=True, timeout=120)
            try:
                error = json.loads(r.stdout).get("error")
            except ValueError:
                error = {"code": "no answer", "message": r.stderr.decode(errors="replace")[-200:]}
            seen[i] += not error
            if error and error["code"] in ("INTERNAL_ERROR", "no answer"):
                faults.append(f"{command} {error['code']} with {letter!r} at {at}, {BODY[max(0, at - 12):at]!r} | {BODY[at:at + 12]!r}: {error['message']}")
            if error and i == 0:
                break
    return seen, faults


def main():
    sumi, every = os.path.abspath(sys.argv[1]), "--all" in sys.argv[2:]
    places = [(at, c) for at in range(len(BODY) + 1) for n, c in enumerate("ß文😀") if every or at % 3 == n]
    with tempfile.TemporaryDirectory(prefix="letters.", dir=os.environ.get("TMPDIR", "/var/tmp")) as work:
        os.environ.update({k: work for k in ("SUMI_RUNTIME_DIR", "SUMI_SESSION_BASE")}, **{f"XDG_{k}_HOME": f"{work}/{k}" for k in ("CONFIG", "DATA", "CACHE", "STATE")})
        try:
            plain, faults = sweep(sumi, work, "plain", [(0, "")])
            if sum(plain.values()) < len(COMMANDS):
                sys.exit(f"letters-sweep: only {sum(plain.values())} of {len(COMMANDS)} commands work on the plain drawing {faults}")
            with concurrent.futures.ThreadPoolExecutor(3) as pool:
                parts = list(pool.map(lambda n: sweep(sumi, work, f"s{n}", places[n::3]), range(3)))
        finally:
            subprocess.run([sumi, "session.stop_all"], capture_output=True)
    seen, faults = sum((p[0] for p in parts), collections.Counter()), [f for p in parts for f in p[1]]
    print(*faults[:20], f"letters-sweep: {seen[0]} of {len(places)} drawings opened, {len(faults)} faults", sep="\n")
    sys.exit(bool(faults) or seen[0] < len(places) / 2)


if __name__ == "__main__":
    main()

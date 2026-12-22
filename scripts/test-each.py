#!/usr/bin/env python3
"""Runs each test in a process of its own, with a time limit, and names the one that hangs.

    scripts/test-each.py [--limit SECONDS] [--jobs N] -- <cargo test arguments, e.g. -p sumi-core --lib>

A test counts as passed only when it ran and said so: a name that matches nothing, or a test
that is ignored, is reported as such and never as a pass.
"""

import argparse
import json
import os
import re
import signal
import subprocess
import sys
import time
import privhome
from concurrent.futures import ThreadPoolExecutor


ONLY_IGNORED = []


def binaries(cargo_args):
    cmd = ["cargo", "test", "--no-run", "--message-format=json-render-diagnostics", *cargo_args]
    p = subprocess.run(cmd, stdout=subprocess.PIPE, text=True)
    if p.returncode:
        sys.exit(f"cargo test --no-run failed ({p.returncode})")
    found = []
    for line in p.stdout.splitlines():
        try:
            m = json.loads(line)
        except ValueError:
            continue
        if m.get("reason") == "compiler-artifact" and m["profile"]["test"] and m.get("executable"):
            found.append((m["target"]["name"], m["executable"], os.path.dirname(m["manifest_path"])))
    return found


def tests_of(exe, cwd):
    out = subprocess.run([exe, "--list", "--format", "terse", *ONLY_IGNORED], cwd=cwd, stdout=subprocess.PIPE,
                         text=True, check=True).stdout
    return [line[:-6] for line in out.splitlines() if line.endswith(": test")]


def run_one(job, limit):
    target, exe, cwd, name = job
    env = dict(os.environ, CARGO_MANIFEST_DIR=cwd)
    # The test programs are started here, not by cargo, so cargo's [env] does not reach them: what the
    # hosts write (preferences, recent files, caches) goes under target/, not into the user's home.
    home = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "target", "test-home")
    for var, sub in (("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data"), ("XDG_CACHE_HOME", "cache"), ("XDG_STATE_HOME", "state")):
        env[var] = os.path.join(home, sub)
        os.makedirs(env[var], exist_ok=True)
    privhome.require_private_home(env)
    start = time.monotonic()
    p = subprocess.Popen([exe, "--exact", name, "--test-threads=1", *ONLY_IGNORED, "--nocapture"], cwd=cwd, env=env,
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                         start_new_session=True)
    try:
        out, _ = p.communicate(timeout=limit)
        verdict = "run"
    except subprocess.TimeoutExpired:
        os.killpg(p.pid, signal.SIGKILL)
        out, _ = p.communicate()
        verdict = "timeout"
    seconds = time.monotonic() - start
    if verdict == "run":
        ran = re.search(r"test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored", out)
        if p.returncode == 0 and ran and ran.group(2) == "1" and ran.group(4) == "0":
            verdict = "ok"
        elif p.returncode == 0 and ran and ran.group(4) == "1":
            reason = re.search(r"\.\.\. ignored(?:, (.*))?", out)
            verdict = "ignored: " + (reason.group(1) if reason and reason.group(1) else "no reason given")
        else:
            verdict = "failed" if ran or p.returncode else "ran nothing"
    return target, name, verdict, seconds, out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--limit", type=float, default=90)
    ap.add_argument("--ignored", action="store_true", help="run the tests marked ignored, and only those")
    ap.add_argument("--only", default="", help="run only the tests whose name contains this")
    ap.add_argument("--jobs", type=int, default=os.cpu_count() or 2)
    ap.add_argument("cargo_args", nargs=argparse.REMAINDER)
    args = ap.parse_args()
    ONLY_IGNORED.extend(["--ignored"] if args.ignored else [])
    cargo_args = [a for a in args.cargo_args if a != "--"]
    jobs = [(t, exe, cwd, n) for t, exe, cwd in binaries(cargo_args) for n in tests_of(exe, cwd) if args.only in n]
    print(f"{len(jobs)} tests, {args.limit:.0f} s each, {args.jobs} at a time", flush=True)
    counts = {"ok": 0, "ignored": 0, "bad": 0}
    ignored = []
    with ThreadPoolExecutor(args.jobs) as pool:
        for target, name, verdict, seconds, out in pool.map(lambda j: run_one(j, args.limit), jobs):
            for line in out.splitlines():
                if line.startswith(("GIMP connected", "host ")):
                    print(f"{target}::{name}: {line}", flush=True)
            if verdict == "ok":
                counts["ok"] += 1
                if seconds > 20:
                    print(f"slow  {seconds:5.1f}s {target}::{name}", flush=True)
            elif verdict.startswith("ignored"):
                counts["ignored"] += 1
                ignored.append((target, name, verdict[9:]))
            else:
                counts["bad"] += 1
                lines = out.splitlines()
                panics = [l for i, l in enumerate(lines) if "panicked at" in l for l in lines[i:i + 3]]
                print(f"{verdict.upper()} {seconds:5.1f}s {target}::{name}\n" + "\n".join(panics[:30]) + "\n...\n" + out[-4000:], flush=True)
    by_reason = {}
    for target, name, why in ignored:
        by_reason.setdefault(why, []).append(f"{target}::{name}")
    for why, names in sorted(by_reason.items()):
        print(f"ignored, {len(names)} tests: {why}")
        if not why.startswith("needs SUMI_HOST_TESTS"):
            for n in names:
                print(f"    {n}")
    print(f"passed {counts['ok']}, ignored {counts['ignored']}, failed or hung {counts['bad']}")
    sys.exit(1 if counts["bad"] or not jobs else 0)


main()

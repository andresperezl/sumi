"""daemon_cases.py corpus CASES OUT_DIR: write cases.jsonl as a conform corpus (earlier runs become setup steps).
daemon_cases.py check CASES RECORD_DIR: compare each recorded last run with its `want` (`{"error": text}` wants it to fail)."""
import json
import os
import sys


def corpus(src, out):
    os.makedirs(out, exist_ok=True)
    cases = []
    for line in open(src, encoding="utf-8"):
        c = json.loads(line)
        runs = c["runs"]
        setup = [["session.open", {"path": "<ROOT>/d.svg"}]]
        setup += [["script.run", {"code": r["code"], "timeout_ms": r.get("timeout_ms", 10000)}] for r in runs[:-1]]
        last = runs[-1]
        cases.append({"name": c["name"], "session": "i", "files": {"d.svg": c["svg"]}, "setup": setup, "cmd": "script.run",
                      "params": {"code": last["code"], "timeout_ms": last.get("timeout_ms", 10000)}})
    json.dump(cases, open(os.path.join(out, "own.json"), "w", encoding="utf-8"), ensure_ascii=False)


def got_of(r, want):
    out = r["result"]["out"]
    if isinstance(want, dict) and "error" in want:
        if out.get("ok") is False:
            m = out["error"]["message"]
            return {"error": m[len("SCRIPT_ERROR: "):] if m.startswith("SCRIPT_ERROR: ") else m}
        return {"ok": out.get("result")}
    if out.get("ok") is False:
        return {"error": out.get("error")}
    return out.get("result")


def check(src, rec):
    bad = n = 0
    for line in open(src, encoding="utf-8"):
        c = json.loads(line)
        n += 1
        f = os.path.join(rec, c["name"].replace("/", "__") + ".json")
        if not os.path.exists(f):
            bad += 1
            print("MISSING", c["name"])
            continue
        r = json.load(open(f, encoding="utf-8"))
        # Earlier runs may fail on purpose; only session.open must succeed.
        setup_fail = [s for s in r.get("setup", [])[:1] if s.get("exit") != "0"]
        got = got_of(r, c["want"])
        if setup_fail or got != c["want"]:
            bad += 1
            print("FAIL", c["name"], "\n  got ", json.dumps(setup_fail[0]["out"] if setup_fail else got, ensure_ascii=False)[:400],
                  "\n  want", json.dumps(c["want"], ensure_ascii=False)[:300])
    print("%d of %d pass" % (n - bad, n))
    return bad


if __name__ == "__main__":
    if sys.argv[1] == "corpus":
        corpus(sys.argv[2], sys.argv[3])
    else:
        sys.exit(1 if check(sys.argv[2], sys.argv[3]) else 0)

"""check.py PLAN OUT: compare each case's last run with its `want` (`{"error": text}` wants the run to fail)."""
import json
import sys

want = {json.loads(l)["name"]: json.loads(l)["want"] for l in open(sys.argv[1])}
bad = 0
seen = set()
for l in open(sys.argv[2]):
    c = json.loads(l)
    seen.add(c["name"])
    o = json.loads(c["runs"][-1]["out"])
    w = want[c["name"]]
    if isinstance(w, dict) and "error" in w:
        got = {"error": "%s: %s" % (o.get("name"), o.get("message"))} if not o.get("ok") else {"ok": o.get("v")}
    else:
        got = o.get("v") if o.get("ok") else {"error": o}
    if got != w:
        bad += 1
        print("FAIL", c["name"], "\n  got ", json.dumps(got, ensure_ascii=False)[:300], "\n  want", json.dumps(w, ensure_ascii=False)[:300])
for n in sorted(set(want) - seen):
    bad += 1
    print("MISSING", n)
print("%d of %d pass" % (len(want) - bad, len(want)))
sys.exit(1 if bad else 0)

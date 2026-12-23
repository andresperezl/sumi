"""mcp_concurrency.py SUMI WORK_DIR: tool calls through one `sumi mcp` run at once (DIFFERENCES.md "MCP tool calls
run at once"). Checks: two sessions' 5 s rounds finish in under 7 s; a session_card poll made while both run is
answered within 200 ms; 8 calls at once across 4 sessions are all answered; two calls that start one session's
daemon at once start one daemon; three calls to one session sent back to back run in that order while another
session's 5 s round overlaps them; a cancelled call gets no answer."""
import json
import os
import shutil
import subprocess
import sys
import threading
import time

BUSY = "const t = Date.now(); while (Date.now() - t < %d) {} return 1"
INIT = {"protocolVersion": "2025-06-18", "clientInfo": {"name": "t4", "version": "0"},
        "capabilities": {"extensions": {"io.modelcontextprotocol/ui": {"mimeTypes": ["text/html;profile=mcp-app"]}}}}


class Server:
    def __init__(self, sumi, env):
        self.p = subprocess.Popen([sumi, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env, cwd=env["HOME"])
        self.answers, self.cond, self.next = {}, threading.Condition(), 1
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        for line in self.p.stdout:
            m = json.loads(line)
            with self.cond:
                self.answers[m.get("id")] = (time.monotonic(), m)
                self.cond.notify_all()

    def send(self, method, params=None):
        i = self.next
        self.next += 1
        msg = {"jsonrpc": "2.0", "id": i, "method": method}
        if params is not None:
            msg["params"] = params
        self.p.stdin.write((json.dumps(msg) + "\n").encode())
        self.p.stdin.flush()
        return i, time.monotonic()

    def notify(self, method, params):
        self.p.stdin.write((json.dumps({"jsonrpc": "2.0", "method": method, "params": params}) + "\n").encode())
        self.p.stdin.flush()

    def call(self, name, args):
        return self.send("tools/call", {"name": name, "arguments": args})

    def wait(self, i, timeout=60):
        with self.cond:
            self.cond.wait_for(lambda: i in self.answers, timeout)
            return self.answers.get(i)

    def close(self):
        self.p.stdin.close()
        return self.p.wait(60)


def ok(answer):
    return answer is not None and "result" in answer[1] and not answer[1]["result"].get("isError")


def main(sumi, work):
    shutil.rmtree(work, ignore_errors=True)
    home = os.path.join(work, "home")
    os.makedirs(home)
    env = {k: v for k, v in os.environ.items() if not k.startswith("SUMI_")}
    env.update({"HOME": home, "SUMI_RUNTIME_DIR": os.path.join(work, "rt"), "XDG_CONFIG_HOME": home + "/.config",
                "XDG_CACHE_HOME": home + "/.cache", "XDG_DATA_HOME": home + "/.local/share", "XDG_STATE_HOME": home + "/.local/state"})
    if "SUMI_DAEMON_EXE" in os.environ:
        env["SUMI_DAEMON_EXE"] = os.environ["SUMI_DAEMON_EXE"]
    s = Server(sumi, env)
    bad = []
    try:
        s.wait(s.send("initialize", INIT)[0])
        s.notify("notifications/initialized", {})
        names = ["t4a", "t4b", "t4c", "t4d"]
        opened = [s.call("session_new", {"session": n, "backend": "gimp", "width": 16, "height": 16})[0] for n in names]
        for i in opened:
            if not ok(s.wait(i, 120)):
                bad.append("session_new failed: %s" % json.dumps(s.answers.get(i, (0, None))[1])[:300])
        if bad:
            return bad

        # Two sessions' 5 s rounds at once.
        a, t0 = s.call("script_run", {"session": "t4a", "code": BUSY % 5000})
        b, _ = s.call("script_run", {"session": "t4b", "code": BUSY % 5000})
        time.sleep(1.0)
        c, tc = s.call("session_card", {"session": "t4a"})
        ca = s.wait(c, 10)
        ra, rb = s.wait(a, 30), s.wait(b, 30)
        both = max(ra[0], rb[0]) - t0 if ra and rb else None
        card_ms = (ca[0] - tc) * 1000 if ca else None
        print("two 5 s rounds: %.2f s; session_card while they ran: %s ms" % (both or -1, "%.0f" % card_ms if card_ms is not None else "none"))
        if not (ok(ra) and ok(rb)):
            bad.append("a 5 s round failed")
        if both is None or both >= 7.0:
            bad.append("two 5 s rounds took %s s, not under 7" % both)
        if card_ms is None or card_ms > 200:
            bad.append("session_card took %s ms, not within 200" % card_ms)

        # 8 calls at once across 4 sessions.
        ids = [s.call("script_run", {"session": names[k % 4], "code": BUSY % 1000})[0] for k in range(8)]
        got = [s.wait(i, 60) for i in ids]
        print("8 calls across 4 sessions: %d answered ok" % sum(1 for g in got if ok(g)))
        if not all(ok(g) for g in got):
            bad.append("of 8 calls across 4 sessions, %d were not answered ok" % sum(1 for g in got if not ok(g)))

        # Two calls that both start session t4e's daemon: the spawn lock decides, the loser connects to the winner.
        pair = [s.call("session_new", {"session": "t4e", "backend": "gimp", "width": 8, "height": 8})[0] for _ in range(2)]
        got = [s.wait(i, 120) for i in pair]
        daemons = subprocess.run(["pgrep", "-f", "daemon --session t4e --runtime-dir " + env["SUMI_RUNTIME_DIR"]], capture_output=True, text=True).stdout.split()
        print("two starts of one session: %d answered ok, %d daemon(s)" % (sum(1 for g in got if ok(g)), len(daemons)))
        if not all(ok(g) for g in got) or len(daemons) != 1:
            bad.append("two starts of t4e: %d ok, %d daemons" % (sum(1 for g in got if ok(g)), len(daemons)))
        names.append("t4e")

        # Calls to one session keep their order; another session's round overlaps them.
        long_id, t_long = s.call("script_run", {"session": "t4b", "code": BUSY % 5000})
        chain = [s.call("session_new", {"session": "t4o", "backend": "gimp", "width": 16, "height": 16})[0],
                 s.call("script_run", {"session": "t4o", "code": "gimp.layer.new({name: 'o'}); " + BUSY % 1000})[0],
                 s.call("session_info", {"session": "t4o"})[0]]
        got = [s.wait(i, 120) for i in chain]
        rl = s.wait(long_id, 30)
        info = got[2][1]["result"].get("structuredContent", {}) if ok(got[2]) else {}
        in_order = all(ok(g) for g in got) and got[0][0] <= got[1][0] <= got[2][0] and info.get("round") == 1
        long_s = rl[0] - t_long if rl else None
        print("one session's three calls in order: %s (round seen by session_info: %s); other session's 5 s round: %.2f s" % (in_order, info.get("round"), long_s or -1))
        if not in_order:
            bad.append("t4o's calls did not run in order: %s" % [json.dumps(g[1])[:200] if g else None for g in got])
        if not ok(rl) or long_s is None or long_s >= 7.0:
            bad.append("t4b's 5 s round beside t4o's calls took %s s" % long_s)
        names.append("t4o")

        # A cancelled call is not answered; the server goes on answering.
        x, _ = s.call("script_run", {"session": "t4c", "code": BUSY % 3000})
        time.sleep(0.5)
        s.notify("notifications/cancelled", {"requestId": x, "reason": "t4"})
        y, _ = s.call("sumi_describe", {})
        if not ok(s.wait(y, 10)):
            bad.append("no answer after a cancellation")
        time.sleep(4.0)
        if x in s.answers:
            bad.append("the cancelled call was answered")
        print("cancelled call answered: %s" % (x in s.answers))
        for n in names:
            s.wait(s.call("session_close", {"session": n})[0], 60)
    finally:
        code = s.close()
        print("server exit %s" % code)
    return bad


if __name__ == "__main__":
    problems = main(sys.argv[1], sys.argv[2])
    for p in problems:
        print("FAIL", p)
    print("concurrency over MCP %s" % ("passed" if not problems else "failed"))
    sys.exit(1 if problems else 0)

"""Test harness for bridge ops without the Rust daemon.

    from harness import Bridge
    with Bridge() as b:
        b.call("_doc.new", {"width": 64, "height": 64})
        b.call("gimp.layer.new", {"name": "a"})
        b.error("gimp.layer.delete", {"layer": "nope"})   # returns the error dict

Run a test module: python3 -m unittest discover -s crates/sumi-gimp/bridge/tests -v
GIMP startup is ~1.5 s with a warm profile (first ever ~5 s). Every Bridge kills its GIMP on exit.
"""

import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
BRIDGE_DIR = os.path.dirname(HERE)
GIMP = os.environ.get("SUMI_GIMP_BINARY", "/usr/bin/gimp-console")
TEST_HOME = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(BRIDGE_DIR))), "target", "test-home")
# What GIMP and the libraries under it write must stay out of the developer's home: refuse to start unless the
# four XDG variables name directories elsewhere, for example
#   for d in config data cache state; do export XDG_${d^^}_HOME=$PWD/target/test-home/$d; done
sys.path.insert(0, os.path.join(os.path.dirname(TEST_HOME), "..", "scripts"))
import privhome  # noqa: E402
privhome.require_private_home()
SEED = os.path.join(TEST_HOME, "cache", "sumi-test", "gimp-profile-seed")


class BridgeError(Exception):
    def __init__(self, err):
        super().__init__(f"{err.get('code')}: {err.get('message')}")
        self.err = err


class Bridge:
    def __init__(self, timeout=120):
        self.timeout = timeout
        self.tmp = tempfile.mkdtemp(prefix="sumi-bridge-")
        self.proc = None
        self.next_id = 1

    def __enter__(self):
        self.start()
        return self

    def __exit__(self, *exc):
        self.close()

    def start(self):
        profile = os.path.join(self.tmp, "profile")
        if os.path.isdir(SEED):
            shutil.copytree(SEED, profile)
        sock_path = os.path.join(self.tmp, "b.sock")
        srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        srv.bind(sock_path)
        srv.listen(1)
        srv.settimeout(self.timeout)
        # BABL_*: as the daemon sets them (backend/host.rs).
        env = dict(os.environ, GIMP3_DIRECTORY=profile, SUMI_BRIDGE_SOCK=sock_path, BABL_LUT="0", BABL_PATH_LENGTH="2",
                   GIMP3_CACHEDIR=os.path.join(self.tmp, "cache"), GIMP3_TEMPDIR=os.path.join(self.tmp, "tmp"))
        code = f"import sys; sys.path.insert(0, {BRIDGE_DIR!r}); import sumi_bridge.server as s; s.main()"
        self.log = open(os.path.join(self.tmp, "gimp.log"), "wb")
        self.proc = subprocess.Popen(
            ["timeout", "--kill-after=5", str(self.timeout * 5), GIMP, "-i", "-n", "--no-splash", "-c",
             "--batch-interpreter=python-fu-eval", "-b", code, "--quit"],
            env=env, stdout=self.log, stderr=subprocess.STDOUT, start_new_session=True)
        try:
            conn, _ = srv.accept()
        except socket.timeout:
            self.close()
            raise RuntimeError("GIMP did not connect; see " + self.log.name)
        finally:
            srv.close()
        conn.settimeout(self.timeout)
        self.f = conn.makefile("rwb")
        self.conn = conn
        self.hello = json.loads(self.f.readline())
        if self.hello.get("load_errors"):
            raise RuntimeError("bridge op modules failed to import: " + json.dumps(self.hello["load_errors"], indent=1))
        if not os.path.isdir(SEED):
            os.makedirs(os.path.dirname(SEED), exist_ok=True)
            shutil.copytree(profile, SEED, ignore=shutil.ignore_patterns("tmp", "*.lock", "CrashLog"), dirs_exist_ok=True)

    def rss(self, peak=False):
        """Memory of the GIMP process in bytes (the harness starts it through `timeout`)."""
        kids = open(f"/proc/{self.proc.pid}/task/{self.proc.pid}/children").read().split()
        key = "VmHWM:" if peak else "VmRSS:"
        with open(f"/proc/{kids[0]}/status") as f:
            return next(int(l.split()[1]) * 1024 for l in f if l.startswith(key))

    def raw(self, op, params=None):
        rid = self.next_id
        self.next_id += 1
        self.f.write((json.dumps({"id": rid, "op": op, "params": params or {}}) + "\n").encode())
        self.f.flush()
        line = self.f.readline()
        if not line:
            raise RuntimeError("bridge closed the connection; see " + self.log.name)
        resp = json.loads(line)
        assert resp["id"] == rid, resp
        return resp

    def call(self, op, params=None):
        resp = self.raw(op, params)
        if not resp["ok"]:
            raise BridgeError(resp["error"])
        return resp["result"]

    def error(self, op, params=None):
        resp = self.raw(op, params)
        if resp["ok"]:
            raise AssertionError(f"{op} unexpectedly succeeded: {resp['result']}")
        return resp["error"]

    def close(self):
        if self.proc is None:
            return
        try:
            self.raw("_shutdown")
        except Exception:
            pass
        try:
            self.proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            os.killpg(self.proc.pid, 9)
            self.proc.wait()
        self.proc = None
        for h in (getattr(self, "f", None), getattr(self, "conn", None), getattr(self, "log", None)):
            try:
                h.close()
            except Exception:
                pass
        shutil.rmtree(self.tmp, ignore_errors=True)

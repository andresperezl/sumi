"""What GIMP does when its daemon died: write the last finished round, if no checkpoint holds it.

The daemon names every state of the document by its `rev` and puts the last finished one in the session's manifest
before it answers. The bridge knows which rev the document and each snapshot hold, so it writes that one and nothing
else. Whoever comes next waits on the lock GIMP holds while it lives; a file has its name only once it is whole.
"""

import json
import os
import select
import signal
import threading
import time

from . import util

# A GIMP still there this long after its daemon died hangs; nobody waits this long (RESCUE_WHOLE_MS in runtime.blood).
LAST_SECONDS = 70


class Rescue:
    def __init__(self, folder, pid):
        import fcntl
        self.folder, self.pid = folder, pid
        self.lock = open(self.path("lock"), "w")
        fcntl.flock(self.lock, fcntl.LOCK_EX | fcntl.LOCK_NB)

    @classmethod
    def of_session(cls):
        folder, pid = os.environ.get("SUMI_SESSION_DIR"), os.environ.get("SUMI_DAEMON_PID")
        if not folder or not pid or os.name == "nt":
            return None
        try:
            return cls(folder, int(pid))
        except (OSError, ValueError, ImportError):
            return None

    def path(self, end):
        return os.path.join(self.folder, f"rescue-{self.pid}.{end}")

    def watch(self, fd):
        """GIMP must not outlive its daemon for good, also when it hangs."""
        gimp = os.getppid()

        def run():
            p = select.poll()
            p.register(fd, 0)
            p.poll()
            time.sleep(LAST_SECONDS)
            for pid in (gimp, os.getpid()):
                os.kill(pid, signal.SIGKILL)
        threading.Thread(target=run, daemon=True).start()

    def write(self):
        part = self.path("part.xcf")
        try:
            rev = self.wanted()
            if rev is None:
                return
            # Whoever waits sees that the file is on its way.
            open(part, "wb").close()
            st, img = util.STATE, None
            if st.rev == rev:
                img = st.image
            else:
                from .ops_doc import unshelved
                for sid, r in st.snapshot_revs.items():
                    if r == rev:
                        img = unshelved(sid)
                        break
            if img is None:
                return
            from .ops_live import for_file
            out = for_file(img)
            try:
                if util.Gimp.file_save(util.Gimp.RunMode.NONINTERACTIVE, out, util.gfile(part), None):
                    os.rename(part, self.path(f"{rev}.xcf"))
            finally:
                if out is not img:
                    out.delete()
        except Exception as e:
            print(f"sumi: the last round was not written: {type(e).__name__}: {e}", flush=True)
        finally:
            try:
                os.unlink(part)
            except OSError:
                pass

    def wanted(self):
        """The rev the manifest names, if our daemon wrote it and its checkpoint is older."""
        with open(os.path.join(self.folder, "manifest.json"), encoding="utf-8") as f:
            m = json.load(f)
        if m.get("state") != "running" or m.get("pid") != self.pid or m.get("backend") != "gimp" or not m.get("document"):
            return None
        rev = m.get("rev")
        return None if m.get("checkpoint") and m.get("checkpoint_rev") == rev else rev

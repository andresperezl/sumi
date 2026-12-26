"""Bridge main loop. Runs inside gimp-console's python-fu-eval.

Connects to $SUMI_BRIDGE_SOCK (a Unix socket path, or on Windows the name of a pipe, which has no
AF_UNIX in GIMP's Python), sends a hello line, then answers one JSON request per line with
one JSON response line. Never evaluates code from the socket: ops are looked up in util.OPS.
"""

import json
import os
import socket
import sys
import io
import traceback

from . import rescue, util

OP_MODULES = (
    "ops_doc", "ops_image", "ops_layer", "ops_text", "ops_select", "ops_path",
    "ops_draw", "ops_filter", "ops_live", "ops_color", "ops_pixels", "ops_pdb", "ops_movie", "ops_psd",
)


def _load_ops():
    import importlib
    failed = {}
    for name in OP_MODULES:
        try:
            importlib.import_module(f"{__package__}.{name}")
        except Exception:
            failed[name] = traceback.format_exc()
    return failed


def _reply(f, rid, ok, result=None, error=None):
    msg = {"id": rid, "ok": ok}
    if ok:
        msg["result"] = result if result is not None else {}
    else:
        msg["error"] = error
    f.write((json.dumps(msg, default=util.json_default) + "\n").encode())
    f.flush()


# Ops that act "within the selection", which GIMP widens to the whole layer when it is empty.
SELECTION_SCOPED = frozenset((
    "gimp.draw.fill", "gimp.draw.clear", "gimp.draw.gradient", "gimp.draw.paint", "gimp.draw.clone", "gimp.path.stroke",
    "gimp.filter.apply", "gimp.filter.add", "gimp.color.adjust", "gimp.color.levels", "gimp.color.curves",
    "gimp.color.desaturate", "gimp.color.invert", "gimp.pixels.histogram",
))
# Ops that set the selection by geometry or content; an empty result arms the guard.
SELECTING = frozenset((
    "gimp.select.rect", "gimp.select.ellipse", "gimp.select.polygon", "gimp.select.by_color",
    "gimp.select.fuzzy", "gimp.select.alpha", "gimp.select.modify", "gimp.select.from_path",
))
# Explicit whole-selection choices disarm it, through the command or the PDB.
EXPLICIT_PDB = frozenset(("gimp-selection-none", "gimp-selection-all", "gimp-selection-invert"))


def _pdb_name(params):
    return str(params.get("procedure") or "").replace("_", "-")


def _selection_scoped(op, params):
    if op in SELECTION_SCOPED:
        return True
    if op == "gimp.layer.mask":
        return params.get("action") == "add" and params.get("init") == "selection"
    if op == "gimp.pdb.run":
        name = _pdb_name(params)
        return not (name.startswith("gimp-selection-") or name.startswith("gimp-image-select-"))
    return False


def _selection_empty():
    img = util.STATE.image
    return img is None or not img.is_valid() or not util.Gimp.Selection.bounds(img)[1]


def _guard_selection(op, params):
    if util.STATE.empty_by_select and _selection_scoped(op, params) and _selection_empty():
        raise util.OpError(
            "INVALID_STATE",
            f"{op} refused: the last selection command selected nothing, and GIMP would apply this to the "
            "whole layer",
            {"fix": "check the 'empty' result of gimp.select.*; select something, or call "
                    "gimp.select.set {action: 'none'} first if you mean the whole layer"})


def _track_selection(op, params):
    if op in SELECTING:
        util.STATE.empty_by_select = _selection_empty()
    elif op == "gimp.select.set":
        util.STATE.empty_by_select = False
    elif op == "gimp.pdb.run":
        name = _pdb_name(params)
        if name in EXPLICIT_PDB:
            util.STATE.empty_by_select = False
        elif name.startswith("gimp-selection-") or name.startswith("gimp-image-select-"):
            util.STATE.empty_by_select = _selection_empty()


# Mutating ops that leave existing pixels alone: an older snapshot goes on sharing them.
_KEEPS_PIXELS = ("gimp.select.", "gimp.path.", "gimp.layer.new", "gimp.layer.from_file", "gimp.layer.set",
                 "gimp.layer.duplicate", "gimp.layer.move", "gimp.text.new", "gimp.filter.add", "gimp.filter.set",
                 "gimp.filter.move", "gimp.filter.delete")


# Ops that add or copy live filters, see util.copy_image.
_MAKES_FILTERS = ("gimp.filter.add", "gimp.filter.move", "gimp.layer.duplicate", "gimp.layer.from_file", "gimp.pdb.run")


def _track_change(op, params):
    """Estimate what the op makes the newest snapshot hold alone (the snapshot keeps the old tiles)."""
    img = util.STATE.image
    if img is None or not img.is_valid() or not op.startswith("gimp.") or op.startswith(_KEEPS_PIXELS):
        return
    if op.startswith("gimp.image."):
        util.note_change_all()
        return
    if op == "gimp.pdb.run":
        name, args = _pdb_name(params), params.get("args")
        if util.reads_only(name):
            return
        args = args if isinstance(args, dict) else {}
        wanted = {str(v) for a in args.values() for v in (a if isinstance(a, list) else [a])}
        if name.startswith("gimp-image-") and not name.startswith("gimp-image-select-"):
            util.note_change_all()
            return
    else:
        wanted = {params.get("layer")}
    for layer in (img.get_layer_by_name(n) for n in wanted if isinstance(n, str)):
        if layer is not None:
            size = util.layer_bytes(layer)
            # A merge also replaces the layer below.
            util.note_change(layer, _touched(op, params, layer, size) * (2 if op == "gimp.layer.merge_down" else 1))


def _touched(op, params, layer, size):
    px = max(1, layer.get_width() * layer.get_height())
    area = px
    if op in ("gimp.draw.paint", "gimp.draw.clone"):
        strokes = [s for s in params.get("strokes") or [params] if isinstance(s, dict)]
        total = 0
        for s in strokes:
            pts = [q for q in s.get("points") or [] if isinstance(q, (list, tuple)) and len(q) == 2]
            if pts:
                # Tiles are 128 px wide: a stroke touches whole ones.
                pad = 2 * float(s.get("size") or params.get("size") or 10) + 256
                w = max(q[0] for q in pts) - min(q[0] for q in pts) + pad
                h = max(q[1] for q in pts) - min(q[1] for q in pts) + pad
                total += w * h
        area = total or px
    elif op in SELECTION_SCOPED:
        sel = util.Gimp.Selection.bounds(util.STATE.image)
        if sel[1]:
            area = (sel[4] - sel[2] + 256) * (sel[5] - sel[3] + 256)
    return size * min(1.0, area / px)


def handle(req):
    """Run one request dict; returns (ok, result_or_error). Exposed for tests."""
    op = req.get("op")
    params = req.get("params") or {}
    entry = util.OPS.get(op)
    if entry is None:
        return False, {"code": "UNKNOWN_COMMAND", "message": f"bridge has no op '{op}'"}
    fn, _mutating = entry
    util.Gimp.context_push()
    try:
        _guard_selection(op, params)
        if _mutating:
            util.STATE.rev = None
            _track_change(op, params)
        try:
            result = fn(params)
        finally:
            # also after a failure, which may have got halfway
            if _mutating and not util.keeps_sizes(op):
                util.forget_sizes()
        if op in _MAKES_FILTERS and not (op == "gimp.pdb.run" and util.reads_only(_pdb_name(params))):
            util.settle_filters(op.startswith("gimp.filter."))
        _track_selection(op, params)
        return True, result
    except util.OpError as e:
        return False, {"code": e.code, "message": e.message, "details": e.details}
    except Exception as e:
        return False, {
            "code": "HOST_ERROR",
            "message": f"{type(e).__name__}: {e}",
            "details": {"host_message": str(e), "traceback": traceback.format_exc()[-4000:]},
        }
    finally:
        util.Gimp.context_pop()


class _Pipe:
    """The named pipe of Windows, as the file object a socket gives elsewhere."""

    def __init__(self, name):
        self._raw = open(name, "r+b", buffering=0)
        self._in = io.BufferedReader(self._raw)
        self._out = io.BufferedWriter(self._raw)

    def readline(self):
        return self._in.readline()

    def write(self, data):
        return self._out.write(data)

    def flush(self):
        self._out.flush()

    def close(self):
        try:
            self._out.flush()
        finally:
            self._raw.close()


def _connect():
    """(file object of the connection, closer, descriptor or None)."""
    address = os.environ["SUMI_BRIDGE_SOCK"]
    if os.name == "nt":
        pipe = _Pipe(address)
        return pipe, pipe.close, None
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    sock.connect(address)
    return sock.makefile("rwb"), sock.close, sock.fileno()


def main():
    failed = _load_ops()
    f, close, fd = _connect()
    ending = rescue.Rescue.of_session()
    if ending:
        ending.watch(fd)
    hello = {
        "bridge": "sumi-gimp",
        "protocol": util.BRIDGE_PROTOCOL_VERSION,
        "gimp_version": util.Gimp.version(),
        "python_version": sys.version.split()[0],
        "ops": sorted(util.OPS),
    }
    if failed:
        hello["load_errors"] = failed
    f.write((json.dumps(hello) + "\n").encode())
    f.flush()
    try:
        asked = _serve(f)
    except OSError:
        asked = False
    if ending and not asked:
        ending.write()
    try:
        close()
    except Exception:
        pass


def _serve(f):
    """Answers requests; True when the daemon said goodbye, False when it was gone without."""
    while True:
        line = f.readline()
        if not line.endswith(b"\n"):
            return False
        try:
            req = json.loads(line)
            rid = req["id"]
        except Exception as e:
            _reply(f, None, False, error={"code": "PARSE_ERROR", "message": str(e)})
            continue
        if req.get("op") == "_shutdown":
            _reply(f, rid, True, {})
            return True
        ok, out = handle(req)
        if ok:
            _reply(f, rid, True, result=out)
        else:
            _reply(f, rid, False, error=out)

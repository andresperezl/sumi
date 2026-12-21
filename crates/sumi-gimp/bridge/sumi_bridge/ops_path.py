"""gimp.path.* ops. Register handlers with @op from .util; names and params are
fixed by the registry (crates/sumi-spec/src/specs/gimp.rs)."""

import math
import re

from .util import Gimp, OpError, inking, find_layer, find_path, op, require_image, target_of

_ARITY = {"M": 2, "L": 2, "H": 1, "V": 1, "C": 6, "S": 4, "Q": 4, "T": 2, "A": 7, "Z": 0}
_NUM = re.compile(r"[+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?")
_FLAG = re.compile(r"[01]")
_SPACE = re.compile(r"\s*")
_COMMA = re.compile(r"\s*(?:,\s*)?")


def _bad(d, message, **details):
    raise OpError("VALIDATION_ERROR", message, dict(details, d=d[:200]))


def _check_d(d):
    """Parse SVG path data and return it respelled with every number separate. GIMP reads a missing
    number as 0 and draws a spike to the corner, so anything short of a full segment is refused."""
    if not isinstance(d, str) or not re.match(r"\s*[Mm]", d):
        _bad(str(d), "invalid SVG path data; it must start with M, e.g. 'M 10 10 L 90 10 Z'")
    out, i = [], _SPACE.match(d).end()
    while i < len(d):
        cmd = d[i]
        need = _ARITY.get(cmd.upper())
        if need is None:
            _bad(d, f"invalid SVG path data: expected a command at '{d[i:i + 20]}'")
        start = i = _SPACE.match(d, i + 1).end()
        out.append(cmd)
        count = 0
        # One token at a time, so a number is never split in two to make up the count.
        while need:
            j = _COMMA.match(d, i).end() if count else i
            # The two flags of an arc are single digits and need no separator (a1 1 0 01.5.5).
            m = (_FLAG if need == 7 and count % 7 in (3, 4) else _NUM).match(d, j)
            if not m:
                break
            value = float(m.group())
            if not math.isfinite(value):
                _bad(d, f"invalid SVG path data: {m.group()[:40]} is not a finite number")
            out.append(repr(value) if need != 7 or count % 7 not in (3, 4) else m.group())
            i = m.end()
            count += 1
        if need and (count == 0 or count % need):
            end = re.compile(r"[MmLlHhVvCcSsQqTtAaZz]").search(d, start)
            got = d[start:end.start() if end else len(d)].strip()[:80]
            _bad(d, f"incomplete SVG path data: '{cmd}' takes {need} number(s) per segment, got '{got}'",
                 command=cmd, numbers_per_segment=need)
        i = _SPACE.match(d, i).end()
    return " ".join(out)


@op("gimp.path.new", mutating=True)
def path_new(p):
    img = require_image()
    d = p["d"]
    spelled = _check_d(d)
    w, h = img.get_width(), img.get_height()
    svg = (f'<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" '
           f'viewBox="0 0 {w} {h}"><path id="sumi-path" d="{spelled}"/></svg>')
    before = {x.get_id() for x in img.get_paths()}
    try:
        res = img.import_paths_from_string(svg, -1, False, False)
    except Exception as e:
        raise OpError("VALIDATION_ERROR", f"cannot parse path data: {e}", {"d": d})
    new = [x for x in img.get_paths() if x.get_id() not in before]
    if not res[0] or not new:
        for x in new:
            img.remove_path(x)
        raise OpError("VALIDATION_ERROR", "cannot parse path data", {"d": d})
    for extra in new[1:]:
        img.remove_path(extra)
    new[0].set_name(p["name"])
    return {"path": new[0].get_name()}


@op("gimp.path.delete", mutating=True)
def path_delete(p):
    img = require_image()
    path = find_path(p["path"])
    name = path.get_name()
    img.remove_path(path)
    return {"deleted": name}


@op("gimp.path.stroke", mutating=True)
def path_stroke(p):
    path = find_path(p["path"])
    layer = find_layer(p["layer"])
    target_of(layer, {})
    c = inking(p.get("color", "#000000"), "colour")
    Gimp.context_set_foreground(c)
    Gimp.context_set_opacity(100.0 * float(c.get_rgba()[3]))
    Gimp.context_set_line_width(float(p.get("width", 2)))
    Gimp.context_set_antialias(bool(p.get("antialias", True)))
    Gimp.context_set_stroke_method(Gimp.StrokeMethod.LINE)
    layer.edit_stroke_item(path)
    return {"layer": layer.get_name()}

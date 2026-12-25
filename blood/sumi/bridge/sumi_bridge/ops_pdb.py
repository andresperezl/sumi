"""gimp.pdb.* ops. THIS FILE IS A SECURITY BOUNDARY.

GIMP's Python is unconfined, so what stops agent input from reaching procedures that run code,
read or write files outside the session root, or use the network is the allowlist below. It is a
default-deny policy: a procedure is runnable only if ALL of these hold (see `judge`):

  1. its canonical name is plain `[a-z0-9-]` (no NUL, whitespace, case or Unicode tricks), and the
     name GIMP reports for it is exactly that string;
  2. it is an INTERNAL procedure (not a plug-in, extension or temporary procedure, which is where
     file-*, plug-in-*, script-fu-*, python-fu-* live);
  3. its name starts with one of ALLOW_PREFIXES (image / layer / drawable / selection / channel /
     item / path / text-layer / paint-tool families);
  4. no `-`-separated token of its name is in DENY_TOKENS (file, export, import, load, save, new,
     filter, ... ) and it does not match DENY_NAMES;
  5. every argument has a type we can marshal from JSON (SAFE_ARG_TYPES or an enum): this removes
     every GFile, display, callback, parasite, export-options and drawable-filter argument;
  6. it does not return an image, a file or a display.

Arguments are converted by name from JSON; strings are never interpreted as file names because
no allowed procedure takes a file. `run-mode` is always non-interactive.
"""

import base64
import difflib
import math
import re

from gi.repository import GObject

from .ops_color import css_color as color
from .ops_text import need_fonts, renew_fonts
from .util import (Gegl, Gimp, OpError, all_layers, color_hex, find_layer, find_path, op,
                   reads_only, require_image, settle_empty_groups)

ALLOW_PREFIXES = (
    "gimp-image-", "gimp-layer-", "gimp-drawable-", "gimp-selection-", "gimp-channel-",
    "gimp-item-", "gimp-path-", "gimp-vector-layer-", "gimp-text-layer-", "gimp-text-get-extents-",
    "gimp-group-layer-", "gimp-floating-sel-", "gimp-rasterizable-",
    "gimp-paintbrush", "gimp-pencil", "gimp-airbrush", "gimp-eraser", "gimp-clone-",
    "gimp-heal-", "gimp-smudge-", "gimp-convolve-", "gimp-dodgeburn-",
)

# Any '-'-separated token of the name in this set denies the procedure.
DENY_TOKENS = frozenset("""
    file files uri url load save export import eval script scripts python plug plugin plugins
    extension extensions help online quit gimprc display displays progress popup callback temp
    debug message exec clipboard buffer buffers xcf thumbnail parasite parasites context
    new copy duplicate delete filter filters from
""".split())

DENY_NAMES = (
    re.compile(r"^gimp-(file|xcf|plug|pdb|temp|gimprc|help|display|progress|debug|quit|message)"),
    re.compile(r"(^|-)(python|script-fu|plug-in|eval)(-|$)"),
    re.compile(r"^(file|plug-in|script-fu|python-fu|extension)-"),
)

_NAME_OK = re.compile(r"^[a-z0-9]+(?:-[a-z0-9]+)*$")

_OBJECT_TYPES = frozenset("""
    GimpImage GimpItem GimpDrawable GimpLayer GimpChannel GimpLayerMask GimpPath GimpTextLayer
    GimpGroupLayer GimpVectorLayer GimpRasterizable GimpSelection GimpBrush GimpGradient
    GimpPalette GimpPattern GimpFont GimpResource
""".split())
_ARRAY_TYPES = frozenset({"GimpDoubleArray", "GimpInt32Array", "GimpCoreObjectArray"})
_SCALAR_TYPES = frozenset({"gboolean", "gint", "guint", "gdouble", "gchararray", "GeglColor",
                           "GimpUnit", "GimpRunMode"})
SAFE_ARG_TYPES = _OBJECT_TYPES | _ARRAY_TYPES | _SCALAR_TYPES
DENY_RETURN_TYPES = frozenset({"GimpImage", "GFile", "GimpDisplay", "GimpDrawableFilter", "GimpLinkLayer"})
_MAX_ARRAY = 1 << 20


def normalize_name(name):
    """User string -> canonical procedure name, or OpError. Pure; no GIMP calls."""
    if not isinstance(name, str) or not name:
        raise OpError("VALIDATION_ERROR", "procedure must be a procedure name such as gimp-drawable-invert")
    canon = name.replace("_", "-")
    if not _NAME_OK.match(canon):
        raise OpError("PERMISSION_DENIED", f"'{name}' is not a valid procedure name (lowercase letters, digits and '-')",
                      {"procedure": name})
    return canon


def name_refusal(name):
    """Reason string if a canonical `name` fails the name-only rules, else None. Pure."""
    if not any(name.startswith(p) for p in ALLOW_PREFIXES):
        return "not in the allowed procedure families (image, layer, drawable, selection, channel, item, path, text layer, paint tools)"
    bad = sorted(set(name.split("-")) & DENY_TOKENS)
    if bad:
        return f"name contains the refused word '{bad[0]}' (file I/O, creation, filters, plug-in or GUI access)"
    for rx in DENY_NAMES:
        if rx.search(name):
            return "name matches a refused pattern (file I/O, interpreters, plug-ins, GUI, quit, gimprc)"
    return None


def judge(name, proc_type, args, returns):
    """(allowed, reason). args/returns are lists of (name, type_name, is_enum)."""
    why = name_refusal(name)
    if why:
        return False, why
    if int(proc_type) != int(Gimp.PDBProcType.INTERNAL):
        return False, "plug-in, extension and temporary procedures are refused"
    for aname, atype, is_enum in args:
        if atype not in SAFE_ARG_TYPES and not is_enum:
            return False, f"argument '{aname}' has type {atype}, which gimp.pdb.run cannot pass safely"
        if "callback" in aname or aname in ("file", "filename", "uri", "url"):
            return False, f"argument '{aname}' is a file or callback"
    for _rname, rtype, _e in returns:
        if rtype in DENY_RETURN_TYPES:
            return False, f"returns {rtype}, which would escape the session document"
    return True, None


# ---- the table of all procedures (built once; the PDB does not change at runtime) ----------

_table = None


def _pdb():
    return Gimp.get_pdb()


# PyGObject crashes in the cyclic GC when per-access enum classes are freed: build each once.
_ENUMS = {}
_PROCS = {}   # name -> (procedure, arguments, returns), kept alive for the process


def _is_enum(ps):
    return ps.value_type.is_a(GObject.TYPE_ENUM)


def _describe_specs(specs):
    return [(s.name, s.value_type.name, _is_enum(s)) for s in specs]


def _build():
    global _table
    if _table is not None:
        return _table
    pdb = _pdb()
    table = {}
    for n in pdb.query_procedures(".*", "", "", "", "", "", "", ""):
        if not _NAME_OK.match(n):
            continue
        pr = pdb.lookup_procedure(n)
        if pr is None or pr.get_name() != n:
            continue
        args, rets = pr.get_arguments(), pr.get_return_values()
        _PROCS[n] = (pr, args, rets)
        ok, why = judge(n, pr.get_proc_type(), _describe_specs(args), _describe_specs(rets))
        table[n] = (ok, why, pr.get_blurb() or "")
    _table = table
    return table


def allowed_names():
    return sorted(n for n, (ok, _w, _b) in _build().items() if ok)


def _lookup(name):
    """Canonical name -> (procedure, allowed, reason). NOT_FOUND / PERMISSION_DENIED otherwise."""
    canon = normalize_name(name)
    why = name_refusal(canon)
    entry = _build().get(canon)
    if entry is None:
        if why:
            raise OpError("PERMISSION_DENIED", f"procedure '{canon}' is refused: {why}", {"procedure": canon})
        near = difflib.get_close_matches(canon, allowed_names(), n=8, cutoff=0.5)
        raise OpError("NOT_FOUND", f"procedure '{canon}' does not exist", {"close": near,
                      "fix": "gimp.pdb.search {query} lists allowed procedures"})
    return canon, _PROCS[canon], entry[0], entry[1]


# ---- search / describe -----------------------------------------------------------------------

_SAFE_REGEX = re.compile(r"^[\w\s.\-*?|^$]{1,200}$")


def _matcher(query):
    """Case-insensitive regex for simple patterns, plain substring otherwise. Patterns with more
    than two quantifiers or eight alternatives are not compiled: the query comes from an agent and
    a backtracking blow-up would hang GIMP."""
    q = (query or "").strip()
    if (_SAFE_REGEX.match(q) and q.count("*") + q.count("?") <= 2 and q.count("|") <= 8
            and "**" not in q and "*?" not in q):
        try:
            rx = re.compile(q, re.IGNORECASE)
            return lambda s: rx.search(s) is not None
        except re.error:
            pass
    low = q.lower()
    return lambda s: low in s.lower()


@op("gimp.pdb.search", mutating=False)
def pdb_search(p):
    match = _matcher(p["query"])
    limit = p.get("limit")
    limit = 50 if limit is None else int(limit)
    found = [{"name": n, "blurb": b} for n, (ok, _w, b) in sorted(_build().items())
             if ok and (match(n) or match(b))]
    return {"procedures": found[:limit] if limit >= 0 else found, "total": len(found)}


def _accepts(atype, is_enum, ps):
    if is_enum:
        members = _enum_map(ps)
        return "one of: " + ", ".join(members)
    return {
        "gboolean": "true | false", "gint": "integer", "guint": "non-negative integer",
        "gdouble": "number", "gchararray": "string", "GeglColor": "CSS colour string",
        "GimpUnit": "pixel | inch | mm | point | pica",
        "GimpRunMode": "(set automatically)", "GimpImage": "omit: the document",
        "GimpDoubleArray": "[numbers]", "GimpInt32Array": "[integers]",
        "GimpCoreObjectArray": "[layer or path names]",
    }.get(atype, "name of an existing " + atype.replace("Gimp", "").lower())


def _enum_map(ps):
    key = ps.value_type.name
    if key not in _ENUMS:
        _ENUMS[key] = {m.name.lower().replace("_", "-"): m for m in ps.enum_class}
    return _ENUMS[key]


def _spec_default(ps):
    d = getattr(ps, "default_value", None)
    if d is None:
        return None
    if _is_enum(ps):
        for nick, m in _enum_map(ps).items():
            if m.value == d:
                return nick
        return None
    if isinstance(d, float) and not math.isfinite(d):
        return None
    return d if isinstance(d, (bool, int, float, str)) else None


@op("gimp.pdb.describe", mutating=False)
def pdb_describe(p):
    canon = normalize_name(p["procedure"])
    entry = _build().get(canon)
    if entry is None:
        raise OpError("NOT_FOUND", f"procedure '{canon}' does not exist",
                      {"close": difflib.get_close_matches(canon, allowed_names(), n=8, cutoff=0.5)})
    _pr, pr_args, pr_rets = _PROCS[canon]
    args = []
    for ps in pr_args:
        atype, en = ps.value_type.name, _is_enum(ps)
        a = {"name": ps.name, "type": atype, "blurb": ps.get_blurb() or "",
             "accepts": _accepts(atype, en, ps)}
        d = _spec_default(ps)
        if d is not None:
            a["default"] = d
        for key in ("minimum", "maximum"):
            v = getattr(ps, key, None)
            if v is not None and atype in ("gint", "guint", "gdouble") and abs(v) < 1e9:
                a[key] = v
        args.append(a)
    rets = [{"name": ps.name, "type": ps.value_type.name, "blurb": ps.get_blurb() or ""}
            for ps in pr_rets]
    out = {"name": canon, "blurb": entry[2], "allowed": entry[0], "arguments": args, "returns": rets}
    if not entry[0]:
        out["reason"] = entry[1]
    return out


# ---- argument marshalling ----------------------------------------------------------------------

def _num(name, v, integer):
    if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v):
        raise OpError("VALIDATION_ERROR", f"argument '{name}' must be a number, got {v!r}")
    if integer:
        if v != int(v):
            raise OpError("VALIDATION_ERROR", f"argument '{name}' must be an integer, got {v!r}")
        return int(v)
    return float(v)


def _find_channel(name):
    img = require_image()
    for ch in img.get_channels():
        if ch.get_name() == name:
            return ch
    raise OpError("NOT_FOUND", f"channel '{name}' does not exist",
                  {"channels": [c.get_name() for c in img.get_channels()]})


def _item(tname, name, v):
    if not isinstance(v, str):
        raise OpError("VALIDATION_ERROR", f"argument '{name}' takes a name (string), got {v!r}")
    if tname == "GimpPath":
        return find_path(v)
    if tname == "GimpChannel":
        return _find_channel(v)
    if tname == "GimpLayerMask":
        mask = find_layer(v).get_mask()
        if mask is None:
            raise OpError("NOT_FOUND", f"layer '{v}' has no mask")
        return mask
    if tname in ("GimpDrawable", "GimpItem"):
        img = require_image()
        found = [l for l in all_layers(img) if l.get_name() == v]
        found += [c for c in img.get_channels() if c.get_name() == v]
        if tname == "GimpItem":
            found += [x for x in img.get_paths() if x.get_name() == v]
        if not found:
            raise OpError("NOT_FOUND", f"item '{v}' does not exist",
                          {"layers": [l.get_name() for l in all_layers(img)][:100]})
        return found[0]
    layer = find_layer(v)
    ok = {
        "GimpLayer": True,
        "GimpTextLayer": isinstance(layer, Gimp.TextLayer),
        "GimpGroupLayer": layer.is_group(),
        "GimpVectorLayer": isinstance(layer, Gimp.VectorLayer),
        "GimpRasterizable": isinstance(layer, (Gimp.TextLayer, Gimp.VectorLayer)),
    }.get(tname, False)
    if not ok:
        raise OpError("VALIDATION_ERROR", f"layer '{v}' is not a {tname.replace('Gimp', '').lower()}")
    return layer


_UNITS = {"pixel": "pixel", "px": "pixel", "inch": "inch", "in": "inch", "mm": "mm",
          "millimeter": "mm", "point": "point", "pt": "point", "pica": "pica"}


def _resource(tname, name, v):
    if not isinstance(v, str):
        raise OpError("VALIDATION_ERROR", f"argument '{name}' takes a name (string), got {v!r}")
    classes = {"GimpBrush": Gimp.Brush, "GimpGradient": Gimp.Gradient, "GimpPalette": Gimp.Palette,
               "GimpPattern": Gimp.Pattern, "GimpFont": Gimp.Font}
    if tname == "GimpResource":
        for cls in classes.values():
            r = cls.get_by_name(v)
            if r is not None:
                return r
        r = None
    else:
        r = classes[tname].get_by_name(v)
    if r is None:
        raise OpError("NOT_FOUND", f"{tname.replace('Gimp', '').lower()} '{v}' does not exist")
    return r


def _array(name, v, kind):
    if not isinstance(v, list) or len(v) > _MAX_ARRAY:
        raise OpError("VALIDATION_ERROR", f"argument '{name}' must be a list (at most {_MAX_ARRAY} items)")
    if kind == "GimpDoubleArray":
        return [_num(name, x, False) for x in v]
    return [_num(name, x, True) for x in v]


def _set_arg(cfg, ps, v):
    name, tname = ps.name, ps.value_type.name
    if tname == "GimpRunMode":
        cfg.set_property(name, Gimp.RunMode.NONINTERACTIVE)
    elif _is_enum(ps):
        members = _enum_map(ps)
        if isinstance(v, str) and v.strip().lower().replace("_", "-") in members:
            cfg.set_property(name, members[v.strip().lower().replace("_", "-")])
            return
        if isinstance(v, int) and not isinstance(v, bool):
            for m in members.values():
                if m.value == v:
                    cfg.set_property(name, m)
                    return
        raise OpError("VALIDATION_ERROR", f"argument '{name}' = {v!r} is not one of the allowed values",
                      {"values": list(members)})
    elif tname == "gboolean":
        if not isinstance(v, bool):
            raise OpError("VALIDATION_ERROR", f"argument '{name}' must be true or false, got {v!r}")
        cfg.set_property(name, v)
    elif tname in ("gint", "guint"):
        n = _num(name, v, True)
        _check_range(ps, name, n)
        cfg.set_property(name, n)
    elif tname == "gdouble":
        n = _num(name, v, False)
        _check_range(ps, name, n)
        cfg.set_property(name, n)
    elif tname == "gchararray":
        if not isinstance(v, str):
            raise OpError("VALIDATION_ERROR", f"argument '{name}' must be a string, got {v!r}")
        cfg.set_property(name, v)
    elif tname == "GeglColor":
        if not isinstance(v, str):
            raise OpError("VALIDATION_ERROR", f"argument '{name}' must be a CSS colour string")
        cfg.set_property(name, color(v))
    elif tname == "GimpUnit":
        key = _UNITS.get(str(v).strip().lower())
        if key is None:
            raise OpError("VALIDATION_ERROR", f"argument '{name}': unit must be one of {sorted(set(_UNITS.values()))}")
        cfg.set_property(name, getattr(Gimp.Unit, key)())
    elif tname == "GimpImage":
        if v not in (None, "document"):
            raise OpError("VALIDATION_ERROR", "the image argument can only be the session document: omit it")
        cfg.set_property(name, require_image())
    elif tname in ("GimpDoubleArray", "GimpInt32Array"):
        val = GObject.Value()
        val.init(ps.value_type)
        if tname == "GimpDoubleArray":
            Gimp.value_set_double_array(val, _array(name, v, tname))
        else:
            Gimp.value_set_int32_array(val, _array(name, v, tname))
        cfg.set_property(name, val.get_boxed())
    elif tname == "GimpCoreObjectArray":
        if not isinstance(v, list) or not all(isinstance(x, str) for x in v) or len(v) > _MAX_ARRAY:
            raise OpError("VALIDATION_ERROR", f"argument '{name}' must be a list of layer or path names")
        objs = []
        for x in v:
            objs.append(_item("GimpDrawable", name, x))
        cfg.set_core_object_array(name, objs)
    elif tname in ("GimpBrush", "GimpGradient", "GimpPalette", "GimpPattern", "GimpFont", "GimpResource"):
        cfg.set_property(name, _resource(tname, name, v))
    elif tname in _OBJECT_TYPES:
        cfg.set_property(name, _item(tname, name, v))
    else:
        raise OpError("PERMISSION_DENIED", f"argument '{name}' has unsupported type {tname}")


def _check_range(ps, name, n):
    lo, hi = getattr(ps, "minimum", None), getattr(ps, "maximum", None)
    if (lo is not None and n < lo) or (hi is not None and n > hi):
        raise OpError("VALIDATION_ERROR", f"argument '{name}' = {n} is outside {lo}..{hi}",
                      {"minimum": lo, "maximum": hi})


# ---- return values --------------------------------------------------------------------------------

def _out(v):
    if v is None or isinstance(v, (bool, str)):
        return v
    if isinstance(v, (int, float)):
        return v if not isinstance(v, float) or math.isfinite(v) else None
    if isinstance(v, Gimp.Image):
        return "document"
    if isinstance(v, Gimp.Item):
        return v.get_name()
    if isinstance(v, Gegl.Color):
        return color_hex(v)
    if isinstance(v, (list, tuple)):
        return [_out(x) for x in v]
    if isinstance(v, (bytes, bytearray)):
        return base64.b64encode(bytes(v)).decode("ascii")
    if hasattr(v, "get_name"):
        return v.get_name()
    if hasattr(v, "value_nick"):
        return v.value_nick
    if hasattr(v, "name") and isinstance(getattr(v, "name"), str):
        return v.name.lower()
    return str(v)


def _return_value(res, i, tname):
    try:
        if tname == "GimpCoreObjectArray":
            return [_out(x) for x in (res.get_core_object_array(i) or [])]
        if tname == "GimpColorArray":
            return [_out(x) for x in (res.get_color_array(i) or [])]
        return _out(res.index(i))
    except Exception:
        return None


# libgimp leaves an argument of type GimpRasterizable out of a procedure's config: these run as methods.
_METHODS = {
    "gimp-rasterizable-is-rasterized": "is_rasterized",
    "gimp-rasterizable-rasterize": "rasterize",
    "gimp-rasterizable-restore": "restore",
}


def _run_method(canon, given):
    if "item" not in given:
        raise OpError("VALIDATION_ERROR", "missing required argument(s): item",
                      {"missing": ["item"], "fix": f"gimp.pdb.describe {{procedure: \"{canon}\"}} lists them"})
    layer = _item("GimpRasterizable", "item", given["item"])
    if canon == "gimp-rasterizable-restore" and layer.is_rasterized():
        try:
            need_fonts([layer])
        except OpError as e:   # gimp.text.set does nothing to rasterized text
            e.details["fix"] = "Open the file again with the font (session.open {path, fonts: [FONT FILE]}, or installed), or write the text anew with gimp.text.new."
            raise
    done = getattr(layer, _METHODS[canon])()
    if reads_only(canon):
        return {"values": [bool(done)], "_mutated": False}
    if not done:
        raise OpError("HOST_ERROR", f"{canon} failed: {_pdb().get_last_error() or 'GIMP gives no reason'}", {"procedure": canon})
    if canon == "gimp-rasterizable-restore" and isinstance(layer, Gimp.TextLayer):
        renew_fonts(layer)
    return {"values": []}


@op("gimp.pdb.run", mutating=True)
def pdb_run(p):
    canon, (pr, pr_args, pr_rets), ok, why = _lookup(p["procedure"])
    if not ok:
        raise OpError("PERMISSION_DENIED", f"procedure '{canon}' is refused: {why}",
                      {"procedure": canon, "fix": "gimp.pdb.search lists the allowed procedures"})
    args = p.get("args") or {}
    if not isinstance(args, dict):
        raise OpError("VALIDATION_ERROR", "args must be an object keyed by argument name")
    specs = {ps.name: ps for ps in pr_args}
    given = {}
    for key, value in args.items():
        k = key if key in specs else str(key).replace("_", "-")
        if k not in specs:
            raise OpError("VALIDATION_ERROR", f"{canon} has no argument '{key}'",
                          {"arguments": [n for n in specs]})
        if specs[k].value_type.name == "GimpRunMode":
            raise OpError("VALIDATION_ERROR", "run-mode is always non-interactive and cannot be set")
        given[k] = value
    require_image()
    if canon in _METHODS:
        return _run_method(canon, given)
    cfg = pr.create_config()
    missing = []
    for name, ps in specs.items():
        tname = ps.value_type.name
        if name in given:
            _set_arg(cfg, ps, given[name])
        elif tname in ("GimpImage", "GimpRunMode"):
            _set_arg(cfg, ps, None)
        elif tname == "GeglColor":
            # libgimp segfaults on a colour left unset, so one GIMP ignores here gets a value and any
            # other has to be given.
            if canon == "gimp-drawable-offset" and "color" not in given.get("fill-type", "color"):
                _set_arg(cfg, ps, "#000000")
            else:
                missing.append(name)
        elif _is_enum(ps) or (tname in _SCALAR_TYPES and tname != "gchararray"):
            continue  # GIMP's default for the argument
        else:
            missing.append(name)
    if missing:
        raise OpError("VALIDATION_ERROR", f"missing required argument(s): {', '.join(missing)}",
                      {"missing": missing, "fix": f"gimp.pdb.describe {{procedure: \"{canon}\"}} lists them"})
    if canon.startswith("gimp-text-layer-set-"):
        layer = find_layer(given["layer"])
        if isinstance(layer, Gimp.TextLayer):
            renew_fonts(layer)
    result = pr.run(cfg)
    status = result.index(0)
    if int(status) != int(Gimp.PDBStatusType.SUCCESS):
        msg = _pdb().get_last_error() or str(status)
        code = "VALIDATION_ERROR" if int(status) == int(Gimp.PDBStatusType.CALLING_ERROR) else "HOST_ERROR"
        raise OpError(code, f"{canon} failed: {msg}", {"procedure": canon, "status": getattr(status, "value_nick", str(status))})
    if "convert" in canon:
        settle_empty_groups(require_image())
    rets = [ps.value_type.name for ps in pr_rets]
    out = {"values": [_return_value(result, i + 1, t) for i, t in enumerate(rets)]}
    if reads_only(canon):
        out["_mutated"] = False   # the daemon strips it and keeps the undo step
    return out


"""gimp.filter.* ops.

GEGL operations are applied through Gimp.DrawableFilter. Operations that read or write files,
run scripts, or touch the display are refused (is_refused): the rules are by name and by property
type, so a renamed or newly installed op with a file-path property is refused as well.
"""

import difflib
import math
import re

from gi.repository import GObject

from .ops_color import css_color as color
from .util import Gegl, Gimp, OpError, color_hex, find_layer, layer_mode, op, target_of

_DENY_NAME = re.compile(
    r"^(?:gegl:)?(?:"
    r".*-(?:load|save)"                       # every loader and saver
    r"|load|save|ff-.*|v4l2?"                 # generic loader/saver, ffmpeg, video capture
    r"|gluas|ctx-script|gegl"                 # script / graph-description interpreters
    r"|open-buffer|write-buffer|buffer-sink|buffer-source|copy-buffer|cache"
    r"|pixbuf|save-pixbuf|display|sdl3-display"
    r")$")
_FILE_PROP_TYPES = ("ParamFilePath", "ParamUri")
_FILE_PROP_NAMES = {"path", "uri", "url", "file", "filename", "src", "directory"}

_inited = False
_catalog = None   # sorted names of usable ops
# PyGObject crashes in the cyclic GC when pspec lists or per-access enum classes are freed, so
# both are cached for the life of the process.
_PROPS = {}
_ENUMS = {}


def _init():
    global _inited
    if not _inited:
        Gegl.init(None)
        _inited = True


def _all_ops():
    _init()
    return set(Gegl.list_operations())


def refusal(name):
    """Why `name` may not be applied, or None. Pure name rule plus property types."""
    if _DENY_NAME.match(name):
        return "operations that load or save files, run scripts or use the display are refused"
    for ps in _props(name).values():
        if type(ps).__name__ in _FILE_PROP_TYPES or (
                ps.value_type.name == "gchararray" and ps.name in _FILE_PROP_NAMES):
            return f"property '{ps.name}' takes a file path"
    return None


def is_refused(name):
    return refusal(name) is not None


_APPLICABLE = {}   # op name -> whether GIMP accepts it as a drawable filter


def _gimp_accepts(name, layer=None):
    """GIMP refuses many GEGL ops as layer filters (composers, generators, geometry, gegl:threshold,
    ...): Gimp.DrawableFilter.new then returns NULL. Probe once per op and cache."""
    if name in _APPLICABLE:
        return _APPLICABLE[name]
    scratch = None
    if layer is None:
        scratch = Gimp.Image.new(1, 1, Gimp.ImageBaseType.RGB)
        layer = Gimp.Layer.new(scratch, "probe", 1, 1, Gimp.ImageType.RGBA_IMAGE, 100, Gimp.LayerMode.NORMAL)
        scratch.insert_layer(layer, None, 0)
    try:
        flt = Gimp.DrawableFilter.new(layer, name, name)
        ok = flt is not None
        if ok:
            flt.delete()
    except Exception:
        ok = False
    finally:
        if scratch is not None:
            scratch.delete()
    _APPLICABLE[name] = ok
    return ok


def _not_applicable(name):
    return OpError(
        "VALIDATION_ERROR",
        f"GIMP cannot apply '{name}' as a layer filter (it composes, generates or transforms rather than "
        "filtering pixels in place)",
        {"op": name, "fix": "gimp.filter.list lists only ops GIMP can apply; for thresholds, posterize, levels and "
                              "geometry use gimp.color.*, gimp.layer.transform or gimp.pdb.run (e.g. "
                              "gimp-drawable-threshold, gimp-drawable-posterize)"})


def _usable():
    global _catalog
    if _catalog is None:
        node = Gegl.Node()
        candidates = []
        for n in sorted(_all_ops()):
            if is_refused(n):
                continue
            try:
                if node.create_child(n).has_pad("output"):
                    candidates.append(n)
            except Exception:
                continue
        scratch = Gimp.Image.new(1, 1, Gimp.ImageBaseType.RGB)
        layer = Gimp.Layer.new(scratch, "probe", 1, 1, Gimp.ImageType.RGBA_IMAGE, 100, Gimp.LayerMode.NORMAL)
        scratch.insert_layer(layer, None, 0)
        try:
            _catalog = [n for n in candidates if _gimp_accepts(n, layer)]
        finally:
            scratch.delete()
    return _catalog


def _check_op(name):
    if not isinstance(name, str) or not name:
        raise OpError("VALIDATION_ERROR", "op must be a GEGL operation name such as gegl:gaussian-blur")
    why = None
    if _DENY_NAME.match(name):
        why = refusal(name)
    elif name in _all_ops():
        why = refusal(name)
    else:
        raise OpError("NOT_FOUND", f"GEGL operation '{name}' does not exist",
                      {"close": difflib.get_close_matches(name, sorted(_all_ops()), n=8, cutoff=0.4),
                       "fix": "gimp.filter.list {query} finds operations"})
    if why:
        raise OpError("PERMISSION_DENIED", f"GEGL operation '{name}' is refused: {why}", {"op": name})


def _props(name):
    if name not in _PROPS:
        _init()   # without it the list is empty
        lst = Gegl.Operation.list_properties(name)
        _PROPS[name] = (lst, {ps.name: ps for ps in lst})
    return _PROPS[name][1]


def _kind(ps):
    cls = type(ps).__name__
    vt = ps.value_type.name
    if cls == "ParamSeed":
        return "seed"
    if vt == "gboolean":
        return "boolean"
    if vt in ("gint", "guint", "glong", "gulong", "gint64", "guint64"):
        return "int"
    if vt in ("gdouble", "gfloat"):
        return "double"
    if vt == "gchararray":
        return "string"
    if vt == "GeglColor":
        return "color"
    if cls == "ParamCurve":
        return "curve"
    if cls == "ParamPath":
        return "path"
    if ps.value_type.is_a(GObject.TYPE_ENUM):
        return "enum"
    return "other"


def _enum_members(ps):
    """nick -> enum member, built once per enum type."""
    key = ps.value_type.name
    if key not in _ENUMS:
        _ENUMS[key] = {m.name.lower().replace("_", "-"): m for m in ps.enum_class}
    return _ENUMS[key]


def _default(ps):
    try:
        d = ps.get_default_value()
    except Exception:
        return None
    kind = _kind(ps)
    if kind == "color":
        return color_hex(d) if d is not None else None
    if kind == "enum":
        return str(getattr(d, "name", d)).lower().replace("_", "-")
    if isinstance(d, (bool, int, float, str)) or d is None:
        return d
    return None


def _convert(name, ps, value, op_name=""):
    kind = _kind(ps)
    bad = lambda what: OpError("VALIDATION_ERROR", f"property '{name}' expects {what}, got {value!r}")  # noqa: E731
    if kind == "boolean":
        if not isinstance(value, bool):
            raise bad("true or false")
        return value
    if kind in ("int", "seed", "double"):
        if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
            raise bad("a number")
        if kind != "double":
            if value != int(value):
                raise bad("an integer")
            value = int(value)
        lo, hi = getattr(ps, "minimum", None), getattr(ps, "maximum", None)
        if (lo is not None and value < lo) or (hi is not None and value > hi):
            raise OpError("VALIDATION_ERROR", f"property '{name}' = {value} is outside {lo}..{hi}, the range GEGL allows for it in {op_name or 'this filter'}",
                          {"minimum": lo, "maximum": hi,
                           "fix": "that limit is GEGL's, not sumi's: scale the layer down, apply the filter with a proportionally smaller value, then scale back up"})
        return float(value) if kind == "double" else value
    if kind == "string":
        if not isinstance(value, str):
            raise bad("a string")
        return value
    if kind == "color":
        if not isinstance(value, str):
            raise bad("a CSS colour string")
        return color(value)
    if kind == "enum":
        members = _enum_members(ps)
        if isinstance(value, str):
            key = value.strip().lower().replace("_", "-")
            if key in members:
                return members[key]
        elif isinstance(value, int) and not isinstance(value, bool):
            for m in members.values():
                if m.value == value:
                    return m
        raise OpError("VALIDATION_ERROR", f"property '{name}' = {value!r} is not one of the allowed values",
                      {"values": sorted(members)})
    raise OpError("VALIDATION_ERROR", f"property '{name}' cannot be set from JSON (type {ps.value_type.name})")


def _values(name, raw):
    """`props` as given in JSON -> property name -> value GEGL takes."""
    raw = raw or {}
    if not isinstance(raw, dict):
        raise OpError("VALIDATION_ERROR", "props must be an object")
    specs = _props(name)
    values = {}
    for key, value in raw.items():
        canon = key if key in specs else str(key).replace("_", "-")
        if canon not in specs:
            raise OpError("VALIDATION_ERROR", f"{name} has no property '{key}'",
                          {"properties": {n: _kind(s) for n, s in specs.items() if _kind(s) != "other"}})
        values[canon] = _convert(canon, specs[canon], value, name)
    return values


def _new_filter(target, name, title):
    try:
        flt = Gimp.DrawableFilter.new(target, name, title)
    except TypeError:
        flt = None
    if flt is None:
        _APPLICABLE[name] = False
        raise _not_applicable(name)
    return flt


def _configure(flt, values, opacity=None, mode=None):
    if values:
        cfg = flt.get_config()
        for canon, value in values.items():
            cfg.set_property(canon, value)
    if opacity is not None:
        flt.set_opacity(float(opacity) / 100.0)
    if mode is not None:
        # "normal" means the filter's output replaces the layer (colour-to-alpha etc. need that).
        flt.set_blend_mode(Gimp.LayerMode.REPLACE if mode == "normal" else layer_mode(mode))


@op("gimp.filter.apply", mutating=True)
def filter_apply(p):
    name = p["op"]
    _check_op(name)
    layer = find_layer(p["layer"])
    target = target_of(layer, p)
    _check_not_emptying(name)
    values = _values(name, p.get("props"))
    before = _bounds(layer)
    flt = _new_filter(target, name, name)
    try:
        _configure(flt, values, 100.0 if p.get("opacity") is None else p["opacity"], p.get("mode") or "normal")
        target.merge_filter(flt)
    finally:
        if flt.is_valid():
            flt.delete()
    after = _bounds(layer)
    return dict(after, layer=layer.get_name(), op=name, resized=after != before)


def _bounds(layer):
    _ok, x, y = layer.get_offsets()
    return {"x": x, "y": y, "width": layer.get_width(), "height": layer.get_height()}


_TRIALS = {}   # op name -> "same", "resized", "empty" or None (cannot be tried)


def _trial(name):
    """What applying `name` with its defaults does to a test layer's bounds."""
    if name not in _TRIALS:
        scratch = Gimp.Image.new(128, 128, Gimp.ImageBaseType.RGB)
        try:
            scratch.undo_disable()
            layer = Gimp.Layer.new(scratch, "probe", 64, 48, Gimp.ImageType.RGBA_IMAGE, 100, Gimp.LayerMode.NORMAL)
            scratch.insert_layer(layer, None, 0)
            layer.set_offsets(32, 40)
            layer.fill(Gimp.FillType.WHITE)
            before = _bounds(layer)
            flt = Gimp.DrawableFilter.new(layer, name, name)
            flt.set_blend_mode(Gimp.LayerMode.REPLACE)
            layer.merge_filter(flt)
            after = _bounds(layer)
            _TRIALS[name] = ("empty" if not (after["width"] and after["height"])
                             else "resized" if after != before else "same")
        except Exception:
            _TRIALS[name] = None
        finally:
            scratch.delete()
    return _TRIALS[name]


def _check_not_emptying(name):
    if _trial(name) == "empty":
        raise OpError("VALIDATION_ERROR",
                      f"'{name}' needs a second input that a layer filter cannot give it: it would empty the layer",
                      {"op": name, "fix": "use another op; gimp.filter.list finds them"})


@op("gimp.filter.list", mutating=False)
def filter_list(p):
    q = (p.get("query") or "").lower()
    limit = p.get("limit")
    limit = 100 if limit is None else int(limit)
    ops = [n for n in _usable() if q in n.lower()]
    return {"ops": ops[:limit] if limit >= 0 else ops, "total": len(ops)}


@op("gimp.filter.describe", mutating=False)
def filter_describe(p):
    name = p["op"]
    _check_op(name)
    if not _gimp_accepts(name):
        raise _not_applicable(name)
    props = []
    for pname, ps in _props(name).items():
        kind = _kind(ps)
        d = {"name": pname, "type": kind, "default": _default(ps), "blurb": ps.get_blurb() or ""}
        for attr, key in (("minimum", "minimum"), ("maximum", "maximum"),
                          ("ui_minimum", "ui_minimum"), ("ui_maximum", "ui_maximum")):
            if kind in ("int", "double", "seed") and hasattr(ps, attr):
                d[key] = getattr(ps, attr)
        if kind == "seed":
            d["unset"] = f"{d['default']}, not random: give another number for another pattern"
        if kind == "enum":
            d["enum"] = list(_enum_members(ps))
        if kind in ("int", "double", "seed", "boolean", "string", "color", "enum"):
            props.append(d)
    _check_not_emptying(name)
    trial = _trial(name)
    return dict({} if trial is None else {"resizes_with_defaults": trial == "resized"}, **{
        "op": name,
        "description": Gegl.Operation.get_key(name, "description") or "",
        "title": Gegl.Operation.get_key(name, "title") or "",
        "categories": Gegl.Operation.get_key(name, "categories") or "",
        "properties": props,
    })

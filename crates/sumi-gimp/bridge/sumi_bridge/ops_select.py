"""gimp.select.* ops. Register handlers with @op from .util; names and params are
fixed by the registry (crates/sumi-spec/src/specs/gimp.rs)."""

from .util import (Gimp, OpError, all_layers, channel_op, color, enum_value, find_layer, find_path,
                   op, require_image, selection_out)


def _feather(radius):
    r = float(radius or 0)
    Gimp.context_set_feather(r > 0)
    if r > 0:
        Gimp.context_set_feather_radius(r, r)


def _shape(fn_name, p):
    img = require_image()
    _feather(p.get("feather", 0))
    getattr(img, fn_name)(channel_op(p.get("op")), float(p["x"]), float(p["y"]),
                          float(p["width"]), float(p["height"]))
    return selection_out()


@op("gimp.select.rect", mutating=True)
def select_rect(p):
    return _shape("select_rectangle", p)


@op("gimp.select.ellipse", mutating=True)
def select_ellipse(p):
    return _shape("select_ellipse", p)


@op("gimp.select.polygon", mutating=True)
def select_polygon(p):
    img = require_image()
    pts = p["points"]
    if len(pts) < 3:
        raise OpError("VALIDATION_ERROR", "a polygon needs at least 3 points")
    segs = []
    for pt in pts:
        segs += [float(pt[0]), float(pt[1])]
    _feather(p.get("feather", 0))
    img.select_polygon(channel_op(p.get("op")), segs)
    return selection_out()


def _sample_layer(p, merged):
    if p.get("layer"):
        return find_layer(p["layer"])
    layers = all_layers()
    if not layers:
        raise OpError("INVALID_STATE", "the document has no layers")
    if merged:
        return layers[0]
    sel = require_image().get_selected_layers()
    return sel[0] if sel else layers[0]


def _sampling(p):
    merged = bool(p.get("sample_merged", False))
    Gimp.context_set_sample_merged(merged)
    Gimp.context_set_sample_threshold_int(int(p.get("threshold", 15)))
    return merged


@op("gimp.select.by_color", mutating=True)
def select_by_color(p):
    img = require_image()
    merged = _sampling(p)
    Gimp.context_set_sample_criterion(
        enum_value(Gimp.SelectCriterion, p.get("criterion", "composite"), "criterion"))
    drawable = _sample_layer(p, merged)
    img.select_color(channel_op(p.get("op")), drawable, color(p["color"]))
    return selection_out()


@op("gimp.select.fuzzy", mutating=True)
def select_fuzzy(p):
    img = require_image()
    merged = _sampling(p)
    Gimp.context_set_sample_criterion(Gimp.SelectCriterion.COMPOSITE)
    drawable = _sample_layer(p, merged)
    x, y = float(p["x"]), float(p["y"])
    if not merged:
        _, ox, oy = drawable.get_offsets()
        x, y = x - ox, y - oy
    img.select_contiguous_color(channel_op(p.get("op")), drawable, x, y)
    return selection_out()


@op("gimp.select.alpha", mutating=True)
def select_alpha(p):
    img = require_image()
    layer = find_layer(p["layer"])
    img.select_item(channel_op(p.get("op")), layer)
    return selection_out()


@op("gimp.select.set", mutating=True)
def select_set(p):
    img = require_image()
    action = p["action"]
    fn = {"all": Gimp.Selection.all, "none": Gimp.Selection.none,
          "invert": Gimp.Selection.invert}.get(action)
    if fn is None:
        raise OpError("VALIDATION_ERROR", f"unknown action '{action}'")
    fn(img)
    return selection_out()


@op("gimp.select.modify", mutating=True)
def select_modify(p):
    img = require_image()
    action = p["action"]
    r = float(p.get("radius", 1))
    if action == "sharpen":
        Gimp.Selection.sharpen(img)
    elif action == "feather":
        Gimp.Selection.feather(img, r)
    elif action == "grow":
        Gimp.Selection.grow(img, int(round(r)))
    elif action == "shrink":
        Gimp.Selection.shrink(img, int(round(r)))
    elif action == "border":
        Gimp.Selection.border(img, int(round(r)))
    else:
        raise OpError("VALIDATION_ERROR", f"unknown action '{action}'")
    return selection_out()


@op("gimp.select.from_path", mutating=True)
def select_from_path(p):
    img = require_image()
    img.select_item(channel_op(p.get("op")), find_path(p["path"]))
    return selection_out()


@op("gimp.select.bounds", mutating=False)
def select_bounds(p):
    return selection_out()

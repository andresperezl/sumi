"""gimp.draw.* ops. Register handlers with @op from .util; names and params are
fixed by the registry (crates/sumi-spec/src/specs/gimp.rs)."""

import difflib
import glob
import os
import re

from .ops_color import css_color as color
from .util import (Gegl, Gimp, OpError, alpha_of, enum_value, find_layer, inking, layer_mode, layer_out, op, require_image,
                   target_of)

_DEFAULT_BRUSH = "2. Hardness 100"


def _close(name, names):
    return difflib.get_close_matches(name, names, n=8, cutoff=0.4)


def _resource(cls, lister, name, what):
    res = cls.get_by_name(name)
    if res is None:
        names = [r.get_name() for r in lister("")]
        raise OpError("NOT_FOUND", f"{what} '{name}' does not exist",
                      {"close": _close(name, names), "total": len(names)})
    return res


_random_cache = None


def _random_brushes():
    """Names of the image pipes that pick cells at random or in turn: GIMP offers no seed or reset,
    and its turn carries over from one stroke to the next. The PDB does not tell a pipe's selection
    modes, so they are read from the .gih headers on GIMP's brush path."""
    global _random_cache
    if _random_cache is None:
        _random_cache = set()
        for base in (Gimp.gimprc_query("brush-path") or "").split(os.pathsep):
            for path in glob.glob(os.path.join(glob.escape(base), "**", "*.gih"), recursive=True) if base else []:
                try:
                    with open(path, "rb") as f:
                        name, params = (f.readline(4096).decode("utf-8", "replace").strip() for _ in range(2))
                except OSError:
                    continue
                # angular, velocity, pressure and tilt follow from the stroke itself
                if any(t.startswith("sel") and t.split(":")[-1] in ("random", "incremental") for t in params.split()):
                    _random_cache.add(name)
    return _random_cache


def _is_random(name):
    # GIMP renames a clashing brush to "name #2"; a file's own name may end like that too.
    return name in _random_brushes() or re.sub(r" #\d+$", "", name) in _random_brushes()


@op("gimp.brush.list", mutating=False)
def brush_list(p):
    q = (p.get("query") or "").lower()
    brushes = {b.get_name(): b for b in Gimp.brushes_get_list("")}
    names = sorted(n for n in brushes if q in n.lower())
    names, total = names[:int(p.get("limit", 50))], len(names)
    return {"brushes": names, "total": total, "random": [n for n in names if _is_random(n)],
            "spacing": {n: brushes[n].get_spacing() for n in names}}


def _percent(p, default=100.0):
    v = p.get("opacity")
    return float(default if v is None else v)


def _set_paint_context(p):
    Gimp.context_set_opacity(_percent(p))
    Gimp.context_set_paint_mode(layer_mode(p.get("mode")))
    Gimp.context_set_antialias(True)


def _ensure_alpha(layer):
    if not layer.has_alpha():
        layer.add_alpha()


def _local(layer, x, y):
    """Image coordinates -> layer-relative coordinates."""
    _ok, ox, oy = layer.get_offsets()
    return float(x) - ox, float(y) - oy


def _point(v, what):
    if not isinstance(v, (list, tuple)) or len(v) != 2 or not all(
            isinstance(c, (int, float)) and not isinstance(c, bool) for c in v):
        raise OpError("VALIDATION_ERROR", f"{what} must be [x, y]")
    return float(v[0]), float(v[1])


@op("gimp.draw.fill", mutating=True)
def draw_fill(p):
    layer = find_layer(p["layer"])
    target = target_of(layer, p)
    kind = p.get("fill") or "color"
    _set_paint_context(p)
    if kind == "color":
        if p.get("color") is None:
            raise OpError("VALIDATION_ERROR", "fill:color needs a 'color'",
                          {"fix": "pass color, or fill: white|transparent|pattern"})
        c = inking(p["color"], "colour")
        Gimp.context_set_foreground(c)
        # GIMP fills with the colour's RGB only: carry its alpha through the fill opacity.
        Gimp.context_set_opacity(_percent(p) * alpha_of(c))
        fill = Gimp.FillType.FOREGROUND
    elif kind == "white":
        fill = Gimp.FillType.WHITE
    elif kind == "transparent":
        if target is not layer:
            raise OpError("VALIDATION_ERROR", "a mask has no transparency", {"fix": "fill it with black to hide"})
        _ensure_alpha(layer)
        fill = Gimp.FillType.TRANSPARENT
    elif kind == "pattern":
        if not p.get("pattern"):
            raise OpError("VALIDATION_ERROR", "fill:pattern needs a 'pattern' name")
        Gimp.context_set_pattern(_resource(Gimp.Pattern, Gimp.patterns_get_list, p["pattern"], "pattern"))
        fill = Gimp.FillType.PATTERN
    else:
        raise OpError("VALIDATION_ERROR", f"unknown fill '{kind}'")
    target.edit_fill(fill)
    return layer_out(layer)


@op("gimp.draw.clear", mutating=True)
def draw_clear(p):
    layer = find_layer(p["layer"])
    target_of(layer, {})
    _ensure_alpha(layer)
    Gimp.context_set_opacity(100.0)
    Gimp.context_set_paint_mode(Gimp.LayerMode.NORMAL)
    layer.edit_clear()
    return layer_out(layer)


_SHAPES = {
    "linear": "LINEAR", "bilinear": "BILINEAR", "radial": "RADIAL", "square": "SQUARE",
    "conical_symmetric": "CONICAL_SYMMETRIC", "conical_asymmetric": "CONICAL_ASYMMETRIC",
    "shapeburst_angular": "SHAPEBURST_ANGULAR", "shapeburst_spherical": "SHAPEBURST_SPHERICAL",
    "shapeburst_dimpled": "SHAPEBURST_DIMPLED", "spiral_clockwise": "SPIRAL_CLOCKWISE",
    "spiral_anticlockwise": "SPIRAL_ANTICLOCKWISE",
}


@op("gimp.draw.gradient", mutating=True)
def draw_gradient(p):
    layer = find_layer(p["layer"])
    target = target_of(layer, p)
    colors, gname = p.get("colors"), p.get("gradient")
    if (colors is None) == (gname is None):
        raise OpError("VALIDATION_ERROR", "give exactly one of 'colors' (two or more) or 'gradient' (name)")
    positions = None
    if p.get("positions") is not None:
        positions = _positions(p["positions"], colors)
    shape = p.get("shape") or "linear"
    if shape not in _SHAPES:
        raise OpError("VALIDATION_ERROR", f"unknown shape '{shape}'", {"shapes": sorted(_SHAPES)})
    gtype = getattr(Gimp.GradientType, _SHAPES[shape])
    repeat = enum_value(Gimp.RepeatMode, p.get("repeat") or "none", "repeat mode")
    x1, y1 = _local(layer, *_point(p["start"], "start"))
    x2, y2 = _local(layer, *_point(p["end"], "end"))
    _set_paint_context(p)
    tmp = None
    try:
        if colors is None:
            Gimp.context_set_gradient(_resource(Gimp.Gradient, Gimp.gradients_get_list, gname, "gradient"))
        else:
            if len(colors) < 2:
                raise OpError("VALIDATION_ERROR", "colors needs at least two colours")
            stops = [color(c) for c in colors]
            if len(stops) == 2 and all(alpha_of(c) >= 0.999 for c in stops):
                Gimp.context_set_foreground(stops[0])
                Gimp.context_set_background(stops[1])
                Gimp.context_set_gradient_fg_bg_rgb()
            else:
                # FG-to-BG gradients have two ends and ignore alpha.
                tmp = Gimp.Gradient.new("sumi-tmp-gradient")
                _set_stops(tmp, stops, positions or [i / (len(stops) - 1) for i in range(len(stops))])
                Gimp.context_set_gradient(tmp)
        Gimp.context_set_gradient_repeat_mode(repeat)
        Gimp.context_set_gradient_reverse(bool(p.get("reverse", False)))
        target.edit_gradient_fill(gtype, 0.0, False, 1, 0.2, False, x1, y1, x2, y2)
    finally:
        if tmp is not None:
            tmp.delete()
    return layer_out(layer)


def _positions(positions, colors):
    ok = (colors is not None and isinstance(positions, list) and len(positions) == len(colors) and len(positions) >= 2
          and all(isinstance(v, (int, float)) and not isinstance(v, bool) for v in positions)
          and positions[0] == 0 and positions[-1] == 1 and all(a < b for a, b in zip(positions, positions[1:])))
    if not ok:
        raise OpError("VALIDATION_ERROR",
                      "positions needs one number per colour, strictly ascending, the first 0 and the last 1",
                      {"positions": positions, "colors": None if colors is None else len(colors)})
    return [float(v) for v in positions]


def _set_stops(gradient, stops, positions):
    """Turn a new one-segment gradient into one segment between each pair of neighbouring stops."""
    for i, pos in enumerate(positions[1:-1]):
        # Splitting the last segment at its midpoint places a boundary without GIMP's handle clamping.
        gradient.segment_set_middle_pos(i, pos)
        gradient.segment_range_split_midpoint(i, i)
    for i, (left, right) in enumerate(zip(stops, stops[1:])):
        gradient.segment_set_left_color(i, left)
        gradient.segment_set_right_color(i, right)


@op("gimp.draw.stroke_selection", mutating=True)
def draw_stroke_selection(p):
    layer = find_layer(p["layer"])
    target_of(layer, {})
    img = require_image()
    if not Gimp.Selection.bounds(img)[1]:
        raise OpError("INVALID_STATE", "there is no selection to stroke",
                      {"fix": "make one with gimp.select.* first"})
    c = inking(p.get("color") or "#000000", "colour")
    Gimp.context_set_foreground(c)
    Gimp.context_set_line_width(float(p.get("width", 2)))
    Gimp.context_set_stroke_method(Gimp.StrokeMethod.LINE)
    Gimp.context_set_antialias(True)
    Gimp.context_set_opacity(100.0 * alpha_of(c))
    Gimp.context_set_paint_mode(Gimp.LayerMode.NORMAL)
    layer.edit_stroke_selection()
    return layer_out(layer)


def _flat_points(pts, what):
    if not isinstance(pts, list) or not pts:
        raise OpError("VALIDATION_ERROR", f"{what} must be a non-empty [[x,y],...]")
    out = []
    for pt in pts:
        x, y = _point(pt, "each point")
        out += [x, y]
    if len(pts) == 1:
        out += out  # GIMP wants a segment; a zero-length one paints a dab
    return out


class _Brush:
    """Applies brush settings to the context, skipping the calls that would change nothing."""

    def __init__(self):
        self.brushes = {}
        self.applied = None

    def use(self, name, size, hardness, spacing=None, angle=None):
        key = (name, size, hardness, spacing, angle)
        if key == self.applied:
            return
        brush = self.brushes.get(name)
        if brush is None:
            brush = _resource(Gimp.Brush, Gimp.brushes_get_list, name, "brush") if name \
                else Gimp.Brush.get_by_name(_DEFAULT_BRUSH)
            self.brushes[name] = brush
        if brush is not None:
            Gimp.context_set_brush(brush)
        Gimp.context_set_brush_size(float(size))
        if hardness is None:
            Gimp.context_set_brush_default_hardness()
        else:
            Gimp.context_set_brush_hardness(float(hardness))
        if spacing is None:
            Gimp.context_set_brush_default_spacing()
        else:
            Gimp.context_set_brush_spacing(float(spacing) / 100.0)
        Gimp.context_set_brush_angle(float(angle or 0.0))
        self.applied = key


@op("gimp.draw.paint", mutating=True)
def draw_paint(p):
    layer = find_layer(p["layer"])
    target = target_of(layer, p)
    batch = p.get("strokes")
    if (batch is None) == (p.get("points") is None):
        raise OpError("VALIDATION_ERROR", "give exactly one of 'points' or 'strokes'")
    if batch is not None and (not isinstance(batch, list) or not batch):
        raise OpError("VALIDATION_ERROR", "strokes must be a non-empty list")
    shared = {k: p.get(k) for k in ("points", "size", "opacity", "color", "hardness", "brush", "spacing", "angle")}
    strokes = []
    for i, s in enumerate(batch if batch is not None else [{}]):
        s = dict(shared, **{k: v for k, v in s.items() if v is not None})
        strokes.append((_flat_points(s["points"], "points" if batch is None else f"strokes[{i}].points"), s))
    tool = p.get("tool") or "paintbrush"
    if tool not in ("paintbrush", "pencil", "airbrush", "eraser"):
        raise OpError("VALIDATION_ERROR", f"unknown tool '{tool}'")
    if tool == "eraser":
        if target is not layer:
            raise OpError("VALIDATION_ERROR", "the eraser does not work on a mask",
                          {"fix": "paint it black to hide, white to show"})
        _ensure_alpha(layer)
    _set_paint_context(p)
    Gimp.context_set_dynamics_name("Dynamics Off")
    brush, colors, paint = _Brush(), {}, None
    for points, s in strokes:
        css = s["color"] or "#000000"
        if css not in colors:
            colors[css] = color(css) if tool == "eraser" else inking(css, "colour")
        opacity = _percent(s) * alpha_of(colors[css])
        if paint != (css, opacity):
            Gimp.context_set_foreground(colors[css])
            Gimp.context_set_opacity(opacity)
            paint = (css, opacity)
        brush.use(s["brush"], 10 if s["size"] is None else s["size"], s["hardness"], s["spacing"], s["angle"])
        if tool == "paintbrush":
            Gimp.paintbrush(target, 0.0, points, Gimp.PaintApplicationMode.CONSTANT, 0.0)
        elif tool == "pencil":
            Gimp.pencil(target, points)
        elif tool == "airbrush":
            Gimp.airbrush(target, 50.0, points)
        else:
            soft = Gimp.context_get_brush_hardness() < 1.0
            mode = Gimp.BrushApplicationMode.SOFT if soft else Gimp.BrushApplicationMode.HARD
            Gimp.eraser(layer, points, mode, Gimp.PaintApplicationMode.CONSTANT)
    return layer_out(layer)


def _heal_needs_pixels(layer, points, size):
    """Healing blends with the pixels under the brush: on a layer with none it paints nothing yet reports success."""
    if not layer.has_alpha():
        return
    _ok, ox, oy = layer.get_offsets()
    pad = float(size) + 2
    x0, y0 = int(max(0, min(points[0::2]) - pad - ox)), int(max(0, min(points[1::2]) - pad - oy))
    x1 = int(min(layer.get_width(), max(points[0::2]) + pad - ox))
    y1 = int(min(layer.get_height(), max(points[1::2]) + pad - oy))
    if x1 <= x0 or y1 <= y0:
        return
    rect = Gegl.Rectangle.new(x0, y0, x1 - x0, y1 - y0)
    if not any(layer.get_buffer().get(rect, 1.0, "A u8", Gegl.AbyssPolicy.NONE)):
        raise OpError("VALIDATION_ERROR", f"layer '{layer.get_name()}' is fully transparent under the stroke, and healing blends with "
                      "the pixels under the brush, so it would paint nothing",
                      {"fix": "heal on a layer that has the pixels (a gimp.layer.duplicate of the source layer), or use heal: false to paint a copy "
                              "onto a transparent layer; GIMP's heal has no sample-merged option"})


@op("gimp.draw.clone", mutating=True)
def draw_clone(p):
    layer = find_layer(p["layer"])
    source = find_layer(p["source_layer"]) if p.get("source_layer") else layer
    for item in (layer, source):
        if item.is_group():
            raise OpError("VALIDATION_ERROR", f"'{item.get_name()}' is a group; clone from and onto layers")
    points = _flat_points(p.get("points"), "points")
    sx, sy = _point(p["source"], "source")
    _ok, ox, oy = source.get_offsets()
    if not (ox <= sx < ox + source.get_width() and oy <= sy < oy + source.get_height()):
        raise OpError("VALIDATION_ERROR", f"source {sx:g},{sy:g} is outside layer '{source.get_name()}', which covers "
                      f"x {ox}..{ox + source.get_width() - 1}, y {oy}..{oy + source.get_height() - 1}",
                      {"bounds": [ox, oy, source.get_width(), source.get_height()]})
    if p.get("heal"):
        _heal_needs_pixels(layer, points, p.get("size", 20))
    _set_paint_context(p)
    Gimp.context_set_dynamics_name("Dynamics Off")
    _Brush().use(p.get("brush"), p.get("size", 20), p.get("hardness"))
    # Strokes and source are both image coordinates, whatever the layer offsets.
    if p.get("heal"):
        ok = Gimp.heal(layer, source, sx, sy, points)
    else:
        ok = Gimp.clone(layer, source, Gimp.CloneType.IMAGE, sx, sy, points)
    if not ok:
        raise OpError("HOST_ERROR", Gimp.get_pdb().get_last_error() or "GIMP could not clone")
    return layer_out(layer)

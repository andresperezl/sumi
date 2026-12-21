"""gimp.color.* ops. All of them respect the selection."""

from .util import Gimp, OpError, color, find_layer, layer_out, op, target_of

css_color = color  # kept for importers

_CHANNELS = {
    "value": "VALUE", "red": "RED", "green": "GREEN", "blue": "BLUE", "alpha": "ALPHA",
}
_DESAT = {
    "luminance": "LUMINANCE", "luma": "LUMA", "lightness": "LIGHTNESS", "average": "AVERAGE",
    "value": "VALUE",
}


def _channel(name):
    name = name or "value"
    if name not in _CHANNELS:
        raise OpError("VALIDATION_ERROR", f"unknown channel '{name}'", {"channels": sorted(_CHANNELS)})
    return getattr(Gimp.HistogramChannel, _CHANNELS[name])


def _num(p, key, default):
    v = p.get(key)
    return float(default if v is None else v)


@op("gimp.color.adjust", mutating=True)
def color_adjust(p):
    layer = find_layer(p["layer"])
    target_of(layer, {})
    if p.get("brightness") is not None or p.get("contrast") is not None:
        layer.brightness_contrast(_num(p, "brightness", 0), _num(p, "contrast", 0))
    if any(p.get(k) is not None for k in ("hue", "saturation", "lightness")):
        layer.hue_saturation(Gimp.HueRange.ALL, _num(p, "hue", 0), _num(p, "lightness", 0),
                             _num(p, "saturation", 0), 0.0)
    return layer_out(layer)


@op("gimp.color.levels", mutating=True)
def color_levels(p):
    layer = find_layer(p["layer"])
    target_of(layer, {})
    lo, hi = _num(p, "low_input", 0), _num(p, "high_input", 1)
    olo, ohi = _num(p, "low_output", 0), _num(p, "high_output", 1)
    gamma = _num(p, "gamma", 1)
    if not 0.0 <= lo < hi <= 1.0 or not 0.0 <= olo <= ohi <= 1.0:
        raise OpError("VALIDATION_ERROR", "levels need 0 <= low_input < high_input <= 1 and 0 <= low_output <= high_output <= 1")
    if not 0.1 <= gamma <= 10.0:
        raise OpError("VALIDATION_ERROR", "gamma must be between 0.1 and 10")
    layer.levels(_channel(p.get("channel")), lo, hi, True, gamma, olo, ohi, True)
    return layer_out(layer)


@op("gimp.color.curves", mutating=True)
def color_curves(p):
    layer = find_layer(p["layer"])
    target_of(layer, {})
    pts = p.get("points")
    flat = []
    last_x = None
    for pt in pts or []:
        if not isinstance(pt, (list, tuple)) or len(pt) != 2:
            raise OpError("VALIDATION_ERROR", "points must be [[in,out],...]")
        x, y = float(pt[0]), float(pt[1])
        if not (0.0 <= x <= 1.0 and 0.0 <= y <= 1.0):
            raise OpError("VALIDATION_ERROR", f"curve point [{x}, {y}] is outside 0-1")
        if last_x is not None and x < last_x:
            raise OpError("VALIDATION_ERROR", "curve points must be sorted by input value")
        last_x = x
        flat += [x, y]
    if len(flat) < 4:
        raise OpError("VALIDATION_ERROR", "curves need at least two points")
    layer.curves_spline(_channel(p.get("channel")), flat)
    return layer_out(layer)


@op("gimp.color.desaturate", mutating=True)
def color_desaturate(p):
    layer = find_layer(p["layer"])
    target_of(layer, {})
    mode = p.get("mode") or "luminance"
    if mode not in _DESAT:
        raise OpError("VALIDATION_ERROR", f"unknown mode '{mode}'", {"modes": sorted(_DESAT)})
    layer.desaturate(getattr(Gimp.DesaturateMode, _DESAT[mode]))
    return layer_out(layer)


@op("gimp.color.invert", mutating=True)
def color_invert(p):
    layer = find_layer(p["layer"])
    target_of(layer, {})
    layer.invert(bool(p.get("linear", False)))
    return layer_out(layer)

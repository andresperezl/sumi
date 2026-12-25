"""gimp.pixels.* ops. Coordinates are image pixels; data is non-linear sRGB RGBA8."""

import base64
import contextlib
import math

from .ops_text import keep_lost_text
from .util import Gegl, Gimp, OpError, copy_image, find_layer, layer_out, op, require_image

MAX_PIXELS = 65536
_FMT = "R'G'B'A u8"
_HIST = {
    "value": "VALUE", "red": "RED", "green": "GREEN", "blue": "BLUE", "alpha": "ALPHA",
    "luminance": "LUMINANCE",
}


def _int(p, key):
    v = p.get(key)
    if isinstance(v, bool) or not isinstance(v, (int, float)) or v != int(v):
        raise OpError("VALIDATION_ERROR", f"'{key}' must be an integer")
    return int(v)


def _region(p):
    x, y, w, h = _int(p, "x"), _int(p, "y"), _int(p, "width"), _int(p, "height")
    if w < 1 or h < 1:
        raise OpError("VALIDATION_ERROR", "width and height must be at least 1")
    if w * h > MAX_PIXELS:
        raise OpError("RESOURCE_LIMIT", f"{w}x{h} = {w * h} pixels exceeds the {MAX_PIXELS} pixel limit",
                      {"max_pixels": MAX_PIXELS, "fix": "read in tiles, or use gimp.pixels.sample/histogram"})
    return x, y, w, h


@contextlib.contextmanager
def _source(layer_name):
    """Yield (drawable, offset_x, offset_y); the composite is a merged duplicate of the image."""
    img = require_image()
    if layer_name:
        d = find_layer(layer_name)
        _ok, ox, oy = d.get_offsets()
        yield d, ox, oy
        return
    dup = copy_image(img)
    try:
        if dup.get_base_type() == Gimp.ImageBaseType.INDEXED:
            keep_lost_text(dup)
            dup.convert_rgb()
        kind = (Gimp.ImageType.GRAYA_IMAGE if dup.get_base_type() == Gimp.ImageBaseType.GRAY
                else Gimp.ImageType.RGBA_IMAGE)
        # a transparent image-sized layer underneath makes the merged layer cover the whole image
        base = Gimp.Layer.new(dup, "sumi-base", dup.get_width(), dup.get_height(), kind, 100,
                              Gimp.LayerMode.NORMAL)
        dup.insert_layer(base, None, len(dup.get_layers()))
        base.edit_fill(Gimp.FillType.TRANSPARENT)
        merged = dup.merge_visible_layers(Gimp.MergeType.CLIP_TO_IMAGE)
        _ok, ox, oy = merged.get_offsets()
        yield merged, ox, oy
    finally:
        dup.delete()


def _inside(x, y, w, h, bounds):
    bx, by, bw, bh = bounds
    return x >= bx and y >= by and x + w <= bx + bw and y + h <= by + bh


def _bounds(drawable, ox, oy):
    return ox, oy, drawable.get_width(), drawable.get_height()


def _covers(bounds):
    x, y, w, h = bounds
    return f"x {x}..{x + w - 1}, y {y}..{y + h - 1}"


@op("gimp.pixels.read", mutating=False)
def pixels_read(p):
    x, y, w, h = _region(p)
    with _source(p.get("layer")) as (d, ox, oy):
        b = _bounds(d, ox, oy)
        if not _inside(x, y, w, h, b):
            what = f"layer '{p['layer']}'" if p.get("layer") else "the image"
            raise OpError("VALIDATION_ERROR", f"region {x},{y} {w}x{h} is not inside {what}, which covers {_covers(b)}",
                          {"bounds": list(b)})
        data = d.get_buffer().get(Gegl.Rectangle.new(x - ox, y - oy, w, h), 1.0, _FMT, Gegl.AbyssPolicy.NONE)
    return {"width": w, "height": h, "format": "rgba8", "data": base64.b64encode(bytes(data)).decode("ascii")}


@op("gimp.pixels.write", mutating=True)
def pixels_write(p):
    x, y, w, h = _region(p)
    layer = find_layer(p["layer"])
    try:
        raw = base64.b64decode(p.get("data") or "", validate=True)
    except Exception:
        raise OpError("VALIDATION_ERROR", "data is not valid base64")
    if len(raw) != w * h * 4:
        raise OpError("VALIDATION_ERROR", f"data has {len(raw)} bytes, expected {w * h * 4} (width*height*4)")
    _ok, ox, oy = layer.get_offsets()
    if not _inside(x, y, w, h, _bounds(layer, ox, oy)):
        b = _bounds(layer, ox, oy)
        raise OpError("VALIDATION_ERROR",
                      f"region {x},{y} {w}x{h} is not inside layer '{p['layer']}', which covers {_covers(b)}",
                      {"bounds": list(b)})
    buf = layer.get_buffer()
    buf.set(Gegl.Rectangle.new(x - ox, y - oy, w, h), _FMT, raw)
    buf.flush()
    layer.update(x - ox, y - oy, w, h)
    out = layer_out(layer)
    if not layer.has_alpha():
        out["alpha_discarded"] = True
    return out


def _average(d, cx, cy, radius):
    """Mean RGBA over the disc of `radius` around (cx, cy) in drawable coordinates."""
    r = max(0.0, float(radius))
    px, py = math.floor(cx), math.floor(cy)
    if r <= 0:
        raw = d.get_buffer().get(Gegl.Rectangle.new(px, py, 1, 1), 1.0, _FMT, Gegl.AbyssPolicy.NONE)
        return [int(v) for v in raw]
    n = int(math.ceil(r))
    x0, y0, size = px - n, py - n, 2 * n + 1
    raw = bytes(d.get_buffer().get(Gegl.Rectangle.new(x0, y0, size, size), 1.0, _FMT, Gegl.AbyssPolicy.NONE))
    sums, count = [0, 0, 0, 0], 0
    for j in range(size):
        for i in range(size):
            if (x0 + i + 0.5 - cx) ** 2 + (y0 + j + 0.5 - cy) ** 2 <= r * r:
                o = (j * size + i) * 4
                for c in range(4):
                    sums[c] += raw[o + c]
                count += 1
    if count == 0:
        count, sums = 1, [raw[(n * size + n) * 4 + c] for c in range(4)]
    return [int(round(s / count)) for s in sums]


@op("gimp.pixels.sample", mutating=False)
def pixels_sample(p):
    x, y = float(p["x"]), float(p["y"])
    radius = float(p.get("radius") or 0)
    if radius > 256:
        raise OpError("RESOURCE_LIMIT", "radius is limited to 256")
    with _source(p.get("layer")) as (d, ox, oy):
        b = _bounds(d, ox, oy)
        if not _inside(math.floor(x), math.floor(y), 1, 1, b):
            raise OpError("VALIDATION_ERROR", "point {},{} is outside {} (x {}..{}, y {}..{})".format(
                x, y, "the layer" if p.get("layer") else "the image", b[0], b[0] + b[2] - 1, b[1], b[1] + b[3] - 1),
                          {"bounds": list(b), "fix": "sample inside the bounds, or leave out layer to read the composite"})
        rgba = _average(d, x - ox, y - oy, radius)
    return {"color": "#%02x%02x%02x%02x" % tuple(rgba), "rgba": rgba}


@op("gimp.pixels.histogram", mutating=False)
def pixels_histogram(p):
    name = p.get("channel") or "value"
    if name not in _HIST:
        raise OpError("VALIDATION_ERROR", f"unknown channel '{name}'", {"channels": sorted(_HIST)})
    chan = getattr(Gimp.HistogramChannel, _HIST[name])
    with _source(p.get("layer")) as (d, _ox, _oy):
        res = d.histogram(chan, 0.0, 1.0)
    _ok, mean, std, median, pixels, count, _pct = res

    def finite(v):   # an empty or fully transparent region yields NaN, which is not valid JSON
        return float(v) if math.isfinite(v) else 0.0

    out = {"mean": finite(mean), "std_dev": finite(std), "median": finite(median),
           "pixels": int(finite(pixels)), "count": int(finite(count))}
    if name == "luminance":
        out["note"] = "luminance is measured in linear light; other channels are non-linear 0-255"
    return out


"""gimp.text.* ops. Register handlers with @op from .util; names and params are
fixed by the registry (crates/sumi-spec/src/specs/gimp.rs)."""

import difflib

from .util import Gimp, OpError, color, enum_value, find_layer, insert_layer, op, opaque, require_image


def _font_names():
    return [f.get_name() for f in Gimp.fonts_get_list(None)]


def _font(name):
    font = Gimp.Font.get_by_name(name)
    if font is None:
        names = _font_names()
        close = difflib.get_close_matches(name, names, n=8, cutoff=0.4)
        if not close:
            close = [n for n in names if name.lower() in n.lower()][:8]
        raise OpError("VALIDATION_ERROR", f"unknown font '{name}'", {"close": close})
    return font


def _justify(name):
    return enum_value(Gimp.TextJustification, name, "justify")


def _apply(layer, p, creating):
    if p.get("font") is not None:
        layer.set_font(_font(p["font"]))
    if p.get("size") is not None:
        layer.set_font_size(float(p["size"]), Gimp.Unit.pixel())
    if p.get("color") is not None:
        layer.set_color(opaque(p["color"], "text colour"))
    if p.get("justify") is not None:
        layer.set_justification(_justify(p["justify"]))
    if p.get("line_spacing") is not None:
        layer.set_line_spacing(float(p["line_spacing"]))
    if p.get("letter_spacing") is not None:
        layer.set_letter_spacing(float(p["letter_spacing"]))
    if p.get("text") is not None:
        layer.set_text(p["text"])
    if p.get("box") is not None:
        layer.resize(float(p["box"]["width"]), float(p["box"]["height"]))


def _baseline(layer):
    """Distance from the layer's top to the first line's baseline: the font's ascent at its size."""
    size, _unit = layer.get_font_size()
    res = Gimp.text_get_extents_font("H", size, layer.get_font())
    return int(res[-2])


def _out(layer):
    return {"layer": layer.get_name(), "width": layer.get_width(), "height": layer.get_height(),
            "baseline": _baseline(layer)}


@op("gimp.text.new", mutating=True)
def text_new(p):
    img = require_image()
    font = _font(p.get("font", "Sans-serif"))
    layer = Gimp.TextLayer.new(img, p["text"], font, float(p.get("size", 32)), Gimp.Unit.pixel())
    if layer is None:
        raise OpError("HOST_ERROR", "GIMP could not create the text layer")
    name = p.get("name") or p["text"].strip().split("\n")[0][:64] or "Text"
    layer.set_name(name)
    insert_layer(layer, p.get("parent"), int(p.get("position", 0)))
    layer.set_color(opaque(p.get("color", "#000000"), "text colour"))
    layer.set_antialias(bool(p.get("antialias", True)))
    _apply(layer, {k: p.get(k) for k in ("justify", "line_spacing", "letter_spacing", "box")}, True)
    y = p.get("y", 0)
    if p.get("baseline") is not None:
        if p.get("y") is not None:
            raise OpError("VALIDATION_ERROR", "give y (top of the layer) or baseline (y of the first baseline), not both")
        y = float(p["baseline"]) - _baseline(layer)
    layer.set_offsets(int(round(p.get("x", 0))), int(round(y)))
    return _out(layer)


@op("gimp.text.set", mutating=True)
def text_set(p):
    layer = find_layer(p["layer"])
    if not isinstance(layer, Gimp.TextLayer):
        raise OpError("VALIDATION_ERROR", f"layer '{layer.get_name()}' is not a text layer")
    _apply(layer, p, False)
    return _out(layer)


@op("gimp.font.list", mutating=False)
def font_list(p):
    q = (p.get("query") or "").lower()
    names = [n for n in _font_names() if q in n.lower()]
    limit = int(p.get("limit", 50))
    return {"fonts": names[:limit], "total": len(names)}

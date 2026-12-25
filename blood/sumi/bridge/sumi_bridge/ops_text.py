"""gimp.text.* ops. Register handlers with @op from .util; names and params are
fixed by the registry (blood/sumi/src/spec_data.blood)."""

import difflib
import json
import os
import re
import shlex

from .util import (Gegl, Gimp, OpError, all_layers, color, enum_value, find_layer, insert_layer, is_group, op, opaque,
                   require_image)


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


# ---- fonts that are not installed. GIMP loads such a layer with its pixels and an empty font name (`font=""` in markup),
# and draws it in another font at the next change. Aliases it resolves while loading, so they have a name here.

def lost_fonts(layer, retyped=False):
    """Names of the fonts of a text layer that are not here, or None when all are. `retyped`: its text is replaced, which drops the markup."""
    font = layer.get_font()
    now = font.get_name() if font else ""
    if now and Gimp.Font.get_by_name(now) is None:   # hidden since by a font of the session's
        return [now]
    if now and (retyped or not re.search(r'<[^>]*\bfont=""', layer.get_markup() or "")):
        return None
    # What the file says stays with the layer until it is drawn anew.
    kept = layer.get_parasite("gimp-text-layer")
    names = re.findall(r'\(fullname "((?:[^"\\]|\\.)*)"', bytes(kept.get_data()).decode("utf-8", "replace")) if kept else []
    return [n for n in dict.fromkeys(names) if Gimp.Font.get_by_name(n) is None]


_reread = False   # whether this GIMP has read its fonts again


def renew_fonts(layer):
    """Before a text layer is drawn anew: once GIMP has read its fonts again, older layers name theirs right and draw with any other."""
    if not _reread or layer.is_rasterized():
        return
    font = layer.get_font()
    font = Gimp.Font.get_by_name(font.get_name()) if font and font.get_name() else None
    if font:
        layer.set_font(font)
    markup = layer.get_markup()
    if markup and re.search(r"<[^>]*\bfont=", markup):
        layer.set_markup(markup)


def need_fonts(layers, more="", retyped=False):
    """Refuses when a change would draw one of `layers` in another font."""
    for layer in layers:
        if not isinstance(layer, Gimp.TextLayer):
            continue
        lost = lost_fonts(layer, retyped)
        if lost is None:
            renew_fonts(layer)
            continue
        name = layer.get_name()
        which = "uses " + ", ".join(f"'{n}'" for n in lost) if lost else "uses a font its file does not name"
        raise OpError("INVALID_STATE", f"text layer '{name}' {which}, which this session does not have: GIMP would draw it in another font",
                      {"layer": name, "fonts": lost,
                       "fix": f"Open the file again with the font (session.open {{path, fonts: [FONT FILE]}}, or installed), or choose another with gimp.text.set {{layer, font}}{more}."})


def keep_lost_text(img):
    """In a copy about to be converted: text whose font is not here stays as the pixels it has."""
    for layer in all_layers(img):
        if isinstance(layer, Gimp.TextLayer):
            if lost_fonts(layer) is None:
                renew_fonts(layer)
            else:
                layer.rasterize()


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


def _out(layer, boxed=True):
    out = {"layer": layer.get_name(), "width": layer.get_width(), "height": layer.get_height(),
           "baseline": _baseline(layer)}
    if boxed:
        warnings = text_warnings([layer])
        if warnings:
            out["warnings"] = warnings
    else:
        _remember(_layout(layer), None)
    return out


# ---- text cut off by its box. GIMP draws what fits and says nothing, nor does it tell the size of the whole. A copy
# of the layer in an image of its own, given more room, shows it.

_rooms = {}   # layout -> None when all of the text shows, else the (width, height) it needs, or () when too large to try


def _remember(key, room):
    if len(_rooms) >= 1000:
        _rooms.clear()
    _rooms[key] = room


def _layout(layer):
    """What decides whether the text fits."""
    size, unit = layer.get_font_size()
    font = layer.get_font()
    outline, outline_unit = layer.get_outline_width()
    _ok, _x, res = layer.get_image().get_resolution()
    px = [n if u.get_id() == Gimp.Unit.pixel().get_id() else n * res / u.get_factor() for n, u in ((size, unit), (outline, outline_unit))]
    return (layer.get_text(), layer.get_markup(), font.get_name() if font else None, px[0],
            px[1] if layer.get_outline() != Gimp.TextOutline.NONE else 0.0, layer.get_line_spacing(), layer.get_letter_spacing(),
            layer.get_indent(), int(layer.get_justification()), int(layer.get_base_direction()), int(layer.get_hint_style()),
            layer.get_kerning(), layer.get_antialias(), layer.get_language(), res, layer.get_width(), layer.get_height())


def _alpha(layer, x, y, w, h):
    # Four times as fast as asking for "A u8", which is converted.
    return bytes(layer.get_buffer().get(Gegl.Rectangle.new(x, y, w, h), 1.0, "R'G'B'A u8", Gegl.AbyssPolicy.NONE))[3::4]


def _drawn(alpha):
    return alpha.count(0) != len(alpha)


def _gap(key):
    """More px than any two pieces of the text lie apart: empty lines at their largest."""
    text, markup, _font, size, outline, spacing = key[:6]
    words = re.sub(r"<[^>]*>", "", markup) if markup else text or ""
    sizes = [int(n) / 512 for n in re.findall(r"size=[\"'](\d+)[\"']", markup or "")]
    empty = max((run.count("\n") for run in re.findall(r"\s+", words)), default=0)
    return int((empty + 2) * (3 * max([size] + sizes) + max(0, spacing) + 2 * outline)) + 1


class _Whole:
    """A copy of a text layer whose box can be changed."""

    def __init__(self, layer, key):
        self.gap = _gap(key)
        self.most = max(1 << 24, 4 * key[-2] * key[-1])   # px worth trying
        self.live = True
        self.image = Gimp.Image.new(1, 1, Gimp.ImageBaseType.RGB)
        self.image.undo_disable()
        self.image.set_resolution(key[-3], key[-3])
        self.copy = Gimp.Layer.new_from_drawable(layer, self.image)
        self.image.insert_layer(self.copy, None, 0)
        if isinstance(self.copy, Gimp.TextLayer):
            renew_fonts(self.copy)

    def fits_in(self, w, h):
        """Gives the copy this box; False when it is too large to try. GIMP refuses once the layer was scaled or painted on."""
        if max(w, h) > Gimp.MAX_IMAGE_SIZE or w * h > self.most:
            return False
        self.copy.resize(w, h)
        self.live = (self.copy.get_width(), self.copy.get_height()) == (w, h)
        return self.live

    def height(self, w, h):
        """The height all of the text needs at width `w`, tried from `h` up; None when it is too large."""
        while True:
            h += self.gap
            if not self.fits_in(w, h):
                return None
            used = -(-len(_alpha(self.copy, 0, 0, w, h).rstrip(b"\0")) // w)
            if h - used >= self.gap:
                return used
            h *= 2

    def cut_sideways(self, w, h):
        """Whether a letter wider than `w` loses its side: 2 px more show more of it and leave the rest as it was."""
        if not self.fits_in(w, h):
            return False
        if not _drawn(_alpha(self.copy, 0, 0, 1, h)) and not _drawn(_alpha(self.copy, w - 1, 0, 1, h)):
            return False
        narrow = _alpha(self.copy, 0, 0, w, h)
        if not self.fits_in(w + 2, h):
            return False
        return any(_alpha(self.copy, left, 0, w, h) == narrow
                   and (left > 0 and _drawn(_alpha(self.copy, 0, 0, left, h))
                        or left < 2 and _drawn(_alpha(self.copy, w + left, 0, 2 - left, h)))
                   for left in (0, 1, 2))

    def wide_enough(self, w, h):
        """The least width that cuts no letter, or None."""
        low, step = w, 2
        while self.cut_sideways(low + step, h):
            low, step = low + step, step * 2
            if step > 4 * h:
                return None
        high = low + step
        while high - low > 1:
            mid = (low + high) // 2
            low, high = (mid, high) if self.cut_sideways(mid, h) else (low, mid)
        return high


def _room(layer, key):
    w, h = layer.get_width(), layer.get_height()
    whole = _Whole(layer, key)
    try:
        if not isinstance(whole.copy, Gimp.TextLayer) or not whole.fits_in(w, h + whole.gap):
            return () if whole.live and isinstance(whole.copy, Gimp.TextLayer) else None
        below = _drawn(_alpha(whole.copy, 0, h, w, whole.gap))
        tall = whole.height(w, h) if below else h
        if tall is None:
            return ()
        # The layer's own edges say most often that no letter is cut, which saves drawing it again.
        wide = (below or _drawn(_alpha(layer, 0, 0, 1, h)) or _drawn(_alpha(layer, w - 1, 0, 1, h))) and whole.cut_sideways(w, tall)
        # What a file shows may have been drawn with fonts that are not here: then nothing is known.
        if (below or wide) and (not whole.fits_in(w, h) or _alpha(whole.copy, 0, 0, w, h) != _alpha(layer, 0, 0, w, h)):
            return None
        if wide:
            wide = whole.wide_enough(w, tall)
            if wide is not None:
                tall = whole.height(wide, 1)
                return () if tall is None else (wide, tall)
        return (w, tall) if below else None
    finally:
        whole.image.delete()


def text_warnings(layers):
    """text_overflow for each text layer among `layers` whose box cuts off some of its text."""
    out = []
    for layer in layers:
        if not isinstance(layer, Gimp.TextLayer):
            continue
        key = _layout(layer)
        if key not in _rooms:
            # Vertical text runs on sideways, which is not measured.
            sideways = "TTB" in str(layer.get_base_direction()).upper()
            _remember(key, None if sideways else _room(layer, key))
        room = _rooms[key]
        if room is None:
            continue
        name = layer.get_name()
        warning = {"code": "text_overflow", "ids": [name]}
        needs = "It needs a much larger box"
        if room:
            warning["box"] = {"width": room[0], "height": room[1]}
            needs = f"All of it needs box {{width: {room[0]}, height: {room[1]}}}"
        warning["message"] = (f"text layer '{name}': more text than its box holds; the rest is not drawn. {needs}. "
                              "Set that with gimp.text.set, lower size or shorten the text.")
        out.append(warning)
    return out


def shown_layers(img, only=None):
    """The layers a picture of `img`, or of the layer or group `only`, shows."""
    out = []

    def walk(items):
        for it in items:
            if it.get_visible():
                out.append(it)
                if is_group(it):
                    walk(it.get_children())

    if only is None:
        walk(img.get_layers())
    else:
        out.append(only)
        if is_group(only):
            walk(only.get_children())
    return out


@op("_doc.text_warnings", mutating=False)
def doc_text_warnings(p):
    return {"warnings": text_warnings(shown_layers(require_image()))}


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
    return _out(layer, boxed=p.get("box") is not None)


def _need_text(layer):
    """Refuses when a text layer has become pixels: GIMP takes a change to its text and draws nothing."""
    if not layer.is_rasterized():
        return
    name = layer.get_name()
    if lost_fonts(layer) is None:
        call = json.dumps({"procedure": "gimp-rasterizable-restore", "args": {"item": name}}, ensure_ascii=False)
        folder = os.environ.get("SUMI_SESSION_DIR")
        session = f"--session {shlex.quote(os.path.basename(folder))} " if folder else ""
        fix = (f"Make it text again. Its scaling, rotation, filters and painting are lost with that. In a script: `gimp.pdb.run({call})`. "
               f"In a shell: `sumi {session}gimp.pdb.run --json {shlex.quote(call)}`. "
               "Then repeat gimp.text.set, with a new size if wanted.")
    else:
        fix = ("Its font is not here either, so it cannot be made text again. Open the file again with the font (session.open {path, fonts: [FONT FILE]}, "
               "or installed), or delete the layer and write the text anew with gimp.text.new.")
    raise OpError("INVALID_STATE", f"text layer '{name}' is pixels since it was scaled, transformed, filtered or painted on: its text cannot be changed",
                  {"layer": name, "fix": fix})


@op("gimp.text.set", mutating=True)
def text_set(p):
    layer = find_layer(p["layer"])
    if not isinstance(layer, Gimp.TextLayer):
        raise OpError("VALIDATION_ERROR", f"layer '{layer.get_name()}' is not a text layer")
    if any(v is not None for k, v in p.items() if k != "layer"):
        _need_text(layer)
        if p.get("font") is None:
            need_fonts([layer], retyped=p.get("text") is not None)
        else:
            renew_fonts(layer)
    _apply(layer, p, False)
    return _out(layer)


@op("gimp.font.list", mutating=False)
def font_list(p):
    q = (p.get("query") or "").lower()
    names = [n for n in _font_names() if q in n.lower()]
    limit = int(p.get("limit", 50))
    return {"fonts": names[:limit], "total": len(names)}


@op("_fonts.refresh", mutating=False)
def fonts_refresh(_p):
    """Reads the session's fontconfig file and its fonts again; text layers keep theirs."""
    global _reread
    _reread = True
    if not Gimp.fonts_refresh():
        raise OpError("HOST_ERROR", "GIMP could not read the fonts again")
    _rooms.clear()   # the same name may now be another font
    return {}


@op("_fonts.used", mutating=False)
def fonts_used(_p):
    """Fonts of the text that is still text."""
    out = set()
    for layer in all_layers(require_image()):
        if isinstance(layer, Gimp.TextLayer) and not layer.is_rasterized():
            font = layer.get_font()
            out.add(font.get_name() if font else "")
            out.update(re.findall(r'<[^>]*\bfont="([^"]*)"', layer.get_markup() or ""))
    return {"names": sorted(n for n in out if n)}


@op("_fonts.names", mutating=False)
def fonts_names(_p):
    return {"names": _font_names()}

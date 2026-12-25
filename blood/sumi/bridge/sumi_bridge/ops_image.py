"""gimp.image.* ops. Register handlers with @op from .util; names and params are
fixed by the registry (blood/sumi/src/spec_data.blood)."""

from .ops_doc import to_srgb, wants_profile
from .ops_text import need_fonts
from .util import (Gimp, OpError, all_layers, doc_info, document_bytes, interpolation, op, opaque,
                   require_image, require_layers, require_room, settle_empty_groups)

_ROTATIONS = {90: Gimp.RotationType.DEGREES90, 180: Gimp.RotationType.DEGREES180,
              270: Gimp.RotationType.DEGREES270}


def _need_int(p, key):
    v = p.get(key)
    if v is None:
        raise OpError("VALIDATION_ERROR", f"'{key}' is required")
    return int(v)


@op("gimp.image.resize_canvas", mutating=True)
def resize_canvas(p):
    img = require_image()
    w, h = int(p["width"]), int(p["height"])
    if w < 1 or h < 1:
        raise OpError("VALIDATION_ERROR", "width and height must be at least 1")
    which = p.get("layers") or "image_sized"
    ow, oh = img.get_width(), img.get_height()
    targets = []
    for l in all_layers(img):
        if l.is_group():
            continue
        ok, x, y = l.get_offsets()
        if which == "all" or (which == "image_sized" and (x, y, l.get_width(), l.get_height()) == (0, 0, ow, oh)):
            targets.append(l)
    grown = sum(w * h * l.get_bpp() - l.get_width() * l.get_height() * l.get_bpp() for l in targets)
    require_room(w, h, "gimp.image.resize_canvas", total=document_bytes(img) + grown)
    img.resize(w, h, int(p.get("offset_x") or 0), int(p.get("offset_y") or 0))
    for l in targets:
        l.resize_to_image_size()
    return doc_info()


@op("gimp.image.scale", mutating=True)
def scale(p):
    img = require_image()
    w, h = p.get("width"), p.get("height")
    if w is None and h is None:
        raise OpError("VALIDATION_ERROR", "give width, height or both")
    ow, oh = img.get_width(), img.get_height()
    if w is None:
        w = max(1, round(ow * int(h) / oh))
    elif h is None:
        h = max(1, round(oh * int(w) / ow))
    w, h = int(w), int(h)
    if w < 1 or h < 1:
        raise OpError("VALIDATION_ERROR", "width and height must be at least 1")
    require_room(w, h, "gimp.image.scale", total=int(document_bytes(img) * (w / ow) * (h / oh)))
    Gimp.context_set_interpolation(interpolation(p.get("interpolation")))
    img.scale(w, h)
    return doc_info()


@op("gimp.image.crop", mutating=True)
def crop(p):
    img = require_image()
    x, y, w, h = (int(p[k]) for k in ("x", "y", "width", "height"))
    if w < 1 or h < 1 or x < 0 or y < 0 or x + w > img.get_width() or y + h > img.get_height():
        raise OpError("VALIDATION_ERROR",
                      f"crop rectangle {x},{y} {w}x{h} must lie inside the {img.get_width()}x{img.get_height()} image")
    img.crop(w, h, x, y)
    return doc_info()


@op("gimp.image.flip", mutating=True)
def flip(p):
    img = require_image()
    axis = p["axis"]
    if axis not in ("horizontal", "vertical"):
        raise OpError("VALIDATION_ERROR", "axis must be horizontal or vertical")
    img.flip(Gimp.OrientationType.HORIZONTAL if axis == "horizontal" else Gimp.OrientationType.VERTICAL)
    return doc_info()


@op("gimp.image.rotate", mutating=True)
def rotate(p):
    img = require_image()
    a = int(p["angle"])
    if a not in _ROTATIONS:
        raise OpError("VALIDATION_ERROR", "angle must be 90, 180 or 270")
    img.rotate(_ROTATIONS[a])
    return doc_info()


@op("gimp.image.flatten", mutating=True)
def flatten(p):
    img = require_image()
    require_layers(img)
    if not any(l.get_visible() for l in img.get_layers()):
        raise OpError("INVALID_STATE", "no visible layer to merge", {"fix": "show one with gimp.layer.set {visible: true}"})
    if p.get("keep_alpha"):
        if p.get("background") is not None:
            raise OpError("VALIDATION_ERROR", "keep_alpha keeps transparency, so it takes no background")
        # Merge what is visible into one layer, keep its transparency, drop hidden layers (as
        # flatten does).
        for layer in list(img.get_layers()):
            if not layer.get_visible():
                img.remove_layer(layer)
        layer = img.merge_visible_layers(Gimp.MergeType.CLIP_TO_IMAGE)
        if not layer.has_alpha():
            layer.add_alpha()
        return {"layer": layer.get_name()}
    Gimp.context_set_background(opaque(p.get("background") or "white", "flatten background"))
    layer = img.flatten()
    return {"layer": layer.get_name()}


_DITHER = {"none": "NONE", "fs": "FS", "fs_lowbleed": "FSLOWBLEED", "fixed": "FIXED"}


@op("gimp.image.convert", mutating=True)
def convert(p):
    img = require_image()
    mode, profile = p.get("mode"), p.get("profile")
    if mode is None and profile is None:
        raise OpError("VALIDATION_ERROR", "give mode, profile or both")
    kind = {Gimp.ImageBaseType.RGB: "rgb", Gimp.ImageBaseType.GRAY: "gray"}.get(img.get_base_type(), "indexed")
    if mode in ("rgb", "gray", "indexed") and mode != kind or profile is not None and kind == "indexed" and wants_profile(img):
        # A layer that was scaled or painted on is pixels already.
        need_fonts([l for l in all_layers(img) if isinstance(l, Gimp.TextLayer) and not l.is_rasterized()],
                   ", or keep the look with gimp.image.flatten first")
    if profile is not None:
        to_srgb(img)
    if mode is None:
        pass
    elif mode == "rgb":
        img.convert_rgb()
    elif mode == "gray":
        img.convert_grayscale()
    elif mode == "indexed":
        d = p.get("dither") or "none"
        if d not in _DITHER:
            raise OpError("VALIDATION_ERROR", f"unknown dither '{d}'")
        n = int(p.get("colors") or 256)
        img.convert_indexed(getattr(Gimp.ConvertDitherType, _DITHER[d]),
                            Gimp.ConvertPaletteType.GENERATE, n, True, False, "")
    else:
        raise OpError("VALIDATION_ERROR", "mode must be rgb, gray or indexed")
    settle_empty_groups(img)
    return doc_info()

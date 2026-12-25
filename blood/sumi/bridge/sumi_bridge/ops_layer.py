"""gimp.layer.* ops. Register handlers with @op from .util; names and params are
fixed by the registry (blood/sumi/src/spec_data.blood)."""

import os

from . import ops_live
from .util import (STATE, Gegl, Gimp, OpError, all_layers, check_image_file, color, document_bytes, find_layer, find_parent, gfile,
                   insert_layer, interpolation, layer_mode, layer_out, note_filtered, op, require_image, require_room,
                   upright)

_NO_PARENT = object()


def _mode_note(layer, out):
    """A blend mode inside an isolated group blends only with what the group holds, not with what lies below it."""
    if layer.get_mode() in (Gimp.LayerMode.NORMAL, Gimp.LayerMode.PASS_THROUGH):
        return out
    group = layer.get_parent()
    while group is not None and group.get_mode() == Gimp.LayerMode.PASS_THROUGH:
        group = group.get_parent()
    if group is not None:
        out["warnings"] = [{"code": "mode_in_isolated_group", "layer": layer.get_name(), "group": group.get_name(),
                            "message": f"'{layer.get_name()}' has blend mode {layer.get_mode().value_nick} but sits in group "
                                       f"'{group.get_name()}', which is isolated: the mode blends only with layers inside that group, "
                                       "not with what lies below it",
                            "fix": f"gimp.layer.set {{layer: '{group.get_name()}', mode: 'pass_through'}} if the group only organises"}]
    return out


def _image_type(img, alpha=True):
    base = img.get_base_type()
    if base == Gimp.ImageBaseType.GRAY:
        return Gimp.ImageType.GRAYA_IMAGE if alpha else Gimp.ImageType.GRAY_IMAGE
    if base == Gimp.ImageBaseType.INDEXED:
        return Gimp.ImageType.INDEXEDA_IMAGE if alpha else Gimp.ImageType.INDEXED_IMAGE
    return Gimp.ImageType.RGBA_IMAGE if alpha else Gimp.ImageType.RGB_IMAGE


def _siblings(layer):
    parent = layer.get_parent()
    return list(parent.get_children() if parent else require_image().get_layers())


def _fill_buffer(layer, c):
    # Gegl buffer fill ignores the active selection, unlike edit_fill.
    buf = layer.get_buffer()
    buf.set_color(Gegl.Rectangle.new(0, 0, layer.get_width(), layer.get_height()), c)
    buf.flush()
    layer.update(0, 0, layer.get_width(), layer.get_height())


@op("gimp.layer.new", mutating=True)
def layer_new(p):
    img = require_image()
    w = int(p.get("width") or img.get_width())
    h = int(p.get("height") or img.get_height())
    if w < 1 or h < 1:
        raise OpError("VALIDATION_ERROR", "width and height must be positive")
    require_room(w, h, "gimp.layer.new")
    parent = find_parent(p.get("parent"))
    fill = p.get("fill", "transparent")
    c = color(fill)
    layer = Gimp.Layer.new(img, p["name"], w, h, _image_type(img), float(p.get("opacity", 100)),
                           layer_mode(p.get("mode")))
    img.insert_layer(layer, parent, int(p.get("position", 0)))
    layer.set_offsets(int(p.get("x", 0)), int(p.get("y", 0)))
    _fill_buffer(layer, c)
    return _mode_note(layer, layer_out(layer))


@op("gimp.layer.new_group", mutating=True)
def layer_new_group(p):
    img = require_image()
    parent = find_parent(p.get("parent"))
    group = Gimp.GroupLayer.new(img, p["name"])
    img.insert_layer(group, parent, int(p.get("position", 0)))
    group.set_mode(layer_mode(p.get("mode")))
    group.set_opacity(float(p.get("opacity", 100)))
    return _mode_note(group, layer_out(group))


# GIMP's own limit, for a side of an image and for the loaders' width and height.
_MAX_SIDE = 524288


def _sized_loader(path):
    """The GIMP procedure that draws this vector file at a given size, or None. EPS and PS have one too, but it moves the drawing."""
    with open(path, "rb") as f:
        head = f.read(4096)
    if head.startswith(b"%PDF-"):
        return "file-pdf-load"
    if path.lower().endswith((".svg", ".svgz")) or b"<svg" in head:
        return "file-svg-load"
    return None


def _draw_at(path, w, h):
    """A vector file drawn at w x h: an image with one layer of that size, or None if GIMP cannot."""
    name = _sized_loader(path)
    proc = Gimp.get_pdb().lookup_procedure(name) if name and max(w, h) <= _MAX_SIDE else None
    if proc is None:
        return None
    require_room(w, h, os.path.basename(path))
    cfg = proc.create_config()
    # From the file itself: relative links in an SVG are resolved, and refused, by where it lies.
    for key, value in (("file", gfile(path)), ("width", w), ("height", h), ("keep-ratio", False)):
        cfg.set_property(key, value)
    res = proc.run(cfg)
    if res.index(0) != Gimp.PDBStatusType.SUCCESS:
        return None
    drawn = res.index(1)
    layers = drawn.get_layers()
    if len(layers) == 1 and (layers[0].get_width(), layers[0].get_height()) == (w, h):
        return drawn
    drawn.delete()
    return None


@op("gimp.layer.from_file", mutating=True)
def layer_from_file(p):
    img = require_image()
    path = p["path"]
    if not os.path.isfile(path):
        raise OpError("NOT_FOUND", f"file '{path}' does not exist")
    warnings = check_image_file(path)
    fit = p.get("fit") or "none"
    if fit not in ("none", "contain", "cover"):
        raise OpError("VALIDATION_ERROR", f"unknown fit '{fit}'")
    parent = find_parent(p.get("parent"))
    src = Gimp.file_load(Gimp.RunMode.NONINTERACTIVE, gfile(p.get("drawn") or path))
    if src is None:
        raise OpError("HOST_ERROR", f"cannot load '{path}'")
    try:
        require_room(src.get_width(), src.get_height(), os.path.basename(path),
                     total=document_bytes(img) + document_bytes(src))
        warnings += upright(src, path) + (p.get("drawn_warnings") or [])
        if path.lower().endswith((".xcf", ".xcf.gz")):
            src = ops_live.from_file(src)
        if src.get_id() in STATE.filtered:
            note_filtered(img, STATE.filtered[src.get_id()])
        srcs = list(src.get_layers())
        dx, dy = int(p.get("x", 0)), int(p.get("y", 0))
        k, drawn = 1.0, None
        if fit != "none":
            pick = min if fit == "contain" else max
            k = pick(img.get_width() / src.get_width(), img.get_height() / src.get_height())
            dx += round((img.get_width() - src.get_width() * k) / 2)
            dy += round((img.get_height() - src.get_height() * k) / 2)
            Gimp.context_set_interpolation(Gimp.InterpolationType.CUBIC)
        single = len(srcs) == 1 and not srcs[0].is_group()
        if single and k != 1:
            size = [max(1, round(n * k)) for n in (srcs[0].get_width(), srcs[0].get_height())]
            drawn = _draw_at(p.get("drawn") or path, *size)
            if drawn is not None:
                src.delete()
                src, srcs = drawn, list(drawn.get_layers())
        names, groups = [], []

        def copy(items, into, pos):
            # Groups are rebuilt rather than copied: new_from_drawable would flatten them.
            for i, sl in enumerate(items):
                if sl.is_group():
                    g = Gimp.GroupLayer.new(img, sl.get_name())
                    img.insert_layer(g, into, pos + i)
                    g.set_opacity(sl.get_opacity())
                    g.set_mode(sl.get_mode())
                    g.set_visible(sl.get_visible())
                    groups.append(g.get_name())
                    copy(list(sl.get_children()), g, 0)
                    continue
                nl = Gimp.Layer.new_from_drawable(sl, img)
                nl.set_name(p["name"] if single and p.get("name") else sl.get_name())
                img.insert_layer(nl, into, pos + i)
                ox, oy = 0, 0
                if not single:
                    _, ox, oy = sl.get_offsets()
                if fit != "none" and drawn is None:
                    nl.scale(max(1, round(nl.get_width() * k)), max(1, round(nl.get_height() * k)), False)
                nl.set_offsets(round(ox * k) + dx, round(oy * k) + dy)
                names.append(nl.get_name())

        copy(srcs, parent, int(p.get("position", 0)))
    finally:
        src.delete()
    out = {"layers": names, "groups": groups}
    if warnings:
        out["warnings"] = warnings
    return out


@op("gimp.layer.set", mutating=True)
def layer_set(p):
    layer = find_layer(p["layer"])
    if p.get("add_alpha") and not layer.has_alpha():
        layer.add_alpha()
    if p.get("name") is not None:
        layer.set_name(p["name"])
    if p.get("opacity") is not None:
        layer.set_opacity(float(p["opacity"]))
    if p.get("mode") is not None:
        layer.set_mode(layer_mode(p["mode"]))
    if p.get("visible") is not None:
        layer.set_visible(bool(p["visible"]))
    if p.get("lock_alpha") is not None:
        layer.set_lock_alpha(bool(p["lock_alpha"]))
    if p.get("x") is not None or p.get("y") is not None:
        _, ox, oy = layer.get_offsets()
        x = ox if p.get("x") is None else round(p["x"])
        y = oy if p.get("y") is None else round(p["y"])
        layer.set_offsets(x, y)
    return _mode_note(layer, layer_out(layer)) if p.get("mode") is not None else layer_out(layer)


@op("gimp.layer.duplicate", mutating=True)
def layer_duplicate(p):
    img = require_image()
    layer = find_layer(p["layer"])
    require_room(layer.get_width(), layer.get_height(), "gimp.layer.duplicate")
    new = layer.copy()
    if p.get("name"):
        new.set_name(p["name"])
    parent = layer.get_parent()
    pos = [s.get_id() for s in _siblings(layer)].index(layer.get_id())
    img.insert_layer(new, parent, pos)
    return layer_out(new)


@op("gimp.layer.delete", mutating=True)
def layer_delete(p):
    img = require_image()
    layer = find_layer(p["layer"])
    name = layer.get_name()
    img.remove_layer(layer)
    return {"deleted": name}


@op("gimp.layer.move", mutating=True)
def layer_move(p):
    img = require_image()
    layer = find_layer(p["layer"])
    if "parent" in p:
        parent = find_parent(p["parent"])
        if parent is not None:
            if parent.get_id() == layer.get_id() or (
                    layer.is_group() and any(c.get_id() == parent.get_id()
                                             for c in all_layers(img) if _is_descendant(c, layer))):
                raise OpError("VALIDATION_ERROR", "cannot move a group into itself")
    else:
        parent = layer.get_parent()
    img.reorder_item(layer, parent, max(0, int(p["position"])))
    return _mode_note(layer, layer_out(layer))


def _is_descendant(item, ancestor):
    cur = item.get_parent()
    while cur is not None:
        if cur.get_id() == ancestor.get_id():
            return True
        cur = cur.get_parent()
    return False


_MERGE = {
    "expand": Gimp.MergeType.EXPAND_AS_NECESSARY,
    "clip_to_image": Gimp.MergeType.CLIP_TO_IMAGE,
    "clip_to_bottom": Gimp.MergeType.CLIP_TO_BOTTOM_LAYER,
}


@op("gimp.layer.merge_down", mutating=True)
def layer_merge_down(p):
    img = require_image()
    layer = find_layer(p["layer"])
    sibs = _siblings(layer)
    idx = [s.get_id() for s in sibs].index(layer.get_id())
    if idx + 1 >= len(sibs):
        raise OpError("VALIDATION_ERROR", f"layer '{layer.get_name()}' has no layer below it")
    mode = p.get("mode", "expand")
    if mode not in _MERGE:
        raise OpError("VALIDATION_ERROR", f"unknown merge mode '{mode}'")
    merged = img.merge_down(layer, _MERGE[mode])
    return layer_out(merged)


@op("gimp.layer.scale", mutating=True)
def layer_scale(p):
    layer = find_layer(p["layer"])
    w, h = p.get("width"), p.get("height")
    if w is None and h is None:
        raise OpError("VALIDATION_ERROR", "give width, height or both")
    ow, oh = layer.get_width(), layer.get_height()
    if w is None:
        w = max(1, round(ow * int(h) / oh))
    elif h is None:
        h = max(1, round(oh * int(w) / ow))
    w, h = int(w), int(h)
    if w < 1 or h < 1:
        raise OpError("VALIDATION_ERROR", "width and height must be positive")
    require_room(w, h, "gimp.layer.scale")
    Gimp.context_set_interpolation(interpolation(p.get("interpolation")))
    layer.scale(w, h, bool(p.get("local_origin", True)))
    _ok, x, y = layer.get_offsets()
    return dict(layer_out(layer), x=x, y=y, width=layer.get_width(), height=layer.get_height())


@op("gimp.layer.resize", mutating=True)
def layer_resize(p):
    layer = find_layer(p["layer"])
    w, h = p.get("width"), p.get("height")
    if w is None and h is None:
        raise OpError("VALIDATION_ERROR", "give width, height or both")
    ow, oh = layer.get_width(), layer.get_height()
    if w is None:
        w = max(1, round(ow * int(h) / oh))
    elif h is None:
        h = max(1, round(oh * int(w) / ow))
    w, h = int(w), int(h)
    if w < 1 or h < 1:
        raise OpError("VALIDATION_ERROR", "width and height must be positive")
    require_room(w, h, "gimp.layer.resize")
    # Gimp.TextLayer.resize is another method (the text box); this one keeps the pixels.
    Gimp.Layer.resize(layer, w, h, int(p.get("offset_x", 0)), int(p.get("offset_y", 0)))
    return layer_out(layer)


@op("gimp.layer.offset", mutating=True)
def layer_offset(p):
    layer = find_layer(p["layer"])
    if layer.is_group():
        raise OpError("VALIDATION_ERROR", f"'{layer.get_name()}' is a group; offset its layers")
    edge = p.get("edge", "wrap")
    if edge == "transparent" and not layer.has_alpha():
        layer.add_alpha()
    fill = {"wrap": Gimp.OffsetType.WRAP_AROUND, "transparent": Gimp.OffsetType.TRANSPARENT,
            "color": Gimp.OffsetType.COLOR}.get(edge)
    if fill is None:
        raise OpError("VALIDATION_ERROR", f"unknown edge '{edge}'", {"edges": ["wrap", "transparent", "color"]})
    if (edge == "color") != (p.get("color") is not None):
        raise OpError("VALIDATION_ERROR", "edge:color needs a 'color', and 'color' needs edge:color")
    layer.offset(edge == "wrap", fill, color(p.get("color") or "#000000"), int(p["x"]), int(p["y"]))
    return layer_out(layer)


@op("gimp.layer.transform", mutating=True)
def layer_transform(p):
    layer = find_layer(p["layer"])
    given = [k for k in ("rotate", "flip", "matrix") if p.get(k) is not None]
    if len(given) != 1:
        raise OpError("VALIDATION_ERROR", "give exactly one of rotate, flip, matrix",
                      {"given": given})
    Gimp.context_set_interpolation(interpolation(p.get("interpolation")))
    clip = p.get("clip", "adjust")
    if clip not in ("adjust", "clip"):
        raise OpError("VALIDATION_ERROR", f"unknown clip '{clip}'")
    Gimp.context_set_transform_resize(
        Gimp.TransformResize.ADJUST if clip == "adjust" else Gimp.TransformResize.CLIP)
    img = require_image()
    saved = Gimp.Selection.save(img) if not Gimp.Selection.is_empty(img) else None
    try:
        if saved is not None:
            Gimp.Selection.none(img)
        res = _do_transform(layer, p)
    finally:
        if saved is not None:
            img.select_item(Gimp.ChannelOps.REPLACE, saved)
            img.remove_channel(saved)
    return layer_out(res if res is not None else layer)


def _do_transform(layer, p):
    import math
    center = p.get("center")
    if p.get("rotate") is not None:
        angle = math.radians(float(p["rotate"]))
        if center:
            res = layer.transform_rotate(angle, False, float(center[0]), float(center[1]))
        else:
            res = layer.transform_rotate(angle, True, 0.0, 0.0)
    elif p.get("flip") is not None:
        orient = {"horizontal": Gimp.OrientationType.HORIZONTAL,
                  "vertical": Gimp.OrientationType.VERTICAL}.get(p["flip"])
        if orient is None:
            raise OpError("VALIDATION_ERROR", f"unknown flip '{p['flip']}'")
        if center:
            axis = float(center[0 if p["flip"] == "horizontal" else 1])
            res = layer.transform_flip_simple(orient, False, axis)
        else:
            res = layer.transform_flip_simple(orient, True, 0.0)
    else:
        m = [float(v) for v in p["matrix"]]
        if len(m) != 9:
            raise OpError("VALIDATION_ERROR", "matrix needs exactly 9 numbers")
        res = layer.transform_matrix(*m)
    return res


@op("gimp.layer.mask", mutating=True)
def layer_mask(p):
    layer = find_layer(p["layer"])
    action = p["action"]
    if action == "add":
        if layer.get_mask() is not None:
            raise OpError("INVALID_STATE", f"layer '{layer.get_name()}' already has a mask")
        init = p.get("init", "white")
        kinds = {"white": Gimp.AddMaskType.WHITE, "black": Gimp.AddMaskType.BLACK,
                 "alpha": Gimp.AddMaskType.ALPHA, "selection": Gimp.AddMaskType.SELECTION,
                 "copy": Gimp.AddMaskType.COPY}
        if init not in kinds:
            raise OpError("VALIDATION_ERROR", f"unknown mask init '{init}'")
        layer.add_mask(layer.create_mask(kinds[init]))
    elif action in ("apply", "discard"):
        if layer.get_mask() is None:
            raise OpError("INVALID_STATE", f"layer '{layer.get_name()}' has no mask")
        layer.remove_mask(Gimp.MaskApplyMode.APPLY if action == "apply" else Gimp.MaskApplyMode.DISCARD)
    else:
        raise OpError("VALIDATION_ERROR", f"unknown mask action '{action}'")
    return layer_out(layer)

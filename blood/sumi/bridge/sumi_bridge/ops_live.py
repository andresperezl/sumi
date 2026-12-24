"""gimp.filter.add, stack, set, move, delete and merge: filters that stay on a layer and can be changed later.

GIMP keeps them in the image, so copies (undo, snapshots) and XCF files (checkpoints) carry them.
"""

import functools
import os
import struct

from .ops_filter import (_bounds, _check_not_emptying, _check_op, _configure, _kind, _new_filter, _props, _values)
from .util import (STATE, Gegl, Gimp, OpError, all_layers, color_hex, copy_image, find_layer, gfile, give_selection,
                   hold_selection, note_filtered, op, require_image, swap_document)

_AUX = {}   # op name -> whether it has a second input
# Drawn differently each time, or in another way when merged: what an editable filter shows has to stay.
_UNSTEADY = {"gegl:alpha-inpaint", "gegl:c2g", "gegl:fattal02", "gegl:shuffle-search", "gegl:stress"}


def _check_editable(name):
    """GIMP merges filters with a second input but does not keep them on a layer."""
    if name not in _AUX:
        _AUX[name] = bool(Gegl.Node().create_child(name).has_pad("aux"))
    if _AUX[name]:
        raise OpError("VALIDATION_ERROR",
                      f"'{name}' cannot stay editable: GIMP keeps no filter that has a second input",
                      {"op": name, "fix": "gimp.filter.apply merges it into the layer; duplicate the layer first to keep the original"})
    if name in _UNSTEADY:
        raise OpError("VALIDATION_ERROR",
                      f"'{name}' cannot stay editable: GIMP draws it differently from one time to the next, so the picture would change by itself",
                      {"op": name, "fix": "gimp.filter.apply merges one result into the layer; duplicate the layer first to keep the original"})


_KEPT = {}   # op name -> (specs, names) of what a filter's configuration holds; the specs stay referenced, see _PROPS


def _config_names(name, cfg):
    if name not in _KEPT:
        specs = cfg.list_properties()
        _KEPT[name] = (specs, [ps.name for ps in specs])
    return _KEPT[name][1]


def _find_filter(layer, ref):
    """The filter called `ref`, or at position `ref` (0 = top)."""
    live = layer.get_filters()
    known = [f.get_name() for f in live]
    if isinstance(ref, str):
        found = [f for f in live if f.get_name() == ref]
        if len(found) > 1:
            raise OpError("VALIDATION_ERROR", f"layer '{layer.get_name()}' has {len(found)} filters named '{ref}'",
                          {"positions": [i for i, n in enumerate(known) if n == ref], "fix": "give the position instead of the name"})
        if found:
            return found[0]
    elif 0 <= int(ref) < len(live):
        return live[int(ref)]
    raise OpError("NOT_FOUND", f"layer '{layer.get_name()}' has no filter " + (f"'{ref}'" if isinstance(ref, str) else f"at position {int(ref)}"),
                  {"filters": known})


def _free_name(layer, wanted):
    taken = {f.get_name() for f in layer.get_filters()}
    name, n = wanted, 0
    while name in taken:
        n += 1
        name = f"{wanted} #{n}"
    return name


def _value_out(ps, value):
    kind = _kind(ps)
    if kind == "color":
        return color_hex(value) if value is not None else None
    if kind == "enum":
        return str(value).lower().replace("_", "-")
    return value


def _filter_out(flt):
    name = flt.get_operation_name()
    cfg = flt.get_config()
    has = _config_names(name, cfg)
    mode = flt.get_blend_mode()
    return {
        "name": flt.get_name(), "op": name, "visible": flt.get_visible(), "opacity": round(flt.get_opacity() * 100.0, 4),
        "mode": "normal" if mode == Gimp.LayerMode.REPLACE else mode.value_nick.replace("-", "_"),
        "props": {n: _value_out(ps, cfg.get_property(n)) for n, ps in _props(name).items()
                  if n in has and _kind(ps) not in ("curve", "path", "other")},
    }


def _position(layer, flt):
    return [f.get_id() for f in layer.get_filters()].index(flt.get_id())


def _where(layer, flt):
    return {"layer": layer.get_name(), "filter": flt.get_name(), "position": _position(layer, flt)}


def _keeps_selection(fn):
    """GIMP reads a selection with sRGB bytes wrongly when it makes a filter: run `fn` with linear ones, then give the bytes back."""
    @functools.wraps(fn)
    def run(p):
        held = hold_selection(require_image())
        if held and held[1]:
            swap_document(copy_image(require_image()))
        try:
            return fn(p)
        finally:
            swap_document(give_selection(require_image(), held))
    return run


def _note_filters():
    """After some were removed: an image without any is copied and saved as GIMP does it."""
    img = require_image()
    if not any(l.get_filters() for l in all_layers(img)):
        STATE.filtered.pop(img.get_id(), None)


@op("gimp.filter.add", mutating=True)
@_keeps_selection
def filter_add(p):
    name = p["op"]
    _check_op(name)
    layer = find_layer(p["layer"])
    _check_editable(name)
    _check_not_emptying(name)
    values = _values(name, p.get("props"))
    flt = _new_filter(layer, name, _free_name(layer, p.get("name") or Gegl.Operation.get_key(name, "title") or name))
    try:
        _configure(flt, values, 100.0 if p.get("opacity") is None else p["opacity"], p.get("mode") or "normal")
        flt.set_visible(p.get("visible") is not False)
        layer.append_filter(flt)
        note_filtered(require_image(), not Gimp.Selection.is_empty(require_image()))
    except Exception:
        if flt.is_valid():
            flt.delete()
        raise
    if p.get("position"):
        _reorder(layer, flt, int(p["position"]))
    return _where(layer, flt)


@op("gimp.filter.stack", mutating=False)
def filter_stack(p):
    layer = find_layer(p["layer"])
    return {"layer": layer.get_name(), "filters": [_filter_out(f) for f in layer.get_filters()]}


@op("gimp.filter.set", mutating=True)
def filter_set(p):
    layer = find_layer(p["layer"])
    flt = _find_filter(layer, p["filter"])
    _configure(flt, _values(flt.get_operation_name(), p.get("props")), p.get("opacity"), p.get("mode"))
    if p.get("visible") is not None:
        flt.set_visible(bool(p["visible"]))
    flt.update()
    return _where(layer, flt)


@op("gimp.filter.move", mutating=True)
@_keeps_selection
def filter_move(p):
    layer = find_layer(p["layer"])
    flt = _reorder(layer, _find_filter(layer, p["filter"]), int(p["position"]))
    return _where(layer, flt)


@op("gimp.filter.delete", mutating=True)
def filter_delete(p):
    layer = find_layer(p["layer"])
    flt = _find_filter(layer, p["filter"])
    name = flt.get_name()
    flt.delete()
    _note_filters()
    return {"layer": layer.get_name(), "deleted": name}


@op("gimp.filter.merge", mutating=True)
def filter_merge(p):
    layer = find_layer(p["layer"])
    if layer.is_group():
        raise OpError("VALIDATION_ERROR", f"'{layer.get_name()}' is a layer group, which has no pixels to merge its filters into",
                      {"fix": "merge the group into one layer: gimp.pdb.run {procedure: 'gimp-group-layer-merge', "
                              "args: {group_layer: <name>}}"})
    merged = [f.get_name() for f in layer.get_filters() if f.get_visible()]
    if not merged:
        raise OpError("INVALID_STATE", f"layer '{layer.get_name()}' has no visible filter to merge",
                      {"filters": [f.get_name() for f in layer.get_filters()]})
    before = _bounds(layer)
    held = hold_selection(require_image())
    layer.merge_filters()
    after = _bounds(layer)
    out = dict(after, layer=layer.get_name(), merged=merged, kept=[f.get_name() for f in layer.get_filters()],
               resized=after != before)
    swap_document(give_selection(require_image(), held))
    _note_filters()
    return out


# ---- order. GIMP can only put a new filter on top, so the ones that belong above are made again.

def _reorder(layer, flt, position):
    """Move `flt` to `position` (0 = top); returns the filter there, which may be a new one."""
    now = list(reversed(layer.get_filters()))   # bottom first, as they apply
    ids = [f.get_id() for f in now]
    at = ids.index(flt.get_id())
    wanted = now[:at] + now[at + 1:]
    wanted.insert(max(0, len(wanted) - max(0, position)), flt)
    # What already lies in the wanted order from the bottom up stays.
    keep, seen = 0, -1
    for f in wanted:
        i = ids.index(f.get_id())
        if i < seen:
            break
        keep, seen = keep + 1, i
    again = wanted[keep:]
    if not again:
        return flt
    areas = _areas(layer, "Y float")
    moved = [f.get_id() for f in again]
    made = _again(layer, again, [areas[ids.index(f.get_id())] for f in again], "Y float")
    return made[moved.index(flt.get_id())] if flt.get_id() in moved else flt


def _again(layer, filters, areas, fmt):
    """Make `filters` (bottom first) again on top of the layer, each within its area, in place of the old ones."""
    img = layer.get_image()
    selected = img.get_selected_layers()
    saved = None if Gimp.Selection.is_empty(img) else Gimp.Selection.save(img)
    made = []
    try:
        for old, area in zip(filters, areas):
            _select(img, area, fmt)
            name = old.get_operation_name()
            new = _new_filter(layer, name, old.get_name())
            source, target = old.get_config(), new.get_config()
            for prop in _config_names(name, source):
                target.set_property(prop, source.get_property(prop))
            new.set_opacity(old.get_opacity())
            new.set_blend_mode(old.get_blend_mode())
            new.set_visible(old.get_visible())
            layer.append_filter(new)
            made.append(new)
    finally:
        Gimp.Selection.none(img)
        if saved is not None:
            img.select_item(Gimp.ChannelOps.REPLACE, saved)
            img.remove_channel(saved)
        img.set_selected_layers(selected)
    for old in filters:
        old.delete()
    return made


def _select(img, area, fmt):
    Gimp.Selection.none(img)
    if area is None:
        return
    w, h = img.get_width(), img.get_height()
    channel = Gimp.Channel.new(img, "area", w, h, 100, Gegl.Color.new("black"))
    img.insert_channel(channel, None, 0)
    try:
        buf = channel.get_buffer()
        buf.set(Gegl.Rectangle.new(0, 0, w, h), fmt, area)
        buf.flush()
        channel.update(0, 0, w, h)
        img.select_item(Gimp.ChannelOps.REPLACE, channel)
    finally:
        img.remove_channel(channel)


# In an 8-bit image GIMP reads the partly selected edge of a filter's area as linear when the image was made here and as
# sRGB when it came from an XCF file, so a soft edge would look different after the first save. sumi keeps all of
# them linear: it converts those of a file on opening it, and writes them so that GIMP, too, shows what was saved.

def from_file(img):
    """The image to go on with in place of `img`, just loaded from an XCF file."""
    if not any(l.get_filters() for l in all_layers(img)):
        return img
    note_filtered(img, False)
    held = hold_selection(img)
    made = _converted(img, "Y float", "Y' float")   # only a copy makes linear areas again
    img.delete()
    copy = copy_image(made)
    made.delete()
    return give_selection(copy, held)


def for_file(img):
    """`img`, or a copy to delete after saving it: what to write to an XCF file."""
    if not STATE.filtered.get(img.get_id()):
        return img
    return give_selection(_converted(img, "Y' float", "Y float"), hold_selection(img))


def _converted(img, read, write):
    copy = img.duplicate()
    copy.undo_disable()
    note_filtered(copy, STATE.filtered[img.get_id()])
    try:
        _convert_areas(copy, read, write)
    except Exception:
        copy.delete()
        raise
    return copy


def _convert_areas(img, read, write):
    for layer in all_layers(img):
        live = list(reversed(layer.get_filters()))
        if not live:
            continue
        try:
            areas = _areas(layer, read)
        except OpError as e:
            if e.code != "INVALID_STATE":
                raise
            continue   # options only GIMP's window sets: left as GIMP has them
        if any(a is not None for a in areas):
            note_filtered(img, True)
            if img.get_precision() == Gimp.Precision.U8_NON_LINEAR:
                _again(layer, live, areas, write)


# When a canvas is resized, GIMP sets the size some patterns are drawn for (plasma, sinus, spiral) to that of their layer.

def _sized_filters(img):
    for at, layer in enumerate(all_layers(img) if img.get_id() in STATE.filtered else ()):
        for n, flt in enumerate(layer.get_filters()):
            names = [k for k in ("width", "height") if k in _props(flt.get_operation_name())]
            if names:
                yield at, n, flt, names


def pattern_sizes(img):
    """What set_pattern_sizes puts back after a resize."""
    return {(at, n): {k: flt.get_config().get_property(k) for k in names} for at, n, flt, names in _sized_filters(img)}


def set_pattern_sizes(img, sizes):
    for at, n, flt, names in _sized_filters(img):
        cfg = flt.get_config()
        for k in names:
            cfg.set_property(k, sizes[at, n][k])
        flt.update()


# XCF properties of a filter that only GIMP's window sets: composite mode, composite space, blend space, clipping.
_WINDOW_ONLY = (35, 36, 37, 46)


def _areas(layer, fmt):
    """The selection each filter of `layer` was made with, bottom first: bytes (`fmt`) of a canvas-sized mask, or None
    for all of it. GIMP has no call for that; an XCF file holds it as a channel per filter, which GIMP loads as a
    channel of the image once the image's channel list points at it."""
    img = layer.get_image()
    w, h = img.get_width(), img.get_height()
    name = layer.get_name()
    made = [f.get_name() for f in layer.get_filters()]
    path = Gimp.temp_file("xcf").get_path()
    images = []
    try:
        dup = img.duplicate()
        images.append(dup)
        dup.undo_disable()
        Gimp.Selection.none(dup)
        for c in dup.get_channels():
            dup.remove_channel(c)
        copy = next(l for l in all_layers(dup) if l.get_name() == name)
        dup.reorder_item(copy, None, 0)
        for other in list(dup.get_layers())[1:] + (list(copy.get_children()) if copy.is_group() else []):
            dup.remove_layer(other)
        if not copy.is_group():   # the pixels only make the file large
            buf = copy.get_buffer()
            buf.set_color(Gegl.Rectangle.new(0, 0, copy.get_width(), copy.get_height()), Gegl.Color.new("black"))
            buf.flush()
        # A filter as sumi makes them, to compare the others with.
        copy.append_filter(Gimp.DrawableFilter.new(copy, "gegl:invert-linear", "plain"))
        for i in range(len(made)):
            dup.insert_channel(Gimp.Channel.new(dup, f"area {i}", w, h, 100, Gegl.Color.new("black")), None, 0)
        if not Gimp.file_save(Gimp.RunMode.NONINTERACTIVE, dup, gfile(path), None):
            raise OpError("HOST_ERROR", "GIMP could not write the filters to move them")
        with open(path, "r+b") as f:
            slots, effects = _xcf_filters(f)
            plain, rest = effects[0], effects[1:]
            if len(rest) != len(made) or len(slots) != len(made):
                raise OpError("HOST_ERROR", "GIMP wrote the filters of this layer in a way sumi cannot read")
            for title, e in zip(made, rest):
                if e["window"] != plain["window"]:
                    raise OpError("INVALID_STATE", f"filter '{title}' has blending or clipping options that only GIMP's window can set, "
                                                   "so sumi cannot move it, or one below it, without losing them",
                                  {"filter": title, "fix": "reorder the filters in GIMP, or delete this one and add it again"})
            for at, e in zip(slots, rest):
                f.seek(at)
                f.write(e["mask"])
        loaded = Gimp.file_load(Gimp.RunMode.NONINTERACTIVE, gfile(path))
        images.append(loaded)
        out = []
        for c in loaded.get_channels():
            _ok, _mean, _std, _median, _pixels, count, _percentile = c.histogram(Gimp.HistogramChannel.VALUE, 0.0, 0.998)
            out.append(bytes(c.get_buffer().get(Gegl.Rectangle.new(0, 0, w, h), 1.0, fmt, Gegl.AbyssPolicy.NONE))
                       if count else None)
        return list(reversed(out))
    finally:
        for i in images:
            i.delete()
        if os.path.exists(path):
            os.remove(path)


def _xcf_filters(f):
    """(file offsets of the image's channel pointers, filters of the first layer top first) of an XCF file."""
    f.seek(9)
    version = int(f.read(4)[1:])
    size = 8 if version >= 11 else 4

    def u32():
        return struct.unpack(">I", f.read(4))[0]

    def pointers():
        out = []
        while True:
            at, raw = f.tell(), f.read(size)
            if not any(raw):
                return out
            out.append((at, raw))

    def text():
        f.seek(u32(), 1)

    def props():
        out = {}
        while True:
            kind, length = u32(), u32()
            if kind == 0:
                return out
            out[kind] = f.read(length)

    f.seek(26 if version < 4 else 30)
    props()
    layers, channels = pointers(), pointers()
    f.seek(int.from_bytes(layers[0][1], "big") + 12)
    text()
    props()
    f.seek(2 * size, 1)
    filters = []
    for _at, raw in pointers():
        back = f.tell()
        f.seek(int.from_bytes(raw, "big"))
        for _ in range(4):   # name, icon, operation, its version
            text()
        found = props()
        filters.append({"window": [found.get(k) for k in _WINDOW_ONLY], "mask": f.read(size)})
        f.seek(back)
    return [at for at, _raw in channels], filters

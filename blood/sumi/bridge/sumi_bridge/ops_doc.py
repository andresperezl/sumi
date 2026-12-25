"""Internal document ops: _ping, _doc.* and _snapshot.*."""

import hashlib

from . import ops_live
from .ops_text import keep_lost_text, shown_layers, text_warnings
from .util import (KEPT_LIMIT, STATE, Gegl, Gimp, OpError, all_layers, canvas_cost, changed_bytes, check_image_file, color, copy_image,
                   doc_info, document_bytes, enum_value, gfile, group_bytes, keep_canvas, note_filtered, op, require_image,
                   require_layers, require_room, set_image, upright)
from .whole import is_whole


@op("_ping", mutating=False)
def ping(p):
    return {"gimp_version": Gimp.version()}


@op("_doc.new", mutating=True)
def doc_new(p):
    w, h = int(p["width"]), int(p["height"])
    mode = p.get("mode") or "rgb"
    base = enum_value(Gimp.ImageBaseType, mode, "mode")
    require_room(w, h, "session.new", total=w * h * 4)
    img = Gimp.Image.new(w, h, base)
    res = float(p.get("resolution") or 72)
    img.set_resolution(res, res)
    bg = p.get("background") or "white"
    transparent = bg.strip().lower() in ("transparent", "none")
    if base == Gimp.ImageBaseType.GRAY:
        itype = Gimp.ImageType.GRAYA_IMAGE if transparent else Gimp.ImageType.GRAY_IMAGE
    else:
        itype = Gimp.ImageType.RGBA_IMAGE if transparent else Gimp.ImageType.RGB_IMAGE
    layer = Gimp.Layer.new(img, "Background", w, h, itype, 100, Gimp.LayerMode.NORMAL)
    img.insert_layer(layer, None, 0)
    if transparent:
        layer.edit_fill(Gimp.FillType.TRANSPARENT)
    else:
        Gimp.context_set_foreground(color(bg))
        layer.edit_fill(Gimp.FillType.FOREGROUND)
    img.clean_all()
    set_image(img, None)
    return doc_info()


@op("_doc.info", mutating=False)
def doc_info_op(p):
    return doc_info()


@op("_snapshot.take", mutating=False)
def snapshot_take(p):
    img = require_image()
    sid = int(p["id"])
    snapshot_drop(p)
    _shelve(sid, copy_image(img), img)
    STATE.snapshot_revs[sid] = STATE.rev
    STATE.changed = {}
    return {}


def _shelve(sid, snap, img):
    snap.undo_disable()
    STATE.snapshots[sid] = snap
    # When idle GIMP renders every image it holds, a full canvas of pixels per snapshot. On a 1x1
    # canvas there is nothing to render; layers are not cropped. Selection, channels and guides
    # would be, so a document that has any keeps its canvas. Shrinking takes time that grows with the
    # square of the layer count, so where that costs more than the canvas the canvas is kept, and weighed.
    if keep_canvas(img) and sum(STATE.snapshot_kept.values()) + canvas_cost(img) <= KEPT_LIMIT:
        STATE.snapshot_kept[sid] = canvas_cost(img)
    elif (Gimp.Selection.is_empty(img) and not img.get_channels() and not img.find_next_guide(0)
            and not img.find_next_sample_point(0)):
        STATE.snapshot_canvas[sid] = (img.get_width(), img.get_height())
        STATE.snapshot_sizes[sid] = ops_live.pattern_sizes(snap)
        snap.resize(1, 1, 0, 0)


@op("_doc.weight", mutating=False)
def doc_weight(p):
    img = require_image()
    kept = canvas_cost(img) if keep_canvas(img) else 0
    return {"undo_bytes": changed_bytes() + group_bytes(img) + kept, "document_bytes": document_bytes(),
            "width": img.get_width(), "height": img.get_height(), "layers": len(all_layers(img))}


@op("_snapshot.restore", mutating=True)
def snapshot_restore(p):
    set_image(unshelved(int(p["id"])), keep_path=True)
    STATE.rev = STATE.snapshot_revs.get(int(p["id"]))
    return doc_info()


@op("_doc.holds", mutating=False)
def doc_holds(p):
    STATE.rev = p["rev"]
    return {}


def unshelved(sid):
    snap = STATE.snapshots.get(sid)
    if snap is None or not snap.is_valid():
        raise OpError("NOT_FOUND", f"snapshot {sid} does not exist")
    img = copy_image(snap)
    if sid in STATE.snapshot_canvas:
        img.undo_disable()
        img.resize(*STATE.snapshot_canvas[sid], 0, 0)
        ops_live.set_pattern_sizes(img, STATE.snapshot_sizes[sid])
    return img


@op("_snapshot.write", mutating=False)
def snapshot_write(p):
    img = unshelved(int(p["id"]))
    out = img
    try:
        out = ops_live.for_file(img)
        if not Gimp.file_save(Gimp.RunMode.NONINTERACTIVE, out, gfile(p["path"]), None):
            raise OpError("HOST_ERROR", f"GIMP could not write '{p['path']}'")
    finally:
        if out is not img:
            out.delete()
        img.delete()
    return {}


@op("_snapshot.load", mutating=False)
def snapshot_load(p):
    img = Gimp.file_load(Gimp.RunMode.NONINTERACTIVE, gfile(p["path"]))
    if img is None:
        raise OpError("HOST_ERROR", f"GIMP could not open '{p['path']}'")
    img = ops_live.from_file(img)
    snapshot_drop(p)
    _shelve(int(p["id"]), img, img)
    return {}


@op("_snapshot.drop", mutating=False)
def snapshot_drop(p):
    sid = int(p["id"])
    snap = STATE.snapshots.pop(sid, None)
    STATE.snapshot_canvas.pop(sid, None)
    STATE.snapshot_sizes.pop(sid, None)
    STATE.snapshot_kept.pop(sid, None)
    STATE.snapshot_revs.pop(sid, None)
    if snap is not None and snap.is_valid():
        snap.delete()
    return {}


# ---- Debug ops: let tests observe state without the ops of other modules.

def _guides(img):
    out, g = [], img.find_next_guide(0)
    while g:
        out.append((img.get_guide_orientation(g) == Gimp.OrientationType.HORIZONTAL, img.get_guide_position(g)))
        g = img.find_next_guide(g)
    return out


def _sample_points(img):
    out, s = [], img.find_next_sample_point(0)
    while s:
        res = img.get_sample_point_position(s)
        out.append((res[0], res[1]) if len(res) == 2 else (res[1], res[2]))
        s = img.find_next_sample_point(s)
    return out


@op("_debug.state", mutating=False)
def debug_state(p):
    """Everything a restored snapshot must bring back, pixels as digests."""
    img = require_image()

    def digest(d, fmt="R'G'B'A float"):   # float, so 16-bit differences show
        rect = Gegl.Rectangle.new(0, 0, d.get_width(), d.get_height())
        return hashlib.md5(bytes(d.get_buffer().get(rect, 1.0, fmt, Gegl.AbyssPolicy.NONE))).hexdigest()

    layers = []
    for l in all_layers(img):
        parent, mask = l.get_parent(), l.get_mask()
        layers.append([l.get_name(), parent and parent.get_name(), l.get_offsets()[1:], l.get_width(), l.get_height(),
                       l.get_visible(), l.get_opacity(), int(l.get_mode()), l.get_lock_position(),
                       l.get_lock_visibility(), l.is_text_layer(), digest(l),
                       mask and [digest(mask, "Y float"), l.get_apply_mask(), l.get_show_mask(), l.get_edit_mask()],
                       [f.get_name() for f in l.get_filters()]])
    dup = copy_image(img)
    try:
        flat = dup.merge_visible_layers(Gimp.MergeType.CLIP_TO_IMAGE)
        composite = digest(flat)
    finally:
        dup.delete()
    return {"size": [img.get_width(), img.get_height()], "layers": layers, "composite": composite,
            "selection": digest(img.get_selection(), "Y float"),
            "channels": [[c.get_name(), c.get_opacity(), c.get_visible(), digest(c, "Y float")] for c in img.get_channels()],
            "guides": _guides(img), "points": _sample_points(img),
            "selected": [l.get_name() for l in img.get_selected_layers()]}


@op("_debug.decorate", mutating=True)
def debug_decorate(p):
    """What no command makes but an opened file can hold: a saved channel and live filters."""
    img = require_image()
    note_filtered(img, not Gimp.Selection.is_empty(img))
    Gimp.Selection.save(img)
    for name in p["filtered"]:
        layer = next(l for l in all_layers(img) if l.get_name() == name)
        layer.append_filter(Gimp.DrawableFilter.new(layer, "gegl:gaussian-blur", "soft"))
    return {}


@op("_debug.layers", mutating=False)
def debug_layers(p):
    from .util import all_layers
    require_image()
    out = []
    for l in all_layers():
        ok, x, y = l.get_offsets()
        parent = l.get_parent()
        out.append({
            "name": l.get_name(),
            "kind": "group" if l.is_group() else ("text" if isinstance(l, Gimp.TextLayer) else "layer"),
            "parent": parent.get_name() if parent else None,
            "x": x, "y": y, "width": l.get_width(), "height": l.get_height(),
            "opacity": l.get_opacity(), "mode": l.get_mode().value_nick.replace("-", "_"),
            "visible": l.get_visible(), "has_alpha": l.has_alpha(), "has_mask": l.get_mask() is not None,
        })
    return {"layers": out, "paths": [x.get_name() for x in STATE.image.get_paths()]}


@op("_debug.pixel", mutating=False)
def debug_pixel(p):
    """{x, y, layer?} -> {rgba: [r,g,b,a]} 0-255; layer omitted = visible composite."""
    from .util import find_layer
    img = require_image()
    x, y = int(p["x"]), int(p["y"])
    if p.get("layer"):
        d = find_layer(p["layer"])
        ok, ox, oy = d.get_offsets()
        x, y = x - ox, y - oy
        buf = d.get_buffer()
    else:
        dup = copy_image(img)
        d = dup.merge_visible_layers(Gimp.MergeType.CLIP_TO_IMAGE)
        ok, ox, oy = d.get_offsets()
        x, y = x - ox, y - oy
        buf = d.get_buffer()
    px = buf.get(Gegl.Rectangle.new(x, y, 1, 1), 1.0, "R'G'B'A u8", Gegl.AbyssPolicy.NONE)
    if not p.get("layer"):
        dup.delete()
    return {"rgba": list(px)}


@op("_debug.sleep", mutating=False)
def debug_sleep(p):
    import time
    time.sleep(float(p.get("ms", 0)) / 1000.0)
    return {}


# ---- open / save / export / preview / inspect

import os
import re
import struct
import zlib


def _ext_format(path):
    low = path.lower()
    if low.endswith(".xcf.gz"):
        return "xcf.gz"
    return low.rsplit(".", 1)[-1] if "." in os.path.basename(low) else ""


def require_whole(path, fmt):
    if not is_whole(path, fmt):
        raise OpError("HOST_ERROR", f"GIMP wrote only part of '{path}' and reported no error")


def _file_size(path):
    try:
        return os.path.getsize(path)
    except OSError:
        return 0


@op("_doc.open", mutating=True)
def doc_open(p):
    path = p["path"]
    if not os.path.exists(path):
        raise OpError("NOT_FOUND", f"file '{path}' does not exist")
    if os.path.isdir(path):
        raise OpError("HOST_ERROR", f"'{path}' is a directory, not an image")
    warnings = check_image_file(path)
    if p.get("strict") and warnings:
        raise OpError("VALIDATION_ERROR", warnings[0]["message"],
                      {"warning": warnings[0]["code"], "fix": "get the file again, or open without strict"})
    try:
        # `drawn`: the same SVG with the values of its variables, see drawn_svg in gimp.blood.
        img = Gimp.file_load(Gimp.RunMode.NONINTERACTIVE, gfile(p.get("drawn") or path))
    except Exception as e:
        raise OpError("HOST_ERROR", f"GIMP could not open '{path}': {e}", {"host_message": str(e)})
    if img is None:
        why = Gimp.get_pdb().get_last_error() or "GIMP gave no reason"
        raise OpError("HOST_ERROR", f"GIMP could not open '{path}': {why}", {"host_message": why})
    try:
        require_room(img.get_width(), img.get_height(), os.path.basename(path), total=document_bytes(img))
        warnings += upright(img, path) + (p.get("drawn_warnings") or [])
        if _ext_format(path) in ("xcf", "xcf.gz"):
            img = ops_live.from_file(img)
    except OpError:
        img.delete()
        raise
    img.clean_all()
    set_image(img, path)
    return dict(doc_info(), warnings=warnings)


@op("_doc.save", mutating=False)
def doc_save(p):
    img = require_image()
    path = p["path"]
    fmt = _ext_format(path)
    if fmt not in ("xcf", "xcf.gz"):
        raise OpError("VALIDATION_ERROR",
                      f"session.save writes .xcf or .xcf.gz only, not '.{fmt}'; use doc.export for other formats")
    out = ops_live.for_file(img)
    try:
        ok = Gimp.file_save(Gimp.RunMode.NONINTERACTIVE, out, gfile(path), None)
    except Exception as e:
        raise OpError("HOST_ERROR", f"GIMP could not save '{path}': {e}", {"host_message": str(e)})
    finally:
        if out is not img:
            out.delete()
    if not ok:
        raise OpError("HOST_ERROR", f"GIMP could not save '{path}'")
    img.clean_all()
    STATE.path = path
    return {"path": path, "bytes": _file_size(path)}


_EXPORT_PROCS = {
    "png": "file-png-export", "jpg": "file-jpeg-export", "webp": "file-webp-export",
    "tif": "file-tiff-export", "bmp": "file-bmp-export", "gif": "file-gif-export",
}
_EXT_FORMATS = {"jpeg": "jpg", "tiff": "tif"}


def _named(img, name):
    layer = next((l for l in all_layers(img) if l.get_name() == name), None)
    if layer is None:
        raise OpError("NOT_FOUND", f"layer '{name}' does not exist", {"layers": [l.get_name() for l in all_layers(img)][:100]})
    return layer


def _isolate(img, name):
    """Leave only layer `name` in img, as it looks on its own: visible, blend mode normal."""
    layer = _named(img, name)
    img.reorder_item(layer, None, 0)
    for other in list(img.get_layers())[1:]:
        img.remove_layer(other)
    layer.set_visible(True)
    layer.set_mode(Gimp.LayerMode.NORMAL)


def _is_frame(layer, w, h):
    """Whether merging the layer onto an empty canvas would give the layer back."""
    return (not layer.is_group() and layer.has_alpha() and layer.get_mask() is None and not layer.get_filters()
            and layer.get_mode() == Gimp.LayerMode.NORMAL and layer.get_opacity() == 100.0
            and layer.get_offsets()[1:] == (0, 0) and (layer.get_width(), layer.get_height()) == (w, h))


def _bounds_on_canvas(img, layer):
    """x, y, width, height of the layer where it shows on the canvas."""
    _ok, lx, ly = layer.get_offsets()
    x0, y0 = max(0, lx), max(0, ly)
    x1, y1 = min(img.get_width(), lx + layer.get_width()), min(img.get_height(), ly + layer.get_height())
    if x1 <= x0 or y1 <= y0:
        raise OpError("VALIDATION_ERROR", f"layer '{layer.get_name()}' lies outside the canvas, so there is nothing to export",
                      {"fix": "move it onto the canvas with gimp.layer.set {x, y}"})
    return x0, y0, x1 - x0, y1 - y0


def _target_size(opts, current):
    """(width, height) to scale the export to, or None. One of them keeps the aspect ratio."""
    w, h = opts.get("width"), opts.get("height")
    if w is None and h is None:
        return None
    for name, v in (("width", w), ("height", h)):
        if v is not None and (not isinstance(v, (int, float)) or isinstance(v, bool) or v < 1 or v != int(v)):
            raise OpError("VALIDATION_ERROR", f"{name} must be a whole number of pixels, at least 1")
    cw, ch = current
    w = int(w) if w is not None else max(1, round(cw * int(h) / ch))
    h = int(h) if h is not None else max(1, round(ch * w / cw))
    return (w, h) if (w, h) != (cw, ch) else None


def _animation_copy(img, gif):
    """Duplicate of img with each visible top-level layer composited into its own canvas-sized frame."""
    w, h = img.get_width(), img.get_height()
    frames = sum(1 for l in img.get_layers() if l.get_visible())
    if not frames:
        raise OpError("INVALID_STATE", "there is no visible layer to make a frame of",
                      {"fix": "show the frame layers with gimp.layer.set {visible: true}"})
    require_room(w, h, "doc.export animate", total=document_bytes(img) + frames * w * h * 4)
    dup = copy_image(img)
    dup.undo_disable()
    try:
        keep_lost_text(dup)
        for layer in list(dup.get_layers()):
            if not layer.get_visible():
                dup.remove_layer(layer)
        gray = dup.get_base_type() == Gimp.ImageBaseType.GRAY
        for pos, layer in enumerate(list(dup.get_layers())):
            # A merge converts every pixel to linear light and back: seconds per export when reproducible.
            # GIF only: a merge also drops colour hidden under transparent pixels, which WebP would store.
            if gif and dup.get_base_type() != Gimp.ImageBaseType.INDEXED and _is_frame(layer, w, h):
                continue
            if layer.is_group():
                layer = layer.merge()
            if dup.get_base_type() == Gimp.ImageBaseType.INDEXED:
                dup.convert_rgb()
                layer = dup.get_layers()[pos]
            base = Gimp.Layer.new(dup, "frame", w, h, Gimp.ImageType.GRAYA_IMAGE if gray else Gimp.ImageType.RGBA_IMAGE,
                                  100, Gimp.LayerMode.NORMAL)
            dup.insert_layer(base, None, pos + 1)
            dup.merge_down(layer, Gimp.MergeType.CLIP_TO_IMAGE)
    except Exception:
        dup.delete()
        raise
    return dup


def _animation_settings(fmt, delay_ms, loop):
    if fmt == "gif":
        # "replace": a transparent area must not show the frame before.
        return {"as-animation": True, "loop": loop, "default-delay": delay_ms, "force-delay": True,
                "default-dispose": "replace", "force-dispose": True}
    return {"animation": True, "animation-loop": loop, "default-delay": delay_ms, "force-delay": True}


def wants_profile(img):
    profile = img.get_color_profile()
    if profile is None:
        return False
    return not profile.is_equal(_srgb_like(img))


# Tags that describe the source file's pixels, not the exported ones. Orientation goes because the
# pixels were turned upright on load, so what was previewed is what is written.
_STALE_TAGS = re.compile(
    r"^(Exif\.Thumbnail\.|Exif\.Image\.(ImageWidth|ImageLength|BitsPerSample|Orientation|Compression|PhotometricInterpretation"
    r"|StripOffsets|StripByteCounts|RowsPerStrip|SamplesPerPixel|PlanarConfiguration|InterColorProfile|XMLPacket|IPTCNAA)$"
    r"|Exif\.Photo\.Pixel[XY]Dimension$|Xmp\.tiff\.(Orientation|ImageWidth|ImageLength)$|Xmp\.exif\.Pixel[XY]Dimension$)")


# Where a picture was taken, as coordinates or as words.
_LOCATION_TAGS = re.compile(
    r"GPS|^Iptc\.Application2\.(City|SubLocation|ProvinceState|CountryCode|CountryName|LocationCode|LocationName)$"
    r"|^Xmp\.photoshop\.(City|State|Country)$|^Xmp\.iptc\.(Location|CountryCode)$|^Xmp\.iptcExt\.Location", re.I)
_CREDIT_TAGS = {"copyright": ("Exif.Image.Copyright", "Xmp.dc.rights", "Iptc.Application2.Copyright"),
                "creator": ("Exif.Image.Artist", "Xmp.dc.creator", "Iptc.Application2.Byline")}


def _metadata_tags(md):
    return list(md.get_exif_tags()) + list(md.get_xmp_tags()) + list(md.get_iptc_tags())


def _write_metadata(img, path, opts):
    """Add the document's own tags, or only the credit given in opts, to an exported file. GIMP's
    include-exif/xmp options are not used: they stamp the current time and random ids, so the same
    document would export differently."""
    source = img.get_metadata() if opts.get("metadata") else None
    md = Gimp.Metadata.deserialize(source.serialize()) if source is not None else Gimp.Metadata.new()
    tags = _metadata_tags(md)
    # One structured entry (edit history, derived-from) makes exiv2 refuse all of the XMP.
    nested = {re.split(r"[\[/]", t)[0] for t in tags if t.startswith("Xmp.") and re.search(r"[\[/]", t)}
    location = []
    for tag in tags:
        if tag.startswith("Xmp.") and re.split(r"[\[/]", tag)[0] in nested or _STALE_TAGS.match(tag):
            md.clear_tag(tag)
        elif _LOCATION_TAGS.search(tag) and not opts.get("keep_location"):
            md.clear_tag(tag)
            location.append(tag)
    for key, names in _CREDIT_TAGS.items():
        if opts.get(key):
            for name in names:
                md.clear_tag(name)
                md.set_tag_string(name, opts[key])
    wanted = set(_metadata_tags(md))
    md.save_file(path)
    out = {"location": "removed" if location else "kept" if any(map(_LOCATION_TAGS.search, wanted)) else "none"}
    if path.lower().endswith(".webp"):
        wanted = {t for t in wanted if not t.startswith("Iptc.")}
    written = set(_metadata_tags(Gimp.Metadata.load_from_file(gfile(path))))
    # Camera makers' own blocks are copied whole and may be read back under other names.
    lost = sorted(t for t in wanted - written if re.match(r"(Xmp|Iptc|Exif\.(Image|Photo|GPSInfo))\.", t))
    if lost:
        out["warnings"] = [{"code": "metadata_lost", "ids": lost[:20],
                            "message": f"{len(lost)} metadata field(s) could not be written to this file"}]
    return out


def _srgb_like(img):
    return (Gimp.ColorProfile.new_d65_gray_srgb_trc() if img.get_base_type() == Gimp.ImageBaseType.GRAY
            else Gimp.ColorProfile.new_rgb_srgb())


def to_srgb(img):
    """Convert the pixels to sRGB (grey: its tone curve). An image without a profile already is."""
    if not wants_profile(img):
        return
    if img.get_base_type() == Gimp.ImageBaseType.INDEXED:   # GIMP would drop the profile and leave the palette
        img.convert_rgb()
    if not img.convert_color_profile(
            _srgb_like(img), Gimp.ColorRenderingIntent.RELATIVE_COLORIMETRIC, True):
        raise OpError("HOST_ERROR", "GIMP could not convert the image from its colour profile to sRGB")


def _drop_needless_alpha(img):
    """Merging adds an alpha channel; a file of an opaque picture should have none."""
    layer = img.get_layers()[0]
    _ok, x, y = layer.get_offsets()
    if not layer.has_alpha() or (x, y, layer.get_width(), layer.get_height()) != (0, 0, img.get_width(), img.get_height()):
        return
    Gimp.Selection.none(img)
    _ok, _mean, _std, _median, _pixels, count, _percentile = layer.histogram(Gimp.HistogramChannel.ALPHA, 0.0, 0.998)
    if count == 0:
        img.flatten()


def _flat_copy(img, background=None, keep_alpha=True, only=None):
    """Duplicate of img merged to a single layer; with keep_alpha False composited on background."""
    dup = copy_image(img)
    dup.undo_disable()
    if only is not None:
        _isolate(dup, only)
    if keep_alpha and background is None:
        dup.merge_visible_layers(Gimp.MergeType.CLIP_TO_IMAGE)
    else:
        Gimp.context_set_background(color(background or "white"))
        dup.flatten()
    return dup


def _blends_linear(layers):
    """Whether translucent pixels of these layers were shown blended in linear light, GIMP's default."""
    return any(l.get_composite_space() != Gimp.LayerColorSpace.RGB_PERCEPTUAL
               and l.get_mode() != Gimp.LayerMode.NORMAL_LEGACY for l in layers)


def _tag_linear(path):
    """Note in a PNG how its alpha has to be blended to look as in GIMP; inkscape.trace reads it."""
    with open(path, "rb") as f:
        data = f.read()
    body = b"tEXtsumi:alpha\0linear"
    chunk = struct.pack(">I", len(body) - 4) + body + struct.pack(">I", zlib.crc32(body))
    with open(path, "wb") as f:
        f.write(data[:33] + chunk + data[33:])


def _export_crop(img, opts):
    """(x, y, width, height) of the part to export, or None for the whole canvas."""
    if not opts.get("crop_to_layer"):
        return None
    if opts.get("layer") is None:
        raise OpError("VALIDATION_ERROR", "crop_to_layer needs layer: the layer or group to cut out",
                      {"fix": "pass layer, or leave crop_to_layer out to export the whole canvas"})
    return _bounds_on_canvas(img, _named(img, opts["layer"]))


@op("_doc.export_size", mutating=False)
def doc_export_size(p):
    """What `_doc.export` would write without a width and height."""
    img = require_image()
    require_layers(img)
    crop = _export_crop(img, p.get("options") or {})
    return dict(zip(("width", "height"), crop[2:] if crop else (img.get_width(), img.get_height())))


def _add_room(dup, width, height, x, y):
    """The canvas becomes width by height, transparent around the picture, which goes to x, y."""
    dup.resize(width, height, x, y)
    for layer in dup.get_layers():
        if not layer.has_alpha():
            layer.add_alpha()
        layer.resize_to_image_size()


def _put_on(dup, background):
    """Merge dup onto a colour, which may itself be translucent."""
    if dup.get_base_type() != Gimp.ImageBaseType.RGB:
        dup.convert_rgb()
    w, h = dup.get_width(), dup.get_height()
    below = Gimp.Layer.new(dup, "background", w, h, Gimp.ImageType.RGBA_IMAGE, 100, Gimp.LayerMode.NORMAL)
    dup.insert_layer(below, None, len(dup.get_layers()))
    buf = below.get_buffer()
    buf.set_color(Gegl.Rectangle.new(0, 0, w, h), color(background))
    buf.flush()
    below.update(0, 0, w, h)
    dup.merge_visible_layers(Gimp.MergeType.CLIP_TO_IMAGE)


@op("_doc.export", mutating=False)
def doc_export(p):
    img = require_image()
    path = p["path"]
    fmt = p.get("format") or _ext_format(path)
    fmt = _EXT_FORMATS.get(fmt, fmt)
    if fmt not in _EXPORT_PROCS:
        raise OpError("VALIDATION_ERROR",
                      f"gimp cannot export '{fmt}'; use one of: {', '.join(_EXPORT_PROCS)}")
    require_layers(img)
    opts = p.get("options") or {}
    quality = opts.get("quality", p.get("quality"))
    keep_alpha = fmt in ("png", "webp", "tif")
    colors = opts.get("colors")
    dither = Gimp.ConvertDitherType.FS if opts.get("dither") else Gimp.ConvertDitherType.NONE
    animate = bool(opts.get("animate"))
    if not animate and (opts.get("delay_ms") is not None or opts.get("loop") is not None):
        raise OpError("VALIDATION_ERROR", "delay_ms and loop need animate: true")
    if animate and opts.get("layer") is not None:
        raise OpError("VALIDATION_ERROR", "animate makes frames of all visible layers; it takes no 'layer'")
    background = opts.get("background")
    if animate and background is not None:
        raise OpError("VALIDATION_ERROR", "animate takes no 'background' in a GIMP session",
                      {"fix": "put a filled layer into every frame, or leave background out"})
    crop = _export_crop(img, opts)
    current = crop[2:] if crop else (img.get_width(), img.get_height())
    # Where the picture goes in a file of another shape; sumi works it out.
    fit = opts.get("fit")
    size = _target_size(opts, current)
    if fit:
        size = (fit["w"], fit["h"]) if (fit["w"], fit["h"]) != tuple(current) else None
    profile = wants_profile(img) and not opts.get("srgb")
    meta = {}
    dup = _animation_copy(img, fmt == "gif") if animate else _flat_copy(
        img, None, keep_alpha or bool(fit) or background is not None, opts.get("layer"))
    try:
        if crop:
            dup.crop(crop[2], crop[3], crop[0], crop[1])
        if size:
            require_room(size[0], size[1], "doc.export", total=document_bytes(dup) + size[0] * size[1] * 8)
            Gimp.context_set_interpolation(Gimp.InterpolationType.CUBIC)
            dup.scale(*size)
        if fit:
            require_room(opts["width"], opts["height"], "doc.export",
                         total=document_bytes(dup) + opts["width"] * opts["height"] * 8 * len(dup.get_layers()))
            _add_room(dup, opts["width"], opts["height"], fit["x"], fit["y"])
        if opts.get("srgb"):
            to_srgb(dup)
        if background is not None:
            _put_on(dup, background)
        if not keep_alpha and not animate and (fit or background is not None):
            Gimp.context_set_background(color("white"))
            dup.flatten()
        if keep_alpha and not animate:
            _drop_needless_alpha(dup)
        linear = fmt == "png" and any(l.has_alpha() for l in dup.get_layers()) and _blends_linear(
            [_named(img, opts["layer"])] if opts.get("layer") is not None else [l for l in all_layers(img) if l.get_visible()])
        if fmt == "gif" or colors is not None:
            if dup.get_base_type() != Gimp.ImageBaseType.RGB:
                dup.convert_rgb()
            dup.convert_indexed(dither, Gimp.ConvertPaletteType.GENERATE,
                                int(colors if colors is not None else 255), fmt == "gif", False, "")
        proc = Gimp.get_pdb().lookup_procedure(_EXPORT_PROCS[fmt])
        cfg = proc.create_config()
        cfg.set_property("image", dup)
        cfg.set_property("file", gfile(path))
        names = {pp.get_name() for pp in cfg.list_properties()}
        for name in ("include-thumbnail", "include-exif", "include-xmp", "include-iptc", "include-comment"):
            if name in names:
                cfg.set_property(name, False)
        if "include-color-profile" in names:
            cfg.set_property("include-color-profile", profile)
        if animate:
            delay = int(opts.get("delay_ms") or 100)
            for name, value in _animation_settings(fmt, delay, bool(opts.get("loop", True))).items():
                cfg.set_property(name, value)
        # Reproducible output: no timestamp chunk.
        if fmt == "png":
            cfg.set_property("time", False)
            if opts.get("compression") is not None:
                cfg.set_property("compression", int(opts["compression"]))
        if quality is not None and "quality" in names:
            q, spec = float(quality), cfg.find_property("quality")
            # JPEG counts 0-1, WebP 0-100.
            q = q / 100.0 if spec.maximum <= 1.0 else q
            cfg.set_property("quality", q if spec.value_type.name == "gdouble" else int(q))
        if opts.get("lossless"):
            cfg.set_property("lossless", True)
        if "run-mode" in names:
            cfg.set_property("run-mode", Gimp.RunMode.NONINTERACTIVE)
        res = proc.run(cfg)
        status = res.index(0)
        if status != Gimp.PDBStatusType.SUCCESS:
            raise OpError("HOST_ERROR", f"GIMP export to '{path}' failed: {status.value_nick}")
        w, h = dup.get_width(), dup.get_height()
        if any(opts.get(k) for k in ("metadata", "copyright", "creator")):
            meta = _write_metadata(img, path, opts)
        if linear:
            _tag_linear(path)
        require_whole(path, fmt)
    except OpError:
        raise
    except Exception as e:
        raise OpError("HOST_ERROR", f"GIMP could not export '{path}': {e}", {"host_message": str(e)})
    finally:
        dup.delete()
    cut = text_warnings(shown_layers(img, None if opts.get("layer") is None else _named(img, opts["layer"])))
    if cut:
        meta["warnings"] = cut + meta.get("warnings", [])
    return {"path": path, "bytes": _file_size(path), "width": w, "height": h, **meta}


def _write_pixbuf(pb, path):
    ok, data = pb.save_to_bufferv("png", [], [])
    if not ok:
        raise OpError("HOST_ERROR", "could not encode preview PNG")
    with open(path, "wb") as f:
        f.write(bytes(data))


def _fit(w, h, max_size):
    s = min(1.0, max_size / max(w, h))
    return max(1, round(w * s)), max(1, round(h * s))


@op("_doc.preview", mutating=False)
def doc_preview(p):
    shown = _preview(p)
    if not p.get("apart"):   # a watcher's picture shows no warnings
        shown["warnings"] = text_warnings(shown_layers(require_image()))
    return shown


def _preview(p):
    img = require_image()
    path = p["path"]
    max_size = int(p.get("max_size") or 1024)
    region = p.get("region")
    bg = p.get("background")
    iw, ih = img.get_width(), img.get_height()
    managed = wants_profile(img)
    # GIMP draws the thumbnail of an RGB or grey image in sRGB, of an indexed one in its palette's colours.
    indexed = img.get_base_type() == Gimp.ImageBaseType.INDEXED
    if not region and not bg and max_size <= 1024 and not (managed and indexed):
        tw, th = _fit(iw, ih, max_size)
        # Once drawn, an image keeps its composite up to date, which slows every later edit.
        dup = copy_image(img) if p.get("apart") else None
        try:
            pb = (dup or img).get_thumbnail(tw, th, Gimp.PixbufTransparency.KEEP_ALPHA)
        finally:
            if dup:
                dup.delete()
        if pb is not None:
            _write_pixbuf(pb, path)
            return {"path": path, "width": pb.get_width(), "height": pb.get_height()}
    dup = copy_image(img)
    try:
        if region:
            x0 = max(0, int(round(region["x"])))
            y0 = max(0, int(round(region["y"])))
            x1 = min(iw, int(round(region["x"] + region["width"])))
            y1 = min(ih, int(round(region["y"] + region["height"])))
            if x1 <= x0 or y1 <= y0:
                raise OpError("VALIDATION_ERROR", f"region is outside the {iw}x{ih} canvas")
            dup.crop(x1 - x0, y1 - y0, x0, y0)
        if bg:
            Gimp.context_set_background(color(bg))
            dup.flatten()
        else:
            dup.merge_visible_layers(Gimp.MergeType.CLIP_TO_IMAGE)
        w, h = _fit(dup.get_width(), dup.get_height(), max_size)
        if (w, h) != (dup.get_width(), dup.get_height()):
            Gimp.context_set_interpolation(Gimp.InterpolationType.CUBIC)
            dup.scale(w, h)
        if managed:
            to_srgb(dup)
        ok = Gimp.file_save(Gimp.RunMode.NONINTERACTIVE, dup, gfile(path), None)
        if not ok:
            raise OpError("HOST_ERROR", f"could not write preview '{path}'")
        return {"path": path, "width": dup.get_width(), "height": dup.get_height()}
    finally:
        dup.delete()


def _layer_node(layer, depth):
    ok, x, y = layer.get_offsets()
    is_group = layer.is_group()
    n = {
        "name": layer.get_name(),
        "kind": "group" if is_group else ("text" if isinstance(layer, Gimp.TextLayer) else "layer"),
        "visible": layer.get_visible(),
        "opacity": layer.get_opacity(),
        "mode": layer.get_mode().value_nick.replace("-", "_"),
        "x": x, "y": y, "width": layer.get_width(), "height": layer.get_height(),
        "has_mask": layer.get_mask() is not None,
        "has_alpha": layer.has_alpha(),
    }
    if n["kind"] == "text":
        n["text"] = layer.get_text()
    live = layer.get_filters()
    if live:
        n["filters"] = [{"name": f.get_name(), "op": f.get_operation_name(), "visible": f.get_visible()} for f in live]
    if is_group:
        kids = layer.get_children()
        if depth > 1:
            n["children"] = [_layer_node(c, depth - 1) for c in kids]
        else:
            n["child_count"] = len(kids)
    return n


@op("_doc.inspect", mutating=False)
def doc_inspect(p):
    img = require_image()
    depth = int(p.get("depth") if p.get("depth") is not None else 8)
    root = p.get("root")
    if root:
        from .util import find_layer
        g = find_layer(root)
        if not g.is_group():
            raise OpError("VALIDATION_ERROR", f"layer '{root}' is not a group")
        top = g.get_children()
    else:
        top = img.get_layers()
    res = img.get_resolution()
    sel = Gimp.Selection.bounds(img)
    non_empty = sel[1]
    return {
        "width": img.get_width(), "height": img.get_height(),
        "base_type": img.get_base_type().value_nick,
        "precision": img.get_precision().value_nick,
        "resolution": float(res[1]),
        "layers": [_layer_node(l, max(depth, 1)) for l in top] if depth >= 1 else [],
        "selection": {"empty": not non_empty, "bounds": list(sel[2:6]) if non_empty else None},
        "paths": [x.get_name() for x in img.get_paths()],
        "channels": [c.get_name() for c in img.get_channels()],
    }


_CALLS = {}
_COUNTED = ("is_group", "get_width", "get_height", "get_bpp", "get_mask", "has_alpha", "get_name", "get_offsets",
            "get_visible", "resize")


@op("_debug.calls", mutating=False)
def debug_calls(p):
    """Round trips about single items (and image resizes) since the last call, for scaling tests."""
    if not _CALLS:
        for cls in (Gimp.Item, Gimp.Drawable, Gimp.Layer, Gimp.GroupLayer, Gimp.TextLayer, Gimp.Image):
            for name in _COUNTED:
                if getattr(cls, name, None) is None:
                    continue
                owner = next(c for c in cls.__mro__ if name in vars(c))
                if (owner, name) not in _CALLS:
                    _CALLS[owner, name] = 0

                    def counted(*a, _f=vars(owner)[name], _key=(owner, name)):
                        _CALLS[_key] += 1
                        return _f(*a)
                    setattr(owner, name, counted)
    out = {"calls": sum(_CALLS.values()), "resizes": sum(n for (_, name), n in _CALLS.items() if name == "resize")}
    for key in _CALLS:
        _CALLS[key] = 0
    return out

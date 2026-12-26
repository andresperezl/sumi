"""A GIF or WebP, moving or still, from pictures sumi drew elsewhere; the open document has no part in it."""

import sys
from array import array
from collections import Counter

import gi

gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf  # noqa: E402

from .ops_doc import require_whole  # noqa: E402
from .util import Gegl, Gimp, OpError, color, gfile, op, require_room  # noqa: E402

_PROCS = {"gif": "file-gif-export", "webp": "file-webp-export"}


def _read_png(path, layer, flat, time):
    """GIMP's own loader starts a process for each file, some 90 ms. Adds to `flat` how long each large area's colour shows, and a pixel of it."""
    pb = GdkPixbuf.Pixbuf.new_from_file(path)
    if not pb.get_has_alpha():
        pb = pb.add_alpha(False, 0, 0, 0)
    w, h, raw = pb.get_width(), pb.get_height(), pb.get_pixels()
    layer.get_buffer().set(Gegl.Rectangle.new(0, 0, w, h), "R'G'B'A u8", raw)
    if flat is None:
        return
    pixels = array("I", raw)
    for value, n in Counter(pixels).items():
        rgba = value.to_bytes(4, sys.byteorder)
        if n * 100 >= w * h and rgba[3] == 255:
            shown, *at = flat.get(rgba) or (0, layer, *divmod(pixels.index(value), w)[::-1])
            flat[rgba] = (shown + n * time, *at)


def _keep_flat(img, flat):
    """GIMP averages similar colours into one of the palette; large areas get theirs back exactly, the longest shown first."""
    pal, taken = img.get_palette(), set()
    for rgba, (_, layer, x, y) in sorted(flat.items(), key=lambda f: -f[1][0]):
        i = layer.get_buffer().get(Gegl.Rectangle.new(x, y, 1, 1), 1.0, None, Gegl.AbyssPolicy.NONE)[0]
        if i not in taken:
            taken.add(i)
            pal.set_entry_color(i, color("#" + rgba[:3].hex()))
    img.set_palette(pal)


@op("_movie.write", mutating=False)
def movie_write(p):
    path, fmt, frames, w, h = p["path"], p["format"], p["frames"], int(p["width"]), int(p["height"])
    still = bool(p.get("still"))
    require_room(w, h, "a WebP" if still else f"an animation of {len(frames)} frames", total=len(frames) * w * h * 4)
    img = Gimp.Image.new(w, h, Gimp.ImageBaseType.RGB)
    img.undo_disable()
    flat = {} if fmt == "gif" else None
    try:
        for i, (file, ms) in enumerate(frames):
            # Both export procedures read a frame's time and disposal from its name.
            layer = Gimp.Layer.new(img, f"{i} ({int(ms)}ms) (replace)", w, h, Gimp.ImageType.RGBA_IMAGE, 100, Gimp.LayerMode.NORMAL)
            img.insert_layer(layer, None, 0)
            # What plays once rests on its last picture.
            _read_png(file, layer, flat, ms * (1 if p["loop"] or i + 1 < len(frames) else len(frames)))
        if fmt == "gif":
            dither = Gimp.ConvertDitherType.FS if p.get("dither") else Gimp.ConvertDitherType.NONE
            img.convert_indexed(dither, Gimp.ConvertPaletteType.GENERATE, int(p.get("colors") or 255), True, False, "")
            _keep_flat(img, flat)
        cfg = Gimp.get_pdb().lookup_procedure(_PROCS[fmt]).create_config()
        settings = {"image": img, "file": gfile(path), "run-mode": Gimp.RunMode.NONINTERACTIVE,
                    "include-thumbnail": False, "include-exif": False, "include-xmp": False, "include-iptc": False,
                    "include-comment": False, "include-color-profile": False}
        if fmt == "gif":
            settings.update({"as-animation": True, "loop": bool(p["loop"]), "default-dispose": "replace"})
        else:
            settings.update({"animation": not still, "animation-loop": bool(p["loop"]), "lossless": bool(p["lossless"]),
                             "minimize-size": bool(p["lossless"]) and not still})
            if p.get("quality") is not None:
                settings["quality"] = float(p["quality"])
        names = {pp.get_name() for pp in cfg.list_properties()}
        for name, value in settings.items():
            if name in names:
                cfg.set_property(name, value)
        status = Gimp.get_pdb().lookup_procedure(_PROCS[fmt]).run(cfg).index(0)
        if status != Gimp.PDBStatusType.SUCCESS:
            raise OpError("HOST_ERROR", f"GIMP export to '{path}' failed: {status.value_nick}")
        require_whole(path, fmt)
    finally:
        img.delete()
    return {}

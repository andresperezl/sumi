"""A GIF or WebP, moving or still, from pictures sumi drew elsewhere; the open document has no part in it."""

import gi

gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf  # noqa: E402

from .ops_doc import require_whole  # noqa: E402
from .util import Gegl, Gimp, OpError, gfile, op, require_room  # noqa: E402

_PROCS = {"gif": "file-gif-export", "webp": "file-webp-export"}


def _read_png(path, layer):
    """GIMP's own loader starts a process for each file, some 90 ms."""
    pb = GdkPixbuf.Pixbuf.new_from_file(path)
    w, h, n, stride, raw = pb.get_width(), pb.get_height(), pb.get_n_channels(), pb.get_rowstride(), pb.get_pixels()
    if stride != w * n:
        raw = b"".join(raw[y * stride:y * stride + w * n] for y in range(h))
    layer.get_buffer().set(Gegl.Rectangle.new(0, 0, w, h), "R'G'B'A u8" if n == 4 else "R'G'B' u8", raw)


@op("_movie.write", mutating=False)
def movie_write(p):
    path, fmt, frames, w, h = p["path"], p["format"], p["frames"], int(p["width"]), int(p["height"])
    still = bool(p.get("still"))
    require_room(w, h, "a WebP" if still else f"an animation of {len(frames)} frames", total=len(frames) * w * h * 4)
    img = Gimp.Image.new(w, h, Gimp.ImageBaseType.RGB)
    img.undo_disable()
    try:
        for i, (file, ms) in enumerate(frames):
            # Both export procedures read a frame's time and disposal from its name.
            layer = Gimp.Layer.new(img, f"{i} ({int(ms)}ms) (replace)", w, h, Gimp.ImageType.RGBA_IMAGE, 100, Gimp.LayerMode.NORMAL)
            img.insert_layer(layer, None, 0)
            _read_png(file, layer)
        if fmt == "gif":
            dither = Gimp.ConvertDitherType.FS if p.get("dither") else Gimp.ConvertDitherType.NONE
            img.convert_indexed(dither, Gimp.ConvertPaletteType.GENERATE, int(p.get("colors") or 255), True, False, "")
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

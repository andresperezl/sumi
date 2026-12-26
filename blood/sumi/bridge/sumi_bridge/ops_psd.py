"""PSD with layers, through GIMP's exporter. It writes a copy that looks as other programs will show it."""
from gi.repository import Gimp

from .ops_doc import _file_size, require_whole
from .ops_text import keep_lost_text, shown_layers, text_warnings
from .util import OpError, all_layers, color, copy_image, document_bytes, gfile, is_group, op, require_image, require_layers, require_room

_BYTES = 2_000_000_000
# PSD has none of these: normal there.
_LOST = ("grain-extract", "grain-merge", "color-erase", "erase", "split")
# Other programs calculate these differently, and place the dots of dissolve elsewhere.
_OTHER = ("dissolve", "linear-burn", "linear-light", "luminance", "lch-hue", "lch-chroma", "lch-color",
          "hsv-hue", "hsv-saturation", "hsv-value", "hsl-color")


def _blend_as_others(layer):
    """In gamma, as programs that read a PSD do. GIMP writes the older overlay as soft light."""
    mode = layer.get_mode()
    if mode == Gimp.LayerMode.PASS_THROUGH:
        return
    if mode.value_nick in _LOST or mode == Gimp.LayerMode.MERGE:
        mode = Gimp.LayerMode.NORMAL
    older = getattr(Gimp.LayerMode, mode.value_name.removeprefix("GIMP_LAYER_MODE_") + "_LEGACY", None)
    if older is not None and mode != Gimp.LayerMode.OVERLAY:
        layer.set_mode(older)
    else:
        layer.set_blend_space(Gimp.LayerColorSpace.RGB_PERCEPTUAL)
        layer.set_composite_space(Gimp.LayerColorSpace.RGB_PERCEPTUAL)


def _merge_filtered(img):
    """Names of the groups that become one layer: PSD would lose their filters without a word."""
    names = []
    for group in [l for l in all_layers(img) if l.is_group()]:
        if group.is_valid() and any(f.get_visible() for f in group.get_filters()):
            names.append(group.get_name())
            # Merging a pass-through group swallows the layers below it.
            if group.get_mode() == Gimp.LayerMode.PASS_THROUGH:
                group.set_mode(Gimp.LayerMode.NORMAL)
            group.merge()
    return names


def _plain_pixels(img):
    """GIMP writes no layers of an indexed image, and linear pixels as if they were not."""
    indexed = img.get_base_type() == Gimp.ImageBaseType.INDEXED
    linear = img.get_precision().value_nick not in ("u8-non-linear", "u16-non-linear")
    if indexed or linear:
        keep_lost_text(img)
    if indexed:
        img.convert_rgb()
    if linear:
        img.convert_precision(Gimp.Precision.U16_NON_LINEAR)


def _on_white(img):
    flat = copy_image(img)
    flat.undo_disable()
    # The histogram counts only what is selected.
    Gimp.Selection.none(flat)
    flat.flatten()
    return flat


def _changed(img, copy):
    """Percent of the pixels that differ by more than 8 of 255."""
    Gimp.context_set_background(color("white"))
    a, b = _on_white(img), None
    try:
        _plain_pixels(a)
        b = _on_white(copy)
        layer = Gimp.Layer.new_from_drawable(b.get_layers()[0], a)
        a.insert_layer(layer, None, 0)
        layer.set_mode(Gimp.LayerMode.DIFFERENCE_LEGACY)
        a.flatten()
        return 100 * a.get_layers()[0].histogram(Gimp.HistogramChannel.VALUE, 8.5 / 255, 1.0)[6]
    finally:
        a.delete()
        if b is not None:
            b.delete()


def _warnings(shown, merged, changed):
    out = []

    def say(code, layers, message):
        if layers:
            out.append({"code": code, "ids": layers, "message": message})

    def named(modes):
        return [l.get_name() for l in shown if l.get_mode().value_nick in modes]

    if changed >= 1:
        out.append({"code": "psd_blending", "ids": [],
                    "message": f"{changed:.0f} % of the picture looks different in programs that blend in gamma, as most do: "
                               "soft edges and faded layers come out stronger. For the exact look send a PNG along."})
    say("psd_mode", named(_LOST), "PSD does not have the blend mode of these layers, so they are normal there. "
                                  "Choose another with gimp.layer.set {layer, mode}, or merge each into what is below it with gimp.layer.merge_down.")
    say("psd_mode_differs", named(_OTHER), "Other programs calculate the blend mode of these layers in their own way, so they can look different there, "
                                           "beyond what psd_blending counts. To keep the look, merge each into what is below it with gimp.layer.merge_down.")
    say("psd_merged", merged, "These groups have a filter, so each is one layer of pixels in the PSD. "
                              "To keep the layers apart, put the filter on them instead of the group.")
    say("psd_pixels", [l.get_name() for l in shown if isinstance(l, Gimp.TextLayer)],
        "These texts are pixels in the PSD: their words cannot be edited there.")
    return out


@op("_doc.export_psd", mutating=False)
def export_psd(p):
    img, path = require_image(), p["path"]
    require_layers(img)
    w, h = img.get_width(), img.get_height()
    require_room(w, h, "doc.export", total=document_bytes(img) + w * h * 4 * 4)
    copy = copy_image(img)
    try:
        copy.undo_disable()
        merged = _merge_filtered(copy)
        _plain_pixels(copy)
        for layer in all_layers(copy):
            _blend_as_others(layer)
        changed = _changed(img, copy)
        cfg = (proc := Gimp.get_pdb().lookup_procedure("file-psd-export")).create_config()
        for name, value in (("run-mode", Gimp.RunMode.NONINTERACTIVE), ("image", copy), ("file", gfile(path))):
            cfg.set_property(name, value)
        # For these GIMP would hold the whole finished file in memory once more.
        for name in ("include-exif", "include-iptc", "include-xmp", "include-thumbnail"):
            cfg.set_property(name, False)
        status = proc.run(cfg).index(0)
        if status != Gimp.PDBStatusType.SUCCESS:
            raise OpError("HOST_ERROR", f"GIMP export to '{path}' failed: {Gimp.get_pdb().get_last_error()}")
        require_whole(path, "psd")
        size, groups = _file_size(path), sum(1 for l in all_layers(copy) if is_group(l))
        if size > _BYTES:
            raise OpError("RESOURCE_LIMIT", f"the PSD would have {size / 1e9:.1f} GB, and the format ends at 2",
                          {"fix": "export fewer layers, or make the picture smaller with gimp.image.scale"})
        count = len(all_layers(copy)) - groups
    finally:
        copy.delete()
    shown = shown_layers(img)
    return {"path": path, "bytes": size, "width": w, "height": h, "layers": count, "groups": groups,
            "warnings": text_warnings(shown) + _warnings(shown, merged, changed)}

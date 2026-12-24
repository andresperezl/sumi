"""Shared bridge helpers. Op modules import from here and must not
redefine these. Add private helpers inside your own ops_*.py module instead.

Conventions for op handlers:
  @op("gimp.layer.new", mutating=True)
  def layer_new(p): ...           # p is the validated params dict; return a JSON-able dict
  raise OpError("NOT_FOUND", "layer 'x' does not exist", {"layers": [...]}) for expected errors.
Handlers apply schema defaults themselves (p.get("opacity", 100)). The bridge pushes and pops
the GIMP context around every op, so handlers may change foreground colour, brush, etc. freely.
"""

import colorsys
import mmap
import os
import re

import gi

gi.require_version("Gimp", "3.0")
gi.require_version("Gegl", "0.4")
gi.require_version("Babl", "0.1")
from gi.repository import Babl, Gegl, Gimp, Gio, GLib  # noqa: E402,F401

BRIDGE_PROTOCOL_VERSION = 1

# op name -> (handler, mutating)
OPS = {}


def op(name, mutating):
    def deco(fn):
        if name in OPS:
            raise RuntimeError(f"op {name} registered twice")
        OPS[name] = (fn, mutating)
        return fn
    return deco


_READS = re.compile(
    r"^gimp-(?:[a-z0-9]+-)+?(?:get|is|has)(?:-|$)|^gimp-(?:selection-(?:bounds|value)|drawable-(?:histogram|type|mask-bounds|mask-intersect)"
    r"|drawable-type-with-alpha|image-(?:pick-color|pick-correlate-layer|find-next-guide|find-next-sample-point|floating-sel-attached-to))$")


def reads_only(procedure):
    """Whether a PDB procedure only reads. Anything not clearly a getter counts as a change."""
    return bool(_READS.match(procedure))


class OpError(Exception):
    def __init__(self, code, message, details=None):
        super().__init__(message)
        self.code = code
        self.message = message
        self.details = details


class _State:
    def __init__(self):
        self.image = None          # the session document (Gimp.Image) or None
        self.path = None           # str path the document came from / was saved to
        self.snapshots = {}        # int id -> Gimp.Image (hidden duplicates)
        self.snapshot_canvas = {}  # int id -> (w, h) of snapshots kept on a 1x1 canvas
        self.snapshot_sizes = {}   # int id -> ops_live.pattern_sizes of those
        self.snapshot_kept = {}    # int id -> bytes of snapshots that kept their canvas
        # The daemon's `rev` the document is at, None once an op changed it; and what each snapshot holds.
        self.rev = None
        self.snapshot_revs = {}
        # Pixels changed since the newest snapshot: layer id -> bytes, or "all" -> bytes.
        self.changed = {}
        # The last selection command left the selection empty. GIMP treats an empty selection as
        # "everything", so selection-scoped ops refuse to run until the script selects something
        # or clears the selection explicitly (gimp.select.set none/all/invert).
        self.empty_by_select = False
        # Images with live filters: image id -> whether some filter covers only the selection it was made with.
        # Copying these takes copy_image, and saving those with such an area ops_live.for_file.
        self.filtered = {}


STATE = _State()


def json_default(o):
    if isinstance(o, Gimp.Item):
        return o.get_name()
    if isinstance(o, Gegl.Color):
        return color_hex(o)
    return str(o)


def require_image():
    if STATE.image is None or not STATE.image.is_valid():
        raise OpError("INVALID_STATE", "no document is open")
    return STATE.image


def require_layers(img):
    if not img.get_layers():
        raise OpError("INVALID_STATE", "the document has no layers",
                      {"fix": "add one with gimp.layer.new or gimp.layer.from_file"})


def set_image(img, path=None, keep_path=False):
    """Make img the document, deleting the previous one unless it is a snapshot."""
    old = STATE.image
    STATE.image = img
    # sumi keeps its own history; GIMP's would hold a second copy of every change.
    img.undo_disable()
    STATE.empty_by_select = False
    STATE.changed = {}
    forget_sizes()
    if not keep_path:
        STATE.path = path
    if old is not None and old is not img and old.is_valid() and not any(old is s for s in STATE.snapshots.values()):
        old.delete()


# GIMP gives the operation of a live filter only what lies inside the selection of the image at the moment the filter is
# added or copied, and starts its pattern there, whatever the filter's own area is. So filters are copied while
# nothing is selected: the operation then always sees the whole layer, and the picture does not follow the selection.

def note_filtered(img, areas):
    STATE.filtered[img.get_id()] = STATE.filtered.get(img.get_id(), False) or areas


def copy_image(img):
    """A duplicate of `img` whose live filters see their whole layer."""
    copy = img.duplicate()
    if img.get_id() not in STATE.filtered:
        return copy
    STATE.filtered[copy.get_id()] = STATE.filtered[img.get_id()]
    if Gimp.Selection.is_empty(copy):
        return copy
    try:
        copy.undo_disable()
        saved = Gimp.Selection.save(copy)
        at = [c.get_id() for c in copy.get_channels()].index(saved.get_id())
        Gimp.Selection.none(copy)
        whole = copy.duplicate()
        STATE.filtered[whole.get_id()] = STATE.filtered[img.get_id()]
    finally:
        STATE.filtered.pop(copy.get_id())
        copy.delete()
    saved = whole.get_channels()[at]
    whole.select_item(Gimp.ChannelOps.REPLACE, saved)
    whole.remove_channel(saved)
    for kind, listed in (("channels", lambda i: i.get_channels()), ("layers", all_layers)):
        chosen = {i.get_id() for i in getattr(img, "get_selected_" + kind)()}
        if chosen:
            getattr(whole, "set_selected_" + kind)([b for a, b in zip(listed(img), listed(whole)) if a.get_id() in chosen])
    return whole


# In an 8-bit image the bytes of a selection made here are linear, and those of one GIMP read from an XCF file are sRGB.
# Every copy makes them linear again and merging filters makes them sRGB, while a file takes them as they are: without
# giving both back a soft edge would lose some at every save.

def hold_selection(img):
    """The bytes of the selection of an 8-bit `img` and whether they are sRGB; None where copies are exact."""
    if img.get_precision() != Gimp.Precision.U8_NON_LINEAR:
        return None
    sel = img.get_selection()
    srgb = sel.get_format() == Babl.format("Y' u8")
    raw = b""
    if not Gimp.Selection.is_empty(img):
        raw = bytes(sel.get_buffer().get(Gegl.Rectangle.new(0, 0, sel.get_width(), sel.get_height()), 1.0,
                                         "Y' u8" if srgb else "Y u8", Gegl.AbyssPolicy.NONE))
    return raw, srgb


def give_selection(img, held):
    """`img` with the selection `held`; a copy of it when only that can have linear bytes again."""
    if held is None or hold_selection(img) == held:
        return img
    raw, srgb = held
    if hold_selection(img)[1] and not srgb:
        img = copy_image(img)
        img.undo_disable()
    selected = img.get_selected_layers()
    if raw:
        w, h = img.get_width(), img.get_height()
        channel = Gimp.Channel.new(img, "held", w, h, 100, Gegl.Color.new("black"))
        img.insert_channel(channel, None, 0)
        buf = channel.get_buffer()
        buf.set(Gegl.Rectangle.new(0, 0, w, h), "Y' u8", raw)   # GIMP moves bytes between channels and the selection
        buf.flush()
        channel.update(0, 0, w, h)
        img.select_item(Gimp.ChannelOps.REPLACE, channel)
        img.remove_channel(channel)
    else:
        Gimp.Selection.none(img)
    if srgb and not hold_selection(img)[1]:
        gray = img.get_base_type() == Gimp.ImageBaseType.GRAY
        spare = Gimp.Layer.new(img, "held", 1, 1, Gimp.ImageType.GRAYA_IMAGE if gray else Gimp.ImageType.RGBA_IMAGE, 100,
                               Gimp.LayerMode.NORMAL)
        img.insert_layer(spare, None, 0)
        spare.merge_filters()   # it has none: all this does is to make the selection's bytes sRGB
        img.remove_layer(spare)
    img.set_selected_layers(selected)
    return img


def swap_document(new):
    """Go on with `new`, a copy of the document, in its place."""
    old = STATE.image
    if new is old:
        return
    new.undo_disable()
    ids = {a.get_id(): b.get_id() for a, b in zip(all_layers(old), all_layers(new))}
    STATE.changed = {ids.get(k, k): v for k, v in STATE.changed.items()}
    forget_sizes()
    STATE.image = new
    old.delete()


def settle_filters(always):
    """Put a copy in place of the document after an op that may have made live filters while something was selected."""
    img = STATE.image
    areas = STATE.filtered.get(img.get_id())
    if areas is None or not (always and areas or not Gimp.Selection.is_empty(img)):
        return
    held = hold_selection(img)
    swap_document(copy_image(img))
    swap_document(give_selection(STATE.image, held))


def all_layers(img=None):
    """Every layer in the tree, depth-first, top first."""
    img = img or require_image()
    out = []

    def walk(items):
        for it in items:
            out.append(it)
            if is_group(it):
                walk(it.get_children())

    walk(img.get_layers())
    return out


# ---- memory accounting (DESIGN.md 10.2)

_limit = int(os.environ.get("SUMI_DOC_LIMIT_BYTES") or 0)


# Every PDB call is a round trip, so a walk over the tree asks each layer only once: whether it is a group
# (which never changes) and what its pixels weigh (until an op that could change that, see keeps_sizes).
_groups = {}   # layer id -> bool
_sizes = {}    # layer id -> bytes

# Ops after which every layer that had alpha weighs what it did. A layer without alpha can gain it from
# any of them (GIMP adds it when another layer goes beneath), so those are never remembered.
_KEEPS_SIZES = ("gimp.layer.new", "gimp.layer.from_file", "gimp.layer.set", "gimp.layer.delete",
                "gimp.layer.duplicate", "gimp.layer.move", "gimp.layer.offset", "gimp.text.new", "gimp.draw.",
                "gimp.color.", "gimp.select.", "gimp.path.", "gimp.pixels.")


def keeps_sizes(op):
    return op.startswith(_KEEPS_SIZES)


def forget_sizes():
    _sizes.clear()


def is_group(layer):
    key = layer.get_id()
    group = _groups.get(key)
    if group is None:
        group = _groups[key] = bool(layer.is_group())
    return group


def layer_bytes(layer):
    if is_group(layer):
        return sum(layer_bytes(c) for c in layer.get_children())
    key = layer.get_id()
    size = _sizes.get(key)
    if size is None:
        px = layer.get_width() * layer.get_height()
        size = px * (layer.get_bpp() + (1 if layer.get_mask() else 0))
        if layer.has_alpha():
            _sizes[key] = size
    return size


def document_bytes(img=None):
    return sum(layer_bytes(l) for l in (img or require_image()).get_layers())


def _size(n):
    return f"{n / (1 << 30):.1f} GiB" if n >= 1 << 30 else f"{max(1, n >> 20)} MiB"


def require_room(width, height, what, total=None, limit=None):
    """Refuse a document that cannot exist on this machine, in memory and swap file together, before
    GIMP fills both trying. `total` is the size of the whole document afterwards (default: what is
    open plus one width x height layer)."""
    limit = _limit if limit is None else limit
    if not limit:
        return
    if total is None:
        img = STATE.image
        total = int(width) * int(height) * 4 + (document_bytes(img) if img is not None and img.is_valid() else 0)
    if total > limit:
        raise OpError("RESOURCE_LIMIT",
                      f"{what}: the document would hold {_size(total)} of pixels ({int(width)}x{int(height)} is "
                      f"{_size(int(width) * int(height) * 4)} per layer), and this machine has room for {_size(limit)} "
                      "in memory and GIMP's swap file together",
                      {"needed_bytes": total, "limit_bytes": limit,
                       "fix": "use a smaller canvas or fewer full-size layers, free disk space, or point "
                              "SUMI_SCRATCH_DIR at a larger disk"})


def note_change(layer, n):
    key = layer.get_id()
    STATE.changed[key] = min(layer_bytes(layer), STATE.changed.get(key, 0) + int(n))


def note_change_all():
    STATE.changed["all"] = document_bytes()


def changed_bytes():
    return STATE.changed.get("all") or sum(v for k, v in STATE.changed.items() if k != "all")


# What all snapshots together may hold in kept canvases, also those no round is charged for.
KEPT_LIMIT = min(256 << 20, _limit // 8) if _limit else 256 << 20


def canvas_cost(img):
    """What an idle snapshot's rendered canvas takes: measured 1.7 canvases of RGBA at 8 bits, 1.2 in float."""
    precision = img.get_precision().value_nick
    channel = 1 if precision.startswith("u8") else 2 if precision.startswith(("u16", "half")) else (
        8 if precision.startswith("double") else 4)
    return img.get_width() * img.get_height() * 4 * channel * 2


def keep_canvas(img):
    """Whether snapshots of `img` keep its canvas: shrinking 1000 layers takes 2 s, worth about 16 MiB."""
    layers = len(all_layers(img))
    return canvas_cost(img) <= min(16 * layers * layers, 64 << 20)


def group_bytes(img):
    """What every snapshot costs on its own: GIMP keeps a rendered buffer per group (measured: about
    half of its area)."""
    return sum(2 * l.get_width() * l.get_height() for l in all_layers(img) if is_group(l))


def find_layer(name, required=True):
    if name is None:
        if required:
            raise OpError("VALIDATION_ERROR", "a layer name is required")
        return None
    # GIMP keeps layer names unique across the whole tree.
    layer = require_image().get_layer_by_name(name)
    if layer is not None:
        return layer
    raise OpError("NOT_FOUND", f"layer '{name}' does not exist",
                  {"layers": [l.get_name() for l in all_layers()][:100]})


def settle_empty_groups(img):
    """An empty group keeps its old pixel format when the image's changes, and GIMP then dies on the
    next copy of the image. Holding a layer for a moment makes it take the new one."""
    chosen = None
    for group in [l for l in all_layers(img) if l.is_group() and not l.get_children()]:
        chosen = img.get_selected_layers() if chosen is None else chosen
        kind = {Gimp.ImageBaseType.RGB: Gimp.ImageType.RGBA_IMAGE, Gimp.ImageBaseType.GRAY: Gimp.ImageType.GRAYA_IMAGE,
                Gimp.ImageBaseType.INDEXED: Gimp.ImageType.INDEXEDA_IMAGE}[img.get_base_type()]
        layer = Gimp.Layer.new(img, "settle", 1, 1, kind, 100, Gimp.LayerMode.NORMAL)
        img.insert_layer(layer, group, 0)
        img.remove_layer(layer)
    if chosen is not None:
        img.set_selected_layers(chosen)


def target_of(layer, p):
    """The drawable a draw or filter op works on: the layer's pixels, or its mask."""
    if (p.get("target") or "layer") != "mask":
        # GIMP reports success on a group and changes nothing (or, merging a filter, only breaks its bounds).
        if layer.is_group():
            raise OpError("VALIDATION_ERROR", f"'{layer.get_name()}' is a layer group, which has no pixels of its own to change",
                          {"fix": "target a layer inside it, or merge the group into one layer first: gimp.pdb.run "
                                  "{procedure: 'gimp-group-layer-merge', args: {group_layer: <name>}}"})
        return layer
    mask = layer.get_mask()
    if mask is None:
        raise OpError("INVALID_STATE", f"layer '{layer.get_name()}' has no mask",
                      {"fix": "add one with gimp.layer.mask {action: 'add'}"})
    return mask


def find_parent(name):
    if name is None:
        return None
    layer = find_layer(name)
    if not layer.is_group():
        raise OpError("VALIDATION_ERROR", f"layer '{name}' is not a group")
    return layer


def find_path(name):
    img = require_image()
    for p in img.get_paths():
        if p.get_name() == name:
            return p
    raise OpError("NOT_FOUND", f"path '{name}' does not exist", {"paths": [p.get_name() for p in img.get_paths()]})


def _gegl_color(css):
    """Unvalidated Gegl.Color.new (it never fails: unparseable text gives a sentinel)."""
    if css is None:
        raise OpError("VALIDATION_ERROR", "a colour is required")
    if css.strip().lower() in ("transparent", "none"):
        css = "rgba(0,0,0,0)"
    c = Gegl.Color.new(css)
    if c is None:
        raise OpError("VALIDATION_ERROR", f"cannot parse colour '{css}'")
    return c


_HEX = re.compile(r"^#(?:[0-9a-f]{3}|[0-9a-f]{4}|[0-9a-f]{6}|[0-9a-f]{8})$")
_FUNC = re.compile(r"^(rgba?|hsla?)\(\s*([^)]*?)\s*\)$")
_PARSE_FAILED = (0.0, 1.0, 1.0, 0.67)   # what Gegl.Color.new returns for text it cannot parse


def _component(text, scale):
    t = text.strip()
    try:
        if t.endswith("%"):
            return max(0.0, min(1.0, float(t[:-1]) / 100.0)) * scale
        return max(0.0, min(scale, float(t)))
    except ValueError:
        raise OpError("VALIDATION_ERROR", f"bad colour component '{text}'")


def color(css):
    """CSS colour string -> Gegl.Color, or VALIDATION_ERROR. Validates first: Gegl.Color.new never
    fails (unparseable text gives a sentinel) and reads rgb(255,0,0) as floats."""
    if not isinstance(css, str):
        raise OpError("VALIDATION_ERROR", "a colour is required (CSS string such as '#ff8800')")
    t = css.strip().lower()
    if t in ("transparent", "none"):
        return _gegl_color(t)
    if t.startswith("#"):
        if not _HEX.match(t):
            raise OpError("VALIDATION_ERROR", f"cannot parse colour '{css}'", {"forms": "#rgb #rrggbb #rrggbbaa rgb() rgba() hsl() name"})
        return _gegl_color(t)
    m = _FUNC.match(t)
    if m:
        kind, body = m.groups()
        parts = [x for x in re.split(r"[\s,/]+", body) if x]
        if len(parts) not in (3, 4):
            raise OpError("VALIDATION_ERROR", f"cannot parse colour '{css}'")
        alpha = _component(parts[3], 1.0) if len(parts) == 4 else 1.0
        if kind.startswith("rgb"):
            r, g, b = (_component(x, 255.0) for x in parts[:3])
        else:
            h = float(parts[0].rstrip("deg")) % 360.0 / 360.0 if re.match(r"^-?[\d.]+(deg)?$", parts[0]) else None
            if h is None:
                raise OpError("VALIDATION_ERROR", f"cannot parse colour '{css}'")
            s, l = _component(parts[1], 1.0), _component(parts[2], 1.0)
            r, g, b = (v * 255.0 for v in colorsys.hls_to_rgb(h, l, s))
        return _gegl_color("#%02x%02x%02x%02x" % (round(r), round(g), round(b), round(alpha * 255)))
    if not re.match(r"^[a-z]+$", t):
        raise OpError("VALIDATION_ERROR", f"cannot parse colour '{css}'")
    c = _gegl_color(t)
    if tuple(round(v, 2) for v in c.get_rgba()) == _PARSE_FAILED:
        raise OpError("VALIDATION_ERROR", f"unknown colour name '{css}'")
    return c

def alpha_of(c):
    """Alpha (0-1) of a Gegl.Color."""
    return float(c.get_rgba()[3])


def inking(css, what):
    """A colour to paint with: a fully transparent one would paint nothing and still report success."""
    c = color(css)
    if alpha_of(c) == 0:
        raise OpError("VALIDATION_ERROR", f"{what} '{css}' is fully transparent, so painting with it changes nothing",
                      {"fix": "to make pixels transparent use gimp.draw.clear (or gimp.draw.fill {fill: 'transparent'}, or the eraser tool in gimp.draw.paint)"})
    return c


def opaque(css, what):
    """Parse a colour that GIMP cannot apply with transparency; refuse alpha < 1 instead of dropping it."""
    c = color(css)
    if alpha_of(c) < 0.999:
        raise OpError("VALIDATION_ERROR", f"{what} cannot be translucent ('{css}' has alpha {alpha_of(c):.2f})",
                      {"fix": "use an opaque colour and set transparency with gimp.layer.set {opacity}"})
    return c


def color_hex(c):
    r, g, b, a = c.get_rgba_with_space(None) if hasattr(c, "get_rgba_with_space") else c.get_rgba()
    return "#%02x%02x%02x%02x" % tuple(max(0, min(255, round(v * 255))) for v in (r, g, b, a))


def enum_value(enum_cls, name, what):
    """'darken_only' -> enum_cls.DARKEN_ONLY, or VALIDATION_ERROR."""
    try:
        return getattr(enum_cls, name.upper())
    except AttributeError:
        raise OpError("VALIDATION_ERROR", f"unknown {what} '{name}'")


def layer_mode(name):
    return enum_value(Gimp.LayerMode, name or "normal", "layer mode")


def interpolation(name):
    return enum_value(Gimp.InterpolationType, name or "cubic", "interpolation")


def channel_op(name):
    return enum_value(Gimp.ChannelOps, name or "replace", "selection op")


def insert_layer(layer, parent_name=None, position=0):
    img = require_image()
    img.insert_layer(layer, find_parent(parent_name), position or 0)
    return layer


def layer_out(layer):
    return {"layer": layer.get_name()}


def selection_out():
    img = require_image()
    res = Gimp.Selection.bounds(img)
    non_empty = res[1]
    return {"empty": not non_empty, "bounds": list(res[2:6]) if non_empty else None}


def doc_info():
    img = require_image()
    path = STATE.path
    fmt = None
    if path:
        low = path.lower()
        fmt = "xcf.gz" if low.endswith(".xcf.gz") else low.rsplit(".", 1)[-1]
    res = img.get_resolution()
    return {
        "backend": "gimp",
        "path": path,
        "format": fmt,
        "width": float(img.get_width()),
        "height": float(img.get_height()),
        "units": "px",
        "resolution": float(res[1]),
        "items": len(all_layers(img)),
        "extra": {
            "base_type": img.get_base_type().value_nick,
            "precision": img.get_precision().value_nick,
        },
    }


_MAGIC = (
    (b"\xff\xd8\xff", "JPEG", (".jpg", ".jpeg")),
    (b"\x89PNG\r\n\x1a\n", "PNG", (".png",)),
    (b"GIF8", "GIF", (".gif",)),
    (b"BM", "BMP", (".bmp",)),
    (b"8BPS", "PSD", (".psd",)),
    (b"gimp xcf", "XCF", (".xcf",)),
)


def check_image_file(path):
    """Look at an image file before GIMP loads it. Raises for files that cannot be the image their name
    says; returns warnings for damage GIMP loads without a word (it fills the missing part grey)."""
    name = os.path.basename(path)
    with open(path, "rb") as f:
        data = f.read(16)
        if not data:
            raise OpError("VALIDATION_ERROR", f"'{name}' is empty (0 bytes)", {"fix": "get the file again"})
        ext = os.path.splitext(path)[1].lower()
        real = next((kind for magic, kind, _e in _MAGIC if data.startswith(magic)), None)
        if real is None and any(ext in exts for _m, _k, exts in _MAGIC):
            raise OpError("VALIDATION_ERROR",
                          f"'{name}' is not an image of the type its extension says (it starts with {data[:8]!r})",
                          {"fix": "check the file: it may be text, an error page or cut off at the start"})
        complete = {"JPEG": _jpeg_complete, "PNG": _png_complete, "GIF": _gif_complete, "BMP": _bmp_complete}.get(real)
        if not complete:
            return []
        # Mapped, not read: a copy in this process would count against the session's memory.
        with mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as whole:
            ok = complete(whole)
    if not ok:
        return [{"code": "truncated_file", "ids": [],
                 "message": f"'{name}' is truncated: the file ends in the middle of the image data, so the missing part "
                            "is blank. Get the file again."}]
    return []


def _jpeg_complete(d):
    i = 2
    while i + 4 <= len(d):
        if d[i] != 0xFF:
            return True   # not what we expect: no claim
        m = d[i + 1]
        if m == 0xFF:
            i += 1
        elif m == 0xDA:
            # In the scan data FF D9 can only be the end marker.
            return d.find(b"\xff\xd9", i) >= 0
        elif m == 0x01 or 0xD0 <= m <= 0xD8:
            i += 2
        else:
            i += 2 + int.from_bytes(d[i + 2:i + 4], "big")
    return False


def _png_complete(d):
    i = 8
    while i + 12 <= len(d):
        if d[i + 4:i + 8] == b"IEND":
            return True
        i += 12 + int.from_bytes(d[i:i + 4], "big")
    return False


def _gif_complete(d):
    def skip_blocks(i):
        while i < len(d) and d[i]:
            i += 1 + d[i]
        return i + 1 if i < len(d) else None

    def table(flags):
        return 3 << ((flags & 7) + 1) if flags & 0x80 else 0

    if len(d) < 13:
        return False
    i, frames = 13 + table(d[10]), 0
    while i is not None and i < len(d):
        if d[i] == 0x2C and i + 10 <= len(d):
            i = skip_blocks(i + 11 + table(d[i + 9]))
            frames += i is not None
        elif d[i] == 0x21:
            i = skip_blocks(i + 2)
        else:
            return d[i] != 0x2C   # the trailer, or something we do not know: no claim
    return i is not None and i == len(d) and frames > 0   # many writers leave out the trailer


def _bmp_complete(d):
    if len(d) < 26:
        return False
    start, header = (int.from_bytes(d[a:a + 4], "little") for a in (10, 14))
    if header == 12:
        w, h, bpp, packing = (int.from_bytes(d[a:a + 2], "little") for a in (18, 20, 24, 0))
        packing = 0
    else:
        w, h = (int.from_bytes(d[a:a + 4], "little", signed=True) for a in (18, 22))
        bpp, packing = int.from_bytes(d[28:30], "little"), int.from_bytes(d[30:34], "little")
    if packing not in (0, 3):   # run-length data has no computable size
        return True
    return len(d) >= start + (abs(w) * bpp + 31) // 32 * 4 * abs(h)


def upright(img, path):
    """Rotate or mirror a freshly loaded file as its Exif orientation asks (GIMP does that only in its
    GUI) and return the warning saying so. XCF is skipped: it holds a document as it already looked."""
    if ".xcf" in os.path.basename(path).lower():
        return []
    md = img.get_metadata()
    if md is None or not md.has_tag("Exif.Image.Orientation"):
        # GIMP sometimes loads a file without its metadata; the file itself still says.
        try:
            md = Gimp.Metadata.load_from_file(gfile(path))
        except GLib.Error:
            md = None
        if md is None or not md.has_tag("Exif.Image.Orientation"):
            return []
        img.set_metadata(md)
    value = md.get_tag_long("Exif.Image.Orientation")
    if not 2 <= value <= 8:
        return []
    img.undo_disable()   # or the unrotated pixels stay in memory as an undo step
    if not img.policy_rotate(False):   # also sets the tag to 1
        raise OpError("HOST_ERROR", f"GIMP could not apply the Exif orientation of '{os.path.basename(path)}'")
    return [{"code": "rotated", "ids": [],
             "message": f"'{os.path.basename(path)}' was turned upright (Exif orientation {value}): "
                        f"it is {img.get_width()}x{img.get_height()} here"}]


def gfile(path):
    return Gio.File.new_for_path(path)

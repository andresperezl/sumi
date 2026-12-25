"""Whether an exported file is all there. On a full disk GIMP's exporters lose the last bytes and still report success."""

import struct

_ENDS = {"png": b"IEND\xaeB`\x82", "jpg": b"\xff\xd9", "gif": b";"}
_TIFF_BYTES = {1: 1, 2: 1, 3: 2, 4: 4, 5: 8, 6: 1, 7: 1, 8: 2, 9: 4, 10: 8, 11: 4, 12: 8, 13: 4, 16: 8, 17: 8, 18: 8}
_TIFF_INTS = {3: "H", 4: "I", 16: "Q"}


def _tiff_end(f):
    """Where the last thing a TIFF refers to ends."""
    head = f.read(16)
    e = "<" if head[:2] == b"II" else ">"
    big = struct.unpack(e + "H", head[2:4])[0] == 43
    n, item, word = (8, 20, "Q") if big else (2, 12, "I")
    width = struct.calcsize(word)
    at, end, seen = struct.unpack(e + word, head[8:16] if big else head[4:8])[0], 8, set()
    while at and at not in seen:
        seen.add(at)
        f.seek(at)
        count = struct.unpack(e + ("Q" if big else "H"), f.read(n))[0]
        table = f.read(count * item + width)
        end = max(end, at + n + count * item + width)
        at = struct.unpack(e + word, table[count * item:])[0]
        parts = {}
        for i in range(count):
            tag, kind, many = struct.unpack(e + "HH" + word, table[i * item:i * item + 4 + width])
            value = table[i * item + 4 + width:(i + 1) * item]
            size = many * _TIFF_BYTES.get(kind, 1)
            where = struct.unpack(e + word, value)[0] if size > width else None
            if where is not None:
                end = max(end, where + size)
            if tag in (273, 279, 324, 325) and kind in _TIFF_INTS:   # offsets and lengths of strips and tiles
                if where is not None:
                    f.seek(where)
                    value = f.read(size)
                parts[tag] = struct.unpack(e + str(many) + _TIFF_INTS[kind], value[:size])
        for offsets, lengths in ((273, 279), (324, 325)):
            end = max([end] + [a + b for a, b in zip(parts.get(offsets, ()), parts.get(lengths, ()))])
    return end


def is_whole(path, fmt):
    with open(path, "rb") as f:
        size = f.seek(0, 2)
        f.seek(max(0, size - 12))
        tail = f.read()
        f.seek(0)
        if fmt in _ENDS:
            return tail.endswith(_ENDS[fmt])
        try:
            if fmt == "webp":
                return size >= 8 + struct.unpack("<4xI", f.read(8))[0]
            if fmt == "bmp":
                return size >= struct.unpack("<2xI", f.read(6))[0] > 0
            if fmt == "tif":
                return size >= _tiff_end(f)
        except struct.error:   # it ends before what it should say
            return False
    return size > 0

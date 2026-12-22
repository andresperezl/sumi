#!/usr/bin/env python3
"""check-png.py FILE WIDTH HEIGHT X Y RRGGBB: fails unless the 8-bit PNG has that size and that pixel."""

import struct
import sys
import zlib


def pixel(path, x, y):
    data = open(path, "rb").read()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", "not a PNG"
    pos, idat, head = 8, b"", None
    while pos < len(data):
        n = struct.unpack(">I", data[pos:pos + 4])[0]
        kind, body = data[pos + 4:pos + 8], data[pos + 8:pos + 8 + n]
        if kind == b"IHDR":
            head = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            idat += body
        pos += 12 + n
    w, h, depth, color, _, _, interlace = head
    assert depth == 8 and color in (2, 6) and not interlace, f"unsupported PNG {head}"
    bpp = 4 if color == 6 else 3
    raw, stride, prev = zlib.decompress(idat), w * bpp, bytearray(w * bpp)
    for row_no in range(h):
        kind = raw[row_no * (stride + 1)]
        row = bytearray(raw[row_no * (stride + 1) + 1:(row_no + 1) * (stride + 1)])
        for i in range(stride):
            a = row[i - bpp] if i >= bpp else 0
            b, c = prev[i], prev[i - bpp] if i >= bpp else 0
            if kind == 1:
                row[i] = (row[i] + a) & 255
            elif kind == 2:
                row[i] = (row[i] + b) & 255
            elif kind == 3:
                row[i] = (row[i] + (a + b) // 2) & 255
            elif kind == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                row[i] = (row[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        if row_no == y:
            return w, h, bytes(row[x * bpp:x * bpp + 3]).hex()
        prev = row


path, width, height, x, y, want = sys.argv[1:]
w, h, got = pixel(path, int(x), int(y))
print(f"{path}: {w}x{h}, pixel ({x},{y}) is {got}")
sys.exit(0 if (w, h, got) == (int(width), int(height), want.lower()) else 1)

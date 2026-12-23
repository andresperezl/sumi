"""PNG/ORA fixture writers (stdlib only) shared by the tests."""
import os
import struct
import zlib
import zipfile


def png_bytes(w, h, pixel):
    """pixel(x, y) -> (r,g,b,a)"""
    raw = bytearray()
    for y in range(h):
        raw.append(0)
        for x in range(w):
            raw += bytes(pixel(x, y))
    def chunk(t, d):
        c = struct.pack(">I", len(d)) + t + d
        return c + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(bytes(raw))) + chunk(b"IEND", b""))


def write_png(path, w, h, pixel):
    with open(path, "wb") as f:
        f.write(png_bytes(w, h, pixel))


def write_ora(path, w, h, layers):
    """layers: list of (name, group_or_None, pixel fn) top first; group layers are
    given as ('G', [children...]) tuples."""
    body = []
    files = {}

    def emit(items, indent=""):
        for it in items:
            if it[0] == "group":
                body.append(f'{indent}<stack name="{it[1]}">')
                emit(it[2], indent + " ")
                body.append(f"{indent}</stack>")
            else:
                name, fn = it
                src = f"data/{len(files)}.png"
                files[src] = png_bytes(w, h, fn)
                body.append(f'{indent}<layer name="{name}" src="{src}" x="0" y="0" opacity="1.0" visibility="visible"/>')

    emit(layers)
    xml = f'<?xml version="1.0"?><image w="{w}" h="{h}"><stack>' + "".join(body) + "</stack></image>"
    with zipfile.ZipFile(path, "w") as z:
        z.writestr("mimetype", "image/openraster", compress_type=zipfile.ZIP_STORED)
        z.writestr("stack.xml", xml)
        for k, v in files.items():
            z.writestr(k, v)
        z.writestr("mergedimage.png", png_bytes(w, h, layers[0][-1] if layers[0][0] != "group" else (lambda x, y: (0, 0, 0, 0))))

"""doc.export is reproducible (no timestamps) and PNG takes compression and a palette size."""

import os
import struct
import sys
import time
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402


def png_chunks(path):
    with open(path, "rb") as f:
        b = f.read()
    i, out = 8, []
    while i < len(b):
        n, = struct.unpack(">I", b[i:i + 4])
        out.append((b[i + 4:i + 8].decode(), b[i + 8:i + 8 + n]))
        i += 12 + n
    return out


class ExportReproTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()

    @classmethod
    def tearDownClass(cls):
        cls.b.close()

    def p(self, name):
        return os.path.join(self.b.tmp, name)

    def setUp(self):
        self.b.call("_doc.new", {"width": 64, "height": 48, "background": "#ffffff"})
        self.b.call("gimp.draw.gradient", {"layer": "Background", "start": [0, 0], "end": [64, 0],
                                           "colors": ["#b0472a", "#24407a"]})

    def export(self, name, fmt, **options):
        return self.b.call("_doc.export", {"path": self.p(name), "format": fmt, "options": options})

    def test_every_format_exports_the_same_bytes_twice(self):
        fmts = ["png", "jpg", "webp", "tif", "bmp", "gif"]
        for f in fmts:
            self.export(f"a.{f}", f)
        time.sleep(1.2)  # timestamps have one-second resolution
        for f in fmts:
            self.export(f"b.{f}", f)
            with open(self.p(f"a.{f}"), "rb") as fa, open(self.p(f"b.{f}"), "rb") as fb:
                self.assertEqual(fa.read(), fb.read(), f)
        self.assertNotIn("tIME", [t for t, _ in png_chunks(self.p("a.png"))])

    def test_png_compression_and_palette(self):
        full = self.export("c9.png", "png")["bytes"]
        none = self.export("c0.png", "png", compression=0)["bytes"]
        self.assertGreater(none, full)
        r = self.export("p16.png", "png", colors=16)
        ihdr = dict(png_chunks(self.p("p16.png")))["IHDR"]
        self.assertEqual(ihdr[9], 3, "colour type 3 (indexed)")
        plte = dict(png_chunks(self.p("p16.png")))["PLTE"]
        self.assertLessEqual(len(plte) // 3, 16)
        self.assertLess(r["bytes"], none)
        # Transparency survives in the palette.
        self.b.call("gimp.layer.new", {"name": "t", "fill": "transparent"})
        self.b.call("gimp.layer.set", {"layer": "Background", "visible": False})
        self.b.call("gimp.select.rect", {"x": 0, "y": 0, "width": 10, "height": 10})
        self.b.call("gimp.draw.fill", {"layer": "t", "color": "#1a1816"})
        self.export("pt.png", "png", colors=4, dither=True)
        self.assertIn("tRNS", [t for t, _ in png_chunks(self.p("pt.png"))])
        # The document itself is untouched (export works on a copy).
        self.assertEqual(self.b.call("_debug.layers")["layers"][0]["name"], "t")


if __name__ == "__main__":
    unittest.main()

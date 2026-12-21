"""gimp.pixels.* ops."""

import base64
import json
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402


def block(w, h):
    out = bytearray()
    for y in range(h):
        for x in range(w):
            out += bytes([(x * 16) % 256, (y * 16) % 256, (x * 7 + y * 3) % 256, 255 - (x + y) % 200])
    return bytes(out)


class PixelsTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()

    @classmethod
    def tearDownClass(cls):
        cls.b.close()

    def new(self, w=64, h=48, bg="transparent"):
        self.b.call("_doc.new", {"width": w, "height": h, "background": bg})

    def read(self, **kw):
        return self.b.call("gimp.pixels.read", kw)

    def test_write_read_roundtrip_16x16_exact(self):
        self.new()
        data = block(16, 16)
        r = self.b.call("gimp.pixels.write", {"layer": "Background", "x": 5, "y": 7, "width": 16, "height": 16,
                                               "data": base64.b64encode(data).decode()})
        self.assertEqual(r, {"layer": "Background"})
        got = self.read(layer="Background", x=5, y=7, width=16, height=16)
        self.assertEqual((got["width"], got["height"], got["format"]), (16, 16, "rgba8"))
        self.assertEqual(base64.b64decode(got["data"]), data)
        comp = self.read(x=5, y=7, width=16, height=16)             # the composite agrees (transparent below)
        self.assertEqual(base64.b64decode(comp["data"]), data)
        self.assertEqual(self.b.call("_debug.pixel", {"x": 5, "y": 7})["rgba"], list(data[:4]))
        outside = base64.b64decode(self.read(layer="Background", x=0, y=0, width=2, height=2)["data"])
        self.assertEqual(outside[3::4], bytes([0, 0, 0, 0]))

    def test_write_without_alpha_discards_it(self):
        self.new(bg="#ffffff")
        data = bytes([10, 20, 30, 7]) * 4
        r = self.b.call("gimp.pixels.write", {"layer": "Background", "x": 0, "y": 0, "width": 2, "height": 2,
                                               "data": base64.b64encode(data).decode()})
        self.assertTrue(r.get("alpha_discarded"))
        self.assertEqual(self.b.call("_debug.pixel", {"x": 1, "y": 1})["rgba"], [10, 20, 30, 255])

    def test_read_respects_layer_offset_and_composite(self):
        self.new(bg="#ffffff")
        self.b.call("gimp.pdb.run", {"procedure": "gimp-layer-set-offsets", "args": {"layer": "Background", "offx": 10, "offy": 4}})
        self.b.call("gimp.draw.fill", {"layer": "Background", "color": "#ff0000"})
        px = base64.b64decode(self.read(layer="Background", x=10, y=4, width=1, height=1)["data"])
        self.assertEqual(list(px), [255, 0, 0, 255])
        e = self.b.error("gimp.pixels.read", {"layer": "Background", "x": 0, "y": 0, "width": 1, "height": 1})
        self.assertEqual(e["code"], "VALIDATION_ERROR")
        comp = base64.b64decode(self.read(x=10, y=4, width=1, height=1)["data"])
        self.assertEqual(list(comp), [255, 0, 0, 255])
        corner = base64.b64decode(self.read(x=0, y=0, width=1, height=1)["data"])
        self.assertEqual(corner[3], 0)               # the image area the layer does not cover is transparent

    def test_pixel_limit(self):
        self.new(300, 300)
        e = self.b.error("gimp.pixels.read", {"x": 0, "y": 0, "width": 257, "height": 256})
        self.assertEqual(e["code"], "RESOURCE_LIMIT")
        self.assertEqual(self.read(x=0, y=0, width=256, height=256)["width"], 256)
        data = base64.b64encode(bytes(257 * 256 * 4)).decode()
        e = self.b.error("gimp.pixels.write", {"layer": "Background", "x": 0, "y": 0, "width": 257, "height": 256, "data": data})
        self.assertEqual(e["code"], "RESOURCE_LIMIT")
        e = self.b.error("gimp.pixels.read", {"x": 0, "y": 0, "width": 65537, "height": 1})
        self.assertEqual(e["code"], "RESOURCE_LIMIT")

    def test_read_write_errors(self):
        self.new()
        good = base64.b64encode(bytes(16)).decode()
        cases = [
            ("gimp.pixels.write", {"layer": "Background", "x": 0, "y": 0, "width": 3, "height": 2, "data": good}, "VALIDATION_ERROR"),
            ("gimp.pixels.write", {"layer": "Background", "x": 0, "y": 0, "width": 2, "height": 2, "data": "!!!notbase64"}, "VALIDATION_ERROR"),
            ("gimp.pixels.write", {"layer": "Background", "x": 63, "y": 0, "width": 2, "height": 2, "data": good}, "VALIDATION_ERROR"),
            ("gimp.pixels.write", {"layer": "Background", "x": -1, "y": 0, "width": 2, "height": 2, "data": good}, "VALIDATION_ERROR"),
            ("gimp.pixels.write", {"layer": "nope", "x": 0, "y": 0, "width": 2, "height": 2, "data": good}, "NOT_FOUND"),
            ("gimp.pixels.read", {"x": 0, "y": 0, "width": 0, "height": 2}, "VALIDATION_ERROR"),
            ("gimp.pixels.read", {"x": 60, "y": 0, "width": 8, "height": 2}, "VALIDATION_ERROR"),
            ("gimp.pixels.read", {"x": 0.5, "y": 0, "width": 2, "height": 2}, "VALIDATION_ERROR"),
            ("gimp.pixels.read", {"layer": "nope", "x": 0, "y": 0, "width": 2, "height": 2}, "NOT_FOUND"),
            ("gimp.pixels.sample", {"x": 500, "y": 0}, "VALIDATION_ERROR"),
            ("gimp.pixels.sample", {"x": 1, "y": 1, "layer": "nope"}, "NOT_FOUND"),
            ("gimp.pixels.histogram", {"channel": "hue"}, "VALIDATION_ERROR"),
            ("gimp.pixels.histogram", {"layer": "nope"}, "NOT_FOUND"),
        ]
        for op, p, code in cases:
            self.assertEqual(self.b.error(op, p)["code"], code, f"{op} {json.dumps(p)[:80]}")

    def test_sample(self):
        self.new(bg="#ffffff")
        self.b.call("gimp.pixels.write", {"layer": "Background", "x": 10, "y": 10, "width": 1, "height": 1,
                                           "data": base64.b64encode(bytes([200, 100, 50, 255])).decode()})
        s = self.b.call("gimp.pixels.sample", {"x": 10, "y": 10})
        self.assertEqual(s["rgba"], [200, 100, 50, 255])
        self.assertEqual(s["color"], "#c86432ff")
        s = self.b.call("gimp.pixels.sample", {"x": 10.7, "y": 10.2, "layer": "Background"})
        self.assertEqual(s["rgba"], [200, 100, 50, 255])
        near = self.b.call("gimp.pixels.sample", {"x": 10, "y": 10, "radius": 3})
        self.assertGreater(near["rgba"][0], 200)           # averaged with white neighbours
        self.assertLess(near["rgba"][2], 255)
        far = self.b.call("gimp.pixels.sample", {"x": 40, "y": 30, "radius": 3})
        self.assertEqual(far["rgba"], [255, 255, 255, 255])
        corner = self.b.call("gimp.pixels.sample", {"x": 0, "y": 0, "radius": 5})
        self.assertEqual(len(corner["rgba"]), 4)

    def test_sample_averages_a_two_colour_area(self):
        self.new(20, 20, "#000000")
        self.b.call("gimp.pdb.run", {"procedure": "gimp-image-select-rectangle",
                                      "args": {"operation": "replace", "x": 10, "y": 0, "width": 10, "height": 20}})
        self.b.call("gimp.draw.fill", {"layer": "Background", "color": "#ffffff"})
        s = self.b.call("gimp.pixels.sample", {"x": 10, "y": 10, "radius": 4})
        self.assertTrue(100 < s["rgba"][0] < 160, s)

    def test_histogram_mean_of_gray(self):
        self.new(32, 32, "#808080")
        h = self.b.call("gimp.pixels.histogram", {})
        self.assertAlmostEqual(h["mean"], 128, delta=1.5)
        self.assertAlmostEqual(h["median"], 128, delta=1.5)
        self.assertAlmostEqual(h["std_dev"], 0, delta=0.5)
        self.assertEqual(h["pixels"], 32 * 32)
        for ch in ("value", "red", "green", "blue"):
            h = self.b.call("gimp.pixels.histogram", {"layer": "Background", "channel": ch})
            self.assertAlmostEqual(h["mean"], 128, delta=1.5, msg=ch)
        h = self.b.call("gimp.pixels.histogram", {"channel": "alpha"})
        self.assertAlmostEqual(h["mean"], 255, delta=0.5)
        h = self.b.call("gimp.pixels.histogram", {"channel": "luminance"})
        self.assertGreater(h["mean"], 0)
        json.dumps(h, allow_nan=False)

    def test_histogram_over_selection_and_transparent(self):
        self.new(32, 32, "#000000")
        self.b.call("gimp.pdb.run", {"procedure": "gimp-image-select-rectangle",
                                      "args": {"operation": "replace", "x": 0, "y": 0, "width": 16, "height": 32}})
        self.b.call("gimp.draw.fill", {"layer": "Background", "color": "#ffffff"})
        self.b.call("gimp.pdb.run", {"procedure": "gimp-selection-none"})
        self.assertAlmostEqual(self.b.call("gimp.pixels.histogram", {})["mean"], 127.5, delta=2)
        self.b.call("gimp.pdb.run", {"procedure": "gimp-image-select-rectangle",
                                      "args": {"operation": "replace", "x": 0, "y": 0, "width": 16, "height": 32}})
        self.assertAlmostEqual(self.b.call("gimp.pixels.histogram", {})["mean"], 255, delta=1)
        self.new(8, 8, "transparent")
        h = self.b.call("gimp.pixels.histogram", {"layer": "Background"})
        json.dumps(h, allow_nan=False)           # no NaN leaks onto the wire
        json.dumps(self.b.call("gimp.pixels.histogram", {"channel": "red"}), allow_nan=False)

    def test_outside_a_scaled_layer_names_where_it_is(self):
        self.b.call("_doc.new", {"width": 100, "height": 80, "background": "white"})
        self.b.call("gimp.layer.new", {"name": "probe", "fill": "red"})
        self.b.call("gimp.layer.scale", {"layer": "probe", "width": 20, "height": 16})
        region = {"layer": "probe", "x": 0, "y": 0, "width": 20, "height": 16}
        for op, extra in (("gimp.pixels.read", {}), ("gimp.pixels.write", {"data": base64.b64encode(bytes(1280)).decode()})):
            e = self.b.error(op, dict(region, **extra))
            self.assertIn("covers x 40..59, y 32..47", e["message"], e)
        e = self.b.error("gimp.draw.clone", {"layer": "probe", "source": [0, 0], "points": [[45, 40]]})
        self.assertIn("covers x 40..59, y 32..47", e["message"])


if __name__ == "__main__":
    unittest.main()

"""Brush hardness, batched strokes, clone/heal and the random-brush list."""

import base64
import hashlib
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402


class PaintTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()

    @classmethod
    def tearDownClass(cls):
        cls.b.close()

    def new(self, w=100, h=100, bg="#ffffff"):
        self.b.call("_doc.new", {"width": w, "height": h, "background": bg})

    def px(self, x, y, layer="Background"):
        return self.b.call("_debug.pixel", {"x": x, "y": y, "layer": layer})["rgba"]

    def digest(self, w=100, h=100):
        data = self.b.call("gimp.pixels.read", {"x": 0, "y": 0, "width": w, "height": h})["data"]
        return hashlib.sha256(base64.b64decode(data)).hexdigest()

    def paint(self, **p):
        return self.b.call("gimp.draw.paint", dict({"layer": "Background"}, **p))

    def test_a_brush_keeps_its_own_hardness(self):
        def edge(**p):
            self.new()
            self.paint(points=[[50, 50]], size=60, **p)
            return self.px(75, 50)[0]

        hard = edge()
        soft = edge(brush="2. Hardness 025")
        self.assertEqual(hard, 0)
        self.assertGreater(soft, 100)
        self.assertEqual(edge(brush="2. Hardness 025", hardness=1), 0)
        self.assertGreater(edge(hardness=0), 100)

    def test_strokes_paint_like_single_calls(self):
        each = [{"points": [[10, 10], [90, 10]]},
                {"points": [[10, 40], [90, 40]], "color": "#ff0000", "size": 20, "opacity": 50},
                {"points": [[10, 70]], "brush": "2. Hardness 025", "size": 30},
                {"points": [[10, 90], [90, 90]]}]
        self.new()
        for s in each:
            self.paint(**dict({"size": 8, "color": "#0000ff"}, **s))
        single = self.digest()
        self.new()
        self.paint(strokes=each, size=8, color="#0000ff")
        self.assertEqual(self.digest(), single)
        for bad in ({}, {"points": [[1, 1]], "strokes": each}, {"strokes": [{"points": []}]}):
            self.assertEqual(self.b.error("gimp.draw.paint", dict({"layer": "Background"}, **bad))["code"],
                             "VALIDATION_ERROR", bad)

    def stripes(self):
        """Two layers: 'src' has a red square at image 20..40, offset from the canvas."""
        self.new(120, 100)
        self.b.call("gimp.layer.new", {"name": "src", "width": 80, "height": 80, "x": 10, "y": 10, "fill": "#808080"})
        self.b.call("gimp.select.rect", {"x": 20, "y": 20, "width": 20, "height": 20})
        self.b.call("gimp.draw.fill", {"layer": "src", "color": "#ff0000"})
        self.b.call("gimp.select.set", {"action": "none"})
        self.b.call("gimp.layer.new", {"name": "dst", "width": 100, "height": 90, "x": 15, "y": 5})

    def test_clone_and_heal_read_image_coordinates_across_offsets(self):
        self.stripes()
        self.b.call("gimp.draw.clone", {"layer": "dst", "source_layer": "src", "source": [30, 30],
                                        "points": [[80, 60], [90, 60]], "size": 10, "hardness": 1})
        at = lambda x, y: self.b.call("_debug.pixel", {"x": x, "y": y, "layer": "dst"})["rgba"]  # noqa: E731
        self.assertEqual(at(80, 60), [255, 0, 0, 255])
        self.assertEqual(at(86, 60), [255, 0, 0, 255])
        self.assertEqual(at(100, 60)[3], 0)
        # The same layer, without source_layer, and healing blends into the surroundings.
        self.stripes()
        spot = {"layer": "src", "source": [60, 60], "points": [[30, 30]], "size": 30, "hardness": 1}
        self.b.call("gimp.draw.clone", dict(spot, heal=True))
        r, g, b, _a = self.b.call("_debug.pixel", {"x": 30, "y": 30, "layer": "src"})["rgba"]
        self.assertNotEqual((r, g, b), (255, 0, 0))
        e = self.b.error("gimp.draw.clone", dict(spot, source=[5, 5]))
        self.assertEqual(e["code"], "VALIDATION_ERROR")

    def test_gradient_stops(self):
        def ramp(**p):
            self.new(101, 4)
            self.b.call("gimp.draw.gradient", dict({"layer": "Background", "start": [0, 0], "end": [101, 0]}, **p))
            return [self.px(x, 1) for x in (0, 25, 50, 75, 100)]

        rgb = ["#ff0000", "#00ff00", "#0000ff"]
        _, _, mid, three_quarters, _ = ramp(colors=rgb)
        self.assertGreater(mid[1], 245)
        self.assertLess(abs(three_quarters[1] - three_quarters[2]), 20)
        self.assertGreater(ramp(colors=rgb, positions=[0, 0.25, 1])[1][1], 245)
        four = ramp(colors=rgb + ["#ffffff"], positions=[0, 0.5, 0.75, 1])
        self.assertGreater(four[3][2], 240)
        self.assertLess(four[3][0], 15)
        # Each stop keeps its alpha, over the white ground.
        clear = ramp(colors=["#000000", "#00000000", "#000000"])
        self.assertEqual([clear[0][0] < 40, clear[2][0] > 247, clear[4][0] < 40], [True] * 3, clear)

    def test_two_stops_paint_as_before(self):
        def shot(**p):
            self.new()
            self.b.call("gimp.draw.gradient", dict({"layer": "Background", "start": [5, 5], "end": [90, 70],
                                                    "colors": ["#b0472a", "#24407a"]}, **p))
            return self.digest()

        self.assertEqual(shot(positions=[0, 1]), shot())
        # The digest of the two-colour fill before stops existed.
        self.assertEqual(shot(), "83b16231f4bce4aa91634c97831c48eaba9b3a4a50ea153d83be808e32ab5fad")

    def test_bad_positions(self):
        self.new()
        base = {"layer": "Background", "start": [0, 0], "end": [9, 0], "colors": ["red", "green", "blue"]}
        for bad in ([0, 1], [0, 0.5, 0.9], [0.1, 0.5, 1], [0, 0, 1], [0, 1, 1], [0, 0.7, 0.3, 1]):
            e = self.b.error("gimp.draw.gradient", dict(base, positions=bad))
            self.assertEqual(e["code"], "VALIDATION_ERROR", bad)
        named = {"layer": "Background", "start": [0, 0], "end": [9, 0], "gradient": "Abstract 1", "positions": [0, 1]}
        self.assertEqual(self.b.error("gimp.draw.gradient", named)["code"], "VALIDATION_ERROR")

    def test_brush_list_names_the_brushes_that_cannot_repeat(self):
        r = self.b.call("gimp.brush.list", {"limit": 500})
        self.assertIn("Acrylic 03", r["random"])
        self.assertIn("Sparks", r["random"])
        self.assertNotIn("2. Hardness 100", r["random"])
        for name in ("Acrylic 03", "Chalk 01", "Smoke"):
            seen = set()
            for _ in range(3):
                self.new()
                self.paint(points=[[10, 30], [60, 60], [90, 40]], size=40, brush=name)
                seen.add(self.digest())
            self.assertEqual(len(seen) > 1, name in r["random"], name)


if __name__ == "__main__":
    unittest.main()

import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402


class TextTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()

    @classmethod
    def tearDownClass(cls):
        cls.b.close()

    def setUp(self):
        self.b.call("_doc.new", {"width": 300, "height": 200, "background": "white"})

    def layer(self, name):
        return next(l for l in self.b.call("_debug.layers")["layers"] if l["name"] == name)

    def test_new(self):
        r = self.b.call("gimp.text.new", {"text": "HHHH", "x": 20, "y": 30, "size": 80, "color": "#ff0000"})
        self.assertEqual(r["layer"], "HHHH")
        l = self.layer("HHHH")
        self.assertEqual(l["kind"], "text")
        self.assertGreater(r["width"], 0)
        self.assertGreater(r["height"], 0)
        self.assertEqual((l["x"], l["y"]), (20, 30))
        # an H stem is solid red somewhere on the left of the layer
        found = any(self.b.call("_debug.pixel", {"x": 20 + dx, "y": 30 + r["height"] // 2, "layer": "HHHH"})["rgba"] == [255, 0, 0, 255]
                    for dx in range(0, r["width"] // 4))
        self.assertTrue(found)

    def test_baseline_placement(self):
        r = self.b.call("gimp.text.new", {"text": "H", "name": "h", "size": 60, "baseline": 150, "x": 10})
        l = self.layer("h")
        self.assertEqual(l["y"] + r["baseline"], 150)
        # the H's last row of ink sits on the baseline
        last = max(y for y in range(l["y"], l["y"] + r["height"])
                   if any(self.b.call("_debug.pixel", {"x": 10 + dx, "y": y, "layer": "h"})["rgba"][3] > 127
                          for dx in range(0, r["width"], 2)))
        self.assertEqual(last + 1, 150)
        self.assertEqual(self.b.error("gimp.text.new", {"text": "H", "y": 5, "baseline": 50})["code"], "VALIDATION_ERROR")
        s = self.b.call("gimp.text.set", {"layer": "h", "size": 120})
        self.assertGreater(s["baseline"], r["baseline"])

    def test_fonts(self):
        self.b.call("gimp.text.new", {"text": "a", "font": "Sans-serif"})
        e = self.b.error("gimp.text.new", {"text": "a", "font": "Sans-serf Bld"})
        self.assertEqual(e["code"], "VALIDATION_ERROR")
        self.assertTrue(any("Sans" in n for n in e["details"]["close"]), e)
        e = self.b.error("gimp.text.new", {"text": "a", "font": "NoSuchFontAtAll"})
        self.assertEqual(e["code"], "VALIDATION_ERROR")
        r = self.b.call("gimp.font.list", {"query": "sans"})
        self.assertTrue(r["fonts"])
        self.assertGreaterEqual(r["total"], len(r["fonts"]))
        self.assertEqual(len(self.b.call("gimp.font.list", {"limit": 3})["fonts"]), 3)

    def test_box_and_set(self):
        long = "one two three four five six seven eight nine ten"
        free = self.b.call("gimp.text.new", {"text": long, "name": "free", "size": 24})
        boxed = self.b.call("gimp.text.new", {"text": long, "name": "boxed", "size": 24, "box": {"width": 120, "height": 50}})
        self.assertEqual(boxed["width"], 120)
        wrapped = self.b.call("gimp.text.set", {"layer": "boxed", "box": {"width": 120, "height": 400}})
        self.assertGreater(free["width"], wrapped["width"])
        self.b.call("gimp.text.new", {"text": "hi", "name": "t", "size": 20})
        w0 = self.layer("t")["width"]
        r = self.b.call("gimp.text.set", {"layer": "t", "text": "hi there friend", "size": 40, "color": "#00ff00",
                                          "justify": "center", "letter_spacing": 2, "line_spacing": 3, "font": "Serif"})
        self.assertGreater(r["width"], w0)
        self.assertEqual(self.b.error("gimp.text.set", {"layer": "Background", "text": "x"})["code"], "VALIDATION_ERROR")
        self.assertEqual(self.b.error("gimp.text.set", {"layer": "zz", "text": "x"})["code"], "NOT_FOUND")


if __name__ == "__main__":
    unittest.main()

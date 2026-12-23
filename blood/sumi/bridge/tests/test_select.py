import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402


class SelectTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()

    @classmethod
    def tearDownClass(cls):
        cls.b.close()

    def setUp(self):
        self.b.call("_doc.new", {"width": 100, "height": 80, "background": "#ff0000"})
        # right half blue, in its own layer
        self.b.call("gimp.layer.new", {"name": "blue", "width": 50, "height": 80, "x": 50, "fill": "#0000ff"})

    def c(self, op, p=None):
        return self.b.call("gimp.select." + op, p or {})

    def test_shapes_and_ops(self):
        r = self.c("rect", {"x": 10, "y": 10, "width": 30, "height": 20})
        self.assertEqual((r["empty"], r["bounds"]), (False, [10, 10, 40, 30]))
        r = self.c("rect", {"x": 30, "y": 20, "width": 30, "height": 30, "op": "add"})
        self.assertEqual(r["bounds"], [10, 10, 60, 50])
        r = self.c("rect", {"x": 0, "y": 0, "width": 20, "height": 20, "op": "subtract"})
        self.assertEqual(r["bounds"][2:], [60, 50])
        r = self.c("rect", {"x": 0, "y": 0, "width": 35, "height": 100, "op": "intersect"})
        self.assertEqual(r["bounds"][2], 35)
        r = self.c("ellipse", {"x": 10, "y": 10, "width": 40, "height": 20})
        self.assertEqual(r["bounds"], [10, 10, 50, 30])
        r = self.c("ellipse", {"x": 60, "y": 10, "width": 20, "height": 20, "op": "add"})
        self.assertEqual(r["bounds"], [10, 10, 80, 30])
        r = self.c("polygon", {"points": [[10, 10], [60, 10], [30, 50]]})
        self.assertEqual(r["bounds"], [10, 10, 60, 50])
        r = self.c("polygon", {"points": [[70, 60], [90, 60], [80, 75]], "op": "add"})
        self.assertEqual(r["bounds"], [10, 10, 90, 75])
        self.assertEqual(self.b.error("gimp.select.polygon", {"points": [[1, 1], [2, 2]]})["code"], "VALIDATION_ERROR")

    def test_feather(self):
        hard = self.c("rect", {"x": 30, "y": 30, "width": 20, "height": 20})["bounds"]
        soft = self.c("rect", {"x": 30, "y": 30, "width": 20, "height": 20, "feather": 8})["bounds"]
        self.assertGreater(soft[2] - soft[0], hard[2] - hard[0])
        # feather setting must not leak into the next call
        self.assertEqual(self.c("rect", {"x": 30, "y": 30, "width": 20, "height": 20})["bounds"], hard)

    def test_color_fuzzy_alpha(self):
        r = self.c("by_color", {"color": "#0000ff", "layer": "blue"})
        self.assertEqual(r["bounds"], [50, 0, 100, 80])
        r = self.c("by_color", {"color": "#0000ff", "sample_merged": True})
        self.assertEqual(r["bounds"], [50, 0, 100, 80])
        r = self.c("by_color", {"color": "#ff0000", "sample_merged": True})
        self.assertEqual(r["bounds"], [0, 0, 50, 80])
        r = self.c("by_color", {"color": "#ff0000", "layer": "Background", "criterion": "rgb_red", "threshold": 10})
        self.assertEqual(r["bounds"], [0, 0, 100, 80])
        r = self.c("fuzzy", {"x": 80, "y": 40, "sample_merged": True})
        self.assertEqual(r["bounds"], [50, 0, 100, 80])
        r = self.c("fuzzy", {"x": 80, "y": 40, "layer": "blue"})
        self.assertEqual(r["bounds"], [50, 0, 100, 80])
        r = self.c("fuzzy", {"x": 10, "y": 10, "sample_merged": True, "op": "replace"})
        self.assertEqual(r["bounds"], [0, 0, 50, 80])
        r = self.c("alpha", {"layer": "blue"})
        self.assertEqual(r["bounds"], [50, 0, 100, 80])
        self.assertEqual(self.b.error("gimp.select.alpha", {"layer": "zz"})["code"], "NOT_FOUND")

    def test_set_modify_bounds(self):
        self.assertEqual(self.c("bounds"), {"empty": True, "bounds": None})
        r = self.c("set", {"action": "all"})
        self.assertEqual(r["bounds"], [0, 0, 100, 80])
        r = self.c("set", {"action": "none"})
        self.assertEqual((r["empty"], r["bounds"]), (True, None))
        self.c("rect", {"x": 20, "y": 20, "width": 20, "height": 20})
        r = self.c("set", {"action": "invert"})
        self.assertEqual(r["bounds"], [0, 0, 100, 80])
        self.c("rect", {"x": 20, "y": 20, "width": 20, "height": 20})
        self.assertEqual(self.c("modify", {"action": "grow", "radius": 5})["bounds"], [15, 15, 45, 45])
        self.assertEqual(self.c("modify", {"action": "shrink", "radius": 5})["bounds"], [20, 20, 40, 40])
        b = self.c("modify", {"action": "border", "radius": 3})["bounds"]
        self.assertGreater(b[2] - b[0], 20)
        self.c("rect", {"x": 20, "y": 20, "width": 20, "height": 20})
        b = self.c("modify", {"action": "feather", "radius": 6})["bounds"]
        self.assertGreater(b[2] - b[0], 20)
        r = self.c("modify", {"action": "sharpen"})
        self.assertFalse(r["empty"])
        self.c("rect", {"x": 20, "y": 20, "width": 4, "height": 4})
        self.assertTrue(self.c("modify", {"action": "shrink", "radius": 10})["empty"])

    def test_from_path(self):
        self.b.call("gimp.path.new", {"name": "tri", "d": "M 10 10 L 90 10 L 50 70 Z"})
        r = self.c("from_path", {"path": "tri"})
        self.assertEqual(r["bounds"], [10, 10, 90, 70])
        self.assertEqual(self.b.error("gimp.select.from_path", {"path": "nope"})["code"], "NOT_FOUND")


if __name__ == "__main__":
    unittest.main()

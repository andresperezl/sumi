"""gimp.color.* ops."""

import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402


class ColorTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()

    @classmethod
    def tearDownClass(cls):
        cls.b.close()

    def new(self, color="#808080", size=32):
        self.b.call("_doc.new", {"width": size, "height": size, "background": color})

    def px(self, x=4, y=4):
        return self.b.call("_debug.pixel", {"x": x, "y": y})["rgba"]

    def near(self, got, want, tol=2):
        self.assertTrue(all(abs(a - b) <= tol for a, b in zip(got, want)), f"{got} != {want} (±{tol})")

    def test_invert(self):
        self.new("#102030")
        self.assertEqual(self.b.call("gimp.color.invert", {"layer": "Background"}), {"layer": "Background"})
        self.near(self.px(), [0xef, 0xdf, 0xcf, 255], 1)
        self.b.call("gimp.color.invert", {"layer": "Background"})
        self.near(self.px(), [0x10, 0x20, 0x30, 255], 1)

    def test_invert_linear_differs(self):
        self.new("#102030")
        self.b.call("gimp.color.invert", {"layer": "Background", "linear": True})
        self.assertGreater(abs(self.px()[0] - 0xef), 5)

    def test_adjust_brightness_contrast(self):
        self.new("#808080")
        self.b.call("gimp.color.adjust", {"layer": "Background", "brightness": 0.5})
        self.assertGreater(self.px()[0], 160)
        self.new("#808080")
        self.b.call("gimp.color.adjust", {"layer": "Background", "brightness": -0.5})
        self.assertLess(self.px()[0], 118)
        self.new("#c0c0c0")
        self.b.call("gimp.color.adjust", {"layer": "Background", "contrast": 0.6})
        self.assertGreater(self.px()[0], 0xc0 + 8)

    def test_adjust_hue_saturation_lightness(self):
        self.new("#ff0000")
        self.b.call("gimp.color.adjust", {"layer": "Background", "hue": 120})
        r, g, b, _ = self.px()
        self.assertGreater(g, 200)
        self.assertLess(r, 60)
        self.new("#ff0000")
        self.b.call("gimp.color.adjust", {"layer": "Background", "saturation": -100})
        r, g, b, _ = self.px()
        self.assertLess(max(r, g, b) - min(r, g, b), 6)
        self.new("#808080")
        self.b.call("gimp.color.adjust", {"layer": "Background", "lightness": 50})
        self.assertGreater(self.px()[0], 160)

    def test_adjust_with_nothing_is_a_no_op(self):
        self.new("#336699")
        self.b.call("gimp.color.adjust", {"layer": "Background"})
        self.near(self.px(), [0x33, 0x66, 0x99, 255], 1)

    def test_levels(self):
        self.new("#808080")
        self.b.call("gimp.color.levels", {"layer": "Background", "low_input": 0.5})
        self.assertLess(self.px()[0], 6)
        self.new("#ffffff")
        self.b.call("gimp.color.levels", {"layer": "Background", "high_output": 0.5})
        self.near(self.px(), [188, 188, 188, 255], 3)      # GIMP applies the 0-1 range in linear light
        self.new("#808080")
        self.b.call("gimp.color.levels", {"layer": "Background", "gamma": 2.0})
        self.assertGreater(self.px()[0], 150)
        self.new("#808080")
        self.b.call("gimp.color.levels", {"layer": "Background", "channel": "red", "high_input": 0.2})
        r, g, b, _ = self.px()
        self.assertGreater(r, 250)
        self.near([g, b], [128, 128], 2)

    def test_curves(self):
        self.new("#102030")
        self.b.call("gimp.color.curves", {"layer": "Background", "points": [[0, 1], [1, 0]]})
        self.near(self.px(), [0xef, 0xdf, 0xcf, 255], 6)
        self.new("#404040")
        self.b.call("gimp.color.curves", {"layer": "Background", "points": [[0, 0], [0.25, 0.75], [1, 1]]})
        self.assertGreater(self.px()[0], 0xc0 - 12)
        self.new("#808080")
        self.b.call("gimp.color.curves", {"layer": "Background", "channel": "blue", "points": [[0, 0], [0.5, 1], [1, 1]]})
        r, g, b, _ = self.px()
        self.assertGreater(b, 240)
        self.near([r, g], [128, 128], 2)

    def test_desaturate_modes(self):
        results = {}
        for mode in ("luminance", "luma", "lightness", "average", "value"):
            self.new("#ff8000")
            self.b.call("gimp.color.desaturate", {"layer": "Background", "mode": mode})
            r, g, b, _ = self.px()
            self.assertLess(max(r, g, b) - min(r, g, b), 3, mode)
            results[mode] = r
        self.assertGreater(len(set(results.values())), 2, results)
        self.new("#ff8000")
        self.b.call("gimp.color.desaturate", {"layer": "Background"})
        r, g, b, _ = self.px()
        self.assertEqual(r, results["luminance"])

    def test_respects_selection(self):
        self.new("#102030", 40)
        self.b.call("gimp.pdb.run", {"procedure": "gimp-image-select-rectangle",
                                      "args": {"operation": "replace", "x": 0, "y": 0, "width": 20, "height": 40}})
        self.b.call("gimp.color.invert", {"layer": "Background"})
        self.near(self.px(5, 5), [0xef, 0xdf, 0xcf, 255], 1)
        self.near(self.px(30, 5), [0x10, 0x20, 0x30, 255], 1)

    def test_errors(self):
        self.new()
        for op, p in (
                ("gimp.color.invert", {"layer": "nope"}),
                ("gimp.color.adjust", {"layer": "nope", "hue": 10}),
                ("gimp.color.levels", {"layer": "nope"}),
                ("gimp.color.curves", {"layer": "nope", "points": [[0, 0], [1, 1]]}),
                ("gimp.color.desaturate", {"layer": "nope"}),
        ):
            self.assertEqual(self.b.error(op, p)["code"], "NOT_FOUND", op)
        for op, p in (
                ("gimp.color.levels", {"layer": "Background", "low_input": 0.9, "high_input": 0.1}),
                ("gimp.color.levels", {"layer": "Background", "gamma": 0}),
                ("gimp.color.levels", {"layer": "Background", "channel": "cyan"}),
                ("gimp.color.curves", {"layer": "Background", "points": [[0, 0]]}),
                ("gimp.color.curves", {"layer": "Background", "points": [[0.5, 0], [0.2, 1]]}),
                ("gimp.color.curves", {"layer": "Background", "points": [[0, 0], [2, 1]]}),
                ("gimp.color.curves", {"layer": "Background", "points": [[0, 0, 1], [1, 1]]}),
                ("gimp.color.desaturate", {"layer": "Background", "mode": "sepia"}),
        ):
            self.assertEqual(self.b.error(op, p)["code"], "VALIDATION_ERROR", f"{op} {p}")
        self.near(self.px(), [128, 128, 128, 255], 1)


if __name__ == "__main__":
    unittest.main()

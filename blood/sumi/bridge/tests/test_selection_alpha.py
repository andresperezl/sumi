"""Empty-selection guard, colour alpha and flatten keep_alpha."""

import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402


class SelectionAlphaTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()

    @classmethod
    def tearDownClass(cls):
        cls.b.close()

    def setUp(self):
        self.b.call("_doc.new", {"width": 40, "height": 40, "background": "#ffffff"})
        self.b.call("gimp.layer.new", {"name": "ink", "fill": "transparent"})

    def px(self, x, y, layer="ink"):
        return self.b.call("_debug.pixel", {"x": x, "y": y, "layer": layer})["rgba"]

    def empty_select(self):
        r = self.b.call("gimp.select.ellipse", {"x": 100, "y": 100, "width": 10, "height": 10})
        self.assertTrue(r["empty"])

    # ---- empty selection guard

    def test_selection_scoped_ops_refuse_after_an_empty_select(self):
        self.empty_select()
        for op, params in [
            ("gimp.draw.fill", {"layer": "ink", "color": "#000000"}),
            ("gimp.draw.clear", {"layer": "Background"}),
            ("gimp.draw.gradient", {"layer": "ink", "start": [0, 0], "end": [40, 0], "colors": ["#000", "#fff"]}),
            ("gimp.draw.paint", {"layer": "ink", "points": [[5, 5]]}),
            ("gimp.filter.apply", {"layer": "Background", "op": "gegl:gaussian-blur"}),
            ("gimp.color.invert", {"layer": "Background"}),
            ("gimp.color.adjust", {"layer": "Background", "brightness": 0.2}),
            ("gimp.pixels.histogram", {"layer": "Background"}),
            ("gimp.layer.mask", {"layer": "ink", "action": "add", "init": "selection"}),
            ("gimp.pdb.run", {"procedure": "gimp-drawable-invert", "args": {"drawable": "Background"}}),
        ]:
            e = self.b.error(op, params)
            self.assertEqual(e["code"], "INVALID_STATE", op)
            self.assertIn("gimp.select.set", e["details"]["fix"], op)
        # Nothing was painted.
        self.assertEqual(self.px(5, 5), [0, 0, 0, 0])
        self.assertEqual(self.px(5, 5, "Background"), [255, 255, 255, 255])
        # Ops that do not act within the selection still run.
        self.b.call("gimp.layer.set", {"layer": "ink", "opacity": 50})
        self.b.call("gimp.layer.mask", {"layer": "ink", "action": "add", "init": "white"})

    def test_explicit_none_means_the_whole_layer(self):
        self.empty_select()
        self.b.call("gimp.select.set", {"action": "none"})
        self.b.call("gimp.draw.fill", {"layer": "ink", "color": "#000000"})
        self.assertEqual(self.px(5, 5), [0, 0, 0, 255])

    def test_a_real_selection_disarms_and_limits(self):
        self.empty_select()
        self.b.call("gimp.select.rect", {"x": 0, "y": 0, "width": 10, "height": 10})
        self.b.call("gimp.draw.fill", {"layer": "ink", "color": "#000000"})
        self.assertEqual(self.px(5, 5), [0, 0, 0, 255])
        self.assertEqual(self.px(20, 20), [0, 0, 0, 0])

    def test_operations_that_end_empty_arm_it(self):
        self.b.call("gimp.select.rect", {"x": 0, "y": 0, "width": 10, "height": 10})
        r = self.b.call("gimp.select.rect", {"x": 0, "y": 0, "width": 10, "height": 10, "op": "subtract"})
        self.assertTrue(r["empty"])
        self.assertEqual(self.b.error("gimp.draw.fill", {"layer": "ink", "color": "#000"})["code"], "INVALID_STATE")
        # The PDB's explicit select-none disarms too; PDB selection procedures are never blocked.
        self.b.call("gimp.pdb.run", {"procedure": "gimp-selection-none", "args": {}})
        self.b.call("gimp.draw.fill", {"layer": "ink", "color": "#000"})

    def test_a_new_document_resets_the_guard(self):
        self.empty_select()
        self.b.call("_doc.new", {"width": 8, "height": 8})
        self.b.call("gimp.draw.fill", {"layer": "Background", "color": "#000"})

    def test_untouched_empty_selection_still_means_everything(self):
        # No select call at all: GIMP's convention applies (nothing armed the guard).
        self.b.call("gimp.draw.fill", {"layer": "ink", "color": "#000"})
        self.assertEqual(self.px(30, 30), [0, 0, 0, 255])

    # ---- colour alpha

    def test_colour_alpha_is_honoured(self):
        half = "rgba(0,0,0,0.5)"
        self.b.call("gimp.draw.fill", {"layer": "ink", "color": half})
        self.assertEqual(self.px(5, 5)[3], 128)
        self.b.call("gimp.draw.fill", {"layer": "ink", "fill": "transparent"})
        self.b.call("gimp.draw.fill", {"layer": "ink", "color": half, "opacity": 50})
        self.assertIn(self.px(5, 5)[3], (63, 64))
        self.b.call("gimp.draw.fill", {"layer": "ink", "fill": "transparent"})
        self.b.call("gimp.draw.paint", {"layer": "ink", "points": [[5, 20], [35, 20]], "color": half, "size": 6})
        self.assertEqual(self.px(20, 20)[3], 128)
        self.b.call("gimp.path.new", {"name": "p", "d": "M 2 30 L 38 30"})
        self.b.call("gimp.path.stroke", {"path": "p", "layer": "ink", "color": half, "width": 4})
        self.assertEqual(self.px(20, 30)[3], 128)
        self.b.call("gimp.select.rect", {"x": 5, "y": 5, "width": 10, "height": 10})
        self.b.call("gimp.layer.new", {"name": "s", "fill": "transparent"})
        self.b.call("gimp.draw.stroke_selection", {"layer": "s", "color": half, "width": 4})
        self.assertEqual(self.px(5, 10, "s")[3], 128)

    def test_gradient_keeps_each_end_alpha(self):
        self.b.call("gimp.draw.gradient", {"layer": "ink", "start": [0, 0], "end": [40, 0],
                                           "colors": ["rgba(255,0,0,0)", "rgba(255,0,0,1)"]})
        self.assertLess(self.px(1, 5)[3], 20)
        self.assertGreater(self.px(38, 5)[3], 235)
        # The temporary gradient is deleted, not left in the session's GIMP profile.
        leftovers = []
        for root, _dirs, files in os.walk(os.path.join(self.b.tmp, "profile")):
            leftovers += [f for f in files if "sumi-tmp" in f]
        self.assertEqual(leftovers, [])

    def test_text_colour_alpha_is_refused(self):
        e = self.b.error("gimp.text.new", {"text": "W", "color": "rgba(0,0,0,0.5)"})
        self.assertEqual(e["code"], "VALIDATION_ERROR")
        self.assertIn("opacity", e["details"]["fix"])
        self.b.call("gimp.text.new", {"text": "W", "color": "#000000", "name": "t"})
        self.assertEqual(self.b.error("gimp.text.set", {"layer": "t", "color": "#00000080"})["code"], "VALIDATION_ERROR")

    # ---- flatten

    def test_flatten_removes_alpha_and_keep_alpha_keeps_it(self):
        self.b.call("gimp.layer.new", {"name": "hidden", "fill": "#ff0000"})
        self.b.call("gimp.layer.set", {"layer": "hidden", "visible": False})
        self.b.call("gimp.draw.clear", {"layer": "Background"})
        self.b.call("gimp.select.rect", {"x": 0, "y": 0, "width": 10, "height": 10})
        self.b.call("gimp.draw.fill", {"layer": "ink", "color": "#0000ff"})
        self.b.call("gimp.select.set", {"action": "none"})
        self.b.call("_snapshot.take", {"id": 1})
        r = self.b.call("gimp.image.flatten", {"keep_alpha": True})
        ls = self.b.call("_debug.layers")["layers"]
        self.assertEqual([l["name"] for l in ls], [r["layer"]])
        self.assertTrue(ls[0]["has_alpha"])
        self.assertEqual(self.px(5, 5, r["layer"]), [0, 0, 255, 255])
        self.assertEqual(self.px(30, 30, r["layer"])[3], 0)
        self.b.call("_snapshot.restore", {"id": 1})
        r = self.b.call("gimp.image.flatten", {})
        ls = self.b.call("_debug.layers")["layers"]
        self.assertFalse(ls[0]["has_alpha"])
        self.assertEqual(self.px(30, 30, r["layer"]), [255, 255, 255, 255])
        self.assertEqual(self.b.error("gimp.image.flatten", {"keep_alpha": True, "background": "#fff"})["code"],
                         "VALIDATION_ERROR")
        self.assertEqual(self.b.error("gimp.image.flatten", {"background": "rgba(0,0,0,0.5)"})["code"],
                         "VALIDATION_ERROR")


if __name__ == "__main__":
    unittest.main()

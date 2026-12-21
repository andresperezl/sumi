"""gimp.draw.* ops. Selections are made with gimp.pdb.run so this file needs no other op."""

import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402

W, H = 100, 80


class DrawTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()

    @classmethod
    def tearDownClass(cls):
        cls.b.close()

    def new(self, background="#ffffff"):
        self.b.call("_doc.new", {"width": W, "height": H, "background": background})

    def px(self, x, y, layer=None):
        p = {"x": x, "y": y}
        if layer:
            p["layer"] = layer
        return self.b.call("_debug.pixel", p)["rgba"]

    def select_rect(self, x, y, w, h, op="replace"):
        self.b.call("gimp.pdb.run", {"procedure": "gimp-image-select-rectangle",
                                      "args": {"operation": op, "x": x, "y": y, "width": w, "height": h}})

    def assertNear(self, got, want, tol=2):
        self.assertTrue(all(abs(a - b) <= tol for a, b in zip(got, want)), f"{got} != {want} (±{tol})")

    # ---- fill / clear --------------------------------------------------------------------

    def test_brush_list_names_paintable_brushes(self):
        r = self.b.call("gimp.brush.list", {"limit": 500})
        self.assertGreater(r["total"], 10)
        self.assertEqual(r["brushes"], sorted(r["brushes"]))
        acrylic = self.b.call("gimp.brush.list", {"query": "acrylic"})
        self.assertTrue(acrylic["brushes"] and all("acrylic" in n.lower() for n in acrylic["brushes"]))
        self.b.call("gimp.draw.paint", {"layer": "Background", "points": [[2, 2], [20, 20]], "brush": acrylic["brushes"][0]})
        self.assertEqual(len(self.b.call("gimp.brush.list", {"limit": 2})["brushes"]), 2)

    def test_fill_color_white_transparent(self):
        self.new()
        self.assertEqual(self.b.call("gimp.draw.fill", {"layer": "Background", "color": "#ff0000"}), {"layer": "Background"})
        self.assertEqual(self.px(3, 3), [255, 0, 0, 255])
        self.b.call("gimp.draw.fill", {"layer": "Background", "fill": "white"})
        self.assertEqual(self.px(3, 3), [255, 255, 255, 255])
        self.b.call("gimp.draw.fill", {"layer": "Background", "fill": "transparent"})
        self.assertEqual(self.px(3, 3)[3], 0)
        self.assertTrue(self.b.call("_debug.layers")["layers"][0]["has_alpha"])

    def test_fill_color_with_alpha_and_names(self):
        self.new()
        self.b.call("gimp.draw.fill", {"layer": "Background", "color": "blue"})
        self.assertEqual(self.px(0, 0), [0, 0, 255, 255])
        self.b.call("gimp.draw.fill", {"layer": "Background", "color": "#00ff0080"})
        # a half-transparent colour fill on an opaque layer keeps the layer opaque
        self.assertEqual(self.px(0, 0)[3], 255)

    def test_fill_respects_selection(self):
        self.new()
        self.select_rect(20, 20, 30, 30)
        self.b.call("gimp.draw.fill", {"layer": "Background", "color": "#00ff00"})
        self.assertEqual(self.px(30, 30), [0, 255, 0, 255])
        self.assertEqual(self.px(10, 10), [255, 255, 255, 255])
        self.assertEqual(self.px(60, 60), [255, 255, 255, 255])
        self.assertEqual(self.px(19, 30), [255, 255, 255, 255])
        self.assertEqual(self.px(20, 30), [0, 255, 0, 255])

    def test_fill_pattern(self):
        self.new()
        e = self.b.error("gimp.draw.fill", {"layer": "Background", "fill": "pattern", "pattern": "No Such Pattern"})
        self.assertEqual(e["code"], "NOT_FOUND")
        self.assertIn("close", e["details"])
        self.assertEqual(self.b.error("gimp.draw.fill", {"layer": "Background", "fill": "pattern"})["code"], "VALIDATION_ERROR")
        self.b.call("gimp.draw.fill", {"layer": "Background", "fill": "pattern", "pattern": "Pine"})
        samples = {tuple(self.px(x, y)) for x in range(0, 60, 3) for y in range(0, 60, 3)}
        self.assertGreater(len(samples), 5, "a pattern fill is not a flat colour")
        self.assertNotEqual(self.px(3, 3), [255, 255, 255, 255])
        self.select_rect(0, 0, 10, 10)
        self.b.call("gimp.draw.fill", {"layer": "Background", "fill": "white"})
        self.b.call("gimp.draw.fill", {"layer": "Background", "fill": "pattern", "pattern": "Pine"})  # selection only
        self.assertNotEqual(self.px(3, 3), [255, 255, 255, 255])

    def test_fill_opacity_and_mode(self):
        self.new()
        self.b.call("gimp.draw.fill", {"layer": "Background", "color": "#000000", "opacity": 0})
        self.assertEqual(self.px(5, 5), [255, 255, 255, 255])
        self.b.call("gimp.draw.fill", {"layer": "Background", "color": "#000000", "opacity": 50})
        v = self.px(5, 5)[0]
        self.assertTrue(100 < v < 200, v)
        self.new()
        self.b.call("gimp.draw.fill", {"layer": "Background", "color": "#ff8000", "mode": "multiply"})
        self.assertNear(self.px(5, 5), [255, 128, 0, 255])
        self.b.call("gimp.draw.fill", {"layer": "Background", "color": "#808080", "mode": "multiply"})
        self.assertLess(self.px(5, 5)[0], 200)
        self.assertEqual(self.b.error("gimp.draw.fill", {"layer": "Background", "color": "red", "mode": "nope"})["code"], "VALIDATION_ERROR")

    def test_fill_errors(self):
        self.new()
        self.assertEqual(self.b.error("gimp.draw.fill", {"layer": "nope", "color": "red"})["code"], "NOT_FOUND")
        self.assertEqual(self.b.error("gimp.draw.fill", {"layer": "Background"})["code"], "VALIDATION_ERROR")
        self.assertEqual(self.b.error("gimp.draw.fill", {"layer": "Background", "color": "notacolor"})["code"], "VALIDATION_ERROR")
        self.assertEqual(self.px(1, 1), [255, 255, 255, 255])

    def test_clear(self):
        self.new()
        self.select_rect(10, 10, 20, 20)
        self.b.call("gimp.draw.clear", {"layer": "Background"})
        self.assertEqual(self.px(15, 15)[3], 0)
        self.assertEqual(self.px(50, 50), [255, 255, 255, 255])
        self.b.call("gimp.pdb.run", {"procedure": "gimp-selection-none"})
        self.b.call("gimp.draw.clear", {"layer": "Background"})
        self.assertEqual(self.px(50, 50)[3], 0)
        self.assertEqual(self.px(0, 0)[3], 0)

    def test_fill_uses_layer_offset(self):
        self.new()
        self.b.call("gimp.pdb.run", {"procedure": "gimp-layer-set-offsets", "args": {"layer": "Background", "offx": 30, "offy": 20}})
        self.b.call("gimp.draw.fill", {"layer": "Background", "color": "red"})
        self.assertEqual(self.px(40, 30, "Background"), [255, 0, 0, 255])

    # ---- gradient -----------------------------------------------------------------------------

    def gradient(self, **kw):
        self.new()
        p = {"layer": "Background", "start": [0, 40], "end": [99, 40], "colors": ["#ff0000", "#0000ff"]}
        p.update(kw)
        self.b.call("gimp.draw.gradient", p)
        return [self.px(x, 40) for x in (0, 25, 50, 75, 99)]

    def test_linear_red_to_blue(self):
        row = self.gradient()
        self.assertGreater(row[0][0], 240)
        self.assertLess(row[0][2], 20)
        self.assertGreater(row[4][2], 240)
        self.assertLess(row[4][0], 20)
        self.assertEqual(row[2][3], 255)
        # monotone: red falls, blue rises
        self.assertTrue(all(row[i][0] >= row[i + 1][0] for i in range(4)))
        self.assertTrue(all(row[i][2] <= row[i + 1][2] for i in range(4)))

    def test_reverse_swaps_ends(self):
        row = self.gradient(reverse=True)
        self.assertGreater(row[0][2], 240)
        self.assertGreater(row[4][0], 240)

    def test_radial_and_repeat_differ(self):
        linear = self.gradient()
        radial = self.gradient(shape="radial", start=[50, 40], end=[99, 40])
        self.assertGreater(radial[2][0], 240)           # centre is the start colour
        self.assertGreater(radial[4][2], 240)           # at the end radius it is the end colour
        self.assertNotEqual(linear, radial)
        saw = self.gradient(end=[25, 40], repeat="sawtooth")
        tri = self.gradient(end=[25, 40], repeat="triangular")
        none = self.gradient(end=[25, 40])
        self.assertNotEqual(saw, none)
        self.assertNotEqual(saw, tri)
        # x=20 is 80% along: mostly blue; x=30 wraps (sawtooth: red again) or mirrors (triangular: blue)
        for x, want in ((20, "blue"),):
            self.assertGreater(self.px(x, 40)[2], 150)
        self.assertGreater(self.sample_after("sawtooth", 30)[0], 150)
        self.assertGreater(self.sample_after("triangular", 30)[2], 150)
        self.assertGreater(self.sample_after("none", 30)[2], 240)

    def sample_after(self, repeat, x):
        self.gradient(end=[25, 40], repeat=repeat)
        return self.px(x, 40)

    def test_all_shapes_run(self):
        for shape in ("linear", "bilinear", "radial", "square", "conical_symmetric", "conical_asymmetric",
                      "shapeburst_angular", "shapeburst_spherical", "shapeburst_dimpled", "spiral_clockwise",
                      "spiral_anticlockwise"):
            self.gradient(shape=shape, start=[50, 40], end=[90, 40])

    def test_gradient_respects_selection_and_opacity(self):
        self.new()
        self.select_rect(0, 0, 50, 80)
        self.b.call("gimp.draw.gradient", {"layer": "Background", "start": [0, 0], "end": [49, 0], "colors": ["#ff0000", "#0000ff"]})
        self.assertGreater(self.px(1, 40)[0], 200)
        self.assertEqual(self.px(70, 40), [255, 255, 255, 255])
        self.new()
        self.b.call("gimp.draw.gradient", {"layer": "Background", "start": [0, 0], "end": [99, 0],
                                            "colors": ["#000000", "#000000"], "opacity": 0})
        self.assertEqual(self.px(40, 40), [255, 255, 255, 255])

    def test_gradient_uses_image_coordinates_on_offset_layer(self):
        self.new()
        self.b.call("gimp.pdb.run", {"procedure": "gimp-layer-set-offsets", "args": {"layer": "Background", "offx": 20, "offy": 0}})
        self.b.call("gimp.draw.gradient", {"layer": "Background", "start": [20, 40], "end": [119, 40], "colors": ["#ff0000", "#0000ff"]})
        first = self.px(20, 40, "Background")
        last = self.px(99, 40, "Background")
        self.assertGreater(first[0], 240)                 # the start colour at the start point
        self.assertLess(first[2], 20)
        self.assertGreater(last[2], 150)                  # blue approaches at image x=99 (end is x=119)

    def test_named_gradient_and_errors(self):
        self.new()
        self.b.call("gimp.draw.gradient", {"layer": "Background", "start": [0, 0], "end": [99, 0], "gradient": "Abstract 1"})
        self.assertEqual(self.b.error("gimp.draw.gradient", {"layer": "Background", "start": [0, 0], "end": [9, 0], "gradient": "nope"})["code"], "NOT_FOUND")
        self.assertEqual(self.b.error("gimp.draw.gradient", {"layer": "Background", "start": [0, 0], "end": [9, 0]})["code"], "VALIDATION_ERROR")
        self.assertEqual(self.b.error("gimp.draw.gradient", {"layer": "Background", "start": [0, 0], "end": [9, 0],
                                                            "colors": ["red", "blue"], "gradient": "Abstract 1"})["code"], "VALIDATION_ERROR")
        self.assertEqual(self.b.error("gimp.draw.gradient", {"layer": "Background", "start": [0], "end": [9, 0], "colors": ["red", "blue"]})["code"], "VALIDATION_ERROR")

    # ---- stroke selection --------------------------------------------------------------------------

    def test_stroke_selection(self):
        self.new("transparent")
        self.select_rect(20, 20, 50, 40)
        self.b.call("gimp.draw.stroke_selection", {"layer": "Background", "color": "#ff0000", "width": 6})
        self.assertGreater(self.px(20, 40)[3], 200)       # on the outline
        self.assertGreater(self.px(45, 20)[3], 200)
        self.assertEqual(self.px(45, 40)[3], 0)           # interior untouched
        self.assertEqual(self.px(5, 5)[3], 0)             # far outside untouched
        self.assertGreater(self.px(20, 40)[0], 200)

    def test_stroke_selection_needs_a_selection(self):
        self.new()
        self.b.call("gimp.pdb.run", {"procedure": "gimp-selection-none"})
        self.assertEqual(self.b.error("gimp.draw.stroke_selection", {"layer": "Background"})["code"], "INVALID_STATE")

    # ---- paint -------------------------------------------------------------------------------------

    def paint(self, tool, **kw):
        self.new("transparent" if tool == "x" else "#ffffff")
        self.b.call("gimp.draw.fill", {"layer": "Background", "color": "#ff0000"})
        p = {"layer": "Background", "points": [[10, 40], [90, 40]], "tool": tool, "color": "#0000ff", "size": 8}
        p.update(kw)
        self.b.call("gimp.draw.paint", p)

    def test_paint_each_tool_marks_the_stroke_only(self):
        for tool in ("paintbrush", "pencil", "airbrush"):
            self.paint(tool, size=12)
            self.assertNotEqual(self.px(50, 40), [255, 0, 0, 255], tool)
            self.assertEqual(self.px(50, 10), [255, 0, 0, 255], tool)
            self.assertEqual(self.px(50, 70), [255, 0, 0, 255], tool)
            self.assertEqual(self.px(2, 40), [255, 0, 0, 255], tool)
        self.paint("paintbrush")
        self.assertNear(self.px(50, 40), [0, 0, 255, 255])

    def test_paint_eraser(self):
        self.paint("eraser")
        self.assertLess(self.px(50, 40)[3], 40)
        self.assertEqual(self.px(50, 10), [255, 0, 0, 255])

    def test_paint_polyline_dab_and_options(self):
        self.paint("paintbrush", points=[[50, 40]], size=20)
        self.assertNear(self.px(50, 40), [0, 0, 255, 255])
        self.assertEqual(self.px(80, 40), [255, 0, 0, 255])
        self.paint("paintbrush", points=[[10, 10], [60, 10], [60, 60]], size=6)
        self.assertNear(self.px(35, 10), [0, 0, 255, 255])
        self.assertNear(self.px(60, 35), [0, 0, 255, 255])
        self.assertEqual(self.px(20, 40), [255, 0, 0, 255])
        self.paint("paintbrush", size=30, hardness=0.0)
        edge = self.px(50, 40 + 14)
        self.assertNotEqual(edge, [255, 0, 0, 255])
        self.paint("paintbrush", opacity=0)
        self.assertEqual(self.px(50, 40), [255, 0, 0, 255])
        self.paint("paintbrush", brush="2. Block 01")
        self.assertNotEqual(self.px(50, 40), [255, 0, 0, 255])

    def test_paint_respects_selection(self):
        self.new()
        self.select_rect(0, 0, 50, 80)
        self.b.call("gimp.draw.paint", {"layer": "Background", "points": [[10, 40], [90, 40]], "color": "#000000", "size": 10})
        self.assertEqual(self.px(30, 40), [0, 0, 0, 255])
        self.assertEqual(self.px(70, 40), [255, 255, 255, 255])

    def test_paint_errors(self):
        self.new()
        self.assertEqual(self.b.error("gimp.draw.paint", {"layer": "nope", "points": [[1, 1]]})["code"], "NOT_FOUND")
        self.assertEqual(self.b.error("gimp.draw.paint", {"layer": "Background", "points": []})["code"], "VALIDATION_ERROR")
        self.assertEqual(self.b.error("gimp.draw.paint", {"layer": "Background", "points": [[1]]})["code"], "VALIDATION_ERROR")
        self.assertEqual(self.b.error("gimp.draw.paint", {"layer": "Background", "points": [[1, 1]], "brush": "nope"})["code"], "NOT_FOUND")
        self.assertEqual(self.b.error("gimp.draw.paint", {"layer": "Background", "points": [[1, 1]], "tool": "spray"})["code"], "VALIDATION_ERROR")


if __name__ == "__main__":
    unittest.main()

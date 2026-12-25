"""Defects found in real use, one test each."""

import base64
import os
import re
import struct
import sys
import unittest
import zlib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402



def reads_only(name):
    with open(os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "sumi_bridge", "util.py")) as f:
        source = f.read()
    ns = {"re": re}
    exec(source[source.index("_READS = "):source.index("class OpError")], ns)
    return ns["reads_only"](name)


class FoundInUseTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()

    @classmethod
    def tearDownClass(cls):
        cls.b.close()

    def new(self, w=64, h=64, bg="#808080"):
        self.b.call("_doc.new", {"width": w, "height": h, "background": bg})

    def px(self, x, y, layer=None):
        return self.b.call("_debug.pixel", dict({"x": x, "y": y}, **({"layer": layer} if layer else {})))["rgba"]

    def tmp(self, name):
        return os.path.join(self.b.tmp, name)

    def test_offset_through_the_pdb_does_not_kill_the_host(self):
        run = lambda **a: self.b.raw("gimp.pdb.run", {"procedure": "gimp-drawable-offset", "args": dict(  # noqa: E731
            {"drawable": "Background", "offset-x": 8, "offset-y": 8}, **a)})
        self.new()
        self.assertTrue(run(**{"fill-type": "transparent"})["ok"])
        self.assertTrue(run(**{"fill-type": "wrap-around", "wrap-around": True})["ok"])
        e = run(**{"fill-type": "color"})["error"]
        self.assertEqual((e["code"], e["details"]["missing"]), ("VALIDATION_ERROR", ["color"]))
        e = self.b.error("gimp.pdb.run", {"procedure": "gimp-image-select-color",
                                          "args": {"operation": "replace", "drawable": "Background"}})
        self.assertIn("color", e["details"]["missing"])

    def test_layer_offset(self):
        self.new(bg="#000000")
        self.b.call("gimp.select.rect", {"x": 0, "y": 0, "width": 8, "height": 8})
        self.b.call("gimp.draw.fill", {"layer": "Background", "color": "#ffffff"})
        self.b.call("gimp.select.set", {"action": "none"})
        self.b.call("gimp.layer.offset", {"layer": "Background", "x": -4, "y": 32})
        self.assertEqual([self.px(*p)[0] for p in ((1, 34), (62, 34), (30, 34), (1, 2))], [255, 255, 0, 0])
        self.b.call("gimp.layer.offset", {"layer": "Background", "x": 10, "y": 0, "edge": "transparent"})
        self.assertEqual(self.px(3, 3, "Background")[3], 0)
        self.b.call("gimp.layer.offset", {"layer": "Background", "x": 10, "y": 0, "edge": "color", "color": "#00ff00"})
        self.assertEqual(self.px(3, 3)[:3], [0, 255, 0])
        self.assertEqual(self.b.error("gimp.layer.offset", {"layer": "Background", "x": 1, "y": 0, "edge": "color"})["code"],
                         "VALIDATION_ERROR")

    def test_incomplete_path_data_is_refused(self):
        self.new(200, 200)
        for d in ("M 100 100 C 150 100 150 150", "M 10 10 L 20 20 30", "M 10", "M 1 1 L", "M 1 1 Z 4", "M 1 1 A 5 5 0 0 1 9",
                  "M 1 1 L 2 2 - 3"):
            self.assertEqual(self.b.error("gimp.path.new", {"name": "r", "d": d})["code"], "VALIDATION_ERROR", d)
        for d in ("M10,10L20-20.5.5.5", "m1 1a1 1 0 01.5.5 1 1 0 0 1 3 3z", "M 1 1 2 2 3 3 H5V6S1 2 3 4T5 5Q1 1 2 2",
                  "M1e1 1E-1 l-1-1"):
            self.b.call("gimp.path.new", {"name": "ok", "d": d})

    def test_mask_is_a_target(self):
        self.new(100, 10, "#000000")
        self.b.call("gimp.layer.new", {"name": "a", "fill": "#ffffff"})
        grad = {"layer": "a", "target": "mask", "start": [0, 0], "end": [100, 0], "colors": ["#000000", "#ffffff"]}
        self.assertEqual(self.b.error("gimp.draw.gradient", grad)["code"], "INVALID_STATE")
        self.b.call("gimp.layer.mask", {"layer": "a", "action": "add"})
        self.b.call("gimp.draw.gradient", grad)
        self.assertEqual(self.px(50, 5, "a")[:3], [255, 255, 255])
        left, right = self.px(5, 5)[0], self.px(95, 5)[0]
        self.assertTrue(left < 80 < 180 < right, (left, right))
        self.b.call("gimp.draw.fill", {"layer": "a", "target": "mask", "color": "#000000"})
        self.b.call("gimp.draw.paint", {"layer": "a", "target": "mask", "points": [[50, 5]], "size": 8, "color": "#ffffff"})
        self.assertEqual((self.px(50, 5)[0], self.px(5, 5)[0]), (255, 0))
        self.b.call("gimp.filter.apply", {"layer": "a", "target": "mask", "op": "gegl:gaussian-blur",
                                          "props": {"std-dev-x": 4, "std-dev-y": 0}})
        self.assertTrue(0 < self.px(57, 5)[0] < 255)

    def test_text_layers_resize_and_positions_round(self):
        self.new(300, 200)
        self.b.call("gimp.text.new", {"text": "A", "name": "t", "size": 40, "x": 20, "y": 20})
        self.b.call("gimp.layer.resize", {"layer": "t", "width": 200, "height": 120, "offset_x": 10, "offset_y": 10})
        l = next(x for x in self.b.call("_debug.layers")["layers"] if x["name"] == "t")
        self.assertEqual((l["width"], l["height"], l["x"], l["y"]), (200, 120, 10, 10))
        self.b.call("gimp.layer.set", {"layer": "t", "x": 12.6, "y": -3.4})
        l = next(x for x in self.b.call("_debug.layers")["layers"] if x["name"] == "t")
        self.assertEqual((l["x"], l["y"]), (13, -3))

    def test_single_layer_export(self):
        self.new(60, 40, "#ff0000")
        self.b.call("gimp.layer.new_group", {"name": "g", "opacity": 50})
        self.b.call("gimp.layer.new", {"name": "blue", "parent": "g", "fill": "#0000ff", "width": 20, "height": 20, "x": 5,
                                       "y": 5, "mode": "multiply"})
        self.b.call("gimp.layer.set", {"layer": "blue", "visible": False})
        before = self.b.call("_debug.layers")
        out = self.tmp("blue.png")
        r = self.b.call("_doc.export", {"path": out, "format": "png", "options": {"layer": "blue"}})
        self.assertEqual((r["width"], r["height"]), (60, 40))
        self.assertEqual(self.b.call("_debug.layers"), before)
        e = self.b.error("_doc.export", {"path": out, "format": "png", "options": {"layer": "nope"}})
        self.assertEqual(e["code"], "NOT_FOUND")
        self.b.call("_doc.open", {"path": out})
        self.assertEqual(self.px(10, 10), [0, 0, 255, 255])
        self.assertEqual(self.px(40, 30)[3], 0)

    def test_webp_quality_is_honoured(self):
        self.new(256, 256)
        self.b.call("gimp.filter.apply", {"layer": "Background", "op": "gegl:noise-rgb", "props": {"red": 0.3, "seed": 1}})
        size = lambda q: self.b.call("_doc.export", {"path": self.tmp(f"q{q}.webp"), "format": "webp",  # noqa: E731
                                                     "options": {"quality": q}})["bytes"]
        low, high = size(10), size(95)
        self.assertGreater(high, 4 * low)

    def test_damaged_files(self):
        self.new(400, 400)
        self.b.call("gimp.filter.apply", {"layer": "Background", "op": "gegl:noise-rgb", "props": {"red": 0.3, "seed": 1}})
        for fmt in ("jpg", "png"):
            good = self.tmp("good." + fmt)
            self.b.call("_doc.export", {"path": good, "format": fmt, "options": {}})
            data = open(good, "rb").read()
            self.assertEqual(self.b.call("_doc.open", {"path": good})["warnings"], [])
            cut = self.tmp("cut." + fmt)
            open(cut, "wb").write(data[:len(data) * 2 // 3])
            r = self.b.raw("_doc.open", {"path": cut})
            if r["ok"]:
                self.assertIn("truncated", r["result"]["warnings"][0]["message"])
                self.assertIn("truncated", self.b.call("gimp.layer.from_file", {"path": cut})["warnings"][0]["message"])
        # An end marker inside the EXIF thumbnail says nothing about the picture.
        jpg = open(self.tmp("cut.jpg"), "rb").read()
        app1 = b"\xff\xe1" + struct.pack(">H", 6) + b"\xff\xd9\xff\xd9"
        open(self.tmp("cut2.jpg"), "wb").write(jpg[:2] + app1 + jpg[2:])
        self.assertIn("truncated", self.b.call("_doc.open", {"path": self.tmp("cut2.jpg")})["warnings"][0]["message"])
        open(self.tmp("zero.jpg"), "wb").close()
        open(self.tmp("text.jpg"), "w").write("<html>429</html>")
        for name, word in (("zero.jpg", "empty"), ("text.jpg", "not an image")):
            e = self.b.error("_doc.open", {"path": self.tmp(name)})
            self.assertEqual(e["code"], "VALIDATION_ERROR")
            self.assertIn(word, e["message"])

    def test_group_mode(self):
        self.new(20, 20, "#000000")
        for name, mode in (("iso", "normal"), ("pass", "pass_through")):
            self.b.call("gimp.layer.new_group", {"name": name, "mode": mode})
        modes = {l["name"]: l["mode"] for l in self.b.call("_debug.layers")["layers"]}
        self.assertEqual((modes["iso"], modes["pass"]), ("normal", "pass_through"))

    def test_sample_outside_names_the_bounds(self):
        self.new()
        self.b.call("gimp.layer.new", {"name": "s", "width": 10, "height": 10, "x": 5, "y": 5})
        e = self.b.error("gimp.pixels.sample", {"x": 40, "y": 40, "layer": "s"})
        self.assertIn("x 5..14", e["message"])

    def test_flip_mirrors_about_center(self):
        self.new(100, 60, "#000000")
        self.b.call("gimp.layer.new", {"name": "a"})
        self.b.call("gimp.select.rect", {"x": 10, "y": 40, "width": 5, "height": 5})
        self.b.call("gimp.draw.fill", {"layer": "a", "color": "#ffffff"})
        self.b.call("gimp.select.set", {"action": "none"})
        self.b.call("gimp.layer.transform", {"layer": "a", "flip": "vertical", "center": [0, 45]})
        self.assertEqual(self.px(12, 47, "a")[3], 255)
        self.b.call("gimp.layer.transform", {"layer": "a", "flip": "horizontal", "center": [50, 0]})
        self.assertEqual(self.px(87, 47)[:3], [255, 255, 255])

    def test_a_pdb_getter_says_it_did_not_change_anything(self):
        self.new()
        run = lambda name, **a: self.b.call("gimp.pdb.run", {"procedure": name, "args": a})  # noqa: E731
        self.assertIs(run("gimp-image-undo-is-enabled")["_mutated"], False)
        self.assertIs(run("gimp-drawable-get-width", drawable="Background")["_mutated"], False)
        self.assertNotIn("_mutated", run("gimp-drawable-invert", drawable="Background", linear=False))

    def test_which_procedures_only_read(self):
        with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "pdb_allowed.txt")) as f:
            names = f.read().split()
        reads = {n for n in names if reads_only(n)}
        self.assertTrue({"gimp-image-get-layers", "gimp-item-id-is-layer", "gimp-selection-bounds"} <= reads)
        verbs = ("set", "add", "remove", "insert", "fill", "clear", "scale", "resize", "merge", "convert", "none", "all")
        self.assertEqual([n for n in reads if set(n.split("-")[2:]) & set(verbs) and "-get-" not in n], [])

    def test_scale_reports_where_the_layer_went(self):
        self.new(100, 100)
        r = self.b.call("gimp.layer.scale", {"layer": "Background", "width": 20, "height": 20})
        self.assertEqual((r["x"], r["y"], r["width"], r["height"]), (40, 40, 20, 20))

    def test_from_file_fit(self):
        self.new(40, 20)
        src = self.tmp("s.png")
        self.b.call("_doc.export", {"path": src, "format": "png", "options": {}})
        self.new(100, 100)
        for fit, want in (("none", (0, 0, 40, 20)), ("contain", (0, 25, 100, 50)), ("cover", (-50, 0, 200, 100))):
            name = self.b.call("gimp.layer.from_file", {"path": src, "fit": fit})["layers"][0]
            l = next(l for l in self.b.call("_debug.layers")["layers"] if l["name"] == name)
            self.assertEqual((l["x"], l["y"], l["width"], l["height"]), want, fit)

    def fitted(self, path, fit, w, h):
        """The one layer `path` becomes on a w x h canvas, and its error code if there is none."""
        self.new(w, h, "#ffffff")
        r = self.b.raw("gimp.layer.from_file", {"path": path, "fit": fit})
        if not r["ok"]:
            return r["error"]["code"]
        l = next(l for l in self.b.call("_debug.layers")["layers"] if l["name"] == r["result"]["layers"][0])
        return l["name"], (l["x"], l["y"], l["width"], l["height"])

    def svg(self, name, attrs, body='<rect width="50%" height="100%" fill="#c00000"/>'):
        path = self.tmp(name)
        with open(path, "w") as f:
            f.write(f'<svg xmlns="http://www.w3.org/2000/svg" {attrs}>{body}</svg>')
        return path

    def test_from_file_draws_an_svg_at_its_fitted_size(self):
        # Red on the left, nothing on the right: enlarged pixels would mix the two around the middle.
        for attrs, fit, want in (
                ('width="20" height="10"', "contain", (0, 50, 200, 100)),
                ('width="20" height="10"', "cover", (-100, 0, 400, 200)),
                ('viewBox="0 0 20 10"', "contain", (0, 50, 200, 100)),
                ('width="100%" height="100%" viewBox="0 0 20 10"', "contain", (0, 50, 200, 100)),
                ('width="800" height="400"', "contain", (0, 50, 200, 100)),
                ('width="2" height="400"', "contain", (100, 0, 1, 200)),
                ('width="1in" height="0.5in" viewBox="0 0 2 1"', "cover", (-100, 0, 400, 200))):
            name, box = self.fitted(self.svg("fit.svg", attrs), fit, 200, 200)
            self.assertEqual(box, want, (attrs, fit))
            if box[2] > 1:
                left, right = (self.px(box[0] + box[2] // 2 + d, 100, name) for d in (-1, 0))
                self.assertEqual((left, right[3]), ([192, 0, 0, 255], 0), (attrs, fit))

    def test_from_file_draws_a_pdf_page_at_its_fitted_size(self):
        path = self.tmp("page.pdf")
        draw = b"0.75 0 0 rg 0 0 36 72 re f"
        with open(path, "wb") as f:
            f.write(b"%%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n"
                    b"3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 72 72]/Contents 4 0 R>>endobj\n"
                    b"4 0 obj<</Length %d>>stream\n%s\nendstream endobj\ntrailer<</Root 1 0 R>>\n" % (len(draw), draw))
        name, box = self.fitted(path, "contain", 1000, 1200)
        self.assertEqual(box, (0, 100, 1000, 1000))
        self.assertEqual([self.px(x, 600, name)[:3] for x in (499, 500)], [[191, 0, 0], [255, 255, 255]])

    def test_from_file_fitted_svg_keeps_transparency_and_the_rule_for_links(self):
        half = self.svg("half.svg", 'width="10" height="10"', '<rect width="10" height="10" fill="#00c000" opacity="0.5"/>')
        name, _box = self.fitted(half, "contain", 100, 100)
        green, alpha = self.px(50, 50, name)[1::2]
        self.assertAlmostEqual(green, 192, delta=3)
        self.assertAlmostEqual(alpha, 128, delta=1)
        self.new(8, 8, "#0000ff")
        self.b.call("_doc.export", {"path": self.tmp("blue.png"), "format": "png", "options": {}})
        os.makedirs(self.tmp("below"), exist_ok=True)
        body = '<rect width="8" height="8" fill="#c00000"/><image href="{}blue.png" width="8" height="8"/>'
        for name, link, want in (("beside.svg", "", [0, 0, 255]), ("below/up.svg", "../", [192, 0, 0])):
            layer, _box = self.fitted(self.svg(name, 'width="8" height="8"', body.format(link)), "contain", 100, 100)
            self.assertEqual(self.px(50, 50, layer)[:3], want, name)

    def test_from_file_scales_what_cannot_be_drawn_at_a_size(self):
        png = self.tmp("real.png")
        self.new(8, 8, "#0000ff")
        self.b.call("_doc.export", {"path": png, "format": "png", "options": {}})
        os.replace(png, self.tmp("picture.svg"))
        self.assertEqual(self.fitted(self.tmp("picture.svg"), "contain", 100, 60)[1], (20, 0, 60, 60))
        # Wider than the SVG loader draws.
        self.assertEqual(self.fitted(self.svg("long.svg", 'width="4000" height="4"'), "cover", 40, 40)[1], (-19980, 0, 40000, 40))
        self.assertEqual(self.fitted(self.svg("sizeless.svg", ""), "contain", 40, 40), "HOST_ERROR")

    def test_no_layers_is_an_invalid_state_not_a_crash(self):
        self.new()
        self.b.call("gimp.layer.delete", {"layer": "Background"})
        for op, p in (("_doc.export", {"path": self.tmp("e.png"), "format": "png"}), ("gimp.image.flatten", {})):
            e = self.b.error(op, p)
            self.assertEqual((e["code"], "gimp.layer.new" in e["details"]["fix"]), ("INVALID_STATE", True), op)
        self.new()
        self.b.call("gimp.layer.set", {"layer": "Background", "visible": False})
        self.assertEqual(self.b.error("gimp.image.flatten", {})["code"], "INVALID_STATE")


class ReproducibleTest(unittest.TestCase):
    """babl times its conversions and picks the fastest, so processes may round differently."""

    def build(self):
        with Bridge() as b:
            b.call("_doc.new", {"width": 500, "height": 400, "background": "#e0d8c8"})
            b.call("gimp.layer.new", {"name": "a"})
            b.call("gimp.draw.paint", {"layer": "a", "points": [[30, 40], [300, 200], [460, 350]], "size": 60,
                                       "hardness": 0.5, "opacity": 60, "color": "#a03050"})
            b.call("gimp.filter.apply", {"layer": "a", "op": "gegl:gaussian-blur", "props": {"std-dev-x": 5, "std-dev-y": 5}})
            b.call("gimp.layer.transform", {"layer": "a", "rotate": 7.5})
            b.call("gimp.filter.apply", {"layer": "Background", "op": "gegl:noise-rgb", "props": {"red": 0.1, "seed": 5}})
            b.call("gimp.color.curves", {"layer": "a", "points": [[0, 0], [0.4, 0.6], [1, 1]]})
            return b"".join(base64.b64decode(b.call("gimp.pixels.read", {"x": x, "y": 0, "width": 100, "height": 400})["data"])
                            for x in range(0, 500, 100))

    def test_processes_agree_within_one_level(self):
        first = self.build()
        for _ in range(3):
            diff = [abs(x - y) for x, y in zip(first, self.build())]
            self.assertLessEqual(max(diff), 1)
            self.assertLess(sum(diff), len(diff) / 1000)

    def test_negative_tolerance_is_exact(self):
        # 0.0 is not enough: babl still times a fast path that is exact on its test pixels only against its reference.
        os.environ["BABL_TOLERANCE"] = "-1"
        try:
            first = self.build()
            for _ in range(3):
                self.assertEqual(zlib.crc32(self.build()), zlib.crc32(first))
        finally:
            del os.environ["BABL_TOLERANCE"]


if __name__ == "__main__":
    unittest.main()

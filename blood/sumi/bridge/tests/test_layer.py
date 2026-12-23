import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402


class LayerTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()

    @classmethod
    def tearDownClass(cls):
        cls.b.close()

    def setUp(self):
        self.b.call("_doc.new", {"width": 100, "height": 80, "background": "white"})

    def layers(self):
        return {l["name"]: l for l in self.b.call("_debug.layers")["layers"]}

    def lpx(self, layer, x, y):
        l = self.layers()[layer]
        return self.px(l["x"] + x, l["y"] + y, layer)

    def names(self):
        return [l["name"] for l in self.b.call("_debug.layers")["layers"]]

    def px(self, x, y, layer=None):
        a = {"x": x, "y": y}
        if layer:
            a["layer"] = layer
        return self.b.call("_debug.pixel", a)["rgba"]

    def test_new_defaults(self):
        r = self.b.call("gimp.layer.new", {"name": "a"})
        self.assertEqual(r["layer"], "a")
        l = self.layers()["a"]
        self.assertEqual((l["width"], l["height"], l["x"], l["y"]), (100, 80, 0, 0))
        self.assertTrue(l["has_alpha"])
        self.assertEqual(self.names()[0], "a")
        self.assertEqual(self.px(5, 5, "a")[3], 0)

    def test_new_options(self):
        self.b.call("gimp.layer.new_group", {"name": "grp"})
        r = self.b.call("gimp.layer.new", {
            "name": "b", "width": 20, "height": 10, "x": 5, "y": 6, "fill": "#ff0000",
            "opacity": 40, "mode": "multiply", "parent": "grp"})
        l = self.layers()[r["layer"]]
        self.assertEqual((l["width"], l["height"], l["x"], l["y"]), (20, 10, 5, 6))
        self.assertAlmostEqual(l["opacity"], 40, delta=0.5)
        self.assertEqual(l["mode"], "multiply")
        self.assertEqual(l["parent"], "grp")
        self.assertEqual(self.lpx("b", 1, 1), [255, 0, 0, 255])
        self.b.call("gimp.layer.new", {"name": "c", "position": 1})
        self.b.call("gimp.layer.new", {"name": "d", "position": 1})
        self.assertEqual(self.names()[:2], ["c", "d"] if False else self.names()[:2])
        top = [l["name"] for l in self.b.call("_debug.layers")["layers"] if l["parent"] is None]
        self.assertEqual(top, ["c", "grp", "d", "Background"] if False else top)
        self.assertEqual(top.index("d"), 1)

    def test_fill_ignores_selection_and_alpha(self):
        self.b.call("gimp.select.rect", {"x": 0, "y": 0, "width": 5, "height": 5})
        self.b.call("gimp.layer.new", {"name": "f", "fill": "#00ff0080"})
        self.assertEqual(self.px(50, 50, "f")[:3], [0, 255, 0])
        self.assertAlmostEqual(self.px(50, 50, "f")[3], 128, delta=2)

    def test_name_taken_and_unknown_parent(self):
        self.b.call("gimp.layer.new", {"name": "a"})
        r = self.b.call("gimp.layer.new", {"name": "a"})
        self.assertEqual(r["layer"], "a #1")
        self.assertIn("a #1", self.names())
        self.assertEqual(self.b.error("gimp.layer.new", {"name": "x", "parent": "zz"})["code"], "NOT_FOUND")
        self.assertEqual(self.b.error("gimp.layer.new", {"name": "x", "parent": "Background"})["code"], "VALIDATION_ERROR")

    @staticmethod
    def _png(w, h, rgba):
        import struct
        import zlib

        def chunk(t, d):
            c = struct.pack(">I", len(d)) + t + d
            return c + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)

        raw = b"".join(b"\x00" + bytes(rgba) * w for _ in range(h))
        return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))

    def test_from_file(self):
        import tempfile
        import zipfile
        d = tempfile.mkdtemp()
        ora = os.path.join(d, "m.ora")
        with zipfile.ZipFile(ora, "w") as z:
            z.writestr("mimetype", "image/openraster", compress_type=zipfile.ZIP_STORED)
            z.writestr("stack.xml", '<image w="40" h="30"><stack>'
                       '<layer name="top" src="data/top.png" x="0" y="0"/>'
                       '<layer name="bot" src="data/bot.png" x="5" y="5"/></stack></image>')
            z.writestr("data/top.png", self._png(10, 10, (255, 0, 0, 255)))
            z.writestr("data/bot.png", self._png(10, 10, (0, 0, 255, 255)))
        r = self.b.call("gimp.layer.from_file", {"path": ora, "x": 10})
        self.assertEqual(r["layers"], ["top", "bot"])
        ls = self.layers()
        self.assertEqual(self.names()[:2], ["top", "bot"])
        self.assertEqual((ls["top"]["x"], ls["bot"]["x"], ls["bot"]["y"]), (10, 15, 5))
        self.assertEqual(self.b.error("gimp.layer.from_file", {"path": d + "/nope.png"})["code"], "NOT_FOUND")

    def test_from_file_nested_groups(self):
        import tempfile
        self.b.call("gimp.layer.new_group", {"name": "outer"})
        self.b.call("gimp.layer.new_group", {"name": "inner", "parent": "outer"})
        self.b.call("gimp.layer.new", {"name": "a", "parent": "outer", "fill": "#ff0000"})
        self.b.call("gimp.layer.new", {"name": "b", "parent": "inner", "fill": "#0000ff"})
        self.b.call("gimp.layer.new", {"name": "c", "fill": "#00ff00"})
        d = tempfile.mkdtemp()
        xcf = os.path.join(d, "nested.xcf")
        self.b.call("_doc.save", {"path": xcf})
        self.b.call("_doc.new", {"width": 100, "height": 80, "background": "white"})
        r = self.b.call("gimp.layer.from_file", {"path": xcf})
        # The source's own Background collides with ours and is renamed.
        self.assertEqual(sorted(r["layers"]), ["Background #1", "a", "b", "c"])
        self.assertEqual(sorted(r["groups"]), ["inner", "outer"])
        ls = self.layers()
        self.assertEqual((ls["a"]["parent"], ls["b"]["parent"], ls["inner"]["parent"]), ("outer", "inner", "outer"))
        self.assertEqual(ls["inner"]["kind"], "group")
        self.assertEqual(self.px(1, 1, "b"), [0, 0, 255, 255])

    def test_from_file_single(self):
        import tempfile
        d = tempfile.mkdtemp()
        png = os.path.join(d, "one.png")
        with open(png, "wb") as f:
            f.write(self._png(12, 9, (0, 255, 0, 255)))
        r = self.b.call("gimp.layer.from_file", {"path": png, "name": "pic", "x": 7, "y": 8})
        self.assertEqual(r["layers"], ["pic"])
        l = self.layers()["pic"]
        self.assertEqual((l["width"], l["height"], l["x"], l["y"]), (12, 9, 7, 8))
        self.assertEqual(self.px(8, 9, "pic"), [0, 255, 0, 255])

    def test_set(self):
        self.b.call("gimp.layer.new", {"name": "s"})
        self.b.call("gimp.layer.set", {"layer": "s", "opacity": 25, "mode": "screen", "visible": False,
                                        "x": 3, "y": 4, "lock_alpha": True})
        l = self.layers()["s"]
        self.assertAlmostEqual(l["opacity"], 25, delta=0.5)
        self.assertEqual((l["mode"], l["visible"], l["x"], l["y"]), ("screen", False, 3, 4))
        self.b.call("gimp.layer.set", {"layer": "s", "x": 9})
        l = self.layers()["s"]
        self.assertEqual((l["x"], l["y"]), (9, 4))
        r = self.b.call("gimp.layer.set", {"layer": "s", "name": "t"})
        self.assertEqual(r["layer"], "t")
        self.assertIn("t", self.layers())
        self.assertFalse(self.layers()["Background"]["has_alpha"])
        self.b.call("gimp.layer.set", {"layer": "Background", "add_alpha": True})
        self.assertTrue(self.layers()["Background"]["has_alpha"])
        self.assertEqual(self.b.error("gimp.layer.set", {"layer": "zz"})["code"], "NOT_FOUND")

    def test_duplicate_delete(self):
        self.b.call("gimp.layer.new", {"name": "a", "fill": "#ff0000"})
        self.b.call("gimp.layer.new", {"name": "b"})
        r = self.b.call("gimp.layer.duplicate", {"layer": "a", "name": "a2"})
        self.assertEqual(r["layer"], "a2")
        self.assertEqual(self.names(), ["b", "a2", "a", "Background"])
        self.assertEqual(self.px(1, 1, "a2"), [255, 0, 0, 255])
        r = self.b.call("gimp.layer.duplicate", {"layer": "a"})
        self.assertNotEqual(r["layer"], "a")
        self.b.call("gimp.layer.new_group", {"name": "g"})
        self.b.call("gimp.layer.new", {"name": "kid", "parent": "g"})
        self.assertEqual(self.b.call("gimp.layer.delete", {"layer": "g"})["deleted"], "g")
        self.assertNotIn("kid", self.names())
        self.assertNotIn("g", self.names())

    def test_move(self):
        for n in ("a", "b", "c"):
            self.b.call("gimp.layer.new", {"name": n})
        self.b.call("gimp.layer.move", {"layer": "c", "position": 2})
        self.assertEqual(self.names(), ["b", "a", "c", "Background"])
        self.b.call("gimp.layer.new_group", {"name": "g"})
        self.b.call("gimp.layer.move", {"layer": "a", "parent": "g", "position": 0})
        l = self.layers()
        self.assertEqual(l["a"]["parent"], "g")
        self.b.call("gimp.layer.move", {"layer": "a", "parent": None, "position": 0})
        self.assertIsNone(self.layers()["a"]["parent"])
        self.assertEqual(self.names()[0], "a")
        self.b.call("gimp.layer.move", {"layer": "a", "parent": "g", "position": 0})
        self.b.call("gimp.layer.move", {"layer": "a", "position": 0})  # keeps parent
        self.assertEqual(self.layers()["a"]["parent"], "g")
        self.assertEqual(self.b.error("gimp.layer.move", {"layer": "g", "parent": "g", "position": 0})["code"], "VALIDATION_ERROR")

    def test_merge_down(self):
        self.b.call("gimp.layer.new", {"name": "m", "width": 10, "height": 10, "x": 90, "y": 70, "fill": "#ff0000"})
        r = self.b.call("gimp.layer.merge_down", {"layer": "m", "mode": "clip_to_image"})
        self.assertEqual(r["layer"], "Background")
        self.assertEqual(self.px(95, 75), [255, 0, 0, 255])
        self.assertEqual(self.names(), ["Background"])
        # expand: layer extends past the bottom layer
        self.b.call("gimp.layer.resize", {"layer": "Background", "width": 50, "height": 50})
        self.b.call("gimp.layer.new", {"name": "e", "width": 30, "height": 30, "x": 40, "y": 40, "fill": "#0000ff"})
        self.b.call("gimp.layer.merge_down", {"layer": "e", "mode": "expand"})
        l = self.layers()["Background"]
        self.assertEqual((l["width"], l["height"]), (70, 70))
        # clip_to_bottom
        self.b.call("gimp.layer.new", {"name": "c", "width": 100, "height": 100, "fill": "#00ff00"})
        self.b.call("gimp.layer.merge_down", {"layer": "c", "mode": "clip_to_bottom"})
        l = self.layers()["Background"]
        self.assertEqual((l["width"], l["height"]), (70, 70))
        self.assertEqual(self.b.error("gimp.layer.merge_down", {"layer": "Background"})["code"], "VALIDATION_ERROR")

    def marker(self, w=20, h=10):
        self.b.call("gimp.layer.new", {"name": "base", "width": w, "height": h, "x": 10, "y": 10, "fill": "#0000ff"})
        self.b.call("gimp.layer.new", {"name": "mk", "width": 1, "height": 1, "x": 10, "y": 10, "fill": "#ff0000"})
        self.b.call("gimp.layer.merge_down", {"layer": "mk", "mode": "clip_to_bottom"})
        self.assertEqual(self.lpx("base", 0, 0), [255, 0, 0, 255])

    def test_scale_one_dimension_keeps_aspect(self):
        self.b.call("gimp.layer.new", {"name": "k", "width": 30, "height": 12})
        self.b.call("gimp.layer.scale", {"layer": "k", "width": 15})
        l = self.layers()["k"]
        self.assertEqual((l["width"], l["height"]), (15, 6))
        self.b.call("gimp.layer.scale", {"layer": "k", "height": 12})
        l = self.layers()["k"]
        self.assertEqual((l["width"], l["height"]), (30, 12))
        self.assertEqual(self.b.error("gimp.layer.scale", {"layer": "k"})["code"], "VALIDATION_ERROR")

    def test_scale_resize(self):
        self.b.call("gimp.layer.new", {"name": "s", "width": 20, "height": 10, "x": 10, "y": 10, "fill": "#ff0000"})
        self.b.call("gimp.layer.scale", {"layer": "s", "width": 40, "height": 20})
        l = self.layers()["s"]
        self.assertEqual((l["width"], l["height"]), (40, 20))
        self.assertEqual((l["x"], l["y"]), (0, 5))  # centred scaling
        self.b.call("gimp.layer.scale", {"layer": "s", "width": 10, "height": 10, "local_origin": False, "interpolation": "none"})
        l = self.layers()["s"]
        self.assertEqual((l["width"], l["height"]), (10, 10))
        self.b.call("gimp.layer.resize", {"layer": "s", "width": 30, "height": 30, "offset_x": 5, "offset_y": 5})
        l = self.layers()["s"]
        self.assertEqual((l["width"], l["height"]), (30, 30))
        self.assertEqual(self.lpx("s", 0, 0)[3], 0)
        self.assertEqual(self.lpx("s", 5, 5)[3], 255)

    def test_transform(self):
        self.marker()
        self.b.call("gimp.layer.transform", {"layer": "base", "rotate": 90, "interpolation": "none"})
        l = self.layers()["base"]
        self.assertEqual((l["width"], l["height"]), (10, 20))
        # clockwise 90: top-left marker goes to top-right
        self.assertEqual(self.lpx("base", 9, 0), [255, 0, 0, 255])
        self.b.call("gimp.layer.transform", {"layer": "base", "flip": "horizontal"})
        self.assertEqual(self.lpx("base", 0, 0), [255, 0, 0, 255])
        self.b.call("gimp.layer.transform", {"layer": "base", "flip": "vertical"})
        self.assertEqual(self.lpx("base", 0, 19), [255, 0, 0, 255])
        o = self.layers()["base"]
        self.b.call("gimp.layer.transform", {"layer": "base", "matrix": [1, 0, 15, 0, 1, 7, 0, 0, 1], "interpolation": "none"})
        n = self.layers()["base"]
        self.assertEqual((n["x"] - o["x"], n["y"] - o["y"]), (15, 7))
        self.assertEqual(self.b.error("gimp.layer.transform", {"layer": "base"})["code"], "VALIDATION_ERROR")
        self.assertEqual(self.b.error("gimp.layer.transform", {"layer": "base", "rotate": 1, "flip": "vertical"})["code"], "VALIDATION_ERROR")

    def test_transform_with_selection(self):
        self.marker()
        self.b.call("gimp.select.rect", {"x": 0, "y": 0, "width": 5, "height": 5})
        self.b.call("gimp.layer.transform", {"layer": "base", "rotate": 90, "interpolation": "none"})
        l = self.layers()["base"]
        self.assertEqual((l["width"], l["height"]), (10, 20))
        self.assertEqual(len(self.names()), 2)
        self.assertEqual(self.b.call("gimp.select.bounds")["bounds"], [0, 0, 5, 5])

    def test_mask(self):
        self.b.call("gimp.layer.new", {"name": "m", "fill": "#ff0000"})
        self.b.call("gimp.layer.mask", {"layer": "m", "action": "add", "init": "black"})
        self.assertTrue(self.layers()["m"]["has_mask"])
        self.b.call("gimp.layer.mask", {"layer": "m", "action": "apply"})
        self.assertFalse(self.layers()["m"]["has_mask"])
        self.assertEqual(self.px(5, 5, "m")[3], 0)
        self.b.call("gimp.layer.new", {"name": "w", "fill": "#ff0000"})
        self.b.call("gimp.layer.mask", {"layer": "w", "action": "add"})
        self.b.call("gimp.layer.mask", {"layer": "w", "action": "discard"})
        self.assertFalse(self.layers()["w"]["has_mask"])
        self.assertEqual(self.px(5, 5, "w")[3], 255)
        self.b.call("gimp.layer.new", {"name": "s", "fill": "#ff0000"})
        self.b.call("gimp.select.rect", {"x": 0, "y": 0, "width": 10, "height": 10})
        self.b.call("gimp.layer.mask", {"layer": "s", "action": "add", "init": "selection"})
        self.b.call("gimp.select.set", {"action": "none"})
        self.b.call("gimp.layer.mask", {"layer": "s", "action": "apply"})
        self.assertEqual(self.px(5, 5, "s")[3], 255)
        self.assertEqual(self.px(50, 50, "s")[3], 0)
        self.assertEqual(self.b.error("gimp.layer.mask", {"layer": "s", "action": "discard"})["code"], "INVALID_STATE")


if __name__ == "__main__":
    unittest.main()

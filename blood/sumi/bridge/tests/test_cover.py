import os
import struct
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402


def png_size(path):
    with open(path, "rb") as f:
        d = f.read(24)
    return struct.unpack(">II", d[16:24])


class CoverTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()
        cls.dir = tempfile.mkdtemp(prefix="sumi-cover-", dir=os.environ.get("TMPDIR"))

    @classmethod
    def tearDownClass(cls):
        cls.b.close()

    def c(self, cmd, **p):
        return self.b.call(cmd, p)

    def err(self, cmd, **p):
        return self.b.error(cmd, p)

    def new(self):
        self.c("_doc.new", width=120, height=80, background="white")

    def test_blend_mode_in_an_isolated_group_warns(self):
        self.new()
        self.c("gimp.layer.new_group", name="iso")
        self.c("gimp.layer.new_group", name="pass", mode="pass_through")
        r = self.c("gimp.layer.new", name="a", parent="iso", mode="multiply")
        self.assertEqual(r["warnings"][0]["code"], "mode_in_isolated_group")
        self.assertEqual(r["warnings"][0]["layer"], "a")
        self.assertNotIn("warnings", self.c("gimp.layer.new", name="b", parent="pass", mode="multiply"))
        self.assertNotIn("warnings", self.c("gimp.layer.new", name="n", parent="iso"))
        self.assertIn("warnings", self.c("gimp.layer.set", layer="n", mode="overlay"))
        self.assertNotIn("warnings", self.c("gimp.layer.set", layer="n", opacity=50))
        self.assertIn("warnings", self.c("gimp.layer.move", layer="b", parent="iso", position=0))
        self.assertNotIn("warnings", self.c("gimp.layer.move", layer="b", parent=None, position=0))
        self.c("gimp.layer.new_group", name="inner", parent="pass", mode="pass_through")
        self.assertNotIn("warnings", self.c("gimp.layer.new", name="c", parent="inner", mode="screen"))

    def test_heal_onto_nothing_is_refused_and_clone_works(self):
        self.new()
        self.c("gimp.draw.fill", layer="Background", color="#cc3333")
        self.c("gimp.layer.new", name="retouch")
        args = dict(layer="retouch", source_layer="Background", source=[30, 30], points=[[60, 40], [70, 40]], size=10)
        e = self.err("gimp.draw.clone", heal=True, **args)
        self.assertEqual(e["code"], "VALIDATION_ERROR")
        self.assertIn("transparent", e["message"])
        self.c("gimp.draw.clone", **args)
        self.assertEqual(self.c("gimp.pixels.sample", x=62, y=40, layer="retouch")["color"][1:3], "cc")
        self.c("gimp.layer.duplicate", layer="Background", name="copy")
        self.c("gimp.draw.clone", layer="copy", source=[30, 30], points=[[60, 40], [70, 40]], size=10, heal=True)

    def test_transparent_paint_colours_are_refused(self):
        self.new()
        self.c("gimp.layer.new", name="x", fill="#00ff00")
        before = self.c("_debug.state")
        for cmd, p in (("gimp.draw.fill", {"color": "transparent"}), ("gimp.draw.fill", {"color": "rgba(1,2,3,0)"}),
                       ("gimp.draw.paint", {"points": [[5, 5], [9, 9]], "color": "transparent"})):
            e = self.err(cmd, layer="x", **p)
            self.assertEqual(e["code"], "VALIDATION_ERROR", cmd)
            self.assertIn("gimp.draw.clear", e["details"]["fix"])
        self.assertEqual(self.c("_debug.state"), before)
        self.c("gimp.draw.fill", layer="x", fill="transparent")
        self.assertEqual(self.c("gimp.pixels.sample", x=5, y=5, layer="x")["color"][-2:], "00")

    def test_blur_limit_is_named_as_gegls(self):
        self.new()
        e = self.err("gimp.filter.apply", layer="Background", op="gegl:gaussian-blur", props={"std-dev-x": 3000})
        self.assertEqual(e["code"], "VALIDATION_ERROR")
        self.assertIn("GEGL", e["message"])
        self.assertIn("scale", e["details"]["fix"])

    def export(self, name, **o):
        path = os.path.join(self.dir, name)
        self.c("_doc.export", path=path, format=name.rsplit(".")[-1], options=o)
        return path

    def test_export_at_another_size_and_cropped_to_a_layer(self):
        self.new()
        self.c("gimp.layer.new", name="sprite", width=30, height=20, x=-10, y=50, fill="#ff0000")
        self.assertEqual(png_size(self.export("a.png", width=60)), (60, 40))
        self.assertEqual(png_size(self.export("b.png", height=20)), (30, 20))
        self.assertEqual(png_size(self.export("c.png", width=50, height=50)), (50, 50))
        self.assertEqual(png_size(self.export("d.png", layer="sprite", crop_to_layer=True)), (20, 20))
        self.assertEqual(png_size(self.export("e.png", layer="sprite", crop_to_layer=True, width=40)), (40, 40))
        self.assertEqual(png_size(self.export("f.png", layer="sprite")), (120, 80))
        self.assertEqual(self.err("_doc.export", path=os.path.join(self.dir, "g.png"), options={"crop_to_layer": True})["code"],
                         "VALIDATION_ERROR")
        self.assertEqual(png_size(self.export("h.png")), (120, 80))
        self.assertEqual(self.c("_doc.info")["width"], 120.0)


if __name__ == "__main__":
    unittest.main()

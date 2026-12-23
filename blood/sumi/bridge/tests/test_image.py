"""gimp.image.* ops."""
import os
import shutil
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402
from testutil_e import write_png  # noqa: E402

RED = (255, 0, 0, 255)
BG = (10, 20, 30, 255)


class ImageTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()
        cls.tmp = tempfile.mkdtemp(prefix="sumi-wpe-")

    @classmethod
    def tearDownClass(cls):
        cls.b.close()
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def load(self, w=40, h=30, mark=(5, 3)):
        path = os.path.join(self.tmp, "m.png")
        write_png(path, w, h, lambda x, y: RED if (x, y) == mark else BG)
        return self.b.call("_doc.open", {"path": path})

    def px(self, x, y):
        return self.b.call("_debug.pixel", {"x": x, "y": y})["rgba"]

    def size(self, info):
        return (info["width"], info["height"])

    def test_crop(self):
        self.load()
        info = self.b.call("gimp.image.crop", {"x": 4, "y": 2, "width": 10, "height": 8})
        self.assertEqual(self.size(info), (10.0, 8.0))
        self.assertEqual(self.px(1, 1), list(RED))
        self.assertEqual(self.b.error("gimp.image.crop", {"x": 0, "y": 0, "width": 100, "height": 8})["code"],
                         "VALIDATION_ERROR")

    def test_scale(self):
        self.load()
        self.assertEqual(self.size(self.b.call("gimp.image.scale", {"width": 20})), (20.0, 15.0))
        self.assertEqual(self.size(self.b.call("gimp.image.scale", {"height": 60})), (80.0, 60.0))
        self.assertEqual(self.size(self.b.call("gimp.image.scale", {"width": 10, "height": 10,
                                                                   "interpolation": "none"})), (10.0, 10.0))
        self.assertEqual(self.b.error("gimp.image.scale", {})["code"], "VALIDATION_ERROR")

    def test_resize_canvas(self):
        self.load()
        info = self.b.call("gimp.image.resize_canvas", {"width": 60, "height": 50, "offset_x": 10, "offset_y": 7})
        self.assertEqual(self.size(info), (60.0, 50.0))
        self.assertEqual(self.px(15, 10), list(RED))
        self.assertEqual(self.px(30, 30), list(BG))      # image_sized layer grew
        self.load()
        self.b.call("gimp.image.resize_canvas", {"width": 60, "height": 50, "layers": "none"})
        l = self.b.call("_debug.layers")["layers"][0]
        self.assertEqual((l["width"], l["height"]), (40, 30))

    def test_flip_rotate(self):
        self.load()
        self.b.call("gimp.image.flip", {"axis": "horizontal"})
        self.assertEqual(self.px(40 - 1 - 5, 3), list(RED))
        self.b.call("gimp.image.flip", {"axis": "vertical"})
        self.assertEqual(self.px(34, 30 - 1 - 3), list(RED))
        self.load()
        info = self.b.call("gimp.image.rotate", {"angle": 90})
        self.assertEqual(self.size(info), (30.0, 40.0))
        self.assertEqual(self.px(30 - 1 - 3, 5), list(RED))      # clockwise
        self.load()
        self.b.call("gimp.image.rotate", {"angle": 180})
        self.assertEqual(self.px(34, 26), list(RED))
        self.load()
        info = self.b.call("gimp.image.rotate", {"angle": 270})
        self.assertEqual(self.size(info), (30.0, 40.0))
        self.assertEqual(self.px(3, 40 - 1 - 5), list(RED))

    def test_flatten(self):
        path = os.path.join(self.tmp, "a.png")
        write_png(path, 10, 10, lambda x, y: (255, 0, 0, 0))
        self.b.call("_doc.open", {"path": path})
        self.assertTrue(self.b.call("_debug.layers")["layers"][0]["has_alpha"])
        r = self.b.call("gimp.image.flatten", {"background": "#0000ff"})
        layers = self.b.call("_debug.layers")["layers"]
        self.assertEqual(len(layers), 1)
        self.assertEqual(r["layer"], layers[0]["name"])
        self.assertFalse(layers[0]["has_alpha"])
        self.assertEqual(self.px(1, 1), [0, 0, 255, 255])

    def test_convert(self):
        info = self.load()
        info = self.b.call("gimp.image.convert", {"mode": "gray"})
        self.assertEqual(info["extra"]["base_type"], "gray")
        info = self.b.call("gimp.image.convert", {"mode": "rgb"})
        self.assertEqual(info["extra"]["base_type"], "rgb")
        path = os.path.join(self.tmp, "g.png")
        write_png(path, 32, 32, lambda x, y: (x * 8, y * 8, (x + y) * 4, 255))
        self.b.call("_doc.open", {"path": path})
        info = self.b.call("gimp.image.convert", {"mode": "indexed", "colors": 8, "dither": "fs"})
        self.assertEqual(info["extra"]["base_type"], "indexed")
        self.assertEqual(self.b.error("gimp.image.convert", {"mode": "cmyk"})["code"], "VALIDATION_ERROR")

    def test_no_document(self):
        with Bridge() as b2:
            self.assertEqual(b2.error("gimp.image.flip", {"axis": "horizontal"})["code"], "INVALID_STATE")


if __name__ == "__main__":
    unittest.main()

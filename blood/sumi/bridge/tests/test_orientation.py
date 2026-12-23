"""A photo with an Exif orientation is loaded upright, once."""

import os
import shutil
import subprocess
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402

COLORS = {"a": (255, 0, 0), "b": (0, 255, 0), "c": (0, 0, 255), "d": (255, 255, 255)}
# Stored quadrants are a b / c d; what each orientation shows, as the same two rows.
SHOWN = {1: "abcd", 2: "badc", 3: "dcba", 4: "cdab", 5: "acbd", 6: "cadb", 7: "dbca", 8: "bdac"}


@unittest.skipUnless(shutil.which("exiv2"), "exiv2 is not installed")
class OrientationTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()

    @classmethod
    def tearDownClass(cls):
        cls.b.close()

    def p(self, name):
        return os.path.join(self.b.tmp, name)

    def photo(self, orientation, fmt="jpg"):
        self.b.call("_doc.new", {"width": 48, "height": 32})
        for key, x, y in (("a", 0, 0), ("b", 24, 0), ("c", 0, 16), ("d", 24, 16)):
            self.b.call("gimp.select.rect", {"x": x, "y": y, "width": 24, "height": 16})
            self.b.call("gimp.draw.fill", {"layer": "Background", "color": "#%02x%02x%02x" % COLORS[key]})
        self.b.call("gimp.select.set", {"action": "none"})
        path = self.p(f"o{orientation}.{fmt}")
        self.b.call("_doc.export", {"path": path, "format": fmt})
        subprocess.run(["exiv2", "-M", f"set Exif.Image.Orientation {orientation}", path], check=True)
        return path

    def quadrants(self, layer=None):
        layers = self.b.call("_debug.layers")["layers"]
        l = next(l for l in layers if l["name"] == (layer or layers[-1]["name"]))
        out = ""
        for fy in (0.25, 0.75):
            for fx in (0.25, 0.75):
                rgb = self.b.call("_debug.pixel", {"x": l["x"] + int(l["width"] * fx), "y": l["y"] + int(l["height"] * fy),
                                                   "layer": l["name"]})["rgba"][:3]
                out += min(COLORS, key=lambda k: sum((a - b) ** 2 for a, b in zip(COLORS[k], rgb)))
        return out

    def check(self, info, orientation):
        size = (32, 48) if orientation > 4 else (48, 32)
        self.assertEqual((info["width"], info["height"]), size, orientation)
        self.assertEqual(self.quadrants(), SHOWN[orientation], orientation)

    def test_open_turns_every_orientation_upright(self):
        for o in range(1, 9):
            info = self.b.call("_doc.open", {"path": self.photo(o)})
            self.check(info, o)
            self.assertEqual([w["code"] for w in info["warnings"]], [] if o == 1 else ["rotated"], o)

    def test_other_formats(self):
        for fmt in ("png", "tif", "webp"):
            for o in (2, 6):
                self.check(self.b.call("_doc.open", {"path": self.photo(o, fmt)}), o)

    def test_it_is_applied_once(self):
        self.b.call("_doc.open", {"path": self.photo(6)})
        outputs = [self.p("again.jpg"), self.p("again.png"), self.p("again.tif"), self.p("again.webp")]
        for path in outputs:
            self.b.call("_doc.export", {"path": path, "format": path.rsplit(".")[-1], "options": {"metadata": True}})
        for ext in ("xcf", "xcf.gz"):
            outputs.append(self.p(f"again.{ext}"))
            self.b.call("_doc.save", {"path": outputs[-1]})
        self.b.call("_snapshot.take", {"id": 1})
        self.b.call("gimp.image.flip", {"axis": "horizontal"})
        self.check(self.b.call("_snapshot.restore", {"id": 1}), 6)
        for path in outputs:
            info = self.b.call("_doc.open", {"path": path})
            self.check(info, 6)
            self.assertEqual(info["warnings"], [], path)

    def test_from_file_turns_it_too(self):
        path = self.photo(8)
        self.b.call("_doc.new", {"width": 100, "height": 100})
        r = self.b.call("gimp.layer.from_file", {"path": path, "name": "photo"})
        self.assertEqual([w["code"] for w in r["warnings"]], ["rotated"])
        self.assertEqual(self.quadrants("photo"), SHOWN[8])
        r = self.b.call("gimp.layer.from_file", {"path": path, "name": "fitted", "fit": "contain"})
        l = next(l for l in self.b.call("_debug.layers")["layers"] if l["name"] == "fitted")
        self.assertEqual((l["width"], l["height"]), (67, 100))


if __name__ == "__main__":
    unittest.main()

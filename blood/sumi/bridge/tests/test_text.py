import json
import os
import re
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

    def lose_font(self, name):
        """Saves the document, and again with its fonts renamed to one nobody has; the two paths."""
        here, lost = os.path.join(self.b.tmp, f"{name}.xcf"), os.path.join(self.b.tmp, f"{name}-lost.xcf")
        self.b.call("_doc.save", {"path": here})
        with open(here, "rb") as f:
            data = f.read()
        data, n = re.subn(rb'(\((?:fonthash|fullname|family|psname) ")([^"]*)', lambda m: m[1] + b"Zq" * (len(m[2]) // 2) + b"Z" * (len(m[2]) % 2), data)
        self.assertGreater(n, 0)
        with open(lost, "wb") as f:
            f.write(data)
        return here, lost

    def test_a_font_that_is_not_here(self):
        b, state = self.b, lambda: self.b.call("_debug.state")
        b.call("gimp.text.new", {"text": "Brand", "name": "brand", "size": 40, "font": "Serif"})
        b.call("_doc.open", {"path": self.lose_font("brand")[1]})
        b.call("gimp.text.new", {"text": "Alias", "name": "alias", "y": 90, "font": "Sans-serif"})
        before = state()
        for change in ({"text": "x"}, {"color": "#ff0000"}, {"size": 20}, {"box": {"width": 90, "height": 90}}):
            e = b.error("gimp.text.set", dict(change, layer="brand"))
            self.assertEqual(e["code"], "INVALID_STATE")
            self.assertRegex(e["message"], r"'brand' uses '(Zq)+Z?', which this session does not have")
            self.assertIn("font", e["details"]["fix"])
        self.assertIn("flatten", b.error("gimp.image.convert", {"mode": "gray"})["details"]["fix"])
        self.assertEqual(state(), before)
        # What draws nothing anew goes on, as does text whose font is here.
        b.call("gimp.text.set", {"layer": "alias", "text": "Other"})
        b.call("gimp.text.set", {"layer": "brand", "font": "Sans-serif", "text": "Mine"})
        b.call("gimp.text.set", {"layer": "brand", "size": 20})
        b.call("gimp.image.convert", {"mode": "gray"})

    def test_scaled_or_flattened_text_needs_no_font(self):
        self.b.call("gimp.text.new", {"text": "Brand", "name": "brand", "size": 40, "font": "Serif"})
        lost = self.lose_font("pixels")[1]
        for op, args in (("gimp.image.scale", {"width": 600}), ("gimp.image.flatten", {})):
            self.b.call("_doc.open", {"path": lost})
            self.b.call(op, args)
            self.b.call("gimp.image.convert", {"mode": "gray"})

    def test_rasterized_text_is_not_restored_in_another_font(self):
        def pdb(name):
            return {"procedure": f"gimp-rasterizable-{name}", "args": {"item": "brand"}}
        self.b.call("gimp.text.new", {"text": "Brand", "name": "brand", "size": 40, "font": "Serif"})
        here, lost = self.lose_font("restore")
        self.b.call("_doc.open", {"path": lost})
        self.b.call("gimp.pdb.run", pdb("rasterize"))
        before = self.b.call("_debug.state")
        e = self.b.error("gimp.pdb.run", pdb("restore"))
        self.assertEqual(e["code"], "INVALID_STATE")
        self.assertIn("gimp.text.new", e["details"]["fix"])
        self.assertEqual(self.b.call("_debug.state"), before)
        self.assertEqual(self.b.call("gimp.pdb.run", pdb("is-rasterized"))["values"], [True])
        self.b.call("_doc.open", {"path": here})
        self.b.call("gimp.pdb.run", pdb("rasterize"))
        self.b.call("gimp.pdb.run", pdb("restore"))

    def test_text_that_became_pixels(self):
        b, state = self.b, lambda: self.b.call("_debug.state")
        name = """It's "q" $HOME \\ `é`"""
        lost = "Its scaling, rotation, filters and painting are lost"
        for op, args in (("gimp.layer.scale", {"layer": name, "width": 200, "height": 90}),
                         ("gimp.layer.transform", {"layer": name, "rotate": 20}),
                         ("gimp.image.scale", {"width": 600}),
                         ("gimp.filter.apply", {"layer": name, "op": "gegl:gaussian-blur"})):
            self.setUp()
            b.call("gimp.text.new", {"text": "Brand", "name": name, "size": 40})
            b.call(op, args)
            before = state()
            for change in ({"text": "x"}, {"color": "#ff0000"}, {"size": 20}, {"font": "Serif"}, {"box": {"width": 90, "height": 90}}):
                e = b.error("gimp.text.set", dict(change, layer=name))
                self.assertEqual(e["code"], "INVALID_STATE")
                self.assertIn(lost, e["details"]["fix"])
            self.assertEqual(state(), before, op)
            call = json.JSONDecoder().raw_decode(e["details"]["fix"].split("gimp.pdb.run(", 1)[1])[0]
            b.call("gimp.pdb.run", call)
            r = b.call("gimp.text.set", {"layer": name, "text": "Changed", "size": 60})
            self.assertEqual(self.layer(name)["width"], r["width"])
            self.assertNotEqual(state(), before)

    def test_text_that_became_pixels_and_whose_font_is_not_here(self):
        self.b.call("gimp.text.new", {"text": "Brand", "name": "brand", "size": 40, "font": "Serif"})
        self.b.call("_doc.open", {"path": self.lose_font("both")[1]})
        self.b.call("gimp.layer.scale", {"layer": "brand", "width": 200, "height": 90})
        before = self.b.call("_debug.state")
        for change in ({"text": "x"}, {"font": "Serif"}):
            e = self.b.error("gimp.text.set", dict(change, layer="brand"))
            self.assertEqual(e["code"], "INVALID_STATE")
            self.assertIn("gimp.text.new", e["details"]["fix"])
            self.assertNotIn("restore", e["details"]["fix"])
        self.assertEqual(self.b.call("_debug.state"), before)

    def test_a_font_in_markup_that_is_not_here(self):
        self.b.call("gimp.text.new", {"text": "Two fonts", "name": "t"})
        # So GIMP loads it.
        self.b.call("gimp.pdb.run", {"procedure": "gimp-text-layer-set-markup", "args": {"layer": "t", "markup": 'Two <span font="">fonts</span>'}})
        self.assertIn("a font its file does not name", self.b.error("gimp.text.set", {"layer": "t", "size": 20})["message"])
        self.b.call("gimp.text.set", {"layer": "t", "text": 'New font=""'})   # replaces the markup
        self.b.call("gimp.text.set", {"layer": "t", "size": 20})

    def test_copies_keep_text_whose_font_is_not_here(self):
        self.b.call("gimp.text.new", {"text": "Brand", "name": "brand", "size": 40, "font": "Serif"})
        self.b.call("gimp.image.convert", {"mode": "indexed"})
        got = []
        for path in self.lose_font("indexed"):
            self.b.call("_doc.open", {"path": path})
            self.b.call("_doc.export", {"path": path + ".webp", "format": "webp", "options": {"animate": True}})
            with open(path + ".webp", "rb") as f:
                got.append((f.read(), self.b.call("gimp.pixels.read", {"x": 0, "y": 0, "width": 150, "height": 60})))
        self.assertEqual(got[0], got[1])


if __name__ == "__main__":
    unittest.main()

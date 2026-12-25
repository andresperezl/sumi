import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402

LONG = "Summer sale starts on Friday"


class TextOverflowTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()

    @classmethod
    def tearDownClass(cls):
        cls.b.close()

    def setUp(self):
        self.b.call("_doc.new", {"width": 300, "height": 200, "background": "white"})

    def now(self):
        return self.b.call("_doc.text_warnings")["warnings"]

    def needs(self, answer, layer):
        """The box asked for, after checking the warning, that the box ends it and that a smaller one would not."""
        [w] = answer["warnings"]
        self.assertEqual((w["code"], w["ids"]), ("text_overflow", [layer]))
        box = w["box"]
        self.assertIn(f"{{width: {box['width']}, height: {box['height']}}}", w["message"])
        self.assertEqual(self.now(), [w])
        self.assertNotIn("warnings", self.b.call("gimp.text.set", {"layer": layer, "box": box}))
        self.assertEqual(self.now(), [])
        less = dict(box, height=box["height"] - 1)
        self.assertEqual(self.b.call("gimp.text.set", {"layer": layer, "box": less})["warnings"][0]["box"], box)
        return box

    def test_all_kinds_of_text(self):
        cases = {
            "wrapped": {"text": LONG, "size": 60, "box": {"width": 300, "height": 80}},
            "long word": {"text": "Donaudampfschiff ahoy", "size": 60, "box": {"width": 200, "height": 80}},
            "spaced lines": {"text": "one\ntwo\n\n\n\nthree", "size": 24, "line_spacing": 30, "box": {"width": 200, "height": 60}},
            "tight lines": {"text": LONG, "size": 40, "line_spacing": -12, "box": {"width": 150, "height": 50}},
            "wide letters": {"text": LONG, "size": 30, "letter_spacing": 12, "box": {"width": 250, "height": 40}},
            "large": {"text": "Big news", "size": 500, "box": {"width": 1200, "height": 550}},
            "small": {"text": LONG * 10, "size": 9, "box": {"width": 90, "height": 30}},
            "arabic": {"text": "مرحبا بالعالم هذا نص طويل", "size": 50, "box": {"width": 200, "height": 70}},
            "hebrew": {"text": "שלום עולם זה טקסט ארוך", "size": 50, "justify": "right", "box": {"width": 200, "height": 70}},
            "centred": {"text": LONG, "size": 50, "justify": "center", "box": {"width": 220, "height": 70}},
            "filled": {"text": LONG, "size": 50, "justify": "fill", "box": {"width": 220, "height": 70}},
        }
        for name, params in cases.items():
            with self.subTest(name):
                box = self.needs(self.b.call("gimp.text.new", dict(params, name=name)), name)
                self.assertEqual(box["width"], params["box"]["width"])
                self.b.call("gimp.layer.delete", {"layer": name})

    def test_a_letter_wider_than_the_box(self):
        for justify in ("left", "center", "right"):
            with self.subTest(justify):
                r = self.b.call("gimp.text.new", {"text": "WWW", "name": "w", "size": 80, "justify": justify, "box": {"width": 30, "height": 400}})
                [w] = r["warnings"]
                self.assertGreater(w["box"]["width"], 60)
                self.assertNotIn("warnings", self.b.call("gimp.text.set", {"layer": "w", "box": w["box"]}))
                narrower = dict(w["box"], width=w["box"]["width"] - 1)
                self.assertIn("warnings", self.b.call("gimp.text.set", {"layer": "w", "box": narrower}))
                self.b.call("gimp.layer.delete", {"layer": "w"})

    def test_text_that_fits_says_nothing(self):
        n = 0
        for font in ("Sans-serif", "Serif Italic", "Monospace Bold"):
            for size in (7, 11.5, 16, 33, 60, 121):
                for text in ("fjord", LONG, "one\ntwo lines", "WAVE", "j"):
                    n += 1
                    p = {"text": text, "font": font, "size": size, "name": f"t{n}"}
                    r = self.b.call("gimp.text.new", p)
                    self.assertNotIn("warnings", r)
                    # Changing it looks at it; its own size as a box is an exact fit.
                    self.assertNotIn("warnings", self.b.call("gimp.text.set", {"layer": r["layer"], "color": "#123456"}), p)
                    fit = {"width": r["width"], "height": r["height"]}
                    self.assertNotIn("warnings", self.b.call("gimp.text.set", {"layer": r["layer"], "box": fit}), p)
        self.assertEqual(self.now(), [])

    def test_later_changes(self):
        self.assertNotIn("warnings", self.b.call("gimp.text.new", {"text": "Sale", "name": "t", "size": 40, "box": {"width": 200, "height": 60}}))
        for change in ({"text": LONG}, {"size": 90}, {"font": "Monospace Bold", "text": "Sale today", "size": 40}, {"line_spacing": 60, "text": "a\nb", "size": 20}):
            with self.subTest(change):
                self.assertEqual(len(self.b.call("gimp.text.set", dict(change, layer="t"))["warnings"]), 1)
                self.assertNotIn("warnings", self.b.call("gimp.text.set", {"layer": "t", "text": "Sale", "size": 40, "font": "Sans-serif", "line_spacing": 0}))

    def test_markup_outline_and_the_pdb(self):
        self.b.call("gimp.text.new", {"text": "x", "name": "m", "size": 40, "box": {"width": 300, "height": 90}})
        run = lambda proc, **args: self.b.call("gimp.pdb.run", {"procedure": f"gimp-text-layer-{proc}", "args": dict(args, layer="m")})
        run("set-markup", markup='<markup>only <b>one</b> <span size="80000">BIG</span> word</markup>')
        self.needs({"warnings": self.now()}, "m")
        run("set-markup", markup="<markup>a <b>b</b></markup>")
        self.assertEqual(self.now(), [])
        run("resize", width=20, height=40)
        self.needs({"warnings": self.now()}, "m")

    def test_only_what_is_shown_and_still_text(self):
        self.b.call("gimp.layer.new_group", {"name": "g"})
        r = self.b.call("gimp.text.new", {"text": LONG, "name": "t", "size": 60, "parent": "g", "box": {"width": 300, "height": 80}})
        self.assertEqual(len(self.now()), 1)
        self.b.call("gimp.layer.set", {"layer": "g", "visible": False})
        self.assertEqual(self.now(), [])
        self.b.call("gimp.layer.set", {"layer": "g", "visible": True})
        # A filter, a mask and a move leave the text what it is.
        self.b.call("gimp.filter.add", {"layer": "t", "op": "gegl:gaussian-blur"})
        self.b.call("gimp.layer.mask", {"layer": "t", "action": "add"})
        self.b.call("gimp.layer.set", {"layer": "t", "x": 30, "opacity": 50})
        self.assertEqual(self.now(), r["warnings"])
        self.b.call("gimp.layer.scale", {"layer": "t", "width": 150, "height": 40})
        self.assertEqual(self.now(), [])
        self.b.call("gimp.text.new", {"text": "fits", "name": "u", "size": 60})
        self.b.call("gimp.layer.scale", {"layer": "u", "width": 20, "height": 10})
        self.assertEqual(self.now(), [])

    def test_a_box_too_large_to_try_names_none(self):
        [w] = self.b.call("gimp.text.new", {"text": "long " * 3000, "size": 200, "box": {"width": 900, "height": 100}})["warnings"]
        self.assertNotIn("box", w)
        self.assertIn("much larger box", w["message"])


if __name__ == "__main__":
    unittest.main()

import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402


class PathTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()

    @classmethod
    def tearDownClass(cls):
        cls.b.close()

    def setUp(self):
        self.b.call("_doc.new", {"width": 100, "height": 100, "background": "white"})

    def paths(self):
        return self.b.call("_debug.layers")["paths"]

    def px(self, x, y, layer):
        return self.b.call("_debug.pixel", {"x": x, "y": y, "layer": layer})["rgba"]

    def test_new_stroke_delete(self):
        r = self.b.call("gimp.path.new", {"name": "tri", "d": "M 10 10 L 90 10 L 50 80 Z"})
        self.assertEqual(r, {"path": "tri"})
        self.assertEqual(self.paths(), ["tri"])
        self.b.call("gimp.layer.new", {"name": "ink"})
        out = self.b.call("gimp.path.stroke", {"path": "tri", "layer": "ink", "color": "#ff0000", "width": 6})
        self.assertEqual(out["layer"], "ink")
        self.assertEqual(self.px(50, 10, "ink")[:1] + self.px(50, 10, "ink")[3:], [255, 255])
        self.assertEqual(self.px(50, 40, "ink")[3], 0)  # interior untouched
        self.assertEqual(self.px(50, 95, "ink")[3], 0)
        self.assertEqual(self.b.call("gimp.path.delete", {"path": "tri"}), {"deleted": "tri"})
        self.assertEqual(self.paths(), [])
        self.assertEqual(self.b.error("gimp.path.delete", {"path": "tri"})["code"], "NOT_FOUND")
        self.assertEqual(self.b.error("gimp.path.stroke", {"path": "tri", "layer": "ink"})["code"], "NOT_FOUND")

    def test_curves_relative_and_bad(self):
        self.b.call("gimp.path.new", {"name": "c", "d": "M 10 50 C 30 0 70 0 90 50 s -20 30 -40 30 h -10 v -5 Z"})
        self.b.call("gimp.path.new", {"name": "r", "d": "m 5 5 l 10 0 l 0 10 z"})
        self.assertEqual(sorted(self.paths()), ["c", "r"])
        for bad in ["", "garbage", "L 10 10", "M x y", "M 10 10 <script>"]:
            e = self.b.error("gimp.path.new", {"name": "bad", "d": bad})
            self.assertEqual(e["code"], "VALIDATION_ERROR", bad)
        self.assertEqual(sorted(self.paths()), ["c", "r"])

    def test_every_shortfall_is_refused(self):
        seg = {"M": ["3", "4"], "L": ["30", "40"], "H": ["30"], "V": ["40"], "C": ["10", "20", "30", "40", "50", "60"],
               "S": ["30", "40", "50", "60"], "Q": ["30", "40", "50", "60"], "T": ["50", "60"],
               "A": ["50", "50", "0", "0", "1", "150", "100"]}
        bad = ["L 10 10", "10 10", " ", "M", "M 1 1 Z 5", "M 1,,1", "M ,1 1", "M 1 1,", "M 1 1 L,2 2",
               "M 1e 1", "M 1e999 1", "M 1 1 A 5 5 0 2 0 9 9", "M 1 1 A 5 5 0 0150", "M 1 1 a5 5 0 015e1"]
        for upper, nums in seg.items():
            for cmd in (upper, upper.lower()):
                head = "" if upper == "M" else "M 1 1 "
                full = " ".join(nums)
                bad.append(f"{head}{cmd}")
                bad.append(f"{head}{cmd} Z")
                for n in range(1, len(nums)):
                    short = " ".join(nums[:n])
                    bad += [f"{head}{cmd} {short}",
                            f"{head}{cmd} {short} Z",
                            f"{head}{cmd} {short} L 5 5",
                            f"{head}{cmd} {full} {cmd} {short}",
                            f"{head}{cmd} {full} {short}",  # implicit repeat
                            f"{head}{cmd} {full},{short}"]
        for d in bad:
            with self.subTest(d=d):
                e = self.b.error("gimp.path.new", {"name": "bad", "d": d})
                self.assertEqual(e["code"], "VALIDATION_ERROR")
        self.assertEqual(self.paths(), [])

    def test_every_command_and_compact_forms(self):
        def bounds(d):
            self.b.call("_doc.new", {"width": 400, "height": 400, "background": "white"})
            self.b.call("gimp.path.new", {"name": "p", "d": d})
            return self.b.call("gimp.select.from_path", {"path": "p"})

        for d in ["M1 1 2 2 3 1z", "m1 1l5 5", "M1 1H9h-2V9v-2Z", "M1 1C2 2 3 3 4 1c1 1 2 2 3 0",
                  "M1 1S2 3 4 1s1 1 2 0", "M1 1Q2 3 4 1q1 1 2 0", "M1 1T4 5t2 2"]:
            with self.subTest(d=d):
                bounds(d)
        for compact, spelled in [
                ("M100 100a50 50 0 0150 50z", "M 100 100 a 50 50 0 0 1 50 50 z"),
                ("M100 100A50,50,0,11150,150Z", "M 100 100 A 50 50 0 1 1 150 150 Z"),
                ("M1e2 1E2L2e+2 100 150 2.5e2z", "M 100 100 L 200 100 L 150 250 Z"),
                ("M100.5.5L200-1 150 90z", "M 100.5 0.5 L 200 -1 L 150 90 Z"),
                ("M 100 100 200 100 150 200 z", "M 100 100 L 200 100 L 150 200 Z")]:
            with self.subTest(d=compact):
                self.assertEqual(bounds(compact), bounds(spelled))
        # Against known geometry, so both spellings cannot be wrong together.
        r = bounds("M1e2 1E2L2e+2 100 150 2.5e2z")
        self.assertEqual(r["bounds"], [100, 100, 200, 250])

    def test_spec_examples_and_open_paths(self):
        self.b.call("gimp.path.new", {"name": "tri", "d": "M 10 10 L 90 10 L 50 80 Z"})
        self.b.call("gimp.path.new", {"name": "leaf", "d": "M 20 60 C 20 20 80 20 80 60 C 80 90 20 90 20 60 Z"})
        closed = self.b.call("gimp.select.from_path", {"path": "tri"})
        self.assertFalse(self.b.call("gimp.select.from_path", {"path": "leaf", "op": "subtract"})["empty"])
        self.b.call("gimp.path.new", {"name": "open", "d": "M 10 10 L 90 10 L 50 80"})
        self.assertEqual(self.b.call("gimp.select.from_path", {"path": "open"}), closed)


if __name__ == "__main__":
    unittest.main()

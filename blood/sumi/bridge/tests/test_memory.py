"""What sumi keeps in GIMP's memory, what it refuses to, and that snapshots stay exact."""

import os
import sys
import time
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402

MIB = 1 << 20


def noisy(b, name, **kw):
    b.call("gimp.layer.new", dict({"name": name, "fill": "#808080"}, **kw))
    b.call("gimp.filter.apply", {"layer": name, "op": "gegl:noise-rgb", "props": {"red": 0.3, "seed": 3}})


class MemoryTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        os.environ["SUMI_DOC_LIMIT_BYTES"] = str(1024 * MIB)
        cls.b = Bridge().__enter__()

    @classmethod
    def tearDownClass(cls):
        del os.environ["SUMI_DOC_LIMIT_BYTES"]
        cls.b.close()

    def test_idle_snapshots_are_nearly_free(self):
        b = self.b
        b.call("_doc.new", {"width": 3000, "height": 3000})
        noisy(b, "a")
        noisy(b, "c")
        b.call("_debug.sleep", {"ms": 1500})
        before = b.rss()
        for i in range(8):
            b.call("_snapshot.take", {"id": 100 + i})
        b.call("_debug.sleep", {"ms": 3000})
        grown = b.rss() - before
        for i in range(8):
            b.call("_snapshot.drop", {"id": 100 + i})
        # GIMP would render a 34 MB composite for each of the eight, 275 MB in all.
        self.assertLess(grown, 130 * MIB)

    def test_an_svg_is_not_drawn_larger_than_there_is_room_for(self):
        path = os.path.join(self.b.tmp, "wide.svg")
        with open(path, "w") as f:
            f.write('<svg xmlns="http://www.w3.org/2000/svg" width="40" height="4"><rect width="20" height="4"/></svg>')
        self.b.call("_doc.new", {"width": 100, "height": 6000})
        e = self.b.error("gimp.layer.from_file", {"path": path, "fit": "cover"})
        self.assertEqual((e["code"], "60000x6000" in e["message"]), ("RESOURCE_LIMIT", True))
        self.assertEqual(len(self.b.call("_debug.layers")["layers"]), 1)

    def test_gimp_keeps_no_undo_of_its_own(self):
        b = self.b
        b.call("_doc.new", {"width": 3000, "height": 3000})
        noisy(b, "a")
        b.call("_debug.sleep", {"ms": 1000})
        before = b.rss()
        for i in range(12):
            b.call("gimp.color.invert", {"layer": "a"})
        self.assertLess(b.rss() - before, 150 * MIB)

    def test_conversions_do_not_spike(self):
        with Bridge() as b:
            b.call("_doc.new", {"width": 512, "height": 512})
            b.call("gimp.layer.new", {"name": "a", "fill": "#808080"})
            b.call("gimp.filter.apply", {"layer": "a", "op": "gegl:noise-rgb", "props": {"red": 0.06, "linear": False}})
            b.call("gimp.color.adjust", {"layer": "a", "hue": 180})
            b.call("gimp.color.curves", {"layer": "a", "points": [[0, 0], [1, 1]]})
            self.assertLess(b.rss(peak=True), 600 * MIB)

    def test_cost_follows_what_changed(self):
        b = self.b
        b.call("_doc.new", {"width": 1000, "height": 1000, "background": "transparent"})
        b.call("gimp.layer.new", {"name": "a"})
        b.call("_snapshot.take", {"id": 1})
        cost = lambda: b.call("_doc.weight")["undo_bytes"]  # noqa: E731
        self.assertEqual(cost(), 0)
        b.call("gimp.layer.set", {"layer": "a", "opacity": 50})
        b.call("gimp.layer.new", {"name": "extra"})
        self.assertEqual(cost(), 0)
        b.call("gimp.draw.paint", {"layer": "a", "points": [[10, 10], [20, 20]], "size": 5})
        small = cost()
        self.assertTrue(0 < small < 500_000, small)
        for _ in range(3):
            b.call("gimp.color.invert", {"layer": "a"})
        self.assertEqual(cost(), 4_000_000)
        b.call("gimp.image.flip", {"axis": "horizontal"})
        self.assertEqual(cost(), 12_000_000)
        b.call("_snapshot.take", {"id": 2})
        self.assertEqual(cost(), 0)
        b.call("gimp.pdb.run", {"procedure": "gimp-drawable-invert", "args": {"drawable": "a"}})
        self.assertEqual(cost(), 4_000_000)

    def test_groups_count_towards_every_snapshot(self):
        b = self.b
        b.call("_doc.new", {"width": 1000, "height": 1000})
        b.call("gimp.layer.new_group", {"name": "g"})
        b.call("gimp.layer.new", {"name": "in", "parent": "g"})
        b.call("_snapshot.take", {"id": 3})
        self.assertEqual(b.call("_doc.weight")["undo_bytes"], 2_000_000)

    def test_oversize_is_refused_up_front(self):
        b = self.b
        t = time.time()
        e = b.error("_doc.new", {"width": 60000, "height": 60000})
        self.assertEqual(e["code"], "RESOURCE_LIMIT")
        self.assertIn("SUMI_SCRATCH_DIR", e["details"]["fix"])
        b.call("_doc.new", {"width": 4000, "height": 4000})
        for op, p in (("gimp.image.scale", {"width": 40000}), ("gimp.layer.new", {"name": "x", "width": 30000, "height": 30000}),
                      ("gimp.layer.scale", {"layer": "Background", "width": 40000}),
                      ("gimp.image.resize_canvas", {"width": 40000, "height": 40000})):
            self.assertEqual(b.error(op, p)["code"], "RESOURCE_LIMIT", op)
        # 1 GiB of 4000x4000 RGBA layers is 16 of them.
        for i in range(30):
            r = b.raw("gimp.layer.new", {"name": f"l{i}"})
            if not r["ok"]:
                break
        self.assertEqual(r["error"]["code"], "RESOURCE_LIMIT")
        self.assertIn(i, (14, 15, 16))
        self.assertLess(time.time() - t, 30)

    def test_restore_is_exact(self):
        b = self.b
        for extras in (False, True):
            b.call("_doc.new", {"width": 300, "height": 200, "background": "#204060"})
            b.call("gimp.layer.new_group", {"name": "g", "mode": "pass_through"})
            noisy(b, "in", parent="g", width=200, height=150, x=-20, y=90)
            b.call("gimp.layer.mask", {"layer": "in", "action": "add"})
            b.call("gimp.draw.gradient", {"layer": "in", "target": "mask", "start": [0, 90], "end": [0, 200],
                                          "colors": ["#ffffff", "#000000"]})
            b.call("gimp.text.new", {"text": "Ag", "name": "t", "x": 40, "y": 30, "size": 60})
            b.call("gimp.path.new", {"name": "p", "d": "M 10 20 C 30 40 250 60 290 180"})
            if extras:
                b.call("gimp.select.ellipse", {"x": 30, "y": 30, "width": 200, "height": 120})
            state = lambda: (b.call("_doc.inspect", {"depth": 5}), b.call("_debug.layers"),  # noqa: E731
                             [b.call("gimp.pixels.read", {"x": x, "y": 0, "width": 100, "height": 200})["data"]
                              for x in (0, 100, 200)],
                             b.call("gimp.pdb.run", {"procedure": "gimp-path-get-strokes", "args": {"path": "p"}}))
            before = state()
            b.call("_snapshot.take", {"id": 9})
            b.call("gimp.select.set", {"action": "none"})
            b.call("gimp.image.scale", {"width": 120})
            b.call("gimp.image.flatten")
            for _ in range(2):
                self.assertEqual(b.call("_snapshot.restore", {"id": 9})["width"], 300.0)
                self.assertEqual(state(), before, f"extras={extras}")
            # The path still lies where it was: stroke it and look.
            b.call("gimp.select.set", {"action": "none"})
            b.call("gimp.path.stroke", {"path": "p", "layer": "Background", "color": "#ff0000", "width": 8})
            self.assertEqual(b.call("_debug.pixel", {"x": 288, "y": 174, "layer": "Background"})["rgba"][0], 255)


if __name__ == "__main__":
    unittest.main()

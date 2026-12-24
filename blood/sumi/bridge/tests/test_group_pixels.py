import ast
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402

# Every command that writes pixels to a `layer`.
WRITERS = {
    "gimp.draw.fill": {"color": "#00ff00"},
    "gimp.draw.clear": {},
    "gimp.draw.gradient": {"start": [0, 0], "end": [90, 90], "colors": ["#000000", "#ffffff"]},
    "gimp.draw.stroke_selection": {},
    "gimp.draw.paint": {"points": [[30, 30], [50, 50]]},
    "gimp.draw.clone": {"source": [30, 30], "points": [[50, 50]]},
    "gimp.path.stroke": {"path": "p"},
    "gimp.filter.apply": {"op": "gegl:invert-linear"},
    "gimp.color.adjust": {"hue": 120},
    "gimp.color.levels": {"gamma": 3},
    "gimp.color.curves": {"points": [[0, 1], [1, 0]]},
    "gimp.color.desaturate": {},
    "gimp.color.invert": {},
}


class GroupPixelsTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()

    @classmethod
    def tearDownClass(cls):
        cls.b.close()

    def c(self, cmd, **p):
        return self.b.call(cmd, p)

    def setUp(self):
        self.c("_doc.new", width=100, height=100, background="white")
        self.c("gimp.layer.new_group", name="g")
        self.c("gimp.layer.new", name="a", parent="g", fill="#ff0000", width=60, height=60, x=20, y=20)
        self.c("gimp.path.new", name="p", d="M 0 0 L 90 90")
        self.c("gimp.select.rect", x=10, y=10, width=70, height=70)

    def test_the_list_covers_every_selection_scoped_writer(self):
        source = open(os.path.join(os.path.dirname(__file__), "..", "sumi_bridge", "server.py")).read()
        start = source.index("SELECTION_SCOPED = frozenset((") + len("SELECTION_SCOPED = frozenset((")
        scoped = ast.literal_eval("(" + source[start:source.index("))", start)] + ")")
        # An editable filter leaves pixels alone, and a group can carry one.
        self.assertLessEqual(set(scoped) - {"gimp.pixels.histogram", "gimp.filter.add"}, set(WRITERS))

    def test_a_group_is_refused_and_left_alone(self):
        before = self.c("_debug.state")
        for cmd, params in WRITERS.items():
            with self.subTest(cmd=cmd):
                e = self.b.error(cmd, dict(params, layer="g"))
                self.assertEqual(e["code"], "VALIDATION_ERROR", e)
                self.assertIn("group", e["message"])
                self.assertEqual(self.c("_debug.state"), before)

    def test_a_layer_in_the_group_and_the_group_mask_still_work(self):
        self.c("gimp.layer.mask", layer="g", action="add")
        for cmd, params in (("gimp.draw.fill", {"layer": "a", "color": "#00ff00"}),
                            ("gimp.draw.fill", {"layer": "g", "target": "mask", "color": "#808080"}),
                            ("gimp.filter.apply", {"layer": "g", "target": "mask", "op": "gegl:invert-linear"})):
            before = self.c("_debug.state")
            self.b.call(cmd, params)
            self.assertNotEqual(self.c("_debug.state"), before, (cmd, params))

    def test_the_suggested_merge_works(self):
        self.c("gimp.pdb.run", procedure="gimp-group-layer-merge", args={"group_layer": "g"})
        self.c("gimp.color.invert", layer="g")
        self.assertEqual(self.c("gimp.pixels.sample", x=30, y=30)["color"], "#00ffffff")


if __name__ == "__main__":
    unittest.main()

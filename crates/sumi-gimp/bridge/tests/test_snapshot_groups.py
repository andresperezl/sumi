import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402


class SnapshotGroupsTest(unittest.TestCase):
    """A restored snapshot must give back the same document, groups and all."""

    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()

    @classmethod
    def tearDownClass(cls):
        cls.b.close()

    def c(self, cmd, **p):
        return self.b.call(cmd, p)

    def pdb(self, name, **args):
        return self.c("gimp.pdb.run", procedure=name, args=args)

    def layer(self, name, parent=None, fill="#c0402080", **kw):
        p = {"name": name, "fill": fill, **kw}
        if parent:
            p["parent"] = parent
        self.c("gimp.layer.new", **p)
        self.c("gimp.filter.apply", layer=name, op="gegl:noise-rgb", props={"seed": len(name)})

    def build(self, mode="rgb"):
        self.c("_doc.new", width=300, height=240, background="white", mode=mode)
        self.c("gimp.filter.apply", layer="Background", op="gegl:noise-rgb")
        self.c("gimp.layer.new_group", name="plain")
        self.layer("a", "plain", width=120, height=100, x=10, y=20)
        self.layer("bb", "plain", fill="#20a06090", width=90, height=90, x=80, y=60, mode="multiply")
        self.c("gimp.layer.new_group", name="pass", parent="plain", mode="pass_through", opacity=70)
        self.layer("ccc", "pass", fill="#3050c0a0", width=100, height=80, x=150, y=100, mode="screen")
        self.c("gimp.layer.new_group", name="inner", parent="pass")
        self.layer("dddd", "inner", width=60, height=60, x=-20, y=200)
        self.c("gimp.text.new", text="Parked", size=40, x=30, y=30, name="title", parent="inner")
        self.c("gimp.layer.new_group", name="hidden")
        self.layer("eeeee", "hidden", width=50, height=50)
        self.c("gimp.layer.set", layer="hidden", visible=False)
        self.c("gimp.layer.new_group", name="empty")
        for group in ("plain", "inner"):
            self.c("gimp.layer.mask", layer=group, action="add")
            self.c("gimp.draw.gradient", layer=group, target="mask", start=[0, 0], end=[250, 200],
                   colors=["#ffffff", "#202020"])
        self.c("gimp.layer.mask", layer="a", action="add", init="black")
        self.pdb("gimp-item-set-lock-position", item="ccc", **{"lock-position": True})
        self.pdb("gimp-item-set-lock-visibility", item="inner", **{"lock-visibility": True})

    def decorate(self):
        self.c("gimp.select.ellipse", x=40, y=40, width=180, height=150, feather=12)
        self.c("_debug.decorate", filtered=[])
        self.pdb("gimp-image-add-vguide", xposition=77)
        self.pdb("gimp-image-add-hguide", yposition=33)
        self.pdb("gimp-image-add-sample-point", **{"position-x": 5, "position-y": 6})

    def wreck(self):
        self.c("gimp.select.set", action="none")
        self.c("gimp.layer.delete", layer="pass")
        self.c("gimp.draw.fill", layer="a", color="#000000")
        self.c("gimp.image.scale", width=150)

    def roundtrip(self):
        before = self.c("_debug.state")
        self.c("_snapshot.take", id=1)
        self.assertEqual(self.c("_debug.state"), before, "taking a snapshot changed the document")
        for _ in range(2):   # a snapshot can be restored again
            self.wreck()
            self.c("_snapshot.restore", id=1)
            self.assertEqual(self.c("_debug.state"), before)
            self.b.call("gimp.layer.set", {"layer": "Background", "opacity": 100})
        self.c("_snapshot.take", id=2)   # and a restored document parks like any other
        self.wreck()
        self.c("_snapshot.restore", id=2)
        self.assertEqual(self.c("_debug.state"), before)
        for sid in (1, 2):
            self.c("_snapshot.drop", id=sid)

    def test_groups_masks_filters_and_text(self):
        self.build()
        self.roundtrip()
        self.c("gimp.text.set", layer="title", text="still text")

    def test_with_selection_channel_guides(self):
        self.build()
        self.decorate()
        self.roundtrip()

    def test_16_bit_group_masks_and_a_layer_hidden_before(self):
        self.build()
        self.c("gimp.layer.delete", layer="empty")   # GIMP segfaults duplicating one after a precision change
        self.pdb("gimp-image-convert-precision", precision="u16-non-linear")
        self.assertIn("u16", self.c("_doc.inspect")["precision"])
        self.c("gimp.layer.set", layer="bb", visible=False)
        self.roundtrip()

    def test_grayscale(self):
        self.build("gray")
        self.decorate()
        self.roundtrip()

    def test_live_filters_on_groups(self):
        def composite():
            return self.c("gimp.pixels.read", x=0, y=0, width=256, height=240)["data"]

        for live in (["inner"], ["pass"], ["plain"], ["inner", "pass", "plain"]):
            with self.subTest(live=live):
                self.build()
                unfiltered = composite()
                self.c("_debug.decorate", filtered=live)
                before, tree = composite(), self.c("_debug.layers")
                self.assertTrue(before != unfiltered, "the filters show nothing")
                self.c("_snapshot.take", id=1)
                self.c("gimp.layer.delete", layer="pass")
                self.c("_snapshot.restore", id=1)
                self.assertEqual(self.c("_debug.layers"), tree)
                self.assertTrue(composite() == before, "composite differs after restore")
                self.c("_snapshot.drop", id=1)

    def test_an_empty_group_survives_a_change_of_pixel_format(self):
        """GIMP used to die on the snapshot after it."""
        conversions = [("gimp.image.convert", {"mode": m}) for m in ("gray", "indexed")] + [
            ("gimp.pdb.run", {"procedure": "gimp-image-convert-precision", "args": {"precision": v}})
            for v in ("u16-non-linear", "float-linear")]
        for cmd, p in conversions:
            with self.subTest(cmd, **p):
                self.c("_doc.new", width=64, height=64, background="#c04020")
                self.c("gimp.layer.new_group", name="outer")
                self.c("gimp.layer.new_group", name="inner", parent="outer")
                self.c("gimp.layer.new_group", name="empty")
                tree = [l[:2] for l in self.c("_debug.state")["layers"]]
                self.b.call(cmd, p)
                self.c("_snapshot.take", id=1)
                self.c("_snapshot.restore", id=1)
                self.c("_snapshot.drop", id=1)
                self.assertEqual([l[:2] for l in self.c("_debug.state")["layers"]], tree)


if __name__ == "__main__":
    unittest.main()

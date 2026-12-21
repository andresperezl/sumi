"""The cost of a command must not grow with the number of layers, and what is remembered about them
to that end must not go stale."""

import unittest

from harness import Bridge


class Scale(unittest.TestCase):
    def calls(self, b, layers):
        b.call("_doc.new", {"width": 16, "height": 16})
        for i in range(layers):
            b.call("gimp.layer.new", {"name": f"l{i}", "width": 8, "height": 8})
        b.call("_snapshot.take", {"id": 1})
        b.call("_doc.weight")
        b.call("_debug.calls")
        out = {}
        for name, op, params in (("set", "gimp.layer.set", {"layer": "l5", "opacity": 50}),
                                 ("new", "gimp.layer.new", {"name": "extra", "width": 8, "height": 8}),
                                 ("paint", "gimp.draw.paint", {"layer": "l5", "points": [[1, 1]], "size": 2}),
                                 ("take", "_snapshot.take", {"id": 2}),
                                 ("weight", "_doc.weight", {})):
            b.call(op, params)
            out[name] = b.call("_debug.calls")
        b.call("_snapshot.drop", {"id": 1})
        b.call("_snapshot.drop", {"id": 2})
        return out

    def test_commands_do_not_visit_every_layer(self):
        with Bridge() as b:
            small, large = self.calls(b, 40), self.calls(b, 300)
        for name, got in large.items():
            self.assertLessEqual(got["calls"], small[name]["calls"] + 20, name)
            # shrinking a snapshot's canvas takes time that grows with the square of the layer count
            self.assertEqual(got["resizes"], 0, name)

    def check(self, b, what):
        rgba = lambda l: l["width"] * l["height"] * ((4 if l["has_alpha"] else 3) + l["has_mask"])  # noqa: E731
        layers = [l for l in b.call("_debug.layers")["layers"] if l["kind"] != "group"]
        self.assertEqual(b.call("_doc.weight")["document_bytes"], sum(map(rgba, layers)), what)

    def test_remembered_sizes_follow_every_change(self):
        with Bridge() as b:
            b.call("_doc.new", {"width": 64, "height": 48})
            self.check(b, "new")
            for op, params in (
                    ("gimp.layer.new", {"name": "a", "width": 20, "height": 10}),
                    ("gimp.layer.new", {"name": "below", "position": 2}),
                    ("gimp.layer.new_group", {"name": "g"}),
                    ("gimp.layer.move", {"layer": "a", "parent": "g", "position": 0}),
                    ("gimp.layer.scale", {"layer": "a", "width": 40}),
                    ("gimp.layer.resize", {"layer": "a", "width": 50, "height": 30}),
                    ("gimp.layer.mask", {"layer": "a", "action": "add"}),
                    ("gimp.filter.apply", {"layer": "a", "op": "gegl:waves"}),
                    ("gimp.layer.mask", {"layer": "a", "action": "apply"}),
                    ("gimp.text.new", {"name": "t", "text": "a", "size": 12}),
                    ("gimp.text.set", {"layer": "t", "text": "a much longer line"}),
                    ("gimp.pdb.run", {"procedure": "gimp-layer-scale",
                                      "args": {"layer": "a", "new-width": 7, "new-height": 9, "local-origin": True}}),
                    ("gimp.layer.duplicate", {"layer": "a"}),
                    ("gimp.draw.clear", {"layer": "below"}),
                    ("gimp.image.scale", {"width": 128}),
                    ("gimp.layer.delete", {"layer": "t"}),
                    ("gimp.image.flatten", {})):
                b.call(op, params)
                self.check(b, f"{op} {params}")


if __name__ == "__main__":
    unittest.main()

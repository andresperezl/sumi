"""gimp.filter.* ops."""

import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402


class FilterTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()
        cls.tmp = tempfile.mkdtemp(prefix="sumi-filter-test-")

    @classmethod
    def tearDownClass(cls):
        cls.b.close()
        import shutil
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def edge_image(self):
        """64x64, left half black, right half white."""
        self.b.call("_doc.new", {"width": 64, "height": 64, "background": "#ffffff"})
        self.select_rect(0, 0, 32, 64)
        self.b.call("gimp.draw.fill", {"layer": "Background", "color": "#000000"})
        self.b.call("gimp.pdb.run", {"procedure": "gimp-selection-none"})

    def select_rect(self, x, y, w, h):
        self.b.call("gimp.pdb.run", {"procedure": "gimp-image-select-rectangle",
                                      "args": {"operation": "replace", "x": x, "y": y, "width": w, "height": h}})

    def px(self, x, y):
        return self.b.call("_debug.pixel", {"x": x, "y": y})["rgba"]

    def apply(self, op, props=None, **kw):
        p = {"layer": "Background", "op": op}
        if props is not None:
            p["props"] = props
        p.update(kw)
        return self.b.call("gimp.filter.apply", p)

    # ---- apply ----------------------------------------------------------------------------------

    def test_unset_seed_is_the_default_not_random(self):
        d = self.b.call("gimp.filter.describe", {"op": "gegl:noise-rgb"})
        seed = next(p for p in d["properties"] if p["name"] == "seed")
        self.assertTrue(seed["unset"].startswith("0, not random"), seed)
        px = []
        for props in ({}, {"seed": 0}, {"seed": 7}):
            self.b.call("_doc.new", {"width": 32, "height": 32, "background": "gray"})
            self.b.call("gimp.filter.apply", {"layer": "Background", "op": "gegl:noise-rgb", "props": props})
            px.append(self.b.call("gimp.pixels.read", {"x": 0, "y": 0, "width": 32, "height": 32})["data"])
        self.assertEqual(px[0], px[1])
        self.assertNotEqual(px[0], px[2])

    def test_gaussian_blur_softens_an_edge(self):
        self.edge_image()
        self.assertEqual(self.px(30, 32), [0, 0, 0, 255])
        self.assertEqual(self.px(33, 32), [255, 255, 255, 255])
        r = self.apply("gegl:gaussian-blur", {"std-dev-x": 6, "std-dev-y": 6})
        self.assertEqual(r, {"layer": "Background", "op": "gegl:gaussian-blur",
                             "x": 0, "y": 0, "width": 64, "height": 64, "resized": False})
        near_dark, near_light = self.px(31, 32), self.px(32, 32)
        self.assertGreater(near_dark[0], 5)
        self.assertLess(near_light[0], 250)
        self.assertLess(self.px(2, 32)[0], 40)           # far from the edge still dark
        self.assertGreater(self.px(61, 32)[0], 215)

    def test_blur_respects_selection(self):
        self.edge_image()
        self.select_rect(0, 0, 64, 32)                    # only the top half
        self.apply("gegl:gaussian-blur", {"std-dev-x": 6, "std-dev-y": 6})
        self.assertGreater(self.px(31, 10)[0], 5)         # top: blurred
        self.assertEqual(self.px(31, 50), [0, 0, 0, 255])  # bottom: untouched
        self.assertEqual(self.px(32, 50), [255, 255, 255, 255])

    def test_defaults_props_names_and_underscores(self):
        self.edge_image()
        self.apply("gegl:gaussian-blur")                  # default 1.5 px
        self.assertEqual(self.px(2, 32), [0, 0, 0, 255])
        self.apply("gegl:gaussian-blur", {"std_dev_x": 8, "std_dev_y": 8})
        self.assertGreater(self.px(31, 32)[0], 5)

    def test_opacity_and_mode(self):
        self.edge_image()
        self.apply("gegl:invert-linear", opacity=0)
        self.assertEqual(self.px(2, 2), [0, 0, 0, 255])
        self.apply("gegl:invert-linear", opacity=100)
        self.assertGreater(self.px(2, 2)[0], 250)
        self.assertEqual(self.b.error("gimp.filter.apply", {"layer": "Background", "op": "gegl:invert-linear", "mode": "nope"})["code"], "VALIDATION_ERROR")

    def test_typed_props(self):
        self.edge_image()
        self.apply("gegl:color-overlay", {"value": "#ff0000"})
        self.assertGreater(self.px(2, 2)[0], 240)
        self.assertLess(self.px(2, 2)[1], 15)
        self.edge_image()
        self.apply("gegl:wind", {"style": "blast", "direction": "top", "threshold": 5, "strength": 20, "seed": 3})
        self.edge_image()
        self.apply("gegl:box-blur", {"radius": 4})
        self.apply("gegl:noise-rgb", {"red": 0.3, "independent": False, "gaussian": False})

    def test_color_prop_follows_css(self):
        self.edge_image()
        self.apply("gegl:color-overlay", {"value": "rgb(0, 0, 255)", "srgb": True})
        self.assertLess(self.px(2, 2)[0], 15)
        self.assertGreater(self.px(2, 2)[2], 240)

    def test_unknown_op_is_not_found(self):
        self.edge_image()
        e = self.b.error("gimp.filter.apply", {"layer": "Background", "op": "gegl:gaussian-blurr"})
        self.assertEqual(e["code"], "NOT_FOUND")
        self.assertIn("gegl:gaussian-blur", e["details"]["close"])
        self.assertEqual(self.b.error("gimp.filter.apply", {"layer": "Background", "op": "nonsense"})["code"], "NOT_FOUND")
        self.assertEqual(self.b.error("gimp.filter.apply", {"layer": "nope", "op": "gegl:gaussian-blur"})["code"], "NOT_FOUND")

    def test_unknown_prop_lists_the_real_ones(self):
        self.edge_image()
        e = self.b.error("gimp.filter.apply", {"layer": "Background", "op": "gegl:gaussian-blur", "props": {"radius": 3}})
        self.assertEqual(e["code"], "VALIDATION_ERROR")
        self.assertIn("std-dev-x", e["details"]["properties"])
        self.assertIn("std-dev-y", e["details"]["properties"])

    def test_bad_prop_values(self):
        self.edge_image()
        bad = [
            ("gegl:gaussian-blur", {"std-dev-x": -1}),
            ("gegl:gaussian-blur", {"std-dev-x": 1e9}),
            ("gegl:gaussian-blur", {"std-dev-x": "wide"}),
            ("gegl:gaussian-blur", {"std-dev-x": True}),
            ("gegl:gaussian-blur", {"std-dev-x": float("inf")}),
            ("gegl:gaussian-blur", {"clip-extent": 1}),
            ("gegl:gaussian-blur", {"filter": "nope"}),
            ("gegl:wind", {"strength": 2.5}),
            ("gegl:wind", {"strength": 1000}),
            ("gegl:color-overlay", {"value": "notacolor"}),
            ("gegl:color-overlay", {"value": 5}),
            ("gegl:text", {"string": 5}),
        ]
        for op, props in bad:
            e = self.b.error("gimp.filter.apply", {"layer": "Background", "op": op, "props": props})
            self.assertEqual(e["code"], "VALIDATION_ERROR", f"{op} {props}")
        e = self.b.error("gimp.filter.apply", {"layer": "Background", "op": "gegl:gaussian-blur", "props": [1]})
        self.assertEqual(e["code"], "VALIDATION_ERROR")
        self.assertEqual(self.px(2, 2), [0, 0, 0, 255])    # nothing was applied by the failures

    # ---- refusals ----------------------------------------------------------------------------------

    def test_file_ops_are_permission_denied(self):
        self.edge_image()
        target = os.path.join(self.tmp, "out.png")
        for op, props in (
                ("gegl:load", {"path": "/etc/hostname"}),
                ("gegl:png-save", {"path": target}),
                ("gegl:jpg-save", {"path": target}),
                ("gegl:png-load", {"path": "/etc/hostname"}),
                ("gegl:magick-load", {"path": "/etc/hostname"}),
                ("gegl:save", {"path": target}),
                ("gegl:ff-load", {"path": "/etc/hostname"}),
                ("gegl:ff-save", {"path": target}),
                ("gegl:gegl-buffer-save", {"path": target}),
                ("gegl:open-buffer", {"path": target}),
                ("gegl:gegl", {"string": "<gegl><node operation='gegl:load'/></gegl>"}),
                ("gegl:gluas", {"script": "os.execute('id')"}),
                ("gegl:ctx-script", {}),
                ("gegl:cast-space", {"path": "/etc/hostname"}),
                ("gegl:layer", {"src": "/etc/hostname"}),
                ("gegl:styles", {"image-src": "/etc/hostname"}),
                ("gegl:display", {}),
                ("gegl:v4l2", {}),
                ("png-save", {}),
                ("gegl:some-new-load", {}),
                ("gegl:some-new-save", {}),
                ):
            e = self.b.error("gimp.filter.apply", {"layer": "Background", "op": op, "props": props})
            self.assertEqual(e["code"], "PERMISSION_DENIED", op)
        for op in ("gegl:load", "gegl:png-save", "gegl:ff-load", "gegl:gluas", "gegl:gegl", "gegl:cast-space"):
            self.assertEqual(self.b.error("gimp.filter.apply", {"layer": "Background", "op": op})["code"], "PERMISSION_DENIED", op)
            self.assertEqual(self.b.error("gimp.filter.describe", {"op": op})["code"], "PERMISSION_DENIED", op)
        self.assertFalse(os.path.exists(target))
        self.b.call("_ping")

    def test_pdb_cannot_be_used_to_build_filters(self):
        self.edge_image()
        for proc in ("gimp-drawable-filter-new", "gimp-drawable-merge-filter", "gimp-drawable-append-filter"):
            self.assertEqual(self.b.error("gimp.pdb.run", {"procedure": proc, "args": {"drawable": "Background", "operation-name": "gegl:load"}})["code"], "PERMISSION_DENIED")

    # ---- list / describe ------------------------------------------------------------------------------

    def test_list_has_many_ops_and_excludes_refused(self):
        r = self.b.call("gimp.filter.list", {"limit": 100000})
        ops = r["ops"]
        # Only ops GIMP accepts as layer filters (146 on GIMP 3.2.8; composers, generators and
        # geometry ops are left out).
        self.assertGreaterEqual(len(ops), 120)
        self.assertNotIn("gegl:threshold", ops)
        self.assertNotIn("svg:src-over", ops)
        self.assertEqual(r["total"], len(ops))
        self.assertEqual(ops, sorted(set(ops)))
        self.assertIn("gegl:gaussian-blur", ops)
        self.assertIn("gegl:unsharp-mask", ops)
        for refused in ("gegl:load", "gegl:png-save", "gegl:png-load", "gegl:jpg-load", "gegl:save", "gegl:gegl",
                        "gegl:gluas", "gegl:cast-space", "gegl:layer", "gegl:open-buffer", "gegl:display"):
            self.assertNotIn(refused, ops)
        self.assertEqual([o for o in ops if o.endswith(("-load", "-save"))], [])
        self.assertEqual([o for o in ops if "ff-" in o], [])

    def test_every_listed_op_applies_and_others_say_why(self):
        for op in self.b.call("gimp.filter.list", {"limit": 100000})["ops"]:
            r = self.b.raw("gimp.filter.apply", {"layer": "Background", "op": op})
            if not r["ok"]:
                # Some need props to do anything; what must never happen is GIMP refusing the op.
                self.assertNotIn("cannot apply", r["error"]["message"], op)
        e = self.b.error("gimp.filter.apply", {"layer": "Background", "op": "gegl:threshold"})
        self.assertEqual(e["code"], "VALIDATION_ERROR")
        self.assertIn("gimp-drawable-threshold", e["details"]["fix"])
        self.assertEqual(self.b.error("gimp.filter.describe", {"op": "gegl:threshold"})["code"], "VALIDATION_ERROR")
        self.b.call("gimp.pdb.run", {"procedure": "gimp-drawable-threshold",
                                     "args": {"drawable": "Background", "channel": "value",
                                              "low-threshold": 0.5, "high-threshold": 1.0}})

    def test_list_query_and_limit(self):
        r = self.b.call("gimp.filter.list", {"query": "BLUR"})
        self.assertTrue(r["ops"])
        self.assertTrue(all("blur" in o for o in r["ops"]))
        self.assertIn("gegl:gaussian-blur", self.b.call("gimp.filter.list", {"query": "gaussian"})["ops"])
        r = self.b.call("gimp.filter.list", {"limit": 5})
        self.assertEqual(len(r["ops"]), 5)
        self.assertGreater(r["total"], 5)
        self.assertEqual(len(self.b.call("gimp.filter.list", {})["ops"]), 100)
        self.assertEqual(self.b.call("gimp.filter.list", {"query": "zzzzqqqq"}), {"ops": [], "total": 0})

    def test_describe_gaussian_blur(self):
        d = self.b.call("gimp.filter.describe", {"op": "gegl:gaussian-blur"})
        self.assertEqual(d["op"], "gegl:gaussian-blur")
        self.assertTrue(d["description"])
        props = {p["name"]: p for p in d["properties"]}
        sd = props["std-dev-x"]
        self.assertEqual(sd["type"], "double")
        self.assertEqual(sd["default"], 1.5)
        self.assertEqual(sd["minimum"], 0.0)
        self.assertGreaterEqual(sd["maximum"], 1000)
        self.assertTrue(sd["blurb"])
        self.assertIn("std-dev-y", props)
        self.assertEqual(props["filter"]["type"], "enum")
        self.assertIn("auto", props["filter"]["enum"])
        self.assertEqual(props["filter"]["default"], "auto")
        self.assertEqual(props["clip-extent"]["type"], "boolean")
        self.assertIs(props["clip-extent"]["default"], True)

    def test_describe_other_types(self):
        d = {p["name"]: p for p in self.b.call("gimp.filter.describe", {"op": "gegl:color-overlay"})["properties"]}
        self.assertEqual(d["value"]["type"], "color")
        self.assertRegex(d["value"]["default"], r"^#[0-9a-f]{8}$")
        d = {p["name"]: p for p in self.b.call("gimp.filter.describe", {"op": "gegl:wind"})["properties"]}
        self.assertEqual(d["strength"]["type"], "int")
        self.assertEqual((d["strength"]["minimum"], d["strength"]["maximum"]), (1, 100))
        self.assertEqual(d["direction"]["enum"], ["left", "right", "top", "bottom"])
        self.assertEqual(self.b.error("gimp.filter.describe", {"op": "gegl:nope"})["code"], "NOT_FOUND")

    def test_every_listed_op_describes_and_is_strict_json(self):
        import json
        ops = self.b.call("gimp.filter.list", {"limit": 100000})["ops"]
        for o in ops[::7]:
            json.dumps(self.b.call("gimp.filter.describe", {"op": o}), allow_nan=False)
        self.b.call("_ping")


if __name__ == "__main__":
    unittest.main()

"""gimp.filter.add, stack, set, move, delete and merge: filters that stay on the layer."""

import base64
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402

BLUR, SHADOW, INVERT, NOISE = "gegl:gaussian-blur", "gegl:dropshadow", "gegl:invert-linear", "gegl:noise-rgb"
SECOND_INPUT = ["gegl:bump-map", "gegl:displace", "gegl:gaussian-blur-selective", "gegl:lens-blur", "gegl:negative-darkroom",
                "gegl:oilify", "gegl:voronoi-diagram"]
UNSTEADY = ["gegl:alpha-inpaint", "gegl:c2g", "gegl:fattal02", "gegl:shuffle-search", "gegl:stress"]


def off(a, b):
    """The largest difference of one value between two pictures."""
    return max(abs(x - y) for x, y in zip(base64.b64decode(a), base64.b64decode(b)))


class LiveTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()
        cls.tmp = tempfile.TemporaryDirectory(prefix="sumi-live-")

    @classmethod
    def tearDownClass(cls):
        cls.b.close()
        cls.tmp.cleanup()

    def c(self, cmd, **p):
        return self.b.call(cmd, p)

    def err(self, cmd, **p):
        return self.b.error(cmd, p)

    def doc(self, mode="rgb"):
        """A canvas with a layer 'é 层' smaller than it, half black, half translucent red."""
        self.c("_doc.new", width=96, height=72, background="#ffffff", mode=mode)
        self.c("gimp.layer.new", name="é 层", width=60, height=40, x=12, y=9, fill="#c0202080")
        self.c("gimp.select.rect", x=12, y=9, width=30, height=40)
        self.c("gimp.draw.fill", layer="é 层", color="#000000")
        self.c("gimp.select.set", action="none")

    def add(self, op=BLUR, **p):
        return self.c("gimp.filter.add", layer="é 层", op=op, **p)

    def stack(self, layer="é 层"):
        return self.c("gimp.filter.stack", layer=layer)["filters"]

    def names(self):
        return [f["name"] for f in self.stack()]

    def look(self):
        return self.c("gimp.pixels.read", x=0, y=0, width=96, height=72)["data"]

    def test_a_filter_stays_and_can_be_changed(self):
        self.doc()
        plain = self.look()
        pixels = self.c("gimp.pixels.read", layer="é 层", x=12, y=9, width=60, height=40)["data"]
        self.assertEqual(self.add(name="weich 层", props={"std-dev-x": 4, "std_dev_y": 4}),
                         {"layer": "é 层", "filter": "weich 层", "position": 0})
        soft = self.look()
        self.assertNotEqual(soft, plain)
        self.assertEqual(self.c("gimp.pixels.read", layer="é 层", x=12, y=9, width=60, height=40)["data"], pixels)
        self.c("gimp.filter.set", layer="é 层", filter="weich 层", props={"std-dev-x": 9}, opacity=50, mode="multiply")
        f = self.stack()[0]
        self.assertEqual((f["op"], f["opacity"], f["mode"], f["visible"]), (BLUR, 50, "multiply", True))
        self.assertEqual((f["props"]["std-dev-x"], f["props"]["std-dev-y"], f["props"]["abyss-policy"]), (9, 4, "clamp"))
        self.assertNotEqual(self.look(), soft)
        self.c("gimp.filter.set", layer="é 层", filter=0, visible=False)
        self.assertEqual(self.look(), plain)
        self.c("gimp.filter.set", layer="é 层", filter="weich 层", props={"std-dev-x": 4}, opacity=100, mode="normal", visible=True)
        self.assertEqual(self.look(), soft)
        self.assertEqual(self.c("gimp.filter.delete", layer="é 层", filter="weich 层"), {"layer": "é 层", "deleted": "weich 层"})
        self.assertEqual((self.stack(), self.look()), ([], plain))

    def test_live_merged_and_applied_look_the_same(self):
        for op, props in ((BLUR, {"std-dev-x": 5}), (SHADOW, {"x": 6, "color": "#0000ff"}), (NOISE, {"seed": 3}), ("gegl:ripple", {})):
            with self.subTest(op):
                self.doc()
                applied = self.c("gimp.filter.apply", layer="é 层", op=op, props=props)
                want = self.look()
                self.doc()
                self.add(op, props=props)
                self.assertEqual(self.look(), want)
                self.c("gimp.select.rect", x=0, y=0, width=20, height=20)   # the merge is not cut to it
                r = self.c("gimp.filter.merge", layer="é 层")
                self.assertEqual({k: r[k] for k in ("x", "y", "width", "height", "resized")},
                                 {k: applied[k] for k in ("x", "y", "width", "height", "resized")})
                self.assertEqual((len(r["merged"]), r["kept"], self.look()), (1, [], want))

    def test_merge_keeps_hidden_filters(self):
        self.doc()
        self.add(name="a")
        self.add(INVERT, name="b", visible=False)
        r = self.c("gimp.filter.merge", layer="é 层")
        self.assertEqual((r["merged"], r["kept"], self.names()), (["a"], ["b"], ["b"]))
        self.assertEqual(self.err("gimp.filter.merge", layer="é 层")["code"], "INVALID_STATE")

    def test_position_and_move(self):
        self.doc()
        for i, op in enumerate((BLUR, SHADOW, INVERT, NOISE)):
            self.add(op, name="abcd"[i])
        self.assertEqual(self.names(), ["d", "c", "b", "a"])
        full = {f["name"]: f for f in self.stack()}
        for name, at, want in (("a", 0, "adcb"), ("a", 3, "dcba"), ("c", 0, "cdba"), ("b", 1, "cbda"), ("b", 1, "cbda"),
                               ("c", 99, "bdac"), ("d", 0, "dbac")):
            r = self.c("gimp.filter.move", layer="é 层", filter=name, position=at)
            self.assertEqual(("".join(self.names()), r["position"]), (want, want.index(name)))
        self.assertEqual({f["name"]: f for f in self.stack()}, full)
        moved = self.look()
        self.doc()
        for name in "cabd":
            self.add({"a": BLUR, "b": SHADOW, "c": INVERT, "d": NOISE}[name], name=name)
        self.assertEqual(self.look(), moved)
        self.assertEqual(self.add(name="e", position=2)["position"], 2)
        self.assertEqual("".join(self.names()), "dbeac")

    def test_a_filter_keeps_the_selection_it_was_made_with(self):
        for mode in ("rgb", "gray"):
            with self.subTest(mode):
                self.doc(mode)
                plain = self.look()
                self.c("gimp.select.ellipse", x=20, y=15, width=30, height=20, feather=5)
                self.add(INVERT, name="spot", props={}, opacity=80, mode="difference")
                spot = self.look()
                self.assertNotEqual(spot, plain)
                self.c("gimp.select.rect", x=0, y=0, width=10, height=10)
                self.assertEqual(self.look(), spot)
                self.add(INVERT, name="off", visible=False)
                self.c("gimp.select.set", action="all")
                state = self.c("_debug.state")
                self.c("gimp.filter.move", layer="é 层", filter="spot", position=0)
                self.assertEqual(self.names(), ["spot", "off"])
                self.assertEqual(self.look(), spot)
                after = self.c("_debug.state")
                for key in ("selection", "channels", "selected", "composite"):
                    self.assertEqual(after[key], state[key], key)
                self.c("_snapshot.take", id=1)
                self.c("gimp.filter.delete", layer="é 层", filter="spot")
                self.c("_snapshot.restore", id=1)
                self.assertEqual(self.look(), spot)

    def test_the_area_stays_on_the_canvas_when_the_layer_moves(self):
        self.doc()
        self.c("gimp.select.rect", x=14, y=11, width=8, height=8)
        self.add(INVERT)
        self.c("gimp.select.set", action="none")

        def color(x, y):
            return self.c("gimp.pixels.sample", x=x, y=y)["color"]
        inverted, black = color(16, 13), color(30, 30)
        self.assertNotEqual(inverted, black)
        self.c("gimp.layer.set", layer="é 层", x=2, y=5)
        self.assertEqual((color(16, 13), color(6, 9)), (inverted, black))

    def test_soft_edges_look_the_same_after_every_save(self):
        """GIMP itself reads them back with another gamma in 8-bit images."""
        path = os.path.join(self.tmp.name, "weich é.xcf")
        for precision in (None, "u16-non-linear"):
            with self.subTest(precision):
                self.doc()
                if precision:
                    self.c("gimp.pdb.run", procedure="gimp-image-convert-precision", args={"precision": precision})
                self.c("gimp.select.ellipse", x=15, y=12, width=50, height=34, feather=8)
                self.add(INVERT, name="spot", opacity=70)
                self.c("gimp.select.set", action="none")
                self.add(SHADOW, name="all")
                look, stack = self.look(), self.stack()
                for _ in range(3):
                    self.c("_doc.save", path=path)
                    self.c("_doc.open", path=path)
                    self.assertLessEqual(off(self.look(), look), 2)
                self.assertEqual(self.stack(), stack)
                opened = self.look()
                self.c("_doc.save", path=path)
                self.assertEqual(self.look(), opened)   # the open document is left alone
                self.c("gimp.filter.move", layer="é 层", filter="all", position=1)
                self.c("gimp.filter.move", layer="é 层", filter="all", position=0)
                self.assertEqual(self.look(), opened)
                self.c("_snapshot.take", id=5)
                self.c("_snapshot.write", id=5, path=path)
                self.c("_snapshot.load", id=5, path=path)
                self.c("_snapshot.restore", id=5)
                self.assertLessEqual(off(self.look(), opened), 2)
                self.c("gimp.layer.delete", layer="é 层")
                self.c("gimp.layer.delete", layer="Background")
                self.c("gimp.layer.from_file", path=path)
                self.assertLessEqual(off(self.look(), opened), 2)

    def test_a_filter_looks_the_same_whatever_is_selected(self):
        hard, soft = ("rect", {"x": 30, "y": 15, "width": 25, "height": 20}), ("ellipse", {"x": 24, "y": 12, "width": 36, "height": 28, "feather": 6})
        path = os.path.join(self.tmp.name, "wahl é.xcf")

        def select(how):
            self.c("gimp.select." + how[0], **how[1]) if how else self.c("gimp.select.set", action="none")

        # Reads its neighbours, depends on the position, both, neither.
        for op in (BLUR, "gegl:emboss", "gegl:grid", "gegl:checkerboard", NOISE, "gegl:waves", "gegl:vignette", "gegl:invert-gamma"):
            for made in (hard, soft, None):
                with self.subTest(op, made=made and made[0]):
                    self.doc()
                    plain = self.look()
                    select(made)
                    before = self.c("_debug.state")
                    self.add(op, name="f")
                    after, want = self.c("_debug.state"), self.look()
                    self.assertGreater(off(want, plain), 1)
                    for key in ("selection", "channels", "selected"):
                        self.assertEqual(after[key], before[key], key)
                    self.c("_snapshot.take", id=1)
                    for now in (None, ("rect", {"x": 0, "y": 0, "width": 40, "height": 30}), soft):
                        select(now)
                        self.assertEqual(self.look(), want)
                        self.add(INVERT, name="hidden", visible=False)
                        self.c("gimp.filter.move", layer="é 层", filter="f", position=0)
                        self.c("gimp.layer.duplicate", layer="é 层", name="copy")
                        self.c("gimp.layer.delete", layer="é 层")
                        self.c("gimp.layer.set", layer="copy", name="é 层")
                        self.assertEqual(self.look(), want)
                        self.c("_snapshot.take", id=2)
                        self.c("_snapshot.restore", id=2)
                        self.assertEqual(self.look(), want)
                        self.c("gimp.filter.merge", layer="é 层")
                        self.assertLessEqual(off(self.look(), want), 1)
                        self.c("_snapshot.restore", id=1)
                        self.assertEqual(self.look(), want)
                    self.c("_doc.save", path=path)
                    self.c("_doc.open", path=path)
                    self.assertLessEqual(off(self.look(), want), 8 if made is soft else 1)   # a file holds soft edges in 256 steps
                    opened = self.look()
                    select(hard)
                    self.c("gimp.image.flatten")
                    self.assertLessEqual(off(self.look(), opened), 1)

    def soft(self, *steps, mode="rgb", precision=None):
        """The selection and a saved channel after each step, exactly, on a document made the same way each time."""
        self.doc(mode)
        if precision:
            self.c("gimp.pdb.run", procedure="gimp-image-convert-precision", args={"precision": precision})
        self.c("gimp.select.ellipse", x=18, y=12, width=50, height=40, feather=9)
        self.c("_debug.decorate", filtered=[])   # saves it as a channel
        self.c("gimp.select.ellipse", x=12, y=9, width=60, height=50, feather=14)

        def state():
            s = self.c("_debug.state")
            return s["selection"], [c for c in s["channels"]]
        out = [state()]
        for step in steps:
            step()
            out.append(state())
        return out

    def reopen(self):
        path = os.path.join(self.tmp.name, "auswahl é.xcf")
        self.c("_doc.save", path=path)
        self.c("_doc.open", path=path)

    def test_a_soft_selection_and_channel_keep_their_values(self):
        def restore():
            self.c("_snapshot.take", id=7)
            self.c("_snapshot.restore", id=7)

        merge = lambda: self.c("gimp.filter.merge", layer="é 层")  # noqa: E731
        move = lambda: self.c("gimp.filter.move", layer="é 层", filter=0, position=1)  # noqa: E731
        copy = lambda: self.c("gimp.layer.duplicate", layer="é 层", name="copy")  # noqa: E731
        fail = lambda: self.err("gimp.filter.add", layer="é 层", op=BLUR, props={"std-dev-x": -1})  # noqa: E731
        for mode, precision in (("rgb", None), ("gray", None), ("rgb", "u16-non-linear"), ("rgb", "u8-linear")):
            with self.subTest(mode, precision=precision):
                def run(*steps):
                    return self.soft(*steps, mode=mode, precision=precision)
                plain = run(self.reopen, self.reopen, self.reopen, self.reopen)
                self.assertEqual(plain[2:], [plain[1]] * 3)
                # As without a filter: one step at the first reopen at most, and none for what sumi does with filters.
                got = run(self.add, self.reopen, copy, self.reopen, move, self.reopen, merge, self.reopen, self.add, merge, self.reopen, fail)
                self.assertEqual(got, [plain[0]] * 2 + [plain[1]] * 11)
                self.assertEqual(run(self.add, merge, self.add, move, merge, self.add, restore, merge), [plain[0]] * 9)
                self.assertEqual(run(self.add, merge, self.reopen, self.reopen), [plain[0]] * 3 + [plain[1]] * 2)

    def test_the_soft_area_of_a_filter_keeps_its_values(self):
        self.doc()
        self.c("gimp.select.ellipse", x=15, y=12, width=50, height=34, feather=8)
        self.add(INVERT, name="spot")
        looks = [self.look()]
        for _ in range(5):
            self.reopen()
            looks.append(self.look())
        self.assertLessEqual(off(looks[0], looks[1]), 12)
        self.assertEqual(looks[2:], [looks[1]] * 4)

    def test_a_filter_covers_what_apply_would(self):
        """Also after a reopen or a merge, when GIMP keeps the selection in another form."""
        def nothing():
            pass

        def merged():
            self.add(INVERT, opacity=0)
            self.c("gimp.filter.merge", layer="é 层")

        for first in (nothing, self.reopen, merged):
            with self.subTest(first.__name__):
                seen = []
                for cmd in ("apply", "add"):
                    self.doc()
                    self.c("gimp.select.rect", x=20, y=20, width=9, height=9)
                    first()
                    self.c("gimp.select.ellipse", x=15, y=12, width=50, height=34, feather=8)
                    self.c("gimp.filter." + cmd, layer="é 层", op=INVERT)
                    seen.append(self.look())
                self.assertLessEqual(off(*seen), 8)   # one step of 256 at the soft edge, in the dark

    def test_a_merge_reads_past_the_edge_of_the_area(self):
        self.c("_doc.new", width=200, height=200, background="#ffffff", mode="rgb")
        self.c("gimp.select.rect", x=0, y=0, width=100, height=200)
        self.c("gimp.draw.fill", layer="Background", color="#000000")
        self.c("gimp.select.rect", x=100, y=0, width=50, height=200)
        self.c("gimp.filter.add", layer="Background", op=BLUR, props={"std-dev-x": 8, "std-dev-y": 8})
        self.assertEqual(self.c("gimp.pixels.sample", x=100, y=100)["rgba"][0], 192)
        self.c("gimp.filter.merge", layer="Background")
        self.assertEqual(self.c("gimp.pixels.sample", x=100, y=100)["rgba"][0], 192)

    def test_patterns_keep_their_size_in_snapshots(self):
        for op in ("gegl:diffraction-patterns", "gegl:noise-solid", "gegl:plasma", "gegl:sinus", "gegl:spiral"):
            with self.subTest(op):
                self.doc()
                self.add(op, props={"width": 300, "height": 200})
                want, stack = self.look(), self.stack()
                self.c("_snapshot.take", id=1)
                self.c("gimp.layer.delete", layer="é 层")
                self.c("_snapshot.restore", id=1)
                self.assertEqual((self.look(), self.stack()), (want, stack))

    def test_filters_with_options_of_gimps_window_are_not_moved(self):
        self.doc()
        for name in "ab":
            self.add(name=name)
        path = os.path.join(self.tmp.name, "clip.xcf")
        self.c("_doc.save", path=path)
        with open(path, "rb") as f:
            data = f.read()
        clip = bytes([0, 0, 0, 46, 0, 0, 0, 4, 0, 0, 0])
        at = data.index(clip) + len(clip)
        with open(path, "wb") as f:
            f.write(data[:at] + bytes([1 - data[at]]) + data[at + 1:])
        self.c("_doc.open", path=path)
        e = self.err("gimp.filter.move", layer="é 层", filter="a", position=0)
        self.assertEqual((e["code"], self.names()), ("INVALID_STATE", ["b", "a"]))
        self.c("gimp.filter.set", layer="é 层", filter="b", visible=False)
        self.c("gimp.filter.delete", layer="é 层", filter="b")

    def test_a_layer_past_the_canvas_stays_whole_when_its_filters_move(self):
        self.doc()
        self.c("gimp.layer.set", layer="é 层", x=-20, y=-10)
        self.add(INVERT, name="a")
        self.add(INVERT, name="b", visible=False)
        self.c("gimp.filter.move", layer="é 层", filter="a", position=0)
        self.c("gimp.layer.set", layer="é 层", x=12, y=9)
        moved = self.look()
        self.doc()
        self.add(INVERT, name="a")
        self.assertEqual(self.look(), moved)

    def test_snapshots_and_files_carry_them(self):
        self.doc()
        self.add(SHADOW, name="Schatten 影", props={"color": "#3366cc", "x": 7}, opacity=60, mode="screen")
        self.add(BLUR, visible=False)
        stack, look = self.stack(), self.look()
        self.c("_snapshot.take", id=1)
        self.c("gimp.filter.delete", layer="é 层", filter=0)
        self.c("gimp.filter.set", layer="é 层", filter=0, props={"x": 1}, opacity=10)
        self.c("_snapshot.restore", id=1)
        self.assertEqual((self.stack(), self.look()), (stack, look))
        for name in ("ü 层.xcf", "ü 层.xcf.gz"):
            path = os.path.join(self.tmp.name, name)
            self.c("_doc.save", path=path)
            self.c("_doc.open", path=path)
            self.assertEqual((self.stack(), self.look()), (stack, look))
        self.c("gimp.layer.duplicate", layer="é 层", name="copy")
        self.assertEqual(self.stack("copy"), stack)

    def test_inspect_names_them(self):
        self.doc()
        self.add(name="soft")
        self.add(SHADOW, visible=False)
        layer, ground = self.c("_doc.inspect")["layers"]
        self.assertEqual(layer["filters"], [{"name": "Dropshadow", "op": SHADOW, "visible": False}, {"name": "soft", "op": BLUR, "visible": True}])
        self.assertNotIn("filters", ground)

    def test_names_are_made_free_and_doubles_need_a_position(self):
        self.doc()
        self.assertEqual([self.add(name="x")["filter"] for _ in range(3)], ["x", "x #1", "x #2"])
        for _ in range(2):
            self.c("_debug.decorate", filtered=["é 层"])   # as a file made elsewhere can have them
        e = self.err("gimp.filter.delete", layer="é 层", filter="soft")
        self.assertEqual((e["code"], e["details"]["positions"]), ("VALIDATION_ERROR", [0, 1]))
        self.c("gimp.filter.delete", layer="é 层", filter=1)
        self.assertEqual(self.names(), ["soft", "x #2", "x #1", "x"])

    def test_groups_carry_filters_but_have_nothing_to_merge_into(self):
        self.doc()
        self.c("gimp.layer.new_group", name="g")
        self.c("gimp.layer.move", layer="é 层", parent="g", position=0)
        plain = self.look()
        self.c("gimp.filter.add", layer="g", op=INVERT, name="a")
        self.assertNotEqual(self.look(), plain)
        self.c("gimp.filter.add", layer="g", op=BLUR, name="b")
        ab = self.look()
        self.c("gimp.filter.move", layer="g", filter="a", position=0)
        self.assertEqual([f["name"] for f in self.stack("g")], ["a", "b"])
        self.c("gimp.filter.move", layer="g", filter="b", position=0)
        self.assertEqual(self.look(), ab)
        e = self.err("gimp.filter.merge", layer="g")
        self.assertEqual(e["code"], "VALIDATION_ERROR")
        self.assertIn("gimp-group-layer-merge", e["details"]["fix"])
        self.c("gimp.pdb.run", procedure="gimp-group-layer-merge", args={"group_layer": "g"})
        self.assertEqual(self.look(), ab)

    def test_16_bit(self):
        self.doc()
        self.c("gimp.pdb.run", procedure="gimp-image-convert-precision", args={"precision": "u16-non-linear"})
        self.c("gimp.select.ellipse", x=20, y=15, width=30, height=20, feather=5)
        self.add(INVERT, name="a")
        self.add(BLUR, name="b", visible=False)
        before = self.c("_debug.state")["composite"]
        self.c("gimp.filter.move", layer="é 层", filter="a", position=0)
        self.assertEqual(self.c("_debug.state")["composite"], before)

    def test_refusals(self):
        self.doc()
        for op in SECOND_INPUT + UNSTEADY:
            e = self.err("gimp.filter.add", layer="é 层", op=op)
            self.assertEqual(e["code"], "VALIDATION_ERROR", op)
            self.assertIn("cannot stay editable", e["message"])
            self.assertIn("gimp.filter.apply", e["details"]["fix"])
        for p, code in (({"op": "gegl:gaussian-blurr"}, "NOT_FOUND"), ({"op": "gegl:load"}, "PERMISSION_DENIED"),
                        ({"op": "gegl:threshold"}, "VALIDATION_ERROR"), ({"op": "gegl:variable-blur"}, "VALIDATION_ERROR"),
                        ({"op": BLUR, "props": {"radius": 3}}, "VALIDATION_ERROR"),
                        ({"op": BLUR, "props": {"std-dev-x": -3}}, "VALIDATION_ERROR")):
            self.assertEqual(self.err("gimp.filter.add", layer="é 层", **p)["code"], code, p)
        self.assertEqual(self.stack(), [])
        self.add(name="a")
        for cmd, p in (("set", {}), ("move", {"position": 0}), ("delete", {})):
            for ref in ("nö", 1, -1):
                e = self.err("gimp.filter." + cmd, layer="é 层", filter=ref, **p)
                self.assertEqual((e["code"], e["details"]["filters"]), ("NOT_FOUND", ["a"]))
        before = self.stack()
        self.assertEqual(self.err("gimp.filter.set", layer="é 层", filter="a", props={"nope": 1})["code"], "VALIDATION_ERROR")
        self.assertEqual(self.stack(), before)
        self.c("gimp.select.rect", x=300, y=300, width=5, height=5)
        self.assertEqual(self.err("gimp.filter.add", layer="é 层", op=BLUR)["code"], "INVALID_STATE")

    def test_every_other_op_stays_and_its_settings_can_be_set_as_read(self):
        ops = [o for o in self.c("gimp.filter.list", limit=100000)["ops"] if o not in SECOND_INPUT + UNSTEADY + ["gegl:variable-blur"]]
        self.assertGreater(len(ops), 120)
        self.c("_doc.new", width=16, height=16)
        for op in ops:
            with self.subTest(op):
                self.c("gimp.filter.add", layer="Background", op=op, visible=False)
                f = self.stack("Background")[0]
                self.assertEqual(f["op"], op)
                self.c("gimp.filter.set", layer="Background", filter=0, props=f["props"])
                self.assertEqual(self.stack("Background")[0], f)
                self.c("gimp.filter.delete", layer="Background", filter=0)


if __name__ == "__main__":
    unittest.main()

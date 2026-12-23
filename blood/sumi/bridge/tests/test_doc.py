"""_doc.open/save/export/preview/inspect."""
import os
import struct
import sys
import tempfile
import time
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402
from testutil_e import write_ora, write_png  # noqa: E402


def two_tone(x, y):
    return (255, 0, 0, 255) if x < 20 else (0, 0, 255, 255)


def marker(x, y):
    return (255, 255, 0, 255) if (x, y) == (3, 2) else (10, 20, 30, 255)


def alpha_img(x, y):
    return (200, 50, 50, 0) if x < 10 else (200, 50, 50, 255)


def png_size(path):
    with open(path, "rb") as f:
        d = f.read(24)
    return struct.unpack(">II", d[16:24])


class DocTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()
        cls.tmp = tempfile.mkdtemp(prefix="sumi-wpe-")

    @classmethod
    def tearDownClass(cls):
        cls.b.close()
        import shutil
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def p(self, name):
        return os.path.join(self.tmp, name)

    def px(self, x, y, layer=None):
        a = {"x": x, "y": y}
        if layer:
            a["layer"] = layer
        return self.b.call("_debug.pixel", a)["rgba"]

    def open_png(self, name="in.png", w=40, h=30, fn=two_tone):
        path = self.p(name)
        write_png(path, w, h, fn)
        return self.b.call("_doc.open", {"path": path})

    def test_open_formats(self):
        b = self.b
        info = self.open_png()
        self.assertEqual((info["width"], info["height"], info["format"], info["items"]),
                         (40.0, 30.0, "png", 1))
        self.assertEqual(info["path"], self.p("in.png"))
        self.assertEqual(self.px(0, 0)[:3], [255, 0, 0])
        for fmt in ("jpg", "webp", "tif"):
            out = self.p("conv." + fmt)
            b.call("_doc.export", {"path": out, "format": fmt, "options": {}})
            info = b.call("_doc.open", {"path": out})
            self.assertEqual((info["width"], info["height"], info["format"]), (40.0, 30.0, fmt))
        self.open_png()
        b.call("_doc.save", {"path": self.p("a.xcf")})
        info = b.call("_doc.open", {"path": self.p("a.xcf")})
        self.assertEqual((info["format"], info["items"]), ("xcf", 1))

    def test_open_multilayer(self):
        ora = self.p("ml.ora")
        write_ora(ora, 20, 10, [("top", lambda x, y: (255, 0, 0, 255)),
                                ("mid", lambda x, y: (0, 255, 0, 255)),
                                ("bottom", lambda x, y: (0, 0, 255, 255))])
        self.b.call("_doc.open", {"path": ora})
        self.b.call("_doc.save", {"path": self.p("ml.xcf")})
        info = self.b.call("_doc.open", {"path": self.p("ml.xcf")})
        self.assertEqual(info["items"], 3)
        names = [l["name"] for l in self.b.call("_debug.layers")["layers"]]
        self.assertEqual(names, ["top", "mid", "bottom"])

    def test_strict_refuses_partial_files_and_keeps_the_document(self):
        self.b.call("_doc.new", {"width": 120, "height": 90, "background": "white"})
        self.b.call("gimp.filter.apply", {"layer": "Background", "op": "gegl:noise-rgb"})
        whole = {}
        for fmt in ("jpg", "png", "gif", "bmp"):
            whole[fmt] = f"{self.b.tmp}/whole.{fmt}"
            self.b.call("_doc.export", {"path": whole[fmt], "format": fmt, "overwrite": True})
        self.b.call("_doc.new", {"width": 7, "height": 5})
        for fmt, path in whole.items():
            with open(path, "rb") as f:
                data = f.read()
            cut = f"{self.b.tmp}/cut.{fmt}"
            with open(cut, "wb") as f:
                f.write(data[:len(data) * 3 // 5])
            with self.subTest(fmt=fmt):
                e = self.b.error("_doc.open", {"path": cut, "strict": True})
                if fmt != "png":   # GIMP itself refuses a cut PNG
                    self.assertEqual(e["code"], "VALIDATION_ERROR")
                    self.assertEqual(e["details"]["warning"], "truncated_file")
                    self.assertEqual(self.b.call("_doc.info")["width"], 7)
                    self.assertEqual([w["code"] for w in self.b.call("_doc.open", {"path": cut})["warnings"]],
                                     ["truncated_file"])
                    self.b.call("_doc.new", {"width": 7, "height": 5})
        for fmt, path in whole.items():
            with self.subTest(whole=fmt):
                self.assertEqual(self.b.call("_doc.open", {"path": path, "strict": True})["warnings"], [])

    def test_open_errors(self):
        self.assertEqual(self.b.error("_doc.open", {"path": self.p("missing.png")})["code"], "NOT_FOUND")
        bad = self.p("bad.png")
        with open(bad, "w") as f:
            f.write("this is not an image")
        self.assertEqual(self.b.error("_doc.open", {"path": bad})["code"], "VALIDATION_ERROR")

    def test_save_roundtrip(self):
        b = self.b
        self.open_png("rt.png", 30, 20, marker)
        pts = [(0, 0), (3, 2), (10, 10), (29, 19), (15, 5)]
        before = (b.call("_debug.layers")["layers"], [self.px(*q) for q in pts])
        for ext in ("xcf", "xcf.gz"):
            path = self.p("rt." + ext)
            r = b.call("_doc.save", {"path": path})
            self.assertEqual(r["path"], path)
            self.assertGreater(r["bytes"], 0)
            self.assertEqual(b.call("_doc.info")["path"], path)
            info = b.call("_doc.open", {"path": path})
            self.assertEqual(info["format"], ext)
            after = (b.call("_debug.layers")["layers"], [self.px(*q) for q in pts])
            self.assertEqual(before[0], after[0])
            self.assertEqual(before[1], after[1])
        self.assertEqual(self.px(3, 2), [255, 255, 0, 255])
        self.assertEqual(b.error("_doc.save", {"path": self.p("no.png")})["code"], "VALIDATION_ERROR")

    def test_export(self):
        b = self.b
        # noisy image so jpeg quality matters
        self.open_png("noise.png", 64, 64, lambda x, y: ((x * 37 + y * 11) % 256, (x * 5 + y * 91) % 256, (x * y) % 256, 255))
        sizes = {}
        for q in (30, 95):
            r = b.call("_doc.export", {"path": self.p(f"q{q}.jpg"), "format": "jpg", "options": {"quality": q}})
            sizes[q] = r["bytes"]
            self.assertEqual((r["width"], r["height"]), (64, 64))
        self.assertLess(sizes[30], sizes[95])
        layers = b.call("_debug.layers")
        for fmt in ("png", "webp", "tif", "bmp", "gif", "jpg"):
            out = self.p("e." + fmt)
            r = b.call("_doc.export", {"path": out, "format": fmt})
            self.assertTrue(os.path.getsize(out) > 0 and r["bytes"] == os.path.getsize(out), fmt)
        self.assertEqual(b.call("_debug.layers"), layers)
        self.assertEqual(b.call("_doc.info")["path"], self.p("noise.png"))
        # alpha handling
        self.open_png("al.png", 20, 10, alpha_img)
        b.call("_doc.export", {"path": self.p("al_out.png"), "format": "png"})
        b.call("_doc.export", {"path": self.p("al_out.jpg"), "format": "jpg"})
        b.call("_doc.open", {"path": self.p("al_out.png")})
        self.assertEqual(self.px(2, 2)[3], 0)
        self.assertEqual(self.px(15, 2)[3], 255)
        b.call("_doc.open", {"path": self.p("al_out.jpg")})
        r, g, bl, a = self.px(2, 2)
        self.assertTrue(min(r, g, bl) >= 250 and a == 255, (r, g, bl, a))
        self.assertEqual(b.error("_doc.export", {"path": self.p("x.pdf"), "format": "pdf"})["code"], "VALIDATION_ERROR")

    def test_preview(self):
        b = self.b
        self.open_png("big.png", 1024, 768, lambda x, y: (255, 0, 0, 255) if x < 512 else (0, 0, 255, 255))
        layers = b.call("_debug.layers")
        b.call("_doc.preview", {"path": self.p("warm.png"), "max_size": 512})
        t = time.perf_counter()
        r = b.call("_doc.preview", {"path": self.p("p512.png"), "max_size": 512})
        dt = (time.perf_counter() - t) * 1000
        print(f"\npreview 512 of 1024x768: {dt:.1f} ms")
        self.assertEqual((r["width"], r["height"]), (512, 384))
        self.assertEqual(png_size(r["path"]), (512, 384))
        self.assertLess(dt, 60)
        r = b.call("_doc.preview", {"path": self.p("p2048.png"), "max_size": 2048})
        self.assertEqual((r["width"], r["height"]), (1024, 768))
        self.assertEqual(png_size(r["path"]), (1024, 768))
        # region crops: right half is blue
        r = b.call("_doc.preview", {"path": self.p("reg.png"), "max_size": 256,
                                    "region": {"x": 512, "y": 0, "width": 512, "height": 768}})
        self.assertEqual((r["width"], r["height"]), (171, 256))
        b.call("_doc.open", {"path": self.p("reg.png")})
        self.assertEqual(self.px(5, 5)[:3], [0, 0, 255])
        self.assertEqual(self.px(165, 250)[:3], [0, 0, 255])
        b.call("_doc.open", {"path": self.p("big.png")})
        self.assertEqual(b.call("_debug.layers"), layers)
        # 4000x3000 -> 1024x768
        self.open_png("huge.png", 4000, 3000, lambda x, y: (1, 2, 3, 255))
        r = b.call("_doc.preview", {"path": self.p("huge_p.png"), "max_size": 1024})
        self.assertEqual((r["width"], r["height"]), (1024, 768))
        # background under alpha
        self.open_png("al2.png", 20, 10, alpha_img)
        b.call("_doc.preview", {"path": self.p("bg.png"), "max_size": 64, "background": "#00ff00"})
        b.call("_doc.preview", {"path": self.p("nobg.png"), "max_size": 64})
        b.call("_doc.open", {"path": self.p("bg.png")})
        self.assertEqual(self.px(2, 2), [0, 255, 0, 255])
        b.call("_doc.open", {"path": self.p("nobg.png")})
        self.assertEqual(self.px(2, 2)[3], 0)
        b.call("_doc.open", {"path": self.p("al2.png")})
        self.assertEqual(b.call("_doc.info")["path"], self.p("al2.png"))

    def test_inspect(self):
        b = self.b
        ora = self.p("tree.ora")
        flat = lambda c: (lambda x, y: c)  # noqa: E731
        write_ora(ora, 30, 20, [
            ("group", "outer", [
                ("group", "inner", [("deep", flat((1, 2, 3, 255)))]),
                ("mid", flat((9, 9, 9, 255))),
            ]),
            ("bg", flat((255, 255, 255, 255))),
        ])
        b.call("_doc.open", {"path": ora})
        r = b.call("_doc.inspect", {})
        self.assertEqual((r["width"], r["height"], r["base_type"]), (30, 20, "rgb"))
        top = {l["name"]: l for l in r["layers"]}
        self.assertEqual(top["outer"]["kind"], "group")
        kids = {l["name"]: l for l in top["outer"]["children"]}
        self.assertEqual(kids["inner"]["kind"], "group")
        self.assertEqual(kids["inner"]["children"][0]["name"], "deep")
        self.assertEqual(top["bg"]["kind"], "layer")
        self.assertEqual(r["selection"], {"empty": True, "bounds": None})
        self.assertEqual((r["paths"], r["channels"]), ([], []))
        shallow = b.call("_doc.inspect", {"depth": 1})
        self.assertNotIn("children", shallow["layers"][0])
        two = b.call("_doc.inspect", {"depth": 2})
        o = [l for l in two["layers"] if l["name"] == "outer"][0]
        self.assertNotIn("children", [c for c in o["children"] if c["name"] == "inner"][0])
        sub = b.call("_doc.inspect", {"root": "outer"})
        self.assertEqual({l["name"] for l in sub["layers"]}, {"inner", "mid"})
        self.assertEqual(b.error("_doc.inspect", {"root": "nope"})["code"], "NOT_FOUND")
        self.assertEqual(b.error("_doc.inspect", {"root": "bg"})["code"], "VALIDATION_ERROR")

    def test_inspect_extras(self):
        ops = set(self.b.hello["ops"])
        need = {"gimp.text.new", "gimp.select.rect", "gimp.path.new"}
        if not need <= ops:
            self.skipTest("text/select/path ops not merged yet")
        b = self.b
        b.call("_doc.new", {"width": 100, "height": 60})
        b.call("gimp.text.new", {"text": "Hello", "x": 5, "y": 5, "size": 20, "name": "t"})
        b.call("gimp.select.rect", {"x": 10, "y": 10, "width": 30, "height": 20})
        b.call("gimp.path.new", {"name": "pp", "d": "M 10 10 L 90 10 L 50 50 Z"})
        r = b.call("_doc.inspect", {})
        t = [l for l in r["layers"] if l["name"] == "t"][0]
        self.assertEqual((t["kind"], t["text"]), ("text", "Hello"))
        self.assertEqual(r["selection"], {"empty": False, "bounds": [10, 10, 40, 30]})
        self.assertEqual(r["paths"], ["pp"])


if __name__ == "__main__":
    unittest.main()

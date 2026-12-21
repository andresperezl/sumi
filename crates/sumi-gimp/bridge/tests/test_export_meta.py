"""doc.export keeps the colour profile, writes metadata on request and makes animations."""

import os
import shutil
import struct
import subprocess
import sys
import time
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402

ADOBE = "Compatible with Adobe RGB (1998)"


def gif_frames(path):
    """[delay_ms, ...] of each frame, and whether it loops."""
    with open(path, "rb") as f:
        b = f.read()
    i = 13 + (3 << ((b[10] & 7) + 1) if b[10] & 0x80 else 0)
    delays, delay, loops = [], 0, b"NETSCAPE2.0" in b

    def skip(i):
        while b[i]:
            i += b[i] + 1
        return i + 1

    while b[i] != 0x3B:
        if b[i] == 0x21:
            if b[i + 1] == 0xF9:
                delay = struct.unpack("<H", b[i + 4:i + 6])[0] * 10
            i = skip(i + 2)
        else:
            flags = b[i + 9]
            i = skip(i + 10 + (3 << ((flags & 7) + 1) if flags & 0x80 else 0) + 1)
            delays.append(delay)
    return delays, loops


def webp_frames(path):
    with open(path, "rb") as f:
        b = f.read()
    i, delays, loops = 12, [], None
    while i + 8 <= len(b):
        tag, n = b[i:i + 4], struct.unpack("<I", b[i + 4:i + 8])[0]
        if tag == b"ANIM":
            loops = struct.unpack("<H", b[i + 12:i + 14])[0] == 0
        if tag == b"ANMF":
            delays.append(int.from_bytes(b[i + 20:i + 23], "little"))
        i += 8 + n + (n & 1)
    return delays, loops


def exiv2(*args):
    return subprocess.run(["exiv2", *args], capture_output=True, text=True).stdout


class ExportMetaTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()

    @classmethod
    def tearDownClass(cls):
        cls.b.close()

    def p(self, name):
        return os.path.join(self.b.tmp, name)

    def export(self, name, **options):
        self.b.call("_doc.export", {"path": self.p(name), "format": name.rsplit(".")[-1], "options": options})
        with open(self.p(name), "rb") as f:
            return f.read()

    def camera_jpeg(self):
        self.b.call("_doc.new", {"width": 48, "height": 32, "background": "#3366aa"})
        self.export("plain.jpg")
        path = self.p("camera.jpg")
        os.replace(self.p("plain.jpg"), path)
        exiv2("-M", "set Exif.Image.Artist someone", "-M", "set Exif.GPSInfo.GPSLatitude 1/1 2/1 3/1",
              "-M", "set Exif.Image.Orientation 6", "-M", "set Iptc.Application2.Caption hello",
              "-M", "set Xmp.dc.creator me", path)
        return path

    def test_metadata_is_opt_in_and_reproducible(self):
        if not shutil.which("exiv2"):
            self.skipTest("exiv2 is not installed")
        self.b.call("_doc.open", {"path": self.camera_jpeg()})
        for fmt in ("jpg", "png", "webp", "tif"):
            self.export(f"off.{fmt}")
            self.assertNotIn("someone", exiv2("-pa", self.p(f"off.{fmt}")), fmt)
            first = self.export(f"on.{fmt}", metadata=True)
            time.sleep(1.1)
            self.assertEqual(self.export(f"on2.{fmt}", metadata=True), first, fmt)
            tags = exiv2("-pa", self.p(f"on.{fmt}"))
            self.assertNotIn("GPS", tags, fmt)
            for want in ("someone", "Xmp.dc.creator"):
                self.assertIn(want, tags, fmt)
            self.assertNotIn("right, top", tags, fmt)
            self.b.call("_doc.open", {"path": self.p(f"on.{fmt}")})
            self.assertEqual(self.b.call("_doc.info")["width"], 32, fmt)   # upright, once
            self.b.call("_doc.open", {"path": self.p("camera.jpg")})

    def result(self, name, **options):
        return self.b.call("_doc.export", {"path": self.p(name), "format": name.rsplit(".")[-1], "options": options})

    def test_rights_survive_nested_xmp_and_the_place_goes_unless_kept(self):
        if not shutil.which("exiv2"):
            self.skipTest("exiv2 is not installed")
        path = self.camera_jpeg()
        exiv2("-M", "set Xmp.dc.rights lang=x-default (c) me", "-M", "set Xmp.xmp.Rating 4",
              "-M", "set Xmp.photoshop.City Toronto", "-M", "set Iptc.Application2.City Toronto",
              "-M", "set Xmp.exif.GPSLatitude 43,39.1N",
              "-M", "set Xmp.xmpMM.History XmpText type=Seq",
              "-M", "set Xmp.xmpMM.History[1] XmpText type=Struct",
              "-M", "set Xmp.xmpMM.History[1]/stEvt:action XmpText saved", path)
        self.assertIn("stEvt:action", exiv2("-px", path))
        self.b.call("_doc.open", {"path": path})
        for fmt in ("jpg", "png", "webp", "tif"):
            r = self.result(f"r.{fmt}", metadata=True)
            self.assertEqual(r["location"], "removed", fmt)
            self.assertNotIn("warnings", r, fmt)
            tags = exiv2("-pa", self.p(f"r.{fmt}"))
            for want in ("(c) me", "Xmp.dc.creator", "Xmp.xmp.Rating", "someone"):
                self.assertIn(want, tags, fmt)
            for gone in ("GPS", "Toronto", "stEvt"):
                self.assertNotIn(gone, tags, fmt)
            r = self.result(f"k.{fmt}", metadata=True, keep_location=True)
            self.assertEqual(r["location"], "kept", fmt)
            for want in ("Exif.GPSInfo.GPSLatitude", "Xmp.exif.GPSLatitude", "Toronto"):
                self.assertIn(want, exiv2("-pa", self.p(f"k.{fmt}")), fmt)

    def test_copyright_and_creator_can_be_set(self):
        if not shutil.which("exiv2"):
            self.skipTest("exiv2 is not installed")
        self.b.call("_doc.open", {"path": self.camera_jpeg()})
        for fmt in ("jpg", "png", "webp", "tif"):
            r = self.result(f"c.{fmt}", copyright="\u00a9 2026 Zo\u00eb", creator="Zo\u00eb")
            self.assertEqual(r["location"], "none")
            tags = exiv2("-pa", self.p(f"c.{fmt}"))
            for want in ("Exif.Image.Copyright", "Xmp.dc.rights", "Exif.Image.Artist", "Xmp.dc.creator", "2026 Zo\u00eb"):
                self.assertIn(want, tags, fmt)
            self.assertNotIn("someone", tags, fmt)
            self.result(f"c.{fmt}", metadata=True, creator="Zo\u00eb")
            tags = exiv2("-pa", self.p(f"c.{fmt}"))
            self.assertIn("hello" if fmt != "webp" else "Zo\u00eb", tags)
            self.assertNotIn("someone", tags, fmt)

    def test_lossless_webp_keeps_every_pixel(self):
        if not shutil.which("magick"):
            self.skipTest("needs ImageMagick")
        self.b.call("_doc.new", {"width": 64, "height": 64, "background": "transparent"})
        self.b.call("gimp.layer.new", {"name": "n", "fill": "#4080c0a0", "x": 5, "y": 5, "width": 40, "height": 40})
        self.b.call("gimp.filter.apply", {"layer": "n", "op": "gegl:noise-rgb"})

        def pixels(name):
            return subprocess.run(["magick", self.p(name), "-background", "black", "-alpha", "background", "-depth", "8", "rgba:-"],
                                  capture_output=True, check=True).stdout
        self.export("n.png")
        self.export("lossy.webp")
        self.export("exact.webp", lossless=True)
        self.assertEqual(pixels("exact.webp"), pixels("n.png"))
        self.assertNotEqual(pixels("lossy.webp"), pixels("n.png"))

    def test_an_opaque_picture_has_no_alpha(self):
        def colour_type(name):
            with open(self.p(name), "rb") as f:
                return f.read()[25]
        self.b.call("_doc.new", {"width": 32, "height": 32, "background": "#c04020"})
        self.b.call("gimp.layer.new", {"name": "half", "fill": "#00ff0080"})
        self.export("o.png")
        self.assertEqual(colour_type("o.png"), 2)
        self.b.call("gimp.layer.new", {"name": "one", "fill": "#00ff00", "x": 3, "y": 3, "width": 4, "height": 4})
        self.export("part.png", layer="one")
        self.assertEqual(colour_type("part.png"), 6)
        self.export("half.png", layer="half")
        self.assertEqual(colour_type("half.png"), 6)

    def test_wide_gamut_is_previewed_and_converted_as_it_looks(self):
        icc = "/usr/share/color/icc/krita/LargeRGB-elle-V2-g22.icc"
        if not os.path.exists(icc) or not shutil.which("magick"):
            self.skipTest("needs ImageMagick and a wide colour profile")
        self.b.call("_doc.new", {"width": 64, "height": 64, "background": "#c04020"})
        self.export("srgb.png")
        subprocess.run(["magick", self.p("srgb.png"), "-set", "colorspace", "sRGB", "-profile",
                        "/usr/share/color/icc/krita/sRGB-elle-V2-srgbtrc.icc", "-profile", icc, self.p("wide.png")], check=True)

        def shown(name):
            out = subprocess.run(["magick", self.p(name), "-strip", "-depth", "8", "-crop", "1x1+30+30", "rgb:-"],
                                 capture_output=True, check=True).stdout
            return tuple(out[:3])
        self.b.call("_doc.open", {"path": self.p("wide.png")})
        near = lambda c: all(abs(a - b) <= 3 for a, b in zip(c, (0xc0, 0x40, 0x20)))   # noqa: E731
        self.assertFalse(near(shown("wide.png")))
        for n, extra in enumerate(({}, {"max_size": 32}, {"region": {"x": 0, "y": 0, "width": 50, "height": 50}}, {"background": "white"})):
            self.b.call("_doc.preview", {"path": self.p(f"v{n}.png"), **extra})
            self.assertTrue(near(shown(f"v{n}.png")) or extra.get("max_size"), (extra, shown(f"v{n}.png")))
        self.export("web.png", srgb=True)
        self.assertTrue(near(shown("web.png")), shown("web.png"))
        with open(self.p("web.png"), "rb") as f:
            self.assertNotIn(b"iCCP", f.read())
        self.export("kept.png")
        with open(self.p("kept.png"), "rb") as f:
            self.assertIn(b"iCCP", f.read())
        self.b.call("gimp.image.convert", {"profile": "srgb"})
        self.export("doc.png")
        self.assertTrue(near(shown("doc.png")), shown("doc.png"))

    def test_a_preview_of_a_large_photo_with_a_profile_costs_what_a_thumbnail_does(self):
        icc = "/usr/share/color/icc/krita/sRGB-elle-V2-srgbtrc.icc"
        if not os.path.exists(icc) or not shutil.which("magick"):
            self.skipTest("needs ImageMagick and an sRGB profile other than GIMP's own")
        subprocess.run(["magick", "-size", "5600x3800", "gradient:#c04020-#2040c0", "-quality", "92",
                        self.p("plain.jpg")], check=True)
        subprocess.run(["magick", self.p("plain.jpg"), "-profile", icc, self.p("tagged.jpg")], check=True)

        def best(name, **extra):
            self.b.call("_doc.open", {"path": self.p(name)})
            times = []
            for _ in range(3):
                t = time.perf_counter()
                r = self.b.call("_doc.preview", {"path": self.p("look.png"), **extra})
                times.append(time.perf_counter() - t)
            return min(times), (r["width"], r["height"])

        plain, size = best("plain.jpg")
        tagged, tagged_size = best("tagged.jpg")
        whole, _ = best("tagged.jpg", background="white")   # merges and scales the whole document
        print(f"\npreview of 21 MP: {plain * 1000:.0f} ms plain, {tagged * 1000:.0f} ms with a profile, {whole * 1000:.0f} ms whole")
        self.assertEqual(tagged_size, size)
        subprocess.run(["magick", "-size", "1024x1024", "gradient:#ff2000-#00ff40", "-profile",
                        "/usr/share/color/icc/krita/LargeRGB-elle-V2-g22.icc", "PNG24:" + self.p("wide.png")], check=True)
        self.b.call("_doc.open", {"path": self.p("wide.png")})
        quick = self.b.call("_doc.preview", {"path": self.p("quick.png")})
        exact = self.b.call("_doc.preview", {"path": self.p("exact.png"), "background": "white"})
        self.assertEqual((quick["width"], quick["height"]), (exact["width"], exact["height"]))
        diff = subprocess.run(["magick", "compare", "-metric", "PAE", self.p("quick.png"), self.p("exact.png"), "null:"],
                              capture_output=True, text=True).stderr
        self.assertLessEqual(float(diff.split("(")[1].rstrip(")")), 2 / 255, "the quick preview converts as the full one does")
        self.assertLess(tagged, plain * 1.5 + 0.05)
        self.assertLess(tagged, whole / 2)

    def test_a_colour_profile_survives_and_srgb_is_not_embedded(self):
        self.b.call("_doc.new", {"width": 32, "height": 32, "background": "#c04020"})
        marks = {"png": b"iCCP", "jpg": b"ICC_PROFILE", "webp": b"ICCP"}
        plain = {f: self.export(f"s.{f}") for f in ("png", "jpg", "webp", "tif")}
        for fmt, mark in marks.items():
            self.assertNotIn(mark, plain[fmt], fmt)
        icc = "/usr/share/color/icc/krita/ClayRGB-elle-V4-srgbtrc.icc"
        if not os.path.exists(icc) or not shutil.which("exiv2"):
            self.skipTest("needs exiv2 and a colour profile to insert")
        shutil.copy(icc, self.p("s.icc"))
        exiv2("-iC", "in", self.p("s.jpg"))
        self.b.call("_doc.open", {"path": self.p("s.jpg")})
        for fmt in plain:
            data = self.export(f"a.{fmt}")
            time.sleep(1.1)
            self.assertEqual(self.export(f"a2.{fmt}"), data, fmt)
            if fmt in marks:
                self.assertIn(marks[fmt], data, fmt)
            else:
                self.assertIn(b"ClayRGB".decode().encode("utf-16-be"), data)

    def px(self, x, y, layer):
        return self.b.call("_debug.pixel", {"x": x, "y": y, "layer": layer})["rgba"]

    def frames(self):
        self.b.call("_doc.new", {"width": 32, "height": 32, "background": "#ff0000"})
        for i, c in enumerate(("#00ff00", "#0000ff")):
            self.b.call("gimp.layer.new", {"name": f"f{i}", "width": 8, "height": 8, "x": 4 + 8 * i, "y": 4, "fill": c})
        self.b.call("gimp.layer.new", {"name": "hidden", "fill": "#000000"})
        self.b.call("gimp.layer.set", {"layer": "hidden", "visible": False})

    def test_a_plain_layer_and_a_merged_one_make_the_same_frame(self):
        """Plain layers skip the merge; the same pixels wrapped in a group go through it."""
        out = []
        for wrap in (False, True):
            self.b.call("_doc.new", {"width": 40, "height": 30, "background": "transparent"})
            for i, colour in enumerate(("#ff000080", "#1234567f", "#00ff00ff")):
                parent = None
                if wrap:
                    parent = f"g{i}"
                    self.b.call("gimp.layer.new_group", {"name": parent})
                p = {"name": f"f{i}", "fill": colour, **({"parent": parent} if parent else {})}
                self.b.call("gimp.layer.new", p)
                self.b.call("gimp.draw.clear", {"layer": f"f{i}"}) if i == 2 else None
            self.b.call("gimp.layer.delete", {"layer": "Background"})
            out.append(self.export(f"w{wrap}.gif", animate=True))
        self.assertEqual(out[0], out[1])

    def test_animated_gif_and_webp(self):
        self.frames()
        for fmt, read in (("gif", gif_frames), ("webp", webp_frames)):
            data = self.export(f"w.{fmt}", animate=True, delay_ms=250)
            self.assertEqual(read(self.p(f"w.{fmt}")), ([250, 250, 250], True), fmt)
            self.assertEqual(self.export(f"w2.{fmt}", animate=True, delay_ms=250), data, fmt)
            self.export(f"once.{fmt}", animate=True, loop=False)
            self.assertEqual(read(self.p(f"once.{fmt}")), ([100, 100, 100], False), fmt)
        self.export("flat.gif")
        self.assertEqual(len(gif_frames(self.p("flat.gif"))[0]), 1)
        # The bottom layer is the first frame.
        self.b.call("_doc.open", {"path": self.p("w.gif")})
        frames = self.b.call("_debug.layers")["layers"]
        self.assertEqual(self.px(1, 1, frames[-1]["name"])[:3], [255, 0, 0])
        self.assertEqual(self.px(1, 1, frames[0]["name"])[3], 0)
        self.assertEqual(self.b.error("_doc.export", {"path": self.p("x.gif"), "format": "gif",
                                                      "options": {"delay_ms": 50}})["code"], "VALIDATION_ERROR")


if __name__ == "__main__":
    unittest.main()

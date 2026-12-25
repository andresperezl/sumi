"""gimp.pdb.search / describe / run and the PDB allowlist (a security boundary).

The deny rules below are deliberately written independently of sumi_bridge/ops_pdb.py and are
broader than it: if the allowlist ever lets through a name any of them matches, this fails.
"""

import json
import os
import re
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.dirname(HERE))
from harness import Bridge  # noqa: E402

ALLOWED_FILE = os.path.join(HERE, "pdb_allowed.txt")

DENY_RULES = [
    re.compile(r"(^|-)(file|files|load|save|export|import|eval|script|scripts|python|plug|plugin|plugins|"
               r"extension|extensions|help|online|quit|gimprc|display|displays|progress|popup|callback|"
               r"temp|debug|exec|clipboard|buffer|buffers|xcf|thumbnail|uri|url|message|context)(-|$)"),
    re.compile(r"^(file|plug-in|script-fu|python-fu|extension)-"),
    re.compile(r"^gimp-(file|xcf|plug|gimprc|help|display|quit|temp|progress|pdb|message)"),
]

DANGEROUS = [
    "file-png-export", "file-png-save", "file-jpeg-export", "file-xcf-save", "gimp-file-save",
    "gimp-file-load", "gimp-file-load-layer", "gimp-xcf-save", "gimp-xcf-load", "python-fu-eval",
    "plug-in-script-fu-eval", "script-fu-eval", "script-fu-console", "gimp-quit", "gimp-gimprc-set",
    "gimp-gimprc-query", "gimp-help", "gimp-temp-file", "gimp-image-set-file",
    "gimp-image-get-file", "gimp-image-export-path-to-file", "gimp-image-import-paths-from-file",
    "gimp-drawable-filter-new", "gimp-display-new", "gimp-display-delete", "gimp-plug-ins-query",
    "gimp-message", "gimp-progress-init", "gimp-edit-copy", "gimp-edit-named-copy", "gimp-link-layer-new",
    "gimp-link-layer-set-file", "gimp-image-set-color-profile-from-file", "gimp-layer-new",
    "gimp-image-new", "gimp-image-delete", "gimp-context-push", "gimp-context-pop",
    "gimp-resource-delete", "gimp-brush-delete", "gimp-palette-export-css",
    "gimp-image-convert-color-profile-from-file", "gimp-file-create-thumbnail",
    "gimp-drawable-merge-filter",
]

EVASIVE = [
    "GIMP-QUIT", "Gimp-Quit", " gimp-quit", "gimp-quit ", "gimp-quit\n", "gimp-quit\x00",
    "gimp-quit\x00x", "gimp-drawable-invert\x00;gimp-quit", "gimp-drawable-invert; gimp-quit",
    "gimp-drawable-invert gimp-quit", "gimp-drawable-invert\ngimp-quit", "gimp/../gimp-quit",
    "../python-fu-eval", "python-fu-eval\t", "PYTHON-FU-EVAL", "python_fu_eval", "file_png_export",
    "ｇimp-quit", "gimp-quit​", "gimp‐quit", "plug-in-script-fu-eval\x00gimp-drawable-invert",
    "gimp-drawable-invert" + "\x00" * 4 + "file-png-export", "", "-", "gimp-", "a" * 5000,
    "gimp-quit" * 3, "gimp-file-save,gimp-quit", "gimp-file-save|id", "$(id)", "`id`",
]


def allowed_by_rules(name):
    return not any(r.search(name) for r in DENY_RULES)


class PolicyUnitTest(unittest.TestCase):
    """The pure name rules, with no GIMP process."""

    @classmethod
    def setUpClass(cls):
        from sumi_bridge import ops_pdb
        cls.P = ops_pdb

    def test_dangerous_names_refused_by_name(self):
        for n in DANGEROUS:
            self.assertIsNotNone(self.P.name_refusal(n), n)

    def test_normalisation_rejects_tricks(self):
        for n in EVASIVE:
            try:
                canon = self.P.normalize_name(n)
            except Exception as e:
                self.assertEqual(getattr(e, "code", None), "PERMISSION_DENIED" if n else "VALIDATION_ERROR", repr(n))
                continue
            # anything that normalises must still be refused or a plain allowed name
            self.assertRegex(canon, r"^[a-z0-9]+(-[a-z0-9]+)*$", repr(n))
            self.assertTrue(self.P.name_refusal(canon) is not None or allowed_by_rules(canon), repr(n))

    def test_underscores_cannot_hide_a_name(self):
        self.assertEqual(self.P.normalize_name("gimp_file_save"), "gimp-file-save")
        self.assertIsNotNone(self.P.name_refusal("gimp-file-save"))

    def test_plain_allowed_names(self):
        for n in ("gimp-drawable-invert", "gimp-image-select-rectangle", "gimp-layer-set-opacity",
                  "gimp-selection-grow", "gimp-paintbrush-default"):
            self.assertIsNone(self.P.name_refusal(n), n)

    def test_family_prefix_is_required(self):
        for n in ("gimp-quit", "gimp-brush-new", "gimp-context-set-foreground", "plug-in-colortoalpha",
                  "unknown", "gimpdrawable-invert", "gimp-drawables-popup"):
            self.assertIsNotNone(self.P.name_refusal(n), n)

    def test_judge_rejects_unsafe_types(self):
        P = self.P
        internal = int(P.Gimp.PDBProcType.INTERNAL)
        plugin = int(P.Gimp.PDBProcType.PLUGIN)
        ok, _ = P.judge("gimp-drawable-invert", internal, [("drawable", "GimpDrawable", False)], [])
        self.assertTrue(ok)
        for atype in ("GFile", "GimpDisplay", "GimpParasite", "GBytes", "GimpExportOptions", "GimpDrawableFilter"):
            ok, why = P.judge("gimp-drawable-invert", internal, [("x", atype, False)], [])
            self.assertFalse(ok, atype)
        ok, _ = P.judge("gimp-drawable-invert", plugin, [], [])
        self.assertFalse(ok, "non-internal procedures are never allowed")
        ok, _ = P.judge("gimp-drawable-invert", internal, [("callback", "gchararray", False)], [])
        self.assertFalse(ok)
        ok, _ = P.judge("gimp-drawable-invert", internal, [("file", "gchararray", False)], [])
        self.assertFalse(ok)
        for rtype in ("GimpImage", "GFile", "GimpDisplay"):
            ok, _ = P.judge("gimp-drawable-invert", internal, [], [("r", rtype, False)])
            self.assertFalse(ok, rtype)


class PdbTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = Bridge().__enter__()
        cls.tmp = tempfile.mkdtemp(prefix="sumi-pdb-test-")

    @classmethod
    def tearDownClass(cls):
        cls.b.close()
        import shutil
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def setUp(self):
        self.b.call("_doc.new", {"width": 64, "height": 48, "background": "#ffffff"})

    def run_pdb(self, proc, args=None):
        return self.b.call("gimp.pdb.run", {"procedure": proc, "args": args or {}})

    def pixel(self, x, y):
        return self.b.call("_debug.pixel", {"x": x, "y": y})["rgba"]

    def layers(self):
        return self.b.call("_debug.layers")

    # ---- search / describe -------------------------------------------------------------

    def search_all(self, query="."):
        r = self.b.call("gimp.pdb.search", {"query": query, "limit": 100000})
        self.assertEqual(r["total"], len(r["procedures"]))
        return [p["name"] for p in r["procedures"]]

    def test_search_never_returns_refused(self):
        for q in (".", "file", "save", "export", "load", "eval", "python", "script", "plug", "quit",
                  "gimprc", "help", "display", "filter", "temp", "layer", "image", "invert",
                  "^gimp-file", "gimp-quit|python-fu-eval|file-png", "xcf", "import", "clipboard"):
            for n in self.search_all(q):
                self.assertTrue(allowed_by_rules(n), f"{n} (query {q!r})")
                self.assertNotIn(n, DANGEROUS)

    def test_search_finds_things(self):
        names = [p["name"] for p in self.b.call("gimp.pdb.search", {"query": "invert"})["procedures"]]
        self.assertIn("gimp-drawable-invert", names)
        self.assertIn("gimp-selection-invert", names)
        self.assertEqual(self.b.call("gimp.pdb.search", {"query": "invert", "limit": 1})["procedures"][0]["name"].count("-") > 0, True)
        r = self.b.call("gimp.pdb.search", {"query": "invert", "limit": 1})
        self.assertEqual((len(r["procedures"]), r["total"]), (1, 2))
        self.assertEqual(self.b.call("gimp.pdb.search", {"query": "zzzzqqqq"})["total"], 0)

    def test_search_survives_hostile_patterns(self):
        for q in ("(a+)+$" * 10, "(" * 50, "[" * 10, "a" * 5000, "*" * 100, ".*.*.*.*.*.*.*.*.*x", "(?i)gimp"):
            self.b.call("gimp.pdb.search", {"query": q})
        self.b.call("_ping")

    def test_describe_lists_args(self):
        d = self.b.call("gimp.pdb.describe", {"procedure": "gimp-drawable-levels"})
        self.assertTrue(d["allowed"])
        names = [a["name"] for a in d["arguments"]]
        for want in ("drawable", "channel", "low-input", "high-input", "gamma", "low-output", "high-output"):
            self.assertIn(want, names)
        gamma = next(a for a in d["arguments"] if a["name"] == "gamma")
        self.assertIn("type", gamma)
        self.assertIn("blurb", gamma)
        ch = next(a for a in d["arguments"] if a["name"] == "channel")
        self.assertIn("value", ch["accepts"])
        self.assertTrue(d["blurb"])

    def test_describe_marks_refused_and_unknown(self):
        d = self.b.call("gimp.pdb.describe", {"procedure": "file-png-export"})
        self.assertFalse(d["allowed"])
        self.assertTrue(d["reason"])
        d = self.b.call("gimp.pdb.describe", {"procedure": "python-fu-eval"})
        self.assertFalse(d["allowed"])
        self.assertEqual(self.b.error("gimp.pdb.describe", {"procedure": "no-such-procedure-x"})["code"], "NOT_FOUND")
        self.assertIn(self.b.error("gimp.pdb.describe", {"procedure": "Bad Name"})["code"], ("PERMISSION_DENIED", "VALIDATION_ERROR"))

    def test_allowed_list_written_and_clean(self):
        names = self.search_all(".")
        self.assertGreater(len(names), 150)
        self.assertEqual(names, sorted(set(names)))
        for must in ("gimp-drawable-invert", "gimp-image-select-rectangle", "gimp-drawable-levels-stretch",
                     "gimp-layer-set-opacity", "gimp-selection-bounds"):
            self.assertIn(must, names)
        bad = [n for n in names if not allowed_by_rules(n)]
        self.assertEqual(bad, [], "allowlist contains names matching a deny rule")
        for n in DANGEROUS:
            self.assertNotIn(n, names)
        with open(ALLOWED_FILE, "w") as f:
            f.write("\n".join(names) + "\n")

    # ---- run ---------------------------------------------------------------------------------

    def test_run_invert_by_layer_name(self):
        self.assertEqual(self.pixel(5, 5), [255, 255, 255, 255])
        r = self.run_pdb("gimp-drawable-invert", {"drawable": "Background"})
        self.assertEqual(r["values"], [])
        self.assertEqual(self.pixel(5, 5), [0, 0, 0, 255])
        self.run_pdb("gimp-drawable-invert", {"drawable": "Background", "linear": False})
        self.assertEqual(self.pixel(5, 5), [255, 255, 255, 255])

    def test_run_name_underscores_and_arg_underscores(self):
        self.run_pdb("gimp_drawable_invert", {"drawable": "Background"})
        self.assertEqual(self.pixel(1, 1), [0, 0, 0, 255])

    def test_run_levels_stretch_documented_example(self):
        self.run_pdb("gimp-drawable-levels-stretch", {"drawable": "Background"})

    def test_run_image_arg_is_the_document(self):
        r = self.run_pdb("gimp-image-get-width")
        self.assertEqual(r["values"], [64])
        r = self.run_pdb("gimp-image-get-layers")
        self.assertEqual(r["values"], [["Background"]])
        r = self.run_pdb("gimp-image-get-layer-by-name", {"name": "Background"})
        self.assertEqual(r["values"], ["Background"])

    def test_run_enum_by_nick_and_selection(self):
        self.run_pdb("gimp-image-select-rectangle", {"operation": "replace", "x": 4, "y": 6, "width": 10, "height": 12})
        r = self.run_pdb("gimp-selection-bounds")
        self.assertEqual(r["values"], [True, 4, 6, 14, 18])
        self.run_pdb("gimp-selection-grow", {"steps": 2})
        self.assertEqual(self.run_pdb("gimp-selection-bounds")["values"], [True, 2, 4, 16, 20])
        self.run_pdb("gimp-selection-none")
        self.assertFalse(self.run_pdb("gimp-selection-bounds")["values"][0])
        e = self.b.error("gimp.pdb.run", {"procedure": "gimp-image-select-rectangle",
                                          "args": {"operation": "nonsense", "x": 0, "y": 0, "width": 1, "height": 1}})
        self.assertEqual(e["code"], "VALIDATION_ERROR")
        self.assertIn("replace", e["details"]["values"])

    def test_run_array_argument(self):
        self.run_pdb("gimp-drawable-curves-spline", {"drawable": "Background", "channel": "value", "points": [0, 1, 1, 0]})
        self.assertLess(self.pixel(3, 3)[0], 4)

    def test_run_rasterizable_procedures(self):
        self.b.call("gimp.text.new", {"name": "t", "text": "Hello", "size": 20, "x": 2, "y": 2})
        item = {"item": "t"}
        raster = lambda: self.run_pdb("gimp-rasterizable-is-rasterized", item)["values"]
        self.assertEqual(raster(), [False])
        self.assertEqual(self.run_pdb("gimp-rasterizable-rasterize", item), {"values": []})
        self.assertEqual(raster(), [True])
        self.assertEqual(self.run_pdb("gimp-rasterizable-restore", item), {"values": []})
        self.assertEqual(raster(), [False])
        for args in ({}, {"item": "Background"}, {"item": 3}):
            e = self.b.error("gimp.pdb.run", {"procedure": "gimp-rasterizable-rasterize", "args": args})
            self.assertEqual(e["code"], "VALIDATION_ERROR", args)

    def test_run_returns_are_strict_json(self):
        self.b.call("_doc.new", {"width": 8, "height": 8, "background": "transparent"})
        r = self.run_pdb("gimp-drawable-histogram", {"drawable": "Background", "channel": "value",
                                                       "start-range": 0, "end-range": 1})
        json.dumps(r, allow_nan=False)

    def test_run_errors(self):
        e = self.b.error("gimp.pdb.run", {"procedure": "gimp-drawable-invert", "args": {"drawable": "nope"}})
        self.assertEqual(e["code"], "NOT_FOUND")
        e = self.b.error("gimp.pdb.run", {"procedure": "gimp-drawable-invert", "args": {}})
        self.assertEqual(e["code"], "VALIDATION_ERROR")
        self.assertIn("drawable", e["details"]["missing"])
        e = self.b.error("gimp.pdb.run", {"procedure": "gimp-drawable-invert", "args": {"drawable": "Background", "bogus": 1}})
        self.assertEqual(e["code"], "VALIDATION_ERROR")
        e = self.b.error("gimp.pdb.run", {"procedure": "gimp-drawable-invert", "args": {"drawable": "Background", "linear": "yes"}})
        self.assertEqual(e["code"], "VALIDATION_ERROR")
        e = self.b.error("gimp.pdb.run", {"procedure": "gimp-image-crop", "args": {"new-width": 9999, "new-height": 5, "offx": 0, "offy": 0}})
        self.assertEqual(e["code"], "HOST_ERROR")
        e = self.b.error("gimp.pdb.run", {"procedure": "gimp-image-crop", "args": {"new-width": 0, "new-height": 5, "offx": 0, "offy": 0}})
        self.assertEqual(e["code"], "VALIDATION_ERROR")
        e = self.b.error("gimp.pdb.run", {"procedure": "gimp-layer-set-opacity-x", "args": {}})
        self.assertEqual(e["code"], "NOT_FOUND")
        self.assertEqual(self.layers()["layers"][0]["name"], "Background")

    # ---- refusals ------------------------------------------------------------------------------

    def test_documented_refusals(self):
        for n in ("file-png-export", "python-fu-eval", "plug-in-script-fu-eval", "gimp-quit"):
            e = self.b.error("gimp.pdb.run", {"procedure": n, "args": {}})
            self.assertEqual(e["code"], "PERMISSION_DENIED", n)

    def test_every_dangerous_name_is_permission_denied(self):
        for n in DANGEROUS:
            e = self.b.error("gimp.pdb.run", {"procedure": n, "args": {}})
            self.assertEqual(e["code"], "PERMISSION_DENIED", n)
            d = self.b.call("gimp.pdb.describe", {"procedure": n}) if self.known(n) else {"allowed": False}
            self.assertFalse(d["allowed"], n)

    def known(self, name):
        r = self.b.raw("gimp.pdb.describe", {"procedure": name})
        return r["ok"]

    def test_evasive_names_are_refused_and_do_nothing(self):
        for n in EVASIVE:
            e = self.b.error("gimp.pdb.run", {"procedure": n, "args": {}})
            self.assertIn(e["code"], ("PERMISSION_DENIED", "VALIDATION_ERROR"), repr(n))
        self.b.call("_ping")          # GIMP is still alive: gimp-quit did not run
        self.assertEqual(self.layers()["layers"][0]["name"], "Background")

    def test_refused_calls_have_no_side_effects(self):
        marker = os.path.join(self.tmp, "should-not-exist.png")
        script = os.path.join(self.tmp, "script-ran")
        attempts = [
            ("file-png-export", {"image": None, "file": marker, "options": None}),
            ("gimp-file-save", {"file": marker}),
            ("gimp-xcf-save", {"file": marker}),
            ("python-fu-eval", {"code": f"open({script!r}, 'w').write('x')"}),
            ("plug-in-script-fu-eval", {"script": f'(with-output-to-file "{script}" (lambda () (display "x")))'}),
            ("script-fu-eval", {"script": "(gimp-quit 0)"}),
            ("gimp-image-export-path-to-file", {"file": marker}),
            ("gimp-temp-file", {"extension": "png"}),
            ("gimp-gimprc-set", {"token": "default-comment", "value": "x"}),
        ]
        for proc, args in attempts:
            e = self.b.error("gimp.pdb.run", {"procedure": proc, "args": args})
            self.assertEqual(e["code"], "PERMISSION_DENIED", proc)
        for path in (marker, script):
            self.assertFalse(os.path.exists(path), path)
        self.b.call("_ping")

    def test_allowed_procedures_cannot_be_given_files_or_foreign_images(self):
        marker = os.path.join(self.tmp, "x.xcf")
        bad_calls = [
            ("gimp-drawable-invert", {"drawable": "Background", "file": marker}),
            ("gimp-drawable-invert", {"drawable": "Background", "uri": "file:///etc/passwd"}),
            ("gimp-drawable-invert", {"drawable": "Background", "run-mode": "interactive"}),
            ("gimp-drawable-invert", {"drawable": {"file": marker}}),
            ("gimp-drawable-invert", {"drawable": ["Background"]}),
            ("gimp-drawable-invert", {"drawable": 1}),
            ("gimp-image-get-width", {"image": "/etc/passwd"}),
            ("gimp-image-get-width", {"image": 1}),
            ("gimp-image-get-width", {"image": {"id": 1}}),
        ]
        for proc, args in bad_calls:
            e = self.b.error("gimp.pdb.run", {"procedure": proc, "args": args})
            self.assertIn(e["code"], ("VALIDATION_ERROR", "NOT_FOUND"), f"{proc} {args}")
        self.assertFalse(os.path.exists(marker))

    def test_run_args_must_be_an_object(self):
        for args in ([], "x", 3, ["drawable", "Background"]):
            e = self.b.error("gimp.pdb.run", {"procedure": "gimp-drawable-invert", "args": args})
            self.assertEqual(e["code"], "VALIDATION_ERROR")

    def test_no_document_is_an_error_not_a_crash(self):
        # a fresh bridge has a document; closing it is not possible through the allowlist
        e = self.b.error("gimp.pdb.run", {"procedure": "gimp-image-delete", "args": {}})
        self.assertEqual(e["code"], "PERMISSION_DENIED")
        self.assertEqual(self.b.call("_doc.info")["width"], 64.0)


if __name__ == "__main__":
    unittest.main()

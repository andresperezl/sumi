"""Smoke test of the bridge core: hello, _doc.new, snapshots, errors."""

import os
import sys
import time
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from harness import Bridge  # noqa: E402


class CoreTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        t = time.time()
        cls.b = Bridge().__enter__()
        cls.startup = time.time() - t

    @classmethod
    def tearDownClass(cls):
        cls.b.close()

    def test_hello(self):
        h = self.b.hello
        self.assertEqual(h["bridge"], "sumi-gimp")
        self.assertTrue(h["gimp_version"].startswith("3."))
        self.assertIn("_doc.new", h["ops"])

    def test_new_and_snapshot_roundtrip(self):
        info = self.b.call("_doc.new", {"width": 64, "height": 32, "background": "#ff0000"})
        self.assertEqual((info["width"], info["height"], info["items"]), (64.0, 32.0, 1))
        self.b.call("_snapshot.take", {"id": 1})
        self.b.call("_doc.new", {"width": 8, "height": 8})
        self.assertEqual(self.b.call("_doc.info")["width"], 8.0)
        restored = self.b.call("_snapshot.restore", {"id": 1})
        self.assertEqual(restored["width"], 64.0)
        # restoring twice works: the snapshot survives a restore
        self.assertEqual(self.b.call("_snapshot.restore", {"id": 1})["width"], 64.0)
        self.b.call("_snapshot.drop", {"id": 1})
        self.assertEqual(self.b.error("_snapshot.restore", {"id": 1})["code"], "NOT_FOUND")

    def test_debug_ops(self):
        self.b.call("_doc.new", {"width": 10, "height": 10, "background": "#00ff00"})
        layers = self.b.call("_debug.layers")["layers"]
        self.assertEqual([l["name"] for l in layers], ["Background"])
        self.assertEqual(self.b.call("_debug.pixel", {"x": 3, "y": 3})["rgba"], [0, 255, 0, 255])
        self.assertEqual(self.b.call("_debug.pixel", {"x": 3, "y": 3, "layer": "Background"})["rgba"], [0, 255, 0, 255])
        self.b.call("_debug.sleep", {"ms": 10})

    def test_unknown_op_and_host_error(self):
        self.assertEqual(self.b.error("no.such.op")["code"], "UNKNOWN_COMMAND")
        self.assertEqual(self.b.error("_doc.new", {"width": 1})["code"], "HOST_ERROR")


if __name__ == "__main__":
    unittest.main()

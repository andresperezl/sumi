"""A file is whole, or it is not: every format GIMP exports, cut off anywhere near its end."""
import importlib.util
import os
import subprocess
import tempfile
import unittest

_spec = importlib.util.spec_from_file_location("whole", os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "sumi_bridge", "whole.py"))
whole = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(whole)

CASES = [("png", []), ("jpg", []), ("gif", []), ("webp", []), ("webp", ["-define", "webp:lossless=true"]), ("bmp", []), ("tif", ["-compress", "none"]),
         ("tif", ["-compress", "lzw", "-endian", "MSB"]), ("tif", ["-define", "tiff:tile-geometry=64x64"]), ("tif", ["-define", "tiff:rows-per-strip=9"])]


class WholeTest(unittest.TestCase):
    def test_cut_off(self):
        with tempfile.TemporaryDirectory() as d:
            for fmt, options in CASES:
                path = os.path.join(d, "a." + fmt)
                subprocess.run(["magick", "-size", "150x100", "plasma:red-blue", "-seed", "1", *options, path], check=True)
                with open(path, "rb") as f:
                    data = f.read()
                self.assertTrue(whole.is_whole(path, fmt), (fmt, options))
                for keep in (0, 1, 5, 9, len(data) // 2, len(data) - 100, len(data) - 1):
                    with open(path, "wb") as f:
                        f.write(data[:keep])
                    self.assertFalse(whole.is_whole(path, fmt), (fmt, options, keep, len(data)))


if __name__ == "__main__":
    unittest.main()

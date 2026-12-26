"""gen_hyphens.py DIR: write src/hyphen_data.blood from the hyph-*.tex files of THIRD-PARTY-NOTICES.md in DIR."""
import base64
import hashlib
import os
import re
import sys
import zlib

LANGS = {"de": "de-1996"} | {n: n for n in ["da", "en-gb", "en-us", "es", "fr", "it", "nl", "pl", "pt"]}
HERE = os.path.dirname(os.path.abspath(__file__))
NOTICES = open(os.path.join(HERE, "..", "..", "THIRD-PARTY-NOTICES.md"), encoding="utf-8").read()


def table(source):
    source = re.sub(r"%.*", "", source)
    rows = {}
    for p in re.search(r"\\patterns\s*\{(.*?)\}", source, re.S)[1].split():
        letters = re.sub(r"\d", "", p)
        # A word is letters only, so a pattern for a hyphenated one never applies.
        if "-" not in letters:
            rows[letters] = "".join(d or "0" for d in re.findall(r"(\d?)(?:\D|$)", p))
    listed = re.search(r"\\hyphenation\s*\{(.*?)\}", source, re.S)
    for word in listed[1].split() if listed else []:
        # 8 and 9 are above every pattern in these files.
        rows["." + word.replace("-", "") + "."] = "0" + re.sub(r"(-?)[^-]", lambda m: "9" if m[1] else "8", word) + "8"
    # Letters sort after the digits that end them.
    lines = sorted((k.replace(".", "_").replace("'", "~") + v.rstrip("0")).encode() for k, v in rows.items())
    out, before = [], b""
    for line in lines:
        same = 0
        while same < min(len(line), len(before), 25) and line[same] == before[same]:
            same += 1
        out.append(bytes([65 + same]) + line[same:])
        before = line
    return b"\n".join(out)


with open(os.path.join(HERE, "src", "hyphen_data.blood"), "w") as f:
    f.write("namespace svgdom\n\n// Hyphenation patterns of hyph-utf8, zlib and base64, written by gen_hyphens.py; do not edit.\n")
    f.write("// Their authors and licences are in THIRD-PARTY-NOTICES.md.\n")
    f.write("priv const HYPHENS: [(str, u64, str); %d] = [\n" % len(LANGS))
    for lang, name in sorted(LANGS.items()):
        data = open(os.path.join(sys.argv[1], "hyph-%s.tex" % name), "rb").read()
        assert hashlib.sha256(data).hexdigest() in NOTICES, name + ": not the file named in THIRD-PARTY-NOTICES.md"
        t = table(data.decode())
        f.write('    ("%s", %d, "%s"),\n' % (lang, len(t), base64.b64encode(zlib.compress(t, 9)).decode()))
    f.write("]\n")

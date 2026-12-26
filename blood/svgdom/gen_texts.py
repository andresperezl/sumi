"""Writes the texts in texts.json into js/texts.js and the skill's svg reference.

Run from anywhere: python3 blood/svgdom/gen_texts.py
"""
import json
import os
import re

HERE = os.path.dirname(os.path.abspath(__file__))
SKILL = os.path.join(HERE, "..", "..", "skills", "sumi", "references", "svg.md")
BEGIN, END = "<!-- svgdom:texts begin -->", "<!-- svgdom:texts end -->"

t = json.load(open(os.path.join(HERE, "texts.json"), encoding="utf-8"))

with open(os.path.join(HERE, "js", "texts.js"), "w", encoding="utf-8") as f:
    f.write("// Generated from texts.json by gen_texts.py.\n")
    f.write("Object.defineProperty(globalThis, '__svgdomTexts', { value: " + json.dumps(t, ensure_ascii=False) + " });\n")


def blood_str(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"').replace("$", "\\$") + '"'


with open(os.path.join(HERE, "src", "texts.blood"), "w", encoding="utf-8") as f:
    f.write("namespace svgdom\n\n// Generated from texts.json by gen_texts.py.\n\n")
    f.write("pub fn text_stale_gone() -> str { %s }\n" % blood_str(t["stale_gone"]))


BUNDLE = ["texts.js", "sel.js", "style.js", "dom2.js", "svg_prelude.js", "ink.js"]
# Each file in a block of its own, so that their top-level names do not meet.
js = "".join("{\n" + open(os.path.join(HERE, "js", n), encoding="utf-8").read() + "}\n" for n in BUNDLE)
assert '"###' not in js
with open(os.path.join(HERE, "src", "bundle.blood"), "w", encoding="utf-8") as f:
    f.write("namespace svgdom\n\n// Generated from js/ by gen_texts.py.\n\n")
    f.write("/// The script side of the Inkscape document: evaluated before the core in every run of an Inkscape session.\n")
    f.write('pub const BUNDLE_JS: str = r###"' + js + '"###\n')
    f.write('\n/// `svg.barcode`, `svg.qr` and the chart helpers, a module of its own: loaded when a script first uses one.\npub const CODES_JS: str = r###"' + "".join(open(os.path.join(HERE, "js", n), encoding="utf-8").read() for n in ["charts.js", "codes.js"]) + '"###\n')


def removed_rows():
    rows = ["| Member | Reading or calling it throws |", "|---|---|"]
    for r in t["removed"]:
        owner = {"node": "any node", "element": "elements", "document": "`doc`", "list": "collections", "attributes": "`attributes`", "text": "text and comment nodes"}[r["on"]]
        kind = r.get("error", "SumiError")
        rows.append("| `%s` (%s) | %s: %s |" % (r["member"], owner, kind, t["removed_format"].format(member=r["member"], use=r["use"])))
    return rows


def block():
    out = ["Members a browser DOM has and `doc` does not throw an error that names what to write instead:", ""]
    out += removed_rows()
    out += ["", "Other errors a script can meet:", ""]
    out.append("- An attribute used as a node: " + t["attr_as_node"].format(member="parentNode") + ".")
    out.append("- A property set on an element in an earlier run, read again: " + t["expando"].format(member="label", kebab="label") + ".")
    out.append("- An unknown name assigned on `style`: " + t["style_unknown"].format(member="fooBar", kebab="foo-bar") + ".")
    out.append("- `el.style = …`: " + t["style_assign"] + ".")
    out += ["", "Behaviour that differs from a browser and is not an error:", ""]
    out += ["- " + c for c in t["changed"]]
    out += ["", "Rounds and exports:", ""]
    out += ["- " + r for r in t["rounds"]]
    return "\n".join(out)


def splice(path, text):
    s = open(path, encoding="utf-8").read()
    new = BEGIN + "\n" + text + "\n" + END
    if BEGIN in s:
        s = re.sub(re.escape(BEGIN) + ".*?" + re.escape(END), lambda m: new, s, flags=re.S)
    else:
        s = s.rstrip("\n") + "\n\n" + new + "\n"
    open(path, "w", encoding="utf-8").write(s)


splice(SKILL, block())

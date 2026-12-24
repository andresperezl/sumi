#!/usr/bin/env bash
# Inkscape draws a font that is installed only in the user's own font folder (macOS: the home sumi gives
# Inkscape links to it). Needs a built target/sumi (or SUMI_BIN), Inkscape 1.4 and Python 3.
set -euo pipefail
cd "$(dirname "$0")/.."
sumi="${SUMI_BIN:-$PWD/target/sumi}"
t=$(mktemp -d "${RUNNER_TEMP:-/var/tmp}/user-font.XXXXXX")
trap '"$sumi" session.stop_all >/dev/null 2>&1 || true; rm -rf "$t"; rm -f "$HOME/Library/Fonts/SumiUserFont.ttf"' EXIT
export SUMI_RUNTIME_DIR="$t/rt" XDG_CONFIG_HOME="$t/xdg/config" XDG_DATA_HOME="$t/xdg/data" XDG_CACHE_HOME="$t/xdg/cache" XDG_STATE_HOME="$t/xdg/state"
python3 scripts/privhome.py
# These sessions and the user's do not count each other's memory.
mkdir -m 700 -p "$t/session-base" && export SUMI_SESSION_BASE="$t/session-base"

base=""
for f in "Andale Mono" "Courier New" "Arial"; do
  [ -f "/System/Library/Fonts/Supplemental/$f.ttf" ] && { base="/System/Library/Fonts/Supplemental/$f.ttf"; break; }
done
[ -n "$base" ] || { echo "no base font"; exit 1; }
python3 -m venv "$t/venv" && "$t/venv/bin/pip" install -q fonttools
"$t/venv/bin/python" - "$base" "$t/SumiUserFont.ttf" <<'P'
import sys
from fontTools.ttLib import TTFont
f = TTFont(sys.argv[1])
for n in f["name"].names:
    if n.nameID in (1, 4, 16):
        n.string = "SumiUserFont"
    elif n.nameID in (2, 17):
        n.string = "Regular"
    elif n.nameID == 6:
        n.string = "SumiUserFont-Regular"
f.save(sys.argv[2])
P

draw() { # draw <png>
  "$sumi" --session f session.new --backend inkscape --width 400 --height 80 >/dev/null
  "$sumi" --session f script - --root "$t" >/dev/null <<<"svg.text('Hamburgefonstiv', {id:'t', x:5, y:55, 'font-size':40, 'font-family':'SumiUserFont'}); return 1"
  "$sumi" --session f doc.export --path "$1" >/dev/null
  "$sumi" --session f session.close >/dev/null 2>&1 || "$sumi" session.stop_all >/dev/null
}
draw "$t/without.png"
mkdir -p "$HOME/Library/Fonts"
cp "$t/SumiUserFont.ttf" "$HOME/Library/Fonts/"
draw "$t/with.png"
a=$(shasum "$t/without.png" | cut -d' ' -f1); b=$(shasum "$t/with.png" | cut -d' ' -f1)
echo "without the font: $a"; echo "with it in ~/Library/Fonts: $b"
[ "$a" != "$b" ] || { echo "the font in ~/Library/Fonts was not used"; exit 1; }
echo "ok: a font installed only in ~/Library/Fonts is drawn"

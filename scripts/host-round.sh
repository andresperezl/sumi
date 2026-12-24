#!/usr/bin/env bash
# One real round through the daemon in a GIMP session and in an Inkscape session; the exports are
# checked pixel by pixel. Uses target/sumi (or SUMI_BIN); fails on the first thing that is wrong.
set -euo pipefail
cd "$(dirname "$0")/.."
sumi=${SUMI_BIN:-$PWD/target/sumi}
dir=$(mktemp -d "${TMPDIR:-/tmp}/sumi-round.XXXXXX")
export SUMI_RUNTIME_DIR="$dir/rt"
# What the programs write (preferences, recent files, caches) stays in the scratch directory.
export XDG_CONFIG_HOME="$dir/xdg/config" XDG_DATA_HOME="$dir/xdg/data" XDG_CACHE_HOME="$dir/xdg/cache" XDG_STATE_HOME="$dir/xdg/state"
python3 scripts/privhome.py
# These sessions and the user's do not count each other's memory.
mkdir -m 700 -p "$dir/session-base" && export SUMI_SESSION_BASE="$dir/session-base"
trap '"$sumi" session.stop_all >/dev/null 2>&1 || true' EXIT

echo "== GIMP"
time "$sumi" --session g session.new --backend gimp --width 32 --height 24 --background '#ffffff'
cat >"$dir/gimp.js" <<'JS'
gimp.draw.fill({layer: "Background", color: "#cc3300"});
JS
time "$sumi" --session g script "$dir/gimp.js" --root "$dir"
time "$sumi" --session g doc.export --path "$dir/g.png"
python3 scripts/check-png.py "$dir/g.png" 32 24 10 10 cc3300

echo "== Inkscape"
time "$sumi" --session i session.new --backend inkscape --width 100 --height 60
cat >"$dir/ink.js" <<'JS'
svg.el("rect", {id: "r", x: 10, y: 10, width: 40, height: 30, fill: "#cc3300"});
JS
time "$sumi" --session i script "$dir/ink.js" --root "$dir"
time "$sumi" --session i doc.export --path "$dir/i.png"
python3 scripts/check-png.py "$dir/i.png" 100 60 30 25 cc3300
"$sumi" --session i doc.export --path "$dir/i.pdf"
[ "$(head -c 5 "$dir/i.pdf")" = '%PDF-' ]

"$sumi" session.stop_all
sleep 2
if pgrep -f "$dir" >/dev/null; then
  echo "processes left after stop_all:"
  pgrep -fl "$dir"
  exit 1
fi
rm -rf "$dir"
echo "both rounds passed"

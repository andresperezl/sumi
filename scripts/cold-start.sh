#!/usr/bin/env bash
# The first GIMP session on a fresh profile, on a machine that has not run GIMP, then Inkscape's:
# each must start within the host startup limit. Run it before anything else starts the programs.
set -euo pipefail
cd "$(dirname "$0")/.."
export SUMI_RUNTIME_DIR
SUMI_RUNTIME_DIR=$(mktemp -d "${TMPDIR:-/tmp}/sumi-cold.XXXXXX")
# What the programs write (preferences, recent files, caches) stays beside the runtime directory.
export XDG_CONFIG_HOME="$SUMI_RUNTIME_DIR/xdg/config" XDG_DATA_HOME="$SUMI_RUNTIME_DIR/xdg/data" XDG_CACHE_HOME="$SUMI_RUNTIME_DIR/xdg/cache" XDG_STATE_HOME="$SUMI_RUNTIME_DIR/xdg/state"
python3 scripts/privhome.py
# These sessions and the user's do not count each other's memory.
mkdir -m 700 -p "$SUMI_RUNTIME_DIR/session-base" && export SUMI_SESSION_BASE="$SUMI_RUNTIME_DIR/session-base"
sumi=${SUMI_BIN:-$PWD/target/sumi}
trap '"$sumi" session.stop_all >/dev/null 2>&1 || true' EXIT
echo "first start of GIMP (limit 150 s)"
start=$(date +%s)
"$sumi" --session c session.new --backend gimp --width 8 --height 8
echo "COLD GIMP: $(($(date +%s) - start)) s"
"$sumi" --session c session.close
"$sumi" --session w session.new --backend gimp --width 8 --height 8 >/dev/null
echo "second session, profile seeded: $(($(date +%s) - start)) s since the start"
start=$(date +%s)
"$sumi" --session i session.new --backend inkscape --width 8 --height 8
echo "COLD Inkscape: $(($(date +%s) - start)) s"

#!/usr/bin/env bash
# End-to-end suite: builds the CLI, runs crates/sumi-e2e against real GIMP and Inkscape in a
# private temp dir (15-minute limit), then checks that nothing it started is still running.
set -u
cd "$(dirname "$0")/.."
cargo build -p sumi-cli || exit 1

TMP=$(mktemp -d "${TMPDIR:-/var/tmp}/sumi-e2e.XXXXXX")
export TMPDIR="$TMP" SUMI_RUNTIME_DIR="$TMP/runtime" SUMI_E2E=1
mkdir -p "$SUMI_RUNTIME_DIR"
# What the programs write (preferences, recent files, caches) stays in the scratch directory.
export XDG_CONFIG_HOME="$TMP/xdg/config" XDG_DATA_HOME="$TMP/xdg/data" XDG_CACHE_HOME="$TMP/xdg/cache" XDG_STATE_HOME="$TMP/xdg/state"
python3 scripts/privhome.py || exit 2

timeout --kill-after=30 900 cargo test -p sumi-e2e -- --test-threads=1
status=$?

# Only processes whose command line or environment mentions our temp dir count as ours.
leftover() {
  for p in /proc/[0-9]*; do
    pid=${p#/proc/}
    [ "$pid" = "$$" ] && continue
    if tr '\0' ' ' <"$p/cmdline" 2>/dev/null | grep -qF "$TMP" ||
       tr '\0' '\n' <"$p/environ" 2>/dev/null | grep -qF "$TMP"; then
      st=$(awk '{print $3}' "$p/stat" 2>/dev/null)
      [ "$st" = "Z" ] || echo "$pid $(tr '\0' ' ' <"$p/cmdline" | cut -c1-120)"
    fi
  done
}
sleep 1
left=$(leftover)
if [ -n "$left" ]; then
  echo "e2e: processes left running:" >&2
  echo "$left" >&2
  echo "$left" | awk '{print $1}' | xargs -r kill -9 2>/dev/null
  status=1
fi
rm -rf "$TMP"
exit $status

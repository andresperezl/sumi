#!/bin/sh
# Runs blood/conform/corpus/54-script-rooting.json's cases with a build that collects at every allocation
# (scripts/gc-stress.sh) and with the normal build SUMI, and compares the two: a case that answers differently
# reaches a value the collector does not. Run it when the Psychoscript pin moves or a patch touches the collector.
# Under stress every allocation collects, so each CHURN() needs only a few objects (--churn 8).
# Usage: scripts/rooting-stress.sh SUMI CONFORM [WORK]   (WORK: default a new directory under ${TMPDIR:-/var/tmp})
# Exits as conform compare does: 0 when no case differs.
set -eu
[ $# -ge 2 ] || { echo "usage: scripts/rooting-stress.sh SUMI CONFORM [WORK]" >&2; exit 2; }
abs() { case "$1" in /*) echo "$1" ;; *) echo "$PWD/$1" ;; esac; }
new=$(abs "$1")
conform=$(abs "$2")
repo=$(cd "$(dirname "$0")/.." && pwd)
work=${3:-$(mktemp -d "${TMPDIR:-/var/tmp}/rooting-stress.XXXXXX")}
mkdir -p "$work"
work=$(cd "$work" && pwd)

if [ ! -x "$work/sumi-stress" ]; then
  rm -rf "$work/tree"
  sh "$repo/scripts/gc-stress.sh" "$work/tree"
  (cd "$work/tree/blood" && blood build sumi.main --release -o "$work/sumi-stress")
fi

rm -rf "$work/corpus" "$work/a" "$work/b" "$work/work-a" "$work/work-b" "$work/expected"
mkdir -p "$work/corpus" "$work/a"
python3 -I "$repo/scripts/gen-rooting-corpus.py" --churn 8 --out "$work/corpus/54-script-rooting.json"
ln -s "$repo/blood/conform/expected" "$work/expected"
echo "rooting-stress: recording $new in $work/a/records"
"$conform" record "$new" "$work/corpus" "$work/a/records" "$work/work-a"
echo "rooting-stress: recording the stress build in $work/b"
"$conform" record "$work/sumi-stress" "$work/corpus" "$work/b" "$work/work-b"
"$conform" compare "$work/a/records" "$work/b" "$repo/blood/conform/ignore"

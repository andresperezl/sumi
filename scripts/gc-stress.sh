#!/bin/sh
# Makes DIR a copy of this checkout's Blood workspace (as on disk) in which Psychoscript collects at every
# meter turn and every charge, for the stress pass in blood/patches/psychoscript/README.md. The switch is
# a source constant, false in the checkout, so no build of the product can turn it on.
# Usage: scripts/gc-stress.sh DIR, then build or test in DIR/blood as usual.
# Expected differences from a run without stress (artifacts, not faults):
# - the engine test at hostile_tests.blood:248 expects a full 32-entry regex cache, which every collection empties;
# - corpus cases whose loops allocate a lot hit their timeout, since collecting at every allocation makes them
#   quadratic (on 02a9545: script/garbage discarded_arrays_1m_default_heap and discarded_strings_200k_heap_64,
#   script/limits a_result_too_large_for_the_heap_says_so 2 and five_million_temporary_objects). A timeout is an artifact; a wrong result is a fault.
set -eu
dir=$1
repo=$(cd "$(dirname "$0")/.." && pwd)
[ ! -e "$dir" ] || { echo "gc-stress: $dir exists" >&2; exit 1; }
# The build reads only blood/; the copy leaves out build stores, caches and outputs, and needs no git, so a
# checkout made before git was installed or an unpacked archive works too.
for f in blood/workspace.blood blood/sumi/package.blood blood/vendor/psychoscript/src/vm/gc.blood; do
  [ -f "$repo/$f" ] || { echo "gc-stress: $repo/$f is missing: run it from a sumi checkout or archive" >&2; exit 1; }
done
mkdir -p "$dir"
tar -C "$repo" -cf - --exclude=.git --exclude=.blood --exclude=target --exclude=dist --exclude=__pycache__ \
  --exclude='*.pyc' --exclude=pkg-mutation.lock blood | tar -xf - -C "$dir"
[ -f "$dir/blood/sumi/package.blood" ] || { echo "gc-stress: the copy in $dir has no blood/sumi/package.blood" >&2; exit 1; }
# Packages package.lock pins, when this checkout keeps them in the workspace rather than in BLOOD_PKG_CACHE.
if [ -d "$repo/blood/.blood/pkgs" ]; then mkdir -p "$dir/blood/.blood" && cp -R "$repo/blood/.blood/pkgs" "$dir/blood/.blood/pkgs"; fi
gc="$dir/blood/vendor/psychoscript/src/vm/gc.blood"
sed -i 's/^priv const GC_STRESS: bool = false$/priv const GC_STRESS: bool = true/' "$gc"
grep -q '^priv const GC_STRESS: bool = true$' "$gc" || { echo "gc-stress: switch not found in $gc" >&2; exit 1; }
echo "gc-stress: $dir/blood collects at every trigger"

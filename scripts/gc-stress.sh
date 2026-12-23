#!/bin/sh
# Makes DIR a copy of this checkout's Blood workspace (as on disk) in which Psychoscript collects at every
# meter turn and every charge, for the stress pass in blood/patches/psychoscript/README.md. The switch is
# a source constant, false in the checkout, so no build of the product can turn it on.
# Usage: scripts/gc-stress.sh DIR, then build or test in DIR/blood as usual.
# Expected differences from a run without stress (artifacts, not faults):
# - the engine test at hostile_tests.blood:248 expects a full 32-entry regex cache, which every collection empties;
# - corpus cases whose loops allocate a lot hit their timeout, since collecting at every allocation makes them
#   quadratic (on 02a9545: script/garbage discarded_arrays_1m_default_heap and discarded_strings_200k_heap_64,
#   script/limits a_result_too_large_for_the_heap_says_so 2). A timeout is an artifact; a wrong result is a fault.
set -eu
dir=$1
repo=$(cd "$(dirname "$0")/.." && pwd)
[ ! -e "$dir" ] || { echo "gc-stress: $dir exists" >&2; exit 1; }
mkdir -p "$dir"
(cd "$repo" && git ls-files -z --cached --others --exclude-standard blood | xargs -0 tar -cf - --no-recursion) | tar -xf - -C "$dir"
mkdir -p "$dir/blood/.blood" && cp -R "$repo/blood/.blood/pkgs" "$dir/blood/.blood/pkgs"
gc="$dir/blood/vendor/psychoscript/src/vm/gc.blood"
sed -i 's/^priv const GC_STRESS: bool = false$/priv const GC_STRESS: bool = true/' "$gc"
grep -q '^priv const GC_STRESS: bool = true$' "$gc" || { echo "gc-stress: switch not found in $gc" >&2; exit 1; }
echo "gc-stress: $dir/blood collects at every trigger"

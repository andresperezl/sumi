#!/bin/sh
# Makes DIR a copy of this checkout's Blood workspace whose sumi traps where a call asks it to, and builds
# DIR/sumi from it, for the tests of what a fault inside sumi costs (blood/e2e/src/trap_tests.blood). The switch
# is a source constant, false in the checkout, so no build of the product can turn it on.
# Usage: scripts/trap-build.sh DIR, then: E2E_TAG=trap SUMI_BIN=DIR/sumi blood/e2e/run
set -eu
sh "$(dirname "$0")/copy-blood.sh" "$1"
dir=$(cd "$1" && pwd)
f="$dir/blood/vendor/psychoscript/src/trap_switch.blood"
sed -i 's/^pub const TRAP_SWITCH: bool = false$/pub const TRAP_SWITCH: bool = true/' "$f"
grep -q '^pub const TRAP_SWITCH: bool = true$' "$f" || { echo "trap-build: switch not found in $f" >&2; exit 1; }
cd "$dir/blood"
blood build sumi.main --release -o "$dir/sumi"

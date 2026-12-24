#!/bin/sh
# Makes DIR a copy of this checkout's Blood workspace whose sumi traps where a call asks it to and waits where a test
# asks it to, and builds DIR/sumi from it, for the tests of what a fault inside sumi costs and of when a cancel arrives
# (blood/e2e/src/trap_tests.blood, cancel_tests.blood). The switches are source constants, false in the checkout, so no
# build of the product can turn them on.
# Usage: scripts/trap-build.sh DIR, then: E2E_TAG=trap SUMI_BIN=DIR/sumi blood/e2e/run
set -eu
sh "$(dirname "$0")/copy-blood.sh" "$1"
dir=$(cd "$1" && pwd)
switch_on() {
  sed -i "s/^pub const $1: bool = false\$/pub const $1: bool = true/" "$2"
  grep -q "^pub const $1: bool = true\$" "$2" || { echo "trap-build: switch not found in $2" >&2; exit 1; }
}
switch_on TRAP_SWITCH "$dir/blood/vendor/psychoscript/src/trap_switch.blood"
switch_on PAUSE_SWITCH "$dir/blood/sumi/src/pause_switch.blood"
cd "$dir/blood"
blood build sumi.main --release -o "$dir/sumi"

#!/bin/sh
# Copies this checkout's Blood workspace (as on disk) to DIR, for the builds that turn a test switch on
# (scripts/gc-stress.sh, scripts/trap-build.sh).
# Usage: scripts/copy-blood.sh DIR
set -eu
dir=$1
repo=$(cd "$(dirname "$0")/.." && pwd)
[ ! -e "$dir" ] || { echo "copy-blood: $dir exists" >&2; exit 1; }
# The build reads only blood/; the copy leaves out build stores, caches and outputs, and needs no git, so a
# checkout made before git was installed or an unpacked archive works too.
for f in blood/workspace.blood blood/sumi/package.blood blood/vendor/psychoscript/src/vm/gc.blood; do
  [ -f "$repo/$f" ] || { echo "copy-blood: $repo/$f is missing: run it from a sumi checkout or archive" >&2; exit 1; }
done
mkdir -p "$dir"
tar -C "$repo" -cf - --exclude=.git --exclude=.blood --exclude=target --exclude=dist --exclude=__pycache__ \
  --exclude='*.pyc' --exclude=pkg-mutation.lock blood | tar -xf - -C "$dir"
[ -f "$dir/blood/sumi/package.blood" ] || { echo "copy-blood: the copy in $dir has no blood/sumi/package.blood" >&2; exit 1; }
# Packages package.lock pins, when this checkout keeps them in the workspace rather than in BLOOD_PKG_CACHE.
if [ -d "$repo/blood/.blood/pkgs" ]; then mkdir -p "$dir/blood/.blood" && cp -R "$repo/blood/.blood/pkgs" "$dir/blood/.blood/pkgs"; fi

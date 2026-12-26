#!/bin/sh
# Records the conform corpus with the last release (its published Linux archive, checked against the pinned sum) and
# with a new build, both on this machine, then compares them with blood/conform/ignore.txt and blood/conform/expected.
# The rooting cases (corpus/54-script-rooting.json) are compared instead with Node's answers in
# blood/conform/rooting/reference, with blood/conform/rooting/expected for the new build's known faults.
# Usage: scripts/conform-pair.sh SUMI CONFORM [WORK]   (WORK: default a new directory under ${TMPDIR:-/var/tmp})
# Exits 0 when no case differs.
set -eu
# The last release and its line in SHA256SUMS. After a release: change both and delete the answers in blood/conform/expected.
version=0.10.0
sum=2112afe31221d799a564b692fe5c1a62a256e78887a57b091d7145cd6fa647d2

[ $# -ge 2 ] || { echo "usage: scripts/conform-pair.sh SUMI CONFORM [WORK]" >&2; exit 2; }
abs() { case "$1" in /*) echo "$1" ;; *) echo "$PWD/$1" ;; esac; }
new=$(abs "$1")
conform=$(abs "$2")
repo=$(cd "$(dirname "$0")/.." && pwd)
work=${3:-$(mktemp -d "${TMPDIR:-/var/tmp}/conform-pair.XXXXXX")}
mkdir -p "$work"
work=$(cd "$work" && pwd)

name=sumi-$version-linux-x86_64
old="$work/$name/bin/sumi"
if [ ! -x "$old" ]; then
  curl -fsSL --retry 5 --retry-delay 15 --retry-all-errors "https://github.com/andresperezl/sumi/releases/download/v$version/$name.tar.gz" -o "$work/$name.tar.gz"
  echo "$sum  $work/$name.tar.gz" | sha256sum -c >/dev/null || { echo "conform-pair: $name.tar.gz does not match its pinned sum" >&2; exit 1; }
  tar -xzf "$work/$name.tar.gz" --no-same-owner -C "$work"
fi

# compare reads the answers changed on purpose from expected/ beside the first record.
rm -rf "$work/a" "$work/b" "$work/work-a" "$work/work-b" "$work/corpus"
mkdir -p "$work/a" "$work/corpus"
ln -s "$repo/blood/conform/expected" "$work/a/expected"
for f in "$repo"/blood/conform/corpus/*.json; do
  [ "${f##*/}" = 54-script-rooting.json ] || ln -s "$f" "$work/corpus/"
done
rc=0
echo "conform-pair: recording $version in $work/a/records"
"$conform" record "$old" "$work/corpus" "$work/a/records" "$work/work-a" || rc=$?
echo "conform-pair: recording $new in $work/b"
"$conform" record "$new" "$repo/blood/conform/corpus" "$work/b" "$work/work-b" || rc=$?
"$conform" compare "$work/a/records" "$work/b" "$repo/blood/conform/ignore.txt" || rc=$?
echo "conform-pair: the rooting cases against Node's answers"
"$conform" compare "$repo/blood/conform/rooting/reference" "$work/b" "$repo/blood/conform/rooting/ignore.txt" || rc=$?
exit $rc

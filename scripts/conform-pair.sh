#!/bin/sh
# Records the conform corpus with sumi 0.4.1 (its published Linux release, checked against the pinned sum) and
# with a new build, both on this machine, then compares them with blood/conform/ignore and blood/conform/expected.
# Both answer with this machine's GIMP, Inkscape and fonts, so only what changed between the versions shows.
# The rooting cases (corpus/54-script-rooting.json) are compared instead with Node's answers in
# blood/conform/rooting/reference, with blood/conform/rooting/expected for the new build's known faults.
# Usage: scripts/conform-pair.sh SUMI CONFORM [WORK]   (WORK: default a new directory under ${TMPDIR:-/var/tmp})
# Exits 0 when no case differs.
set -eu
url=https://github.com/andresperezl/sumi/releases/download/v0.4.1/sumi-0.4.1-linux-x86_64.tar.gz
sum=5da56859b3f4649193342a946eb0a13cbba6105a2652c15535c8292265995f81

[ $# -ge 2 ] || { echo "usage: scripts/conform-pair.sh SUMI CONFORM [WORK]" >&2; exit 2; }
abs() { case "$1" in /*) echo "$1" ;; *) echo "$PWD/$1" ;; esac; }
new=$(abs "$1")
conform=$(abs "$2")
repo=$(cd "$(dirname "$0")/.." && pwd)
work=${3:-$(mktemp -d "${TMPDIR:-/var/tmp}/conform-pair.XXXXXX")}
mkdir -p "$work"
work=$(cd "$work" && pwd)

if [ ! -x "$work/sumi-0.4.1-linux-x86_64/bin/sumi" ]; then
  curl -fsSL "$url" -o "$work/sumi-0.4.1.tar.gz"
  echo "$sum  $work/sumi-0.4.1.tar.gz" | sha256sum -c >/dev/null || { echo "conform-pair: $url does not match its pinned sum" >&2; exit 1; }
  tar -xzf "$work/sumi-0.4.1.tar.gz" --no-same-owner -C "$work"
fi
old="$work/sumi-0.4.1-linux-x86_64/bin/sumi"
[ "$("$old" --version)" = "sumi 0.4.1" ] || { echo "conform-pair: $old is not sumi 0.4.1" >&2; exit 1; }

# Three line-breaking cases measure Thai, Khmer and Myanmar text; without a font for it they answer not_measured
# where expected/ has 0.5.0's measured answer.
missing=""
for l in th km my; do [ -n "$(fc-list ":lang=$l" family 2>/dev/null | head -n 1)" ] || missing="$missing $l"; done
if [ -n "$missing" ]; then
  echo "conform-pair: fontconfig has no font for:$missing. dom/linebreak/brackets_marks_and_southeast_asian_words/5, 7 and 8" >&2
  echo "  will differ for that reason. blood/conform/corpus/README.md names the fonts" >&2
fi

# compare reads the chosen 0.5.0 answers from expected/ beside the first record; record reads a case's chosen notes
# from expected/ beside its corpus.
rm -rf "$work/a" "$work/b" "$work/work-a" "$work/work-b" "$work/corpus" "$work/expected"
mkdir -p "$work/a" "$work/corpus"
ln -s "$repo/blood/conform/expected" "$work/a/expected"
ln -s "$repo/blood/conform/expected" "$work/expected"
for f in "$repo"/blood/conform/corpus/*.json; do
  [ "${f##*/}" = 54-script-rooting.json ] || ln -s "$f" "$work/corpus/"
done
echo "conform-pair: recording 0.4.1 in $work/a/records"
# 0.4.1 does not know SUMI_SESSION_BASE; this keeps its sessions out of the user's registry, with the same records.
rt=$(mktemp -d "${TMPDIR:-/var/tmp}/cp.XXXXXX")
trap 'rm -rf "$rt"' EXIT
XDG_RUNTIME_DIR=$rt "$conform" record "$old" "$work/corpus" "$work/a/records" "$work/work-a"
echo "conform-pair: recording $new in $work/b"
"$conform" record "$new" "$repo/blood/conform/corpus" "$work/b" "$work/work-b"
rc=0
"$conform" compare "$work/a/records" "$work/b" "$repo/blood/conform/ignore" || rc=$?
echo "conform-pair: the rooting cases against Node's answers"
"$conform" compare "$repo/blood/conform/rooting/reference" "$work/b" "$repo/blood/conform/rooting/ignore.txt" || rc=$?
exit $rc

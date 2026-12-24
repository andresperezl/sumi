#!/usr/bin/env bash
# Tests install.sh with a release built by scripts/build-release.sh, in temporary directories: install,
# run, install again, update, refusals, uninstall. With GIMP and Inkscape installed it also draws;
# SUMI_TEST_HOSTS=1 makes that a requirement. Runs on Linux and macOS.
# Usage: scripts/test-install.sh [DIR]   (DIR holds the archive and SHA256SUMS; default dist)
set -euo pipefail
release=$(cd "${1:-dist}" && pwd)
repo=$(cd "$(dirname "$0")/.." && pwd)
t=$(mktemp -d)
# private-home: HOME is a scratch directory here, so nothing the programs write reaches the real one.
export HOME="$t/home" SUMI_RUNTIME_DIR="$t/run" SUMI_RELEASE_URL="$release"
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME XDG_STATE_HOME SUMI_PREFIX SUMI_INSTALL SUMI_INSTALL_VERSION
mkdir "$HOME"
# These sessions and the user's do not count each other's memory.
mkdir -m 700 -p "$t/session-base" && export SUMI_SESSION_BASE="$t/session-base"
sumi="$HOME/.local/bin/sumi"
prefix="$HOME/.local/share/sumi"
trap '[ ! -x "$sumi" ] || "$sumi" session.stop_all >/dev/null 2>&1 || true; rm -rf "$t"' EXIT

fail() { echo "FAIL: $*" >&2; exit 1; }
ok() { echo "ok: $*"; }
install() { sh "$repo/install.sh" "$@"; }
refused() { # refused WORDS [ARGS]: the install fails and says WORDS
  local words=$1; shift
  if out=$(install "$@" 2>&1); then fail "expected a refusal: $words"; fi
  grep -qF -- "$words" <<<"$out" || fail "expected '$words', got: $out"
}

case "$(uname -s)" in Darwin) platform=macos-arm64 ;; *) platform=linux-x86_64 ;; esac
archive=$(basename "$release"/sumi-*-$platform.tar.gz)
version=${archive#sumi-}; version=${version%-$platform.tar.gz}

install
[ "$("$sumi" --version)" = "sumi $version" ] || fail "wrong version"
[ -f "$prefix/current/skills/sumi/SKILL.md" ] || fail "no skill"
[ -f "$prefix/current/opencode-panel/gui/plugin.toml" ] && [ -f "$prefix/current/opencode-panel/src/index.ts" ] || fail "no OpenCode panel"
[ -s "$prefix/current/THIRD-PARTY-LICENSES" ] || fail "no licences"
[ ! -e "$HOME/.sumi" ] || fail "installing made ~/.sumi"
ok "installed $version"

if [ "$platform" = macos-arm64 ]; then
  bin=$prefix/current/bin/sumi
  ! xattr -p com.apple.quarantine "$bin" >/dev/null 2>&1 || fail "the installed binary is marked as downloaded"
  codesign -dv "$bin" 2>&1 | grep -q "Signature=adhoc" || fail "the binary has no ad-hoc signature"
  ok "not marked as downloaded, signed ad hoc by the linker"
fi

if "$sumi" doctor >/dev/null; then
  "$sumi" --session t session.new --backend gimp --width 64 --height 64 >/dev/null
  "$sumi" --session t script - --root "$t" <<<"gimp.layer.new({name:'a', fill:'#c03020'}); return 1" >/dev/null
  "$sumi" --session t doc.export --path "$t/a.png" >/dev/null
  "$sumi" --session u session.new --backend inkscape --width 64 --height 64 >/dev/null
  "$sumi" --session u script - --root "$t" <<<"svg.el('rect',{width:9,height:9}); return 1" >/dev/null
  "$sumi" --session u doc.export --path "$t/b.png" >/dev/null
  [ -s "$t/a.png" ] && [ -s "$t/b.png" ] || fail "nothing drawn"
  "$sumi" session.stop_all >/dev/null
  ok "a session in each program"
elif [ "${SUMI_TEST_HOSTS:-}" = 1 ]; then
  "$sumi" doctor --pretty >&2 || true
  fail "SUMI_TEST_HOSTS=1, but sumi doctor does not find GIMP and Inkscape"
else
  "$sumi" --session t session.ping >/dev/null
  "$sumi" --session t session.close >/dev/null
  ok "a session without a document (GIMP or Inkscape is missing here)"
fi

grep -q "already installed" <<<"$(install)" || fail "installed twice"
rm "$sumi"
install --version "$version" >/dev/null
[ -x "$sumi" ] || fail "the link did not come back"
ok "installed over itself"

# An older version in place: updated, kept, and dropped by the update after that.
mv "$prefix/versions/$version" "$prefix/versions/0.0.1"
ln -sfn versions/0.0.1 "$prefix/current"
mkdir "$prefix/versions/0.0.0"
grep -q "keep using 0.0.1" <<<"$(install)" || fail "no word about the previous version"
[ "$(readlink "$prefix/current")" = "versions/$version" ] || fail "current was not moved"
[ -d "$prefix/versions/0.0.1" ] || fail "the previous version is gone"
[ ! -e "$prefix/versions/0.0.0" ] || fail "an old version stayed"
ok "updated"

refused "is $version, not 9.9.9" --version 9.9.9
SUMI_RELEASE_URL='' refused "not a version" --version ../../x
mkdir "$t/bad"
cp "$release/$archive" "$t/bad/"
echo "$(printf '%064d' 0)  $archive" > "$t/bad/SHA256SUMS"
SUMI_RELEASE_URL="$t/bad" refused "checksum mismatch"
SUMI_RELEASE_URL="$t/nowhere" refused "no release at"
[ "$("$sumi" --version)" = "sumi $version" ] || fail "a refused install broke the one in place"
[ -z "$(find "$prefix/versions" -maxdepth 1 -name '.install*')" ] || fail "temporary files stayed"
ok "refusals leave the install alone"

# Sessions of another version: a running or parked one stops the switch, a closed one or a dead daemon does not.
manifest() { # manifest NAME STATE BUILD PID
  mkdir -p "$SUMI_RUNTIME_DIR/sessions/$1"
  printf '{\n  "name": "%s",\n  "state": "%s",\n  "pid": %s,\n  "protocol": 1,\n  "build": "%s"\n}\n' "$1" "$2" "$4" "$3" > "$SUMI_RUNTIME_DIR/sessions/$1/manifest.json"
}
sleep 300 & alive=$!
true & dead=$!; wait "$dead"
manifest old-parked parked "sumi 0.4.1" null
refused "old-parked (parked, sumi 0.4.1)"
rm -r "$SUMI_RUNTIME_DIR/sessions/old-parked"
manifest old-running running "sumi 0.4.1" "$alive"
refused "session.close"
manifest old-running running "sumi 0.4.1" "$dead"
manifest old-closed stopped "sumi 0.4.1" null
manifest same parked "sumi $version" null
install >/dev/null || fail "refused for a dead daemon, a closed session or one of this version"
kill "$alive"
rm -r "$SUMI_RUNTIME_DIR/sessions/old-running" "$SUMI_RUNTIME_DIR/sessions/old-closed" "$SUMI_RUNTIME_DIR/sessions/same"
ok "sessions of another version that run or are parked stop the switch"

if [ "$platform" = linux-x86_64 ]; then
  printf 'flags\t\t: fpu sse sse2 ssse3 sse4_1 sse4_2 avx\n' > "$t/old-cpu"
  SUMI_TEST_CPUINFO="$t/old-cpu" refused "sumi 0.4.1 is the last version for it"
  SUMI_TEST_CPUINFO="$t/old-cpu" refused "is $version, not 0.4.1" --version 0.4.1
  ok "a CPU without AVX2 is pointed at 0.4.1, and 0.4.1 is not refused for it"
fi

mkdir -p "$t/own/bin" "$t/own/data"
echo mine > "$t/own/bin/sumi"
SUMI_INSTALL="$t/own/bin" SUMI_PREFIX="$t/fresh" refused "was not made by this script"
echo mine > "$t/own/data/file"
SUMI_PREFIX="$t/own/data" refused "was not made by this script"
SUMI_INSTALL="$t/own/bin" SUMI_PREFIX="$t/own/data" install uninstall >/dev/null
[ "$(cat "$t/own/bin/sumi" "$t/own/data/file")" = "mine
mine" ] || fail "touched files that are not sumi's"
[ ! -e "$t/fresh" ] || fail "a refused install left its directory"
ok "other people's files stay"

install uninstall
[ ! -e "$prefix" ] || fail "$prefix is still there"
# What is left in the home after doctor, a session in each program and uninstalling: only the caches
# the libraries under GIMP and Inkscape keep for any program that uses them.
left=$(cd "$HOME" && find . ! -type d | sed 's|^\./||' | grep -vE '^(\.cache/(fontconfig|babl|gegl-0\.4)|Library/Caches/GIMP/3\.2/fontconfig)/' || true)
[ -z "$left" ] || fail "left in the home: $left"
ok "uninstalled; only library caches are left in the home"

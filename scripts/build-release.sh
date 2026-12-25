#!/usr/bin/env bash
# Builds a release of the committed state (HEAD) for this system into DIR (default dist/): the archive
# install.sh unpacks, and its line in SHA256SUMS (the lines of other systems' archives there stay).
# Needs git, curl and Clang 16 or newer. The release workflow runs this same script.
# Usage: scripts/build-release.sh [DIR]
#
# On Linux the binary must start on any distribution with glibc 2.36 or newer, as install.sh checks: it binds
# fmod to its old version (blood/sumi/c/fmod_compat.c), and scripts/check-glibc.sh refuses a binary that needs
# a newer glibc symbol. Blood builds for x86-64-v3 (AVX2). On macOS it builds for Apple silicon.
set -euo pipefail
glibc=2.36
blood_version=0.0.22
blood_install=https://github.com/anomalyco/blood/raw/0d07ddcf89721ce27cff19f8a346029fc0f28937/tools/install/install.sh

out=${1:-dist}
mkdir -p "$out"
out=$(cd "$out" && pwd)
cd "$(dirname "$0")/.."
if [ -n "$(git status --porcelain)" ]; then
  echo "note: uncommitted changes are not in this release" >&2
fi
version=$(git show HEAD:blood/sumi/src/protocol.blood | sed -n 's/^pub fn build_id() -> str { "sumi \(.*\)" }$/\1/p')
[ -n "$version" ] || { echo "no version in blood/sumi/src/protocol.blood (build_id)" >&2; exit 1; }
case "$(uname -s)" in
  Linux) platform=linux-x86_64 ;;
  Darwin) platform=macos-arm64 ;;
  *) echo "builds on Linux and macOS only" >&2; exit 1 ;;
esac
name=sumi-$version-$platform

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/src" "$work/home" "$work/$name"
git archive HEAD | tar -x -C "$work/src"

# Blood and its packages at their pins, the binary, the skill, the OpenCode panel, the licences of everything
# compiled in.
build='
    curl -fsSL --retry 5 --retry-delay 15 --retry-all-errors "$BLOOD_INSTALL" -o "$HOME/blood-install.sh"
    sh "$HOME/blood-install.sh" --version "$BLOOD_VERSION" >/dev/null
    export PATH="$HOME/.blood/bin:$PATH"
    for attempt in 1 2 3 4 5; do
      (cd blood && blood pkg fetch) && break
      [ "$attempt" = 5 ] && exit 1
      sleep 15
    done
    (cd blood && blood build sumi.main --release -o "$RELEASE"/bin/sumi)
    mkdir -p "$RELEASE"/skills
    cp -R skills/sumi "$RELEASE"/skills/sumi
    mkdir -p "$RELEASE"/opencode-panel
    cp -R opencode-panel/package.json opencode-panel/README.md opencode-panel/src opencode-panel/gui "$RELEASE"/opencode-panel/
    cp LICENSE "$RELEASE"/LICENSE
    blood=$HOME/.blood/toolchains/v$BLOOD_VERSION
    {
      cat THIRD-PARTY-NOTICES.md
      printf "\n==== Psychoscript: LICENSE\n\n"
      cat blood/vendor/psychoscript/LICENSE
      printf "\n==== Blood v%s, its standard library, runtime and packages: LICENSE\n\n" "$BLOOD_VERSION"
      cat "$blood"/LICENSE
      printf "\n==== Blood: THIRD-PARTY-NOTICES.md, with the licence texts of the works it derives from\n\n"
      cat "$blood"/THIRD-PARTY-NOTICES.md
      printf "\n==== UNICODE-LICENSE.txt\n\n"
      cat "$blood"/UNICODE-LICENSE.txt
    } > "$RELEASE"/THIRD-PARTY-LICENSES
  '
(cd "$work/src" && HOME="$work/home" RELEASE="$work/$name" BLOOD_VERSION="$blood_version" \
  BLOOD_INSTALL="$blood_install" sh -euc "$build")

if [ "$platform" = linux-x86_64 ]; then
  needs=$(scripts/check-glibc.sh "$work/$name/bin/sumi" "$glibc")
else
  needs="macOS $(otool -l "$work/$name/bin/sumi" | awk '/LC_BUILD_VERSION/ { f = 1 } f && $1 == "minos" { print $2; exit }')"
fi

rm -f "$out"/sumi-*-"$platform".tar.gz
chmod -R u=rwX,go=rX "$work/$name"
if [ "$platform" = linux-x86_64 ]; then
  tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$(git log -1 --format=%ct)" \
    -C "$work" -cf - "$name" | gzip -9n > "$out/$name.tar.gz"
  sum=$(sha256sum < "$out/$name.tar.gz")
else
  # bsdtar: the same order, owner and times every build.
  find "$work/$name" -exec touch -h -t "$(date -r "$(git log -1 --format=%ct)" +%Y%m%d%H%M.%S)" {} +
  (cd "$work" && find "$name" | LC_ALL=C sort | tar --uid 0 --gid 0 --uname '' --gname '' -n -cf - -T -) |
    gzip -9n > "$out/$name.tar.gz"
  sum=$(shasum -a 256 < "$out/$name.tar.gz")
fi
{
  grep -v -- "-$platform\.tar\.gz\$" "$out/SHA256SUMS" 2>/dev/null || true
  echo "${sum%% *}  $name.tar.gz"
} | LC_ALL=C sort -k 2 > "$out/SHA256SUMS.new"
mv "$out/SHA256SUMS.new" "$out/SHA256SUMS"
echo "$out/$name.tar.gz ($(du -h "$out/$name.tar.gz" | cut -f 1), needs $needs)"

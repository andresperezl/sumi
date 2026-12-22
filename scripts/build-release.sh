#!/usr/bin/env bash
# Builds a release of the committed state (HEAD) for this system into DIR (default dist/): the archive
# install.sh unpacks, and its line in SHA256SUMS (the lines of other systems' archives there stay).
# Needs git, and on Linux docker. The release workflow runs this same script on each system.
# Usage: scripts/build-release.sh [DIR]
#        scripts/build-release.sh windows [DIR]   the Windows zip instead, on Windows (build-release.ps1)
#
# On Linux it builds in Debian 12, so the binary starts on any distribution with glibc 2.36 or newer;
# install.sh checks for the same number. On macOS it builds for Apple silicon and macOS 11 or newer.
set -euo pipefail
image=rust:1.100.1-slim-bookworm
glibc=2.36

if [ "${1:-}" = windows ]; then
  exec powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$(dirname "$0")/build-release.ps1" "${2:-dist}"
fi

out=${1:-dist}
mkdir -p "$out"
out=$(cd "$out" && pwd)
cd "$(dirname "$0")/.."
if [ -n "$(git status --porcelain)" ]; then
  echo "note: uncommitted changes are not in this release" >&2
fi
version=$(git show HEAD:Cargo.toml | sed -n 's/^version = "\(.*\)"$/\1/p' | head -n 1)
[ -n "$version" ] || { echo "no version in Cargo.toml" >&2; exit 1; }
case "$(uname -s)" in
  Linux) platform=linux-x86_64 triple=x86_64-unknown-linux-gnu ;;
  Darwin) platform=macos-arm64 triple=aarch64-apple-darwin ;;
  *) echo "builds on Linux and macOS only" >&2; exit 1 ;;
esac
name=sumi-$version-$platform

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/src" "$work/cargo" "$work/target" "$work/$name"
git archive HEAD | tar -x -C "$work/src"

# The same steps in both: the binary, the skill, the OpenCode panel, the licences of everything compiled in.
build='
    cargo build --release --locked -p sumi-cli
    mkdir -p "$RELEASE"/bin "$RELEASE"/skills
    cp "$CARGO_TARGET_DIR"/release/sumi "$RELEASE"/bin/sumi
    cp -R skills/sumi "$RELEASE"/skills/sumi
    mkdir -p "$RELEASE"/opencode-panel
    cp -R opencode-panel/package.json opencode-panel/README.md opencode-panel/src opencode-panel/gui "$RELEASE"/opencode-panel/
    cp LICENSE "$RELEASE"/LICENSE
    # The licences of everything compiled in.
    {
      echo "sumi contains the following third-party software."
      printf "\n==== linkedom and the packages bundled with it\n\n"
      cat crates/sumi-script/vendor/LICENSE.linkedom crates/sumi-script/vendor/LICENSE.bundled
      cargo tree --locked -p sumi-cli -e normal --prefix none --target "$TRIPLE" -f "{p}|{l}" |
        sort -u | while IFS="|" read -r package license; do
          case "$package" in sumi-*) continue ;; esac
          crate=$(echo "$package" | cut -d " " -f 1)
          crate=$crate-$(echo "$package" | cut -d " " -f 2 | sed "s/^v//")
          printf "\n==== %s (%s)\n" "$crate" "$license"
          find "$CARGO_HOME"/registry/src/*/"$crate" -type f \( -iname "LICEN[SC]E*" -o -iname "COPYING*" -o -iname "NOTICE*" \) |
            sort | while read -r file; do printf "\n"; cat "$file"; done
        done
    } > "$RELEASE"/THIRD-PARTY-LICENSES
  '
if [ "$platform" = linux-x86_64 ]; then
  docker run --rm --platform linux/amd64 --user "$(id -u):$(id -g)" \
    -v "$work/src:/src" -v "$work/target:/target" -v "$work/cargo:/cargo" -v "$work/$name:/release" -w /src \
    -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/target -e RELEASE=/release -e TRIPLE="$triple" \
    -e CARGO_PROFILE_RELEASE_STRIP=debuginfo -e HOME=/tmp \
    "$image" sh -euc "$build"
else
  (cd "$work/src" && CARGO_HOME="$work/cargo" CARGO_TARGET_DIR="$work/target" RELEASE="$work/$name" \
    TRIPLE="$triple" MACOSX_DEPLOYMENT_TARGET=11.0 CARGO_PROFILE_RELEASE_STRIP=debuginfo sh -euc "$build")
fi

if [ "$platform" = linux-x86_64 ]; then
  needs=$(grep -aoE 'GLIBC_[0-9]+\.[0-9]+' "$work/$name/bin/sumi" | sort -Vu | tail -n 1)
  if [ "$(printf '%s\n' "GLIBC_$glibc" "$needs" | sort -V | tail -n 1)" != "GLIBC_$glibc" ]; then
    echo "the binary needs $needs, more than install.sh checks for" >&2
    exit 1
  fi
else
  needs="macOS $(otool -l "$work/$name/bin/sumi" | awk '/LC_BUILD_VERSION/ { f = 1 } f && $1 == "minos" { print $2; exit }')"
  [ "$needs" = "macOS 11.0" ] || { echo "the binary needs $needs, not macOS 11.0" >&2; exit 1; }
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

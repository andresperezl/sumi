#!/usr/bin/env bash
# Builds a release of the committed state (HEAD) into DIR (default dist/): the archive install.sh
# unpacks, and SHA256SUMS. Needs git and docker. The release workflow runs this same script.
# Usage: scripts/build-release.sh [DIR]
#
# Built in Debian 12, so the binary starts on any distribution with glibc 2.36 or newer; install.sh
# checks for the same number.
set -euo pipefail
image=rust:1.100.1-slim-bookworm
glibc=2.36

out=${1:-dist}
mkdir -p "$out"
out=$(cd "$out" && pwd)
cd "$(dirname "$0")/.."
if [ -n "$(git status --porcelain)" ]; then
  echo "note: uncommitted changes are not in this release" >&2
fi
version=$(git show HEAD:Cargo.toml | sed -n 's/^version = "\(.*\)"$/\1/p' | head -n 1)
[ -n "$version" ] || { echo "no version in Cargo.toml" >&2; exit 1; }
name=sumi-$version-linux-x86_64

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/src" "$work/cargo" "$work/target" "$work/$name"
git archive HEAD | tar -x -C "$work/src"

docker run --rm --platform linux/amd64 --user "$(id -u):$(id -g)" \
  -v "$work/src:/src" -v "$work/target:/target" -v "$work/cargo:/cargo" -v "$work/$name:/release" -w /src \
  -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/target -e CARGO_PROFILE_RELEASE_STRIP=debuginfo -e HOME=/tmp \
  "$image" sh -euc '
    cargo build --release --locked -p sumi-cli
    mkdir -p /release/bin /release/skills
    cp /target/release/sumi /release/bin/sumi
    cp -R skills/sumi /release/skills/sumi
    cp LICENSE /release/LICENSE
    # The licences of everything compiled in.
    {
      echo "sumi contains the following third-party software."
      printf "\n==== linkedom and the packages bundled with it\n\n"
      cat crates/sumi-script/vendor/LICENSE.linkedom crates/sumi-script/vendor/LICENSE.bundled
      cargo tree --locked -p sumi-cli -e normal --prefix none --target x86_64-unknown-linux-gnu -f "{p}|{l}" |
        sort -u | while IFS="|" read -r package license; do
          case "$package" in sumi-*) continue ;; esac
          crate=$(echo "$package" | cut -d " " -f 1)
          crate=$crate-$(echo "$package" | cut -d " " -f 2 | sed "s/^v//")
          printf "\n==== %s (%s)\n" "$crate" "$license"
          find /cargo/registry/src/*/"$crate" -type f \( -iname "LICEN[SC]E*" -o -iname "COPYING*" -o -iname "NOTICE*" \) |
            sort | while read -r file; do printf "\n"; cat "$file"; done
        done
    } > /release/THIRD-PARTY-LICENSES
  '

needs=$(grep -aoE 'GLIBC_[0-9]+\.[0-9]+' "$work/$name/bin/sumi" | sort -Vu | tail -n 1)
if [ "$(printf '%s\n' "GLIBC_$glibc" "$needs" | sort -V | tail -n 1)" != "GLIBC_$glibc" ]; then
  echo "the binary needs $needs, more than install.sh checks for" >&2
  exit 1
fi

rm -f "$out"/sumi-*-linux-x86_64.tar.gz "$out/SHA256SUMS"
chmod -R u=rwX,go=rX "$work/$name"
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$(git log -1 --format=%ct)" \
  -C "$work" -cf - "$name" | gzip -9n > "$out/$name.tar.gz"
(cd "$out" && sha256sum "$name.tar.gz" > SHA256SUMS)
echo "$out/$name.tar.gz ($(du -h "$out/$name.tar.gz" | cut -f 1), needs $needs)"

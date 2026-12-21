#!/bin/sh
# Installs sumi for Linux x86_64 from its GitHub releases.
#
#   curl -fsSL https://raw.githubusercontent.com/andresperezl/sumi/main/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/andresperezl/sumi/main/install.sh | sh -s -- --version 0.2.0
#   curl -fsSL https://raw.githubusercontent.com/andresperezl/sumi/main/install.sh | sh -s -- uninstall
#
# SUMI_INSTALL_VERSION  a version to install instead of the latest, as --version
# SUMI_PREFIX           where sumi goes: default ${XDG_DATA_HOME:-~/.local/share}/sumi, holding
#                       versions/<version>/ (bin/, skills/), current -> versions/<version> and
#                       install.json, the receipt
# SUMI_INSTALL          directory for the sumi link: default ~/.local/bin
# SUMI_RELEASE_URL      a directory, or the URL of one, holding a release's archive and SHA256SUMS,
#                       instead of GitHub: a mirror or a local build (scripts/build-release.sh)
#
# The archive must match the release's SHA256SUMS. Both come from GitHub over HTTPS; releases are
# not signed.
#
# An update unpacks the new version beside the old one and swaps current to it in one rename. The
# previous version stays until the next update, because a running session may still use it.
set -eu

repo="andresperezl/sumi"
platform="linux-x86_64"

fail() {
  echo "sumi install: $*" >&2
  exit 1
}

# ours DIR: whether DIR is a prefix this script made.
ours() {
  { [ -f "$1/install.json" ] && grep -q '"app":"sumi"' "$1/install.json"; } ||
    [ "$(ls -A "$1" 2>/dev/null)" = versions ] # stopped before its receipt
}

our_link() {
  [ -L "$link" ] && [ "$(readlink "$link")" = "$prefix/current/bin/sumi" ]
}

uninstall() {
  removed=""
  if our_link; then
    rm -f "$link"
    echo "Removed $link"
    removed=yes
  fi
  if ours "$prefix"; then
    rm -rf "$prefix"
    echo "Removed $prefix"
    removed=yes
  fi
  [ -n "$removed" ] || echo "There is no sumi installed by this script at $prefix."
  echo "Sessions stay in ~/.sumi, and copies of the skill where you put them; remove them yourself if you no longer want them."
}

check_version() {
  case "$1" in
    "" | *[!0-9A-Za-z.-]* | *..* | [!0-9]*) return 1 ;;
    *.*.*) return 0 ;;
    *) return 1 ;;
  esac
}

# fetch NAME: a file of the release into $tmp.
fetch() {
  if [ -d "$base" ]; then
    cp "$base/$1" "$tmp/$1"
  else
    curl -fsSL -o "$tmp/$1" "$base/$1"
  fi
}

check_system() {
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64 | Linux-amd64) ;;
    *) fail "there are builds for Linux x86_64 only, not for $(uname -s) $(uname -m)" ;;
  esac
  libc="$(getconf GNU_LIBC_VERSION 2>/dev/null | sed -n 's/^glibc \([0-9][0-9]*\)\.\([0-9][0-9]*\).*/\1 \2/p')"
  [ -n "$libc" ] || fail "sumi needs a distribution with glibc 2.36 or newer (not musl, as in Alpine)"
  major="${libc% *}"
  minor="${libc#* }"
  if [ "$major" -lt 2 ] || { [ "$major" -eq 2 ] && [ "$minor" -lt 36 ]; }; then
    fail "sumi needs glibc 2.36 or newer; this system has $major.$minor"
  fi
  for tool in curl tar gzip sha256sum; do
    command -v "$tool" >/dev/null 2>&1 || fail "$tool is required"
  done
}

download() {
  expected="$(awk -v f="$archive" '$2 == f { print $1 }' "$tmp/SHA256SUMS")"
  if [ "$previous" = "$version" ] && grep -q "\"sha256\":\"$expected\"" "$prefix/install.json" 2>/dev/null &&
    [ -x "$prefix/current/bin/sumi" ]; then
    echo "sumi $version is already installed."
    return
  fi
  echo "Downloading sumi $version..."
  fetch "$archive" || fail "could not download $base/$archive"
  actual="$(sha256sum < "$tmp/$archive" | cut -d ' ' -f 1)"
  [ "$expected" = "$actual" ] || fail "checksum mismatch for $archive (expected $expected, got $actual)"
  mkdir "$tmp/unpacked"
  tar -xzf "$tmp/$archive" -C "$tmp/unpacked"
  new="$tmp/unpacked/sumi-$version-$platform"
  [ -f "$new/skills/sumi/SKILL.md" ] || fail "$archive is not a sumi release"
  "$new/bin/sumi" --version >/dev/null || fail "the downloaded sumi does not run on this system"

  escaped="$(printf '%s' "$prefix" | sed 's/[\\"]/\\&/g')"
  printf '{"app":"sumi","version":"%s","sha256":"%s","root":"%s"}\n' "$version" "$expected" "$escaped" > "$tmp/install.json"
  if [ -e "$prefix/versions/$version" ]; then
    mv "$prefix/versions/$version" "$tmp/replaced"
  fi
  mv "$new" "$prefix/versions/$version"
  ln -s "versions/$version" "$tmp/current"
  mv -T "$tmp/current" "$prefix/current"
  mv -f "$tmp/install.json" "$prefix/install.json"

  for old in "$prefix"/versions/*; do
    case "${old##*/}" in
      "$version" | "$previous") ;;
      *) rm -rf "$old" ;;
    esac
  done
}

report() {
  echo "Installed $("$link" --version): $link"
  echo "Skill for your agent: $prefix/current/skills/sumi"
  if [ -n "$previous" ] && [ "$previous" != "$version" ]; then
    echo "Sessions already open keep using $previous until they are closed."
  fi
  case ":$PATH:" in
    *":$dir:"*) ;;
    *) echo "$dir is not on your PATH. Add it: export PATH=\"$dir:\$PATH\"" ;;
  esac
  # In a runtime of its own, so that checking leaves nothing in ~/.sumi.
  if checks="$(SUMI_RUNTIME_DIR="$tmp/runtime" "$link" doctor --pretty 2>/dev/null)"; then
    echo "GIMP 3.2 and Inkscape 1.4 were found. Ready."
    return
  fi
  echo
  echo "sumi is installed, but something it needs is missing (sumi doctor):"
  printf '%s\n' "$checks" | awk '
    /"name":/ { name = $0; sub(/.*"name": "/, "", name); sub(/".*/, "", name); bad = 0; optional = 0 }
    /"ok": false/ { bad = 1 }
    /"optional": true/ { optional = 1 }
    /"detail":/ && name != "" {
      detail = $0; sub(/.*"detail": "/, "", detail); sub(/",?$/, "", detail)
      if (bad && !optional) print "  " name ": " detail
    }'
  echo "sumi does not install GIMP or Inkscape. Get GIMP 3.2 and Inkscape 1.4 from your distribution, or point"
  echo "SUMI_GIMP_BINARY (gimp-console) and SUMI_INKSCAPE_BINARY at them. Then run: sumi doctor"
}

main() {
  action=install
  wanted="${SUMI_INSTALL_VERSION:-}"
  usage="usage: install.sh [install|uninstall] [--version VERSION]"
  while [ $# -gt 0 ]; do
    case "$1" in
      install | uninstall) action="$1" ;;
      --version) [ $# -gt 1 ] || fail "$usage"; wanted="$2"; shift ;;
      --version=*) wanted="${1#--version=}" ;;
      *) fail "$usage" ;;
    esac
    shift
  done
  wanted="${wanted#v}"

  prefix="${SUMI_PREFIX:-${XDG_DATA_HOME:-$HOME/.local/share}/sumi}"
  dir="${SUMI_INSTALL:-$HOME/.local/bin}"
  case "$prefix" in /*) ;; *) prefix="$PWD/$prefix" ;; esac
  case "$dir" in /*) ;; *) dir="$PWD/$dir" ;; esac
  prefix="${prefix%/}"
  dir="${dir%/}"
  link="$dir/sumi"

  if [ "$action" = uninstall ]; then
    uninstall
    return
  fi

  check_system
  # Refused before anything is downloaded or changed.
  if [ -e "$prefix" ] && [ -n "$(ls -A "$prefix")" ] && ! ours "$prefix"; then
    fail "$prefix exists and was not made by this script; move it away, or set SUMI_PREFIX"
  fi
  if { [ -e "$link" ] || [ -L "$link" ]; } && ! our_link; then
    fail "$link exists and was not made by this script; move it away, or set SUMI_INSTALL"
  fi

  if [ -n "${SUMI_RELEASE_URL:-}" ]; then
    base="${SUMI_RELEASE_URL%/}"
  elif [ -n "$wanted" ]; then
    check_version "$wanted" || fail "'$wanted' is not a version like 0.1.0"
    base="https://github.com/$repo/releases/download/v$wanted"
  else
    base="https://github.com/$repo/releases/latest/download"
  fi

  mkdir -p "$prefix/versions" "$dir"
  tmp="$(mktemp -d "$prefix/versions/.install.XXXXXX")"
  trap 'rm -rf "$tmp"; rmdir "$prefix/versions" "$prefix" 2>/dev/null || true' EXIT
  trap 'exit 1' HUP INT TERM

  fetch SHA256SUMS || fail "no release at $base"
  archive="$(awk -v p="-$platform.tar.gz" 'index($2, "sumi-") == 1 && substr($2, length($2) - length(p) + 1) == p { print $2; exit }' "$tmp/SHA256SUMS")"
  version="${archive#sumi-}"
  version="${version%"-$platform.tar.gz"}"
  check_version "$version" || fail "the release at $base has no $platform build"
  [ -z "$wanted" ] || [ "$wanted" = "$version" ] || fail "the release at $base is $version, not $wanted"
  # By name from here on: "latest" may move between two downloads.
  [ "$base" != "https://github.com/$repo/releases/latest/download" ] ||
    base="https://github.com/$repo/releases/download/v$version"

  previous="$(readlink "$prefix/current" 2>/dev/null || true)"
  previous="${previous#versions/}"
  download
  ln -sfn "$prefix/current/bin/sumi" "$link"
  report
}

# Last, so that a download cut short runs nothing.
main "$@"

#!/bin/sh
# Fails unless every glibc symbol version BINARY needs is at most MAX (default 2.36, what install.sh checks).
# Usage: scripts/check-glibc.sh BINARY [MAX]
set -eu
max=${2:-2.36}
needs=$(objdump -T "$1" | grep -oE 'GLIBC_[0-9]+(\.[0-9]+)+' | sort -Vu | tail -n 1)
[ -n "$needs" ] || { echo "$1: no glibc symbol versions found" >&2; exit 1; }
if [ "$(printf '%s\n' "GLIBC_$max" "$needs" | sort -V | tail -n 1)" != "GLIBC_$max" ]; then
  echo "$1 needs $needs, more than GLIBC_$max:" >&2
  objdump -T "$1" | grep -E "\\(${needs}\\)" >&2
  exit 1
fi
echo "$needs"

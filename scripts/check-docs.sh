#!/usr/bin/env bash
# Runs every ```sh and ```js block of the agent docs against the real GIMP and Inkscape.
# Usage: scripts/check-docs.sh [FILE...]   (default: SKILL.md, references/*.md, guide.md)
# SUMI_BIN overrides the binary (default target/sumi).
#
# Conventions for doc authors:
#   - fences must start at column 0; a block preceded by `<!-- no-check -->` is skipped, and one preceded
#     by `<!-- needs-potrace -->` is skipped (with a note) when potrace is not installed;
#   - `<!-- check-session: NAME -->` selects the session js blocks run in (SUMI_SESSION);
#   - sh blocks run in bash -e in a work dir holding copies of docs/samples/*; `sumi` is on PATH;
#   - js blocks run as `sumi script - --root .` (the work dir) in the selected session;
#   - each file gets a fresh runtime dir; all its sessions are stopped afterwards.
# HOME stays yours, so nothing runs when one of the files is a README or a block in it would install or uninstall something.
set -uo pipefail

repo=$(cd "$(dirname "$0")/.." && pwd)
files=("$@")
if [ ${#files[@]} -eq 0 ]; then
  files=("$repo/skills/sumi/SKILL.md" "$repo"/skills/sumi/references/*.md "$repo/blood/sumi/texts/guide.md")
fi

# Emits "kind<TAB>line<TAB>session<TAB>file" for each checked block, bodies in $2/N.body
extract() {
  awk -v out="$2" -v haspotrace="$have_potrace" '
    function flush() { close(body) }
    BEGIN { n = 0; inblk = 0; skip = 0; sess = "default" }
    {
      if (!inblk) {
        if ($0 ~ /^<!-- no-check -->[ \t]*$/) { skip = 1; next }
        if ($0 ~ /^<!-- needs-potrace -->[ \t]*$/) { if (haspotrace != 1) skip = 1; next }
        if ($0 ~ /^<!-- check-session: [A-Za-z0-9_-]+ -->[ \t]*$/) {
          s = $0; sub(/^<!-- check-session: /, "", s); sub(/ -->.*$/, "", s); sess = s; next
        }
        if ($0 ~ /^```(sh|js)[ \t]*$/) {
          kind = ($0 ~ /^```sh/) ? "sh" : "js"
          inblk = 1; start = NR
          if (skip) { inblk = 2 } else { n++; body = out "/" n ".body"; printf "" > body }
          skip = 0
          if (inblk == 1) print kind "\t" start "\t" sess "\t" n
          next
        }
        if ($0 !~ /^[ \t]*$/) skip = 0
        next
      }
      if ($0 ~ /^```[ \t]*$/) { if (inblk == 1) close(body); inblk = 0; next }
      if (inblk == 1) print $0 >> body
    }' "$1"
}

# Prints the line of the first block of $1 with a command that installs or uninstalls.
installs() {
  local dir line n rc=1
  dir=$(mktemp -d "${TMPDIR:-/tmp}/sumi-docs.XXXXXX") || return 2
  if have_potrace=1 extract "$1" "$dir" >"$dir/list"; then
    while IFS=$'\t' read -r _ line _ n; do
      # One command per line, also when it goes on after a backslash or a pipe.
      if sed -e ':a' -e '/\\$/{N;s/\\\n/ /;ba' -e '}' -e '/|[ \t]*$/{N;s/\n/ /;ba' -e '}' "$dir/$n.body" | grep -qiE \
        -e 'install\.sh|uninstall' \
        -e '(curl|wget)[^a-z].*\|.*(^|[^a-z])(ba|da|z|k)?sh([^a-z]|$)' \
        -e '(^|[^a-z])((ba|da|z|k)?sh|eval|source|\.)[ \t].*(<\(|\$\(|`)[ \t]*(curl|wget)[^a-z]'; then
        echo "$line"
        rc=0
        break
      fi
    done <"$dir/list"
  else
    rc=2
  fi
  rm -rf "$dir"
  return $rc
}

for f in "${files[@]}"; do
  case "$(basename "$f" | tr A-Z a-z) $(basename "$(realpath "$f" 2>/dev/null)" | tr A-Z a-z)" in
    readme* | *" readme"*) echo "refused, nothing was run: $f is a README, whose commands install and uninstall sumi" >&2; exit 2 ;;
  esac
  line=$(installs "$f")
  case $? in
    0) echo "refused, nothing was run: the block at $f:$line installs or uninstalls something; put <!-- no-check --> before it" >&2; exit 2 ;;
    1) ;;
    *) echo "refused, nothing was run: cannot read $f" >&2; exit 2 ;;
  esac
done

bin=${SUMI_BIN:-$repo/target/sumi}
# What GIMP, Inkscape and their libraries write (preferences, recent files, caches) stays out of your home.
for d in CONFIG DATA CACHE STATE; do
  export "XDG_${d}_HOME=$repo/target/test-home/$(echo "$d" | tr A-Z a-z)"
done
python3 "$repo/scripts/privhome.py" || exit 2
[ -x "$bin" ] || { echo "missing $bin ((cd blood && blood build sumi.main --release -o ../target/sumi))" >&2; exit 2; }

have_potrace=0
[ -x "${SUMI_POTRACE_BINARY:-/usr/bin/potrace}" ] && have_potrace=1
[ "$have_potrace" = 1 ] || echo "note: potrace is not installed; examples marked needs-potrace are skipped" >&2

total=0
passed=0
failed=0
leaks=0

stop_hosts_check() {
  local rt=$1 pid
  for pid in $(pgrep -f 'gimp-console|bin/inkscape|inkscape --shell|sumi daemon' 2>/dev/null); do
    if tr '\0' '\n' <"/proc/$pid/environ" 2>/dev/null | grep -q "$rt"; then
      echo "LEAK: pid $pid still running for $rt" >&2
      kill "$pid" 2>/dev/null
      leaks=$((leaks + 1))
    fi
  done
}

for f in "${files[@]}"; do
  name=${f#"$repo"/}
  tmp=$(mktemp -d "${TMPDIR:-/tmp}/sumi-docs.XXXXXX")
  mkdir -p "$tmp/rt" "$tmp/work" "$tmp/bin" "$tmp/blocks"
  ln -s "$bin" "$tmp/bin/sumi"
  cp -r "$repo"/docs/samples/. "$tmp/work/"
  export SUMI_RUNTIME_DIR="$tmp/rt" PATH="$tmp/bin:$PATH"
  # These sessions and the user's do not count each other's memory.
  mkdir -m 700 -p "$tmp/session-base" && export SUMI_SESSION_BASE="$tmp/session-base"
  fp=0
  ff=0
  extract "$f" "$tmp/blocks" >"$tmp/list"
  while IFS=$'\t' read -r kind line sess n; do
    body="$tmp/blocks/$n.body"
    total=$((total + 1))
    (
      cd "$tmp/work" || exit 1
      export SUMI_SESSION="$sess"
      if [ "$kind" = sh ]; then
        timeout 300 bash -e "$body"
      else
        timeout 300 "$bin" script - --root "$tmp/work" <"$body"
      fi
    ) >"$tmp/out.$n" 2>&1
    rc=$?
    if [ $rc -eq 0 ] && ! grep -q '"ok":false' "$tmp/out.$n"; then
      passed=$((passed + 1))
      fp=$((fp + 1))
    else
      failed=$((failed + 1))
      ff=$((ff + 1))
      echo "FAIL $name:$line ($kind, session $sess, exit $rc)" >&2
      sed 's/^/    | /' "$body" | head -20 >&2
      head -c 1500 "$tmp/out.$n" | sed 's/^/    > /' >&2
    fi
  done <"$tmp/list"
  "$bin" session.stop_all >/dev/null 2>&1
  sleep 0.5
  stop_hosts_check "$tmp/rt"
  echo "$name: $fp passed, $ff failed"
  rm -rf "$tmp"
done

echo "total: $total examples, $passed passed, $failed failed, $leaks leaked processes"
[ "$failed" -eq 0 ] && [ "$leaks" -eq 0 ]

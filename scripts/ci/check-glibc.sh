#!/bin/sh
# Fail when a Linux binary or bundled shared library needs a newer glibc than
# the release policy allows, so a runner-image upgrade cannot silently raise
# the published floor.
#
# Usage:
#   scripts/ci/check-glibc.sh --binary PATH [--binary PATH]... --max GLIBC_2.35
#   scripts/ci/check-glibc.sh --dir DIR --max GLIBC_2.35
#   (both may be combined; --dir walks ELF files, including bundled .so)
#
# The maximum `GLIBC_*` version named in each file's version info is compared
# with --max using `sort -V`. Both `GLIBC_2.35` and `2.35` are accepted.
#
# Known ABI version symbols are mapped to the glibc release that introduced
# them: `GLIBC_ABI_DT_RELR` (glibc 2.36) can appear on a binary whose highest
# numbered need is only `GLIBC_2.34`, so matching `GLIBC_[0-9]*` alone would
# miss a raised floor.
#
# Test-only override (the workflow uses the default):
#   MUNINN_READELF  readelf binary/path        (default: readelf)
set -eu

READELF=${MUNINN_READELF:-readelf}
BINARIES=
DIRS=
MAX=

usage() {
  printf 'usage: %s --binary PATH [--binary PATH]... [--dir DIR] --max GLIBC_<version>\n' "$0" >&2
  exit 2
}

fail() {
  printf 'check-glibc: %s\n' "$*" >&2
  exit 1
}

is_elf() {
  # Compare the first four bytes to the ELF magic (0x7f E L F).
  [ -f "$1" ] && [ -r "$1" ] || return 1
  magic=$(dd if="$1" bs=1 count=4 2>/dev/null || true)
  printf '%s' "$magic" | grep -q "$ELF_MAGIC"
}

# Literal 0x7fELF. Built once so the function can use grep -q against it.
ELF_MAGIC=$(printf '\177ELF')

while [ "$#" -gt 0 ]; do
  case "$1" in
    --binary)
      [ "$#" -ge 2 ] || usage
      BINARIES="$BINARIES
$2"
      shift 2
      ;;
    --dir)
      [ "$#" -ge 2 ] || usage
      DIRS="$DIRS
$2"
      shift 2
      ;;
    --max)
      [ "$#" -ge 2 ] || usage
      MAX=$2
      shift 2
      ;;
    -h | --help)
      usage
      ;;
    *)
      printf 'check-glibc: unknown argument: %s\n' "$1" >&2
      usage
      ;;
  esac
done

[ -n "$MAX" ] || usage
[ -n "$BINARIES" ] || [ -n "$DIRS" ] || usage

# Normalise the policy to a bare version and reject nonsense before measuring.
POLICY=${MAX#GLIBC_}
case "$POLICY" in
  '' | *[!0-9.]* | .* | *. | *..*)
    printf 'check-glibc: --max must look like GLIBC_2.35 (got %s)\n' "$MAX" >&2
    usage
    ;;
esac

# Collect explicit binaries, then ELF files under each --dir.
TARGETS=
newline="
"
for path in $BINARIES; do
  [ -n "$path" ] || continue
  [ -f "$path" ] || fail "binary not found: $path"
  TARGETS="$TARGETS$newline$path"
done

for dir in $DIRS; do
  [ -n "$dir" ] || continue
  [ -d "$dir" ] || fail "directory not found: $dir"
  # -print0 / xargs would be nicer, but keep this POSIX and filename-safe
  # enough for an AppDir (no newlines in bundled paths).
  found=
  while IFS= read -r file; do
    [ -n "$file" ] || continue
    if is_elf "$file"; then
      TARGETS="$TARGETS$newline$file"
      found=1
    fi
  done <<FIND
$(find "$dir" -type f)
FIND
  [ -n "$found" ] || fail "no ELF files found in $dir"
done

[ -n "$TARGETS" ] || fail "no files to check"

overall=
exceeded=0
checked=0
for binary in $TARGETS; do
  [ -n "$binary" ] || continue
  # readelf writes diagnostics to stderr; keep them on failure so the cause is
  # visible in CI instead of just "no versions found".
  if ! info=$("$READELF" --version-info "$binary" 2>&1); then
    printf '%s\n' "$info" >&2
    fail "$READELF --version-info failed for $binary"
  fi

  versions=$(printf '%s\n' "$info" | sed -n \
    -e 's/.*\(GLIBC_[0-9][0-9.]*\).*/\1/p' \
    -e 's/.*\(GLIBC_ABI_DT_RELR\).*/\1/p')
  if [ -z "$versions" ]; then
    # The main release binary must name a glibc need. Bundled helper objects
    # with no GLIBC_* (rare) are skipped after a note.
    if [ -n "$DIRS" ] && [ -z "$BINARIES" ]; then
      printf 'check-glibc: %s has no GLIBC_* symbols; skipped\n' "$binary"
      continue
    fi
    if [ -n "$BINARIES" ]; then
      case "$newline$BINARIES$newline" in
        *"$newline$binary$newline"*)
          fail "no GLIBC_* symbols found in $binary (static build, wrong file, or unreadable version info)"
          ;;
      esac
    fi
    printf 'check-glibc: %s has no GLIBC_* symbols; skipped\n' "$binary"
    continue
  fi

  # Map ABI version symbols onto the release that introduced them.
  versions=$(printf '%s\n' "$versions" | awk '
    $1 == "GLIBC_ABI_DT_RELR" { print "GLIBC_2.36"; next }
    { print $1 }')
  measured=$(printf '%s\n' "$versions" | sort -V | tail -n 1)
  checked=$((checked + 1))
  printf 'check-glibc: %s needs %s\n' "$binary" "$measured"
  if [ -z "$overall" ]; then
    overall=$measured
  else
    overall=$(printf '%s\n%s\n' "$overall" "$measured" | sort -V | tail -n 1)
  fi
  highest=$(printf '%s\n%s\n' "$measured" "GLIBC_$POLICY" | sort -V | tail -n 1)
  if [ "$highest" != "GLIBC_$POLICY" ]; then
    printf 'check-glibc: %s requires %s but the policy is GLIBC_%s\n' \
      "$binary" "$measured" "$POLICY" >&2
    exceeded=1
  fi
done

[ "$checked" -gt 0 ] || fail "no GLIBC_* symbols found in any checked file"

if [ "$exceeded" -ne 0 ]; then
  printf 'check-glibc: baseline drift: release builds must stay on a glibc %s runner image (Ubuntu 22.04), not a newer one\n' \
    "$POLICY" >&2
  printf 'check-glibc: overall maximum was %s, policy is GLIBC_%s\n' "$overall" "$POLICY" >&2
  exit 1
fi

printf 'check-glibc: overall maximum %s, within the %s policy - ok\n' "$overall" "GLIBC_$POLICY"

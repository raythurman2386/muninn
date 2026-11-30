#!/bin/sh
# Offline fixture test for scripts/ci/appimage-upgrade-note.sh.
# Stubs `gh` to simulate API success (count 0 / count > 0) and failure.
# Run from anywhere: sh scripts/tests/appimage-upgrade-note.sh
set -eu

SCRIPT_DIR=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH='' cd -- "$SCRIPT_DIR/../.." && pwd)
NOTE_SH="$ROOT/scripts/ci/appimage-upgrade-note.sh"

TMP=$(mktemp -d "${TMPDIR:-/tmp}/muninn-upgrade-note-test.XXXXXX")
cleanup() {
  if [ -n "$TMP" ] && [ -d "$TMP" ]; then
    rm -rf "$TMP"
  fi
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

fail() { printf 'FAIL: %s\n' "$*" >&2; exit 1; }
pass() { printf 'ok - %s\n' "$*"; }

FAKEBIN="$TMP/fakebin"
mkdir -p "$FAKEBIN"

# The snippet the note must always contain when included (literal backticks).
# shellcheck disable=SC2016
MARKER='Muninn-<version>-x86_64.AppImage` and `Muninn-<version>-aarch64.AppImage'

write_gh() {
  # $1 = what the stub prints on stdout; $2 = exit status
  cat > "$FAKEBIN/gh" <<STUB
#!/bin/sh
printf '%s\n' '$1'
exit $2
STUB
  chmod 755 "$FAKEBIN/gh"
}

run_note() {
  # stdout -> $1, stderr -> $2, exit status captured
  set +e
  env PATH="$FAKEBIN:$PATH" GITHUB_REPOSITORY=raythurman2386/muninn \
    sh "$NOTE_SH" >"$1" 2>"$2"
  status=$?
  set -e
  [ "$status" -eq 0 ] || fail "script exited $status (stdout=$(cat "$1") stderr=$(cat "$2"))"
}

write_gh 0 0
run_note "$TMP/out" "$TMP/err"
grep -F "$MARKER" "$TMP/out" >/dev/null || fail "count 0 should include the note (stdout=$(cat "$TMP/out"))"
grep -F 'x86_64' "$TMP/out" >/dev/null || fail "note must name the x86_64 AppImage"
grep -F 'aarch64' "$TMP/out" >/dev/null || fail "note must name the aarch64 AppImage"
grep -F 'including the one-time rename note' "$TMP/err" >/dev/null \
  || fail "count 0 should explain including the note (stderr=$(cat "$TMP/err"))"
pass "count 0 includes the rename note for both arches"

write_gh 3 0
run_note "$TMP/out" "$TMP/err"
[ -s "$TMP/out" ] && fail "count 3 should print no note (stdout=$(cat "$TMP/out"))"
grep -F 'found 3 existing Muninn-*.AppImage' "$TMP/err" >/dev/null \
  || fail "count 3 should explain skipping the note (stderr=$(cat "$TMP/err"))"
pass "count > 0 skips the note and explains why"

# Failure: gh exits non-zero (and may print an error). The script must still
# exit 0, include the note, and explain the 'unknown' choice.
cat > "$FAKEBIN/gh" <<'STUB'
#!/bin/sh
printf 'gh: HTTP 502\n' >&2
exit 1
STUB
chmod 755 "$FAKEBIN/gh"
run_note "$TMP/out" "$TMP/err"
grep -F "$MARKER" "$TMP/out" >/dev/null || fail "API failure should keep the note (stdout=$(cat "$TMP/out"))"
grep -F 'could not count existing Muninn-*.AppImage' "$TMP/err" >/dev/null \
  || fail "API failure should explain keeping the note (stderr=$(cat "$TMP/err"))"
pass "gh API failure exits 0, keeps the note, and explains the choice"

# Missing GITHUB_REPOSITORY is treated as unknown (same keep-the-note policy).
set +e
env PATH="$FAKEBIN:$PATH" GITHUB_REPOSITORY= \
  sh "$NOTE_SH" >"$TMP/out" 2>"$TMP/err"
status=$?
set -e
[ "$status" -eq 0 ] || fail "empty repo should still exit 0"
grep -F "$MARKER" "$TMP/out" >/dev/null || fail "empty repo should keep the note"
pass "empty GITHUB_REPOSITORY keeps the note and exits 0"

printf 'All appimage-upgrade-note fixture tests passed.\n'

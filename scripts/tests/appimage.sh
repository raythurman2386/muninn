#!/bin/sh
# Offline fixture test for scripts/build-appimage.sh.
# Uses fake appimagetool/runtime via MUNINN_APPIMAGETOOL and
# MUNINN_APPIMAGE_RUNTIME: no network, no FUSE.
# Run from anywhere: sh scripts/tests/appimage.sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/../.." && pwd)
BUILD="$ROOT/scripts/build-appimage.sh"

TMP=$(mktemp -d "${TMPDIR:-/tmp}/muninn-appimage-test.XXXXXX")
# macOS /var is a symlink to /private/var; AppRun uses `pwd`, which may
# resolve that, so comparisons against $COPY must use the same path.
TMP=$(CDPATH= cd -- "$TMP" && pwd)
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

# --- fake appimagetool: log argv, snapshot the AppDir, create the output -----
FAKEBIN="$TMP/fakebin"
mkdir -p "$FAKEBIN"
cat > "$FAKEBIN/appimagetool" <<'EOF'
#!/bin/sh
set -eu
printf 'ARCH=%s\n' "${ARCH:-}" >> "$MUNINN_FAKE_LOG"
printf 'ARGS' >> "$MUNINN_FAKE_LOG"
for a in "$@"; do printf '\t%s' "$a" >> "$MUNINN_FAKE_LOG"; done
printf '\n' >> "$MUNINN_FAKE_LOG"

src= dest= runtime=
while [ "$#" -gt 0 ]; do
  case "$1" in
    --no-appstream|-n) shift ;;
    --runtime-file)
      [ "$#" -ge 2 ] || { printf 'fake appimagetool: --runtime-file without value\n' >&2; exit 1; }
      runtime=$2; shift 2 ;;
    -*) shift ;;
    *) if [ -z "$src" ]; then src=$1; elif [ -z "$dest" ]; then dest=$1; fi; shift ;;
  esac
done
[ -n "$src" ]  || { printf 'fake appimagetool: no SOURCE\n' >&2; exit 1; }
[ -n "$dest" ] || { printf 'fake appimagetool: no DESTINATION\n' >&2; exit 1; }
[ -n "$runtime" ] || { printf 'fake appimagetool: --runtime-file was not passed\n' >&2; exit 1; }
[ -f "$runtime" ] || { printf 'fake appimagetool: runtime file missing: %s\n' "$runtime" >&2; exit 1; }
printf 'RUNTIME=%s\n' "$runtime" >> "$MUNINN_FAKE_LOG"

# Leave a copy of the AppDir behind for the parent test to inspect.
rm -rf "$MUNINN_FAKE_APPDIR_COPY"
cp -R "$src" "$MUNINN_FAKE_APPDIR_COPY"
printf 'fake AppImage payload\n' > "$dest"
printf 'fake appimagetool: wrote %s\n' "$dest" >&2
EOF
chmod 755 "$FAKEBIN/appimagetool"

# A fake release binary with a recognisable payload.
BIN="$TMP/muninn-bin"
cat > "$BIN" <<'EOF'
#!/bin/sh
printf 'muninn 0.0.0\n'
EOF
chmod 755 "$BIN"

# Dummy libraries so the bundling step can be checked offline.
LIBDIR="$TMP/libs"
mkdir -p "$LIBDIR"
for lib in libxkbcommon-x11.so.0 libxkbcommon.so.0 libxcb-xkb.so.1; do
  printf 'fake %s\n' "$lib" > "$LIBDIR/$lib"
done

LOG="$TMP/fake.log"
COPY="$TMP/appdir-copy"
CACHE="$TMP/cache"
OUT="$TMP/out"
RUNTIME_FIXTURE="$TMP/runtime-fixture"
printf 'fake type-2 runtime payload\n' > "$RUNTIME_FIXTURE"
: > "$LOG"

run_build() {
  MUNINN_APPIMAGETOOL="$FAKEBIN/appimagetool" \
  MUNINN_APPIMAGE_RUNTIME="$RUNTIME_FIXTURE" \
  MUNINN_FAKE_LOG="$LOG" \
  MUNINN_FAKE_APPDIR_COPY="$COPY" \
  MUNINN_APPIMAGE_CACHE="$CACHE" \
  MUNINN_APPIMAGE_LIB_DIR="$LIBDIR" \
    sh "$BUILD" "$@"
}

# --- happy path ---------------------------------------------------------------
TAG=v0.0.0-ci
run_build --binary "$BIN" --tag "$TAG" --arch x86_64 --output "$OUT" \
  > "$TMP/build.out" 2>&1 || { cat "$TMP/build.out" >&2; fail "build failed"; }

expected="Muninn-0.0.0-ci-x86_64.AppImage"
[ -f "$OUT/$expected" ] || fail "expected output $OUT/$expected was not created"
grep -q "$OUT/$expected" "$TMP/build.out" || fail "final path was not printed"

# The fake tool recorded the invocation and the selected arch.
grep -q '^ARCH=x86_64$' "$LOG" || fail "appimagetool did not receive ARCH=x86_64"
grep -q -- '--no-appstream' "$LOG" || fail "appimagetool was not called with --no-appstream"
grep -q -- '--runtime-file' "$LOG" || fail "appimagetool was not called with --runtime-file"
grep -Fq "RUNTIME=$RUNTIME_FIXTURE" "$LOG" || fail "appimagetool was not given the pinned runtime override"
grep -q "$expected" "$LOG" || fail "appimagetool was not given the normalised output name"

# AppDir layout.
[ -x "$COPY/usr/bin/muninn" ] || fail "usr/bin/muninn missing or not executable"
[ -f "$COPY/usr/share/applications/muninn.desktop" ] || fail "desktop file missing"
[ -f "$COPY/usr/share/icons/hicolor/512x512/apps/muninn.png" ] || fail "512x512 icon missing"
[ -f "$COPY/usr/share/licenses/muninn/LICENSE" ] || fail "LICENSE missing"
[ -x "$COPY/AppRun" ] || fail "AppRun missing or not executable"
[ -f "$COPY/muninn.desktop" ] || fail "root muninn.desktop missing"
[ -f "$COPY/muninn.png" ] || fail "root muninn.png missing"
[ -e "$COPY/.DirIcon" ] || fail "root .DirIcon missing"

# Contents of the copied binary, desktop file, license and AppRun.
cmp -s "$BIN" "$COPY/usr/bin/muninn" || fail "usr/bin/muninn is not a copy of the binary"
cmp -s "$ROOT/assets/muninn.desktop" "$COPY/usr/share/applications/muninn.desktop" ||
  fail "desktop file is not a copy of assets/muninn.desktop"
cmp -s "$ROOT/LICENSE" "$COPY/usr/share/licenses/muninn/LICENSE" || fail "LICENSE was not copied"
grep -q 'usr/bin' "$COPY/AppRun" || fail "AppRun does not prepend usr/bin to PATH"
grep -q 'exec muninn "\$@"' "$COPY/AppRun" || fail "AppRun does not exec muninn with arguments"
grep -q 'MUNINN_ORIG_LD_LIBRARY_PATH_SET' "$COPY/AppRun" || fail "AppRun does not record the original LD_LIBRARY_PATH"
grep -q 'MUNINN_APPIMAGE=\$APPIMAGE' "$COPY/AppRun" || fail "AppRun does not export the real AppImage path"
grep -q 'muninn_host_has_xkbcommon_x11' "$COPY/AppRun" || fail "AppRun does not probe the host for libxkbcommon-x11"
for lib in libxkbcommon-x11.so.0 libxkbcommon.so.0 libxcb-xkb.so.1; do
  [ -f "$COPY/usr/lib/$lib" ] || fail "bundled library missing: $lib"
  cmp -s "$LIBDIR/$lib" "$COPY/usr/lib/$lib" || fail "bundled $lib is not a copy of the fixture"
done
pass "AppDir layout, invocation, bundled libraries and output filename"

# --- bad arch is rejected -----------------------------------------------------
BAD_OUT="$TMP/bad-arch-out"
if run_build --binary "$BIN" --tag "$TAG" --arch riscv64 --output "$BAD_OUT" \
    > "$TMP/bad-arch.out" 2>&1; then
  cat "$TMP/bad-arch.out" >&2
  fail "unsupported arch was accepted"
fi
grep -q 'unsupported --arch' "$TMP/bad-arch.out" || fail "bad arch error was unclear"
[ ! -d "$BAD_OUT" ] || fail "bad arch created an output directory"
pass "unsupported arch fails clearly"

# --- missing binary is rejected ----------------------------------------------
if run_build --binary "$TMP/no-such-binary" --tag "$TAG" --arch x86_64 --output "$TMP/missing-out" \
    > "$TMP/missing.out" 2>&1; then
  cat "$TMP/missing.out" >&2
  fail "missing binary was accepted"
fi
grep -q 'binary not found' "$TMP/missing.out" || fail "missing binary error was unclear"
pass "missing binary fails clearly"

# --- missing required libraries are rejected ---------------------------------
MISSING_OUT="$TMP/missing-libs-out"
if MUNINN_APPIMAGETOOL="$FAKEBIN/appimagetool"   MUNINN_APPIMAGE_RUNTIME="$RUNTIME_FIXTURE"   MUNINN_FAKE_LOG="$LOG"   MUNINN_FAKE_APPDIR_COPY="$COPY"   MUNINN_APPIMAGE_CACHE="$CACHE"   MUNINN_APPIMAGE_LIB_DIR="$TMP/empty-libs"   sh "$BUILD" --binary "$BIN" --tag "$TAG" --arch x86_64 --output "$MISSING_OUT"     > "$TMP/missing-libs.out" 2>&1; then
  cat "$TMP/missing-libs.out" >&2
  fail "missing libraries were accepted"
fi
grep -q 'required libraries not found' "$TMP/missing-libs.out" || fail "missing-library error was unclear"
pass "missing required libraries fail clearly"

# --- AppRun prepends bundled libs only when the host lacks libxkbcommon-x11 ---
# Replace the packed binary with a stub that dumps the environment AppRun set.
cat > "$COPY/usr/bin/muninn" <<'STUB'
#!/bin/sh
printf 'LD_LIBRARY_PATH=%s\n' "${LD_LIBRARY_PATH-<unset>}"
printf 'MUNINN_ORIG_LD_LIBRARY_PATH=%s\n' "${MUNINN_ORIG_LD_LIBRARY_PATH-<unset>}"
printf 'MUNINN_ORIG_LD_LIBRARY_PATH_SET=%s\n' "${MUNINN_ORIG_LD_LIBRARY_PATH_SET-<unset>}"
printf 'MUNINN_BUNDLED_XKB=%s\n' "${MUNINN_BUNDLED_XKB-<unset>}"
STUB
chmod 755 "$COPY/usr/bin/muninn"

run_apprun() {
  # Run from a clean env except the variables we pass in.
  # Invoke via sh so a noexec TMPDIR cannot fail the fixture; AppRun itself
  # still execs the muninn stub, which lives on the same filesystem as this
  # test (TMP is resolved above and is normally execable).
  if ! env -i \
    PATH="$COPY/usr/bin:/usr/bin:/bin" \
    HOME="$TMP/home" \
    MUNINN_FORCE_HOST_XKB="$1" \
    ${2+"LD_LIBRARY_PATH=$2"} \
    /bin/sh "$COPY/AppRun" > "$TMP/apprun.env" 2>&1
  then
    status=$?
    cat "$TMP/apprun.env" >&2
    fail "AppRun exited $status"
  fi
}

run_apprun 0
grep -q "^MUNINN_BUNDLED_XKB=1$" "$TMP/apprun.env" || {
  cat "$TMP/apprun.env" >&2
  fail "AppRun did not prepend bundled libs when the host lacks libxkbcommon-x11"
}
grep -q "^MUNINN_ORIG_LD_LIBRARY_PATH_SET=0$" "$TMP/apprun.env" || fail "unset incoming LD_LIBRARY_PATH was not recorded as SET=0"
grep -q "^MUNINN_ORIG_LD_LIBRARY_PATH=<unset>$" "$TMP/apprun.env" || fail "unset incoming LD_LIBRARY_PATH leaked into ORIG"
case "$(grep '^LD_LIBRARY_PATH=' "$TMP/apprun.env")" in
  LD_LIBRARY_PATH="$COPY/usr/lib"|LD_LIBRARY_PATH="$COPY/usr/lib:"*) ;;
  *)
    cat "$TMP/apprun.env" >&2
    fail "bundled usr/lib was not prepended when the host lacks the library"
    ;;
esac

run_apprun 0 "host-lib-dir"
grep -q "^MUNINN_ORIG_LD_LIBRARY_PATH_SET=1$" "$TMP/apprun.env" || fail "incoming LD_LIBRARY_PATH was not recorded as SET=1"
grep -q "^MUNINN_ORIG_LD_LIBRARY_PATH=host-lib-dir$" "$TMP/apprun.env" || fail "incoming LD_LIBRARY_PATH was not saved"
grep -q "^LD_LIBRARY_PATH=$COPY/usr/lib:host-lib-dir$" "$TMP/apprun.env" || {
  cat "$TMP/apprun.env" >&2
  fail "bundled usr/lib was not prepended in front of the incoming path"
}

run_apprun 1 "host-lib-dir"
grep -q "^MUNINN_BUNDLED_XKB=0$" "$TMP/apprun.env" || {
  cat "$TMP/apprun.env" >&2
  fail "AppRun prepended bundled libs even though the host has libxkbcommon-x11"
}
grep -q "^LD_LIBRARY_PATH=host-lib-dir$" "$TMP/apprun.env" || {
  cat "$TMP/apprun.env" >&2
  fail "incoming LD_LIBRARY_PATH was not left alone when the host already has the library"
}
grep -q "^MUNINN_ORIG_LD_LIBRARY_PATH=host-lib-dir$" "$TMP/apprun.env" || fail "original path was not preserved when the host has the library"

run_apprun 1
grep -q "^MUNINN_BUNDLED_XKB=0$" "$TMP/apprun.env" || fail "host-present case should not bundle"
grep -q "^LD_LIBRARY_PATH=<unset>$" "$TMP/apprun.env" || {
  cat "$TMP/apprun.env" >&2
  fail "LD_LIBRARY_PATH should stay unset when the host has the library and none was set"
}
pass "AppRun prepends bundled XKB libraries only when the host lacks them"

printf 'All AppImage fixture tests passed.\n'

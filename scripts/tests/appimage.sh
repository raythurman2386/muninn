#!/bin/sh
# Offline fixture test for scripts/build-appimage.sh.
# Uses fake appimagetool/runtime via MUNINN_APPIMAGETOOL and
# MUNINN_APPIMAGE_RUNTIME, plus a fake curl on PATH for the pinned-download
# retry paths: no network, no FUSE.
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

# --- pinned downloads retry transient failures; the checksum still gates ------
# A fake curl that only retries when the build script asks it to: a real curl
# gives up after one attempt on an HTTP error unless --retry is passed, so a
# forgotten flag fails this fixture the way it would fail CI.
DLBIN="$TMP/curlbin"
mkdir -p "$DLBIN"
cat > "$DLBIN/curl" <<'EOF'
#!/bin/sh
# Fake curl. MUNINN_FAKE_CURL_FAILS answers the first N attempts with the
# nonstandard HTTP 618 seen in issue #348 before serving the payload.
set -eu

printf 'call' >> "$MUNINN_FAKE_CURL_LOG"
for a in "$@"; do printf '\t%s' "$a" >> "$MUNINN_FAKE_CURL_LOG"; done
printf '\n' >> "$MUNINN_FAKE_CURL_LOG"

out=
retries=0
all_errors=0
fail_on_http=0
while [ "$#" -gt 0 ]; do
  case "$1" in
    -o|--output)
      [ "$#" -ge 2 ] || { printf 'fake curl: %s needs a value\n' "$1" >&2; exit 2; }
      out=$2; shift 2 ;;
    --retry)
      [ "$#" -ge 2 ] || { printf 'fake curl: --retry needs a value\n' >&2; exit 2; }
      retries=$2; shift 2 ;;
    --retry-delay|--retry-max-time|--connect-timeout|--max-time) shift 2 ;;
    --retry-all-errors) all_errors=1; shift ;;
    --insecure|-k)
      printf 'fake curl: --insecure must not be used\n' >&2; exit 90 ;;
    -*)
      # Combined short options such as -fsSL: -f is what makes curl report an
      # HTTP error instead of writing the error body to the output file.
      case "$1" in *f*) fail_on_http=1 ;; esac
      shift ;;
    *) shift ;;
  esac
done
[ -n "$out" ] || { printf 'fake curl: no output file (-o)\n' >&2; exit 2; }

if [ "$fail_on_http" -eq 0 ]; then
  printf 'fake curl: an HTTP error is invisible without -f\n' >&2
  cat "$MUNINN_FAKE_CURL_PAYLOAD" > "$out"
  exit 0
fi

limit=${MUNINN_FAKE_CURL_FAILS:-0}
attempt=0
while :; do
  attempt=$((attempt + 1))
  if [ "$attempt" -le "$limit" ]; then
    # A dropped transfer leaves partial bytes behind; real curl truncates the
    # output file before rewriting it on the next attempt.
    printf 'partial' > "$out"
    printf 'attempt %s failed\n' "$attempt" >> "$MUNINN_FAKE_CURL_LOG"
    printf 'curl: (22) The requested URL returned error: 618\n' >&2
    if [ "$all_errors" -eq 1 ] && [ "$attempt" -le "$retries" ]; then
      continue
    fi
    exit 22
  fi
  cat "$MUNINN_FAKE_CURL_PAYLOAD" > "$out"
  printf 'attempt %s ok\n' "$attempt" >> "$MUNINN_FAKE_CURL_LOG"
  exit 0
done
EOF
chmod 755 "$DLBIN/curl"

# Bytes that are not the pinned artifacts, so the SHA-256 gate still decides.
PAYLOAD="$TMP/download-payload"
printf 'not the pinned AppImage artifact\n' > "$PAYLOAD"

attempts() {
  n=$(grep -c '^attempt ' "$1" 2>/dev/null) || n=0
  printf '%s' "$n"
}

# dl_build CACHE LOG FAILS [NAME=VALUE...]
dl_build() {
  dl_cache=$1
  dl_log=$2
  dl_fails=$3
  shift 3
  env PATH="$DLBIN:$PATH" \
    MUNINN_APPIMAGE_CACHE="$dl_cache" \
    MUNINN_APPIMAGE_LIB_DIR="$LIBDIR" \
    MUNINN_FAKE_CURL_LOG="$dl_log" \
    MUNINN_FAKE_CURL_FAILS="$dl_fails" \
    MUNINN_FAKE_CURL_PAYLOAD="$PAYLOAD" \
    MUNINN_FAKE_LOG="$TMP/dl-tool.log" \
    MUNINN_FAKE_APPDIR_COPY="$TMP/dl-appdir-copy" \
    "$@" \
    sh "$BUILD" --binary "$BIN" --tag "$TAG" --arch x86_64 --output "$TMP/dl-out"
}

# Two transient failures are absorbed; the untrusted bytes are still rejected.
DL_LOG="$TMP/dl-retry.log"
DL_CACHE="$TMP/dl-cache-retry"
: > "$DL_LOG"
if dl_build "$DL_CACHE" "$DL_LOG" 2 "MUNINN_APPIMAGETOOL=$FAKEBIN/appimagetool" \
    > "$TMP/dl-retry.out" 2>&1; then
  cat "$TMP/dl-retry.out" >&2
  fail "untrusted runtime bytes were accepted"
fi
[ "$(attempts "$DL_LOG")" -eq 3 ] ||
  fail "expected 3 download attempts, got $(attempts "$DL_LOG")"
grep -q '^attempt 2 failed$' "$DL_LOG" || fail "the transient failure was not simulated"
grep -q '^attempt 3 ok$' "$DL_LOG" || fail "success on the third attempt was not recorded"
grep -q 'SHA-256 mismatch' "$TMP/dl-retry.out" ||
  fail "an unpinned runtime was not rejected by the checksum"
[ ! -e "$DL_CACHE/runtime-x86_64" ] || fail "a runtime with a bad checksum was kept in the cache"
[ -z "$(find "$DL_CACHE" -name '*.tmp.*' -print)" ] || fail "a temp file survived the checksum failure"
# The pinned release URL and the flags curl needs to retry a nonstandard 5xx.
grep -Fq 'type2-runtime/releases/download/20251108/runtime-x86_64' "$DL_LOG" ||
  fail "the pinned type-2 runtime URL was not used"
if grep -Fq 'continuous' "$DL_LOG"; then
  fail "an unpinned runtime URL was used"
fi
grep -Fq "$(printf '\t--retry\t5')" "$DL_LOG" || fail "curl was not given --retry 5"
grep -Fq "$(printf '\t--retry-delay\t2')" "$DL_LOG" || fail "curl was not given --retry-delay 2"
grep -Fq -- '--retry-all-errors' "$DL_LOG" || fail "curl was not given --retry-all-errors"
grep -Fq -- '-fsSL' "$DL_LOG" || fail "curl was not given -fsSL"
if grep -Fq -- '--insecure' "$DL_LOG"; then
  fail "curl was asked to skip TLS verification"
fi
pass "two transient download failures retry and the checksum still gates the result"

# A persistent failure stops after the bounded retry budget.
DL_LOG="$TMP/dl-cap.log"
DL_CACHE="$TMP/dl-cache-cap"
: > "$DL_LOG"
if dl_build "$DL_CACHE" "$DL_LOG" 99 "MUNINN_APPIMAGETOOL=$FAKEBIN/appimagetool" \
    > "$TMP/dl-cap.out" 2>&1; then
  cat "$TMP/dl-cap.out" >&2
  fail "a permanently failing download was accepted"
fi
[ "$(attempts "$DL_LOG")" -eq 6 ] ||
  fail "expected 6 attempts (1 + --retry 5), got $(attempts "$DL_LOG")"
grep -q 'failed to download' "$TMP/dl-cap.out" || fail "the download failure was not reported"
[ ! -e "$DL_CACHE/runtime-x86_64" ] || fail "a failed download left a runtime behind"
[ -z "$(find "$DL_CACHE" -name '*.tmp.*' -print)" ] || fail "a temp file survived the failed download"
pass "a persistent download failure stops after 1 + --retry 5 attempts and leaves no temp file"

# A clean download of the wrong bytes is rejected without being retried.
DL_LOG="$TMP/dl-clean.log"
DL_CACHE="$TMP/dl-cache-clean"
: > "$DL_LOG"
if dl_build "$DL_CACHE" "$DL_LOG" 0 "MUNINN_APPIMAGETOOL=$FAKEBIN/appimagetool" \
    > "$TMP/dl-clean.out" 2>&1; then
  cat "$TMP/dl-clean.out" >&2
  fail "a clean but unpinned runtime was accepted"
fi
[ "$(attempts "$DL_LOG")" -eq 1 ] || fail "a clean download was retried"
grep -q 'SHA-256 mismatch' "$TMP/dl-clean.out" || fail "a clean but unpinned runtime was not rejected"
[ ! -e "$DL_CACHE/runtime-x86_64" ] || fail "the rejected runtime was left in the cache"
pass "a clean but unpinned download is rejected without a retry"

# The pinned appimagetool is fetched under the same retry and checksum rules.
DL_LOG="$TMP/dl-tool.log"
DL_CACHE="$TMP/dl-cache-tool"
: > "$DL_LOG"
if dl_build "$DL_CACHE" "$DL_LOG" 2 "MUNINN_APPIMAGE_RUNTIME=$RUNTIME_FIXTURE" \
    > "$TMP/dl-tool.out" 2>&1; then
  cat "$TMP/dl-tool.out" >&2
  fail "an unpinned appimagetool was accepted"
fi
[ "$(attempts "$DL_LOG")" -eq 3 ] ||
  fail "expected 3 appimagetool attempts, got $(attempts "$DL_LOG")"
grep -Fq 'appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage' "$DL_LOG" ||
  fail "the pinned appimagetool URL was not used"
grep -q 'SHA-256 mismatch' "$TMP/dl-tool.out" || fail "an unpinned appimagetool was not rejected"
[ ! -e "$DL_CACHE/appimagetool-1.9.1-x86_64.AppImage" ] ||
  fail "the rejected appimagetool was left in the cache"
pass "the pinned appimagetool download retries and is checksum-gated too"

printf 'All AppImage fixture tests passed.\n'

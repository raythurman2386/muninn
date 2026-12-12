#!/bin/sh
# Build a single-file Linux AppImage from a Muninn release binary.
#
# Usage:
#   scripts/build-appimage.sh --binary PATH --tag TAG --arch x86_64|aarch64 --output DIR
#
# Both appimagetool and the type-2 runtime are pinned by version and verified
# SHA-256 below - no "continuous" artifact is downloaded. Set
# MUNINN_APPIMAGETOOL / MUNINN_APPIMAGE_RUNTIME to reuse existing files (offline
# fixture tests) and MUNINN_APPIMAGE_CACHE to move the cache.
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)

# Pinned appimagetool 1.9.1, sha256 sums verified from the upstream release.
TOOL_VERSION=1.9.1
TOOL_X86_64_SHA=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
TOOL_AARCH64_SHA=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158

# Pinned type-2 runtime 20251108, also verified from the upstream release.
# Without this appimagetool fetches type2-runtime/continuous at build time.
RUNTIME_VERSION=20251108
RUNTIME_X86_64_SHA=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
RUNTIME_AARCH64_SHA=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444

fail() { printf 'build-appimage: %s\n' "$*" >&2; exit 1; }
usage() {
  printf 'Usage: %s --binary PATH --tag TAG --arch x86_64|aarch64 --output DIR\n' "$0" >&2
}

BINARY=
TAG=
ARCH=
OUTPUT=
while [ "$#" -gt 0 ]; do
  case "$1" in
    --binary) [ "$#" -ge 2 ] || { usage; exit 2; }; BINARY=$2; shift 2 ;;
    --tag)    [ "$#" -ge 2 ] || { usage; exit 2; }; TAG=$2;    shift 2 ;;
    --arch)   [ "$#" -ge 2 ] || { usage; exit 2; }; ARCH=$2;   shift 2 ;;
    --output) [ "$#" -ge 2 ] || { usage; exit 2; }; OUTPUT=$2; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) printf 'unknown argument: %s\n' "$1" >&2; usage; exit 2 ;;
  esac
done

[ -n "$BINARY" ] || { printf 'missing --binary\n' >&2; usage; exit 2; }
[ -n "$TAG" ]    || { printf 'missing --tag\n' >&2; usage; exit 2; }
[ -n "$ARCH" ]   || { printf 'missing --arch\n' >&2; usage; exit 2; }
[ -n "$OUTPUT" ] || { printf 'missing --output\n' >&2; usage; exit 2; }

case "$ARCH" in
  x86_64)
    TOOL_SHA=$TOOL_X86_64_SHA; TOOL_NAME="appimagetool-${ARCH}.AppImage"
    RUNTIME_SHA=$RUNTIME_X86_64_SHA; RUNTIME_NAME="runtime-${ARCH}" ;;
  aarch64)
    TOOL_SHA=$TOOL_AARCH64_SHA; TOOL_NAME="appimagetool-${ARCH}.AppImage"
    RUNTIME_SHA=$RUNTIME_AARCH64_SHA; RUNTIME_NAME="runtime-${ARCH}" ;;
  *) fail "unsupported --arch '$ARCH' (expected x86_64 or aarch64)" ;;
esac

[ -f "$BINARY" ] || fail "binary not found: $BINARY"
[ -x "$BINARY" ] || fail "binary is not executable: $BINARY"
for asset in assets/muninn.desktop assets/logo.png LICENSE; do
  [ -f "$ROOT/$asset" ] || fail "missing build asset: $ROOT/$asset"
done

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    fail "no sha256sum or shasum available to verify pinned AppImage artifacts"
  fi
}

# --- obtain and verify the pinned appimagetool and type-2 runtime -------------
CACHE=${MUNINN_APPIMAGE_CACHE:-$ROOT/target/appimage}
mkdir -p "$CACHE"

# Fetch a pinned artifact with bounded retries. GitHub has answered release
# downloads with transient, nonstandard statuses (issue #348 saw HTTP 618), so
# curl is asked to retry every failure, not just its default 5xx/timeout set.
# --retry-all-errors needs curl >= 7.71; the Ubuntu 22.04 build image has 7.81.
# curl truncates the output file before each attempt, so an attempt never
# appends to the previous one, and that single temp file is removed if every
# attempt fails. The SHA-256 check below still decides what is trusted.
download_pinned() {
  url=$1
  dest=$2
  tmp="$dest.tmp.$$"
  printf 'downloading %s\n' "$url" >&2
  if ! curl -fsSL --retry 5 --retry-delay 2 --retry-all-errors -o "$tmp" "$url"; then
    rm -f "$tmp"
    fail "failed to download $url"
  fi
  mv "$tmp" "$dest"
}

# A cached artifact that does not match the pin is useless to this script and
# would fail every later run, so drop it: the next run re-downloads instead of
# inheriting a truncated file from a flaky fetch or a stale cache entry.
verify_pinned() {
  actual=$(sha256_file "$1")
  if [ "$actual" != "$2" ]; then
    rm -f "$1"
    fail "SHA-256 mismatch for $1: expected $2, got $actual (removed the cached file; rerun to re-download)"
  fi
}

if [ -n "${MUNINN_APPIMAGETOOL:-}" ]; then
  TOOL=$MUNINN_APPIMAGETOOL
  [ -x "$TOOL" ] || fail "MUNINN_APPIMAGETOOL is not executable: $TOOL"
else
  TOOL="$CACHE/$TOOL_NAME"
  [ -f "$TOOL" ] ||
    download_pinned "https://github.com/AppImage/appimagetool/releases/download/${TOOL_VERSION}/${TOOL_NAME}" "$TOOL"
  verify_pinned "$TOOL" "$TOOL_SHA"
  chmod 755 "$TOOL"
fi

if [ -n "${MUNINN_APPIMAGE_RUNTIME:-}" ]; then
  RUNTIME=$MUNINN_APPIMAGE_RUNTIME
  [ -f "$RUNTIME" ] || fail "MUNINN_APPIMAGE_RUNTIME does not exist: $RUNTIME"
else
  RUNTIME="$CACHE/$RUNTIME_NAME"
  [ -f "$RUNTIME" ] ||
    download_pinned "https://github.com/AppImage/type2-runtime/releases/download/${RUNTIME_VERSION}/${RUNTIME_NAME}" "$RUNTIME"
  verify_pinned "$RUNTIME" "$RUNTIME_SHA"
  chmod 755 "$RUNTIME"
fi

# --- assemble the AppDir in a scratch dir under the tool cache ----------------
WORK=$(mktemp -d "$CACHE/appdir.XXXXXX")
cleanup() { [ -n "$WORK" ] && [ -d "$WORK" ] && rm -rf "$WORK"; }
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

APPDIR="$WORK/AppDir"
mkdir -p "$APPDIR/usr/bin" \
  "$APPDIR/usr/share/applications" \
  "$APPDIR/usr/share/icons/hicolor/512x512/apps" \
  "$APPDIR/usr/share/licenses/muninn"

cp "$BINARY" "$APPDIR/usr/bin/muninn"
chmod 755 "$APPDIR/usr/bin/muninn"
cp "$ROOT/assets/muninn.desktop" "$APPDIR/usr/share/applications/muninn.desktop"
cp "$ROOT/assets/logo.png" "$APPDIR/usr/share/icons/hicolor/512x512/apps/muninn.png"
cp "$ROOT/LICENSE" "$APPDIR/usr/share/licenses/muninn/LICENSE"
cp "$ROOT/assets/muninn.desktop" "$APPDIR/muninn.desktop"
cp "$ROOT/assets/logo.png" "$APPDIR/muninn.png"
ln -s muninn.png "$APPDIR/.DirIcon"

cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
# Resolve our own directory so the AppImage works from any working directory.
APPDIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
PATH="$APPDIR/usr/bin:$PATH"
export PATH

# The login item must point at the real AppImage file, not this temporary
# mount. APPIMAGE is set by the AppImage runtime; re-export it under a name
# only Muninn's own AppRun sets, so the app never trusts an inherited value.
if [ -n "${APPIMAGE:-}" ]; then
  MUNINN_APPIMAGE=$APPIMAGE
  export MUNINN_APPIMAGE
fi

# Remember the incoming library path so children (xdg-open, the sign-in
# browser) can drop any bundled libs we prepend below.
if [ "${LD_LIBRARY_PATH+set}" = set ]; then
  MUNINN_ORIG_LD_LIBRARY_PATH=$LD_LIBRARY_PATH
  export MUNINN_ORIG_LD_LIBRARY_PATH
  MUNINN_ORIG_LD_LIBRARY_PATH_SET=1
else
  unset MUNINN_ORIG_LD_LIBRARY_PATH
  MUNINN_ORIG_LD_LIBRARY_PATH_SET=0
fi
export MUNINN_ORIG_LD_LIBRARY_PATH_SET

# The three bundled XKB libraries must stay a unit. Prepend them only when
# the host has no libxkbcommon-x11, so a newer distro (Debian 13+, xkbcommon
# 1.7+) keeps its own libs — and so children do not inherit Ubuntu 22.04's
# 1.4 copy in front of the host Compose data.
muninn_host_has_xkbcommon_x11() {
  case "${MUNINN_FORCE_HOST_XKB-}" in
    1) return 0 ;;
    0) return 1 ;;
  esac
  if command -v ldconfig >/dev/null 2>&1; then
    if ldconfig -p 2>/dev/null | grep -q 'libxkbcommon-x11.so.0 '; then
      return 0
    fi
  fi
  for dir in \
    /lib/x86_64-linux-gnu \
    /usr/lib/x86_64-linux-gnu \
    /lib/aarch64-linux-gnu \
    /usr/lib/aarch64-linux-gnu \
    /lib64 \
    /usr/lib64 \
    /lib \
    /usr/lib
  do
    if [ -e "$dir/libxkbcommon-x11.so.0" ]; then
      return 0
    fi
  done
  return 1
}

if [ -d "$APPDIR/usr/lib" ] && ! muninn_host_has_xkbcommon_x11; then
  LD_LIBRARY_PATH="$APPDIR/usr/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  export LD_LIBRARY_PATH
  MUNINN_BUNDLED_XKB=1
else
  MUNINN_BUNDLED_XKB=0
fi
export MUNINN_BUNDLED_XKB

exec muninn "$@"
EOF
chmod 755 "$APPDIR/AppRun"

# --- bundle libraries that xkbcommon-dl dlopens (not visible to linuxdeploy) ---
# libxkbcommon-x11 is loaded with dlopen, so a tool that follows DT_NEEDED
# will not pick it up. Copy it and the matching core/xkb libs from the same
# prefix so the pair stays one build.
bundle_one_lib() {
  src=$1
  dest_dir=$2
  [ -f "$src" ] || fail "library not found: $src"
  base=$(basename "$src")
  # Copy the real file, then make sure the basename (often a soname symlink)
  # exists in the AppDir under that name.
  if [ -L "$src" ]; then
    real=$(readlink -f "$src") || fail "could not resolve symlink: $src"
    realbase=$(basename "$real")
    cp -L "$real" "$dest_dir/$realbase"
    if [ "$realbase" != "$base" ]; then
      ln -sf "$realbase" "$dest_dir/$base"
    fi
  else
    cp -L "$src" "$dest_dir/$base"
  fi
}

resolve_lib() {
  name=$1
  if [ -n "${MUNINN_APPIMAGE_LIB_DIR:-}" ]; then
    if [ -f "$MUNINN_APPIMAGE_LIB_DIR/$name" ]; then
      printf '%s\n' "$MUNINN_APPIMAGE_LIB_DIR/$name"
      return 0
    fi
    return 1
  fi
  # ldconfig -p prints "libfoo.so.0 (libc6,x86-64) => /path"
  if command -v ldconfig >/dev/null 2>&1; then
    path=$(ldconfig -p 2>/dev/null | awk -v n="$name" '$1 == n { print $NF; exit }')
    if [ -n "$path" ] && [ -f "$path" ]; then
      printf '%s\n' "$path"
      return 0
    fi
  fi
  for dir in \
    /usr/lib/"$ARCH"-linux-gnu \
    /lib/"$ARCH"-linux-gnu \
    /usr/lib \
    /lib
  do
    if [ -f "$dir/$name" ]; then
      printf '%s\n' "$dir/$name"
      return 0
    fi
  done
  return 1
}

LIBDIR="$APPDIR/usr/lib"
mkdir -p "$LIBDIR"
# The names xkbcommon-dl looks up, plus the usual link-time deps of the X11 module.
REQUIRED_LIBS="libxkbcommon-x11.so.0 libxkbcommon.so.0 libxcb-xkb.so.1"
missing=
for lib in $REQUIRED_LIBS; do
  if path=$(resolve_lib "$lib"); then
    bundle_one_lib "$path" "$LIBDIR"
    printf 'bundled %s from %s\n' "$lib" "$path" >&2
  else
    missing="$missing $lib"
  fi
done
if [ -n "$missing" ]; then
  if [ "${MUNINN_APPIMAGE_ALLOW_MISSING_LIBS:-0}" = 1 ]; then
    printf 'build-appimage: warning: missing libraries (allowed):%s\n' "$missing" >&2
    # Leave usr/lib in place only if something was copied.
    if [ -z "$(find "$LIBDIR" -mindepth 1 -maxdepth 1 2>/dev/null)" ]; then
      rmdir "$LIBDIR" 2>/dev/null || :
    fi
  else
    fail "required libraries not found:$missing (install libxkbcommon-x11-0 and libxcb-xkb1, or set MUNINN_APPIMAGE_LIB_DIR)"
  fi
fi

# --- invoke appimagetool and normalise the output name -----------------------
# Tags reach us as "v0.9.1". The catalog asks that the file not contain
# "linux" (every AppImage is for Linux). Published v0.12.0 and earlier used
# muninn_v${version}_linux_${ARCH}.AppImage; those historical assets stay
# under that name. New builds use Muninn-${version}-${ARCH}.AppImage.
version=${TAG#v}
version=${version#V}
name="Muninn-${version}-${ARCH}.AppImage"

BUILD_OUT="$WORK/out"
mkdir -p "$BUILD_OUT"
printf 'using pinned type-2 runtime %s: %s\n' "$RUNTIME_VERSION" "$RUNTIME" >&2
( cd "$BUILD_OUT" && APPIMAGE_EXTRACT_AND_RUN=1 ARCH="$ARCH" \
    "$TOOL" --no-appstream --runtime-file "$RUNTIME" \
    "$APPDIR" "$BUILD_OUT/$name" )

if [ ! -f "$BUILD_OUT/$name" ]; then
  # Some appimagetool builds ignore DEST; rename the single file they emit.
  produced=$(find "$BUILD_OUT" -maxdepth 1 -type f -name '*.AppImage')
  [ -n "$produced" ] || fail "appimagetool produced no AppImage"
  [ "$(printf '%s\n' "$produced" | wc -l | tr -d ' ')" -eq 1 ] ||
    fail "appimagetool produced more than one AppImage"
  mv "$produced" "$BUILD_OUT/$name"
fi

mkdir -p "$OUTPUT"
dest="$OUTPUT/$name"
mv "$BUILD_OUT/$name" "$dest"
printf '%s\n' "$dest"

#!/usr/bin/env bash
# Build a debug APK for the native Muninn Android host without Gradle.
# Requires ANDROID_HOME (SDK platform + build-tools), an NDK, kotlinc and JDK.
#
#   scripts/android-build.sh [--release] [--abi arm64-v8a|x86_64]
#   scripts/android-build.sh --print-version
#
# The output is target/android/muninn-android/<abi>/muninn-android-<abi>.apk.
# Rust and the Kotlin host come from the pinned Rune revision; see
# `docs/research/android/01-rune-android-capabilities.md`.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PROFILE="debug"
CARGO_PROFILE_ARGS=()
ABI="x86_64"
PRINT_VERSION=0
while [ "$#" -gt 0 ]; do
  case "$1" in
    --release) PROFILE="release"; CARGO_PROFILE_ARGS=(--release) ;;
    --abi) shift; ABI="$1" ;;
    --print-version) PRINT_VERSION=1 ;;
    --help|-h) sed -n '2,9p' "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
  shift
done

# The committed manifest is a template. Read the real version from the
# workspace package so an APK can never ship a stale versionName, and derive a
# monotonic integer versionCode from the same semver (0.15.0 -> 1500).
VERSION="$(awk '/^\[workspace\.package\]/{inside=1;next} /^\[/{inside=0} inside && /^version[[:space:]]*=/{sub(/^[^=]*=/, ""); gsub(/["[:space:]]/, ""); print; exit}' "$ROOT/Cargo.toml")"
if [ -z "$VERSION" ]; then
  echo "could not read workspace version from $ROOT/Cargo.toml" >&2
  exit 1
fi
CORE_VERSION="${VERSION%%[-+]*}"
IFS=. read -r MAJOR MINOR PATCH <<<"$CORE_VERSION"
MAJOR="${MAJOR//[^0-9]/}"; MAJOR="${MAJOR:-0}"
MINOR="${MINOR//[^0-9]/}"; MINOR="${MINOR:-0}"
PATCH="${PATCH//[^0-9]/}"; PATCH="${PATCH:-0}"
VERSION_CODE=$((10#$MAJOR * 10000 + 10#$MINOR * 100 + 10#$PATCH))
if [ "$PRINT_VERSION" -eq 1 ]; then
  printf 'versionName=%s\nversionCode=%s\n' "$VERSION" "$VERSION_CODE"
  exit 0
fi

case "$ABI" in
  arm64-v8a) TARGET="aarch64-linux-android" ;;
  x86_64) TARGET="x86_64-linux-android" ;;
  *) echo "unsupported ABI: $ABI (expected arm64-v8a or x86_64)" >&2; exit 2 ;;
esac

SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
if [ -z "$SDK" ] || [ ! -d "$SDK" ]; then
  echo "ANDROID_HOME (or ANDROID_SDK_ROOT) is not set" >&2
  exit 1
fi
NDK="${ANDROID_NDK_LATEST_HOME:-${ANDROID_NDK_HOME:-}}"
if [ -z "$NDK" ] && [ -d "$SDK/ndk" ]; then
  NDK="$(ls -1d "$SDK"/ndk/* 2>/dev/null | sort -V | tail -n 1)"
fi
if [ -z "$NDK" ] || [ ! -d "$NDK" ]; then
  echo "Android NDK not found (set ANDROID_NDK_LATEST_HOME or ANDROID_NDK_HOME)" >&2
  exit 1
fi
NDK_REV=$(sed -n 's/^Pkg.Revision=//p' "$NDK/source.properties" | tr -d '[:space:]')
if [ -n "$NDK_REV" ] && [ "${NDK_REV%%.*}" -lt 28 ] 2>/dev/null; then
  echo "NDK r28+ required for 16 KB page alignment (found r$NDK_REV)" >&2
  exit 1
fi
PLATFORM_DIR="$(ls -1d "$SDK"/platforms/android-* 2>/dev/null | sort -V | tail -n 1)"
BUILD_TOOLS="$(ls -1d "$SDK"/build-tools/* 2>/dev/null | sort -V | tail -n 1)"
ANDROID_JAR="$PLATFORM_DIR/android.jar"
if [ ! -f "$ANDROID_JAR" ] || [ ! -x "$BUILD_TOOLS/aapt2" ] || [ ! -x "$BUILD_TOOLS/d8" ]; then
  echo "Android SDK platform or build-tools (aapt2, d8) missing under $SDK" >&2
  exit 1
fi

HOST_OS="$(uname -s)"
case "$HOST_OS" in
  Linux) PREBUILT="linux-x86_64" ;;
  Darwin) PREBUILT="darwin-x86_64" ;;
  *) echo "unsupported host OS: $HOST_OS" >&2; exit 1 ;;
esac
NDK_BIN="$NDK/toolchains/llvm/prebuilt/$PREBUILT/bin"
CC_PATH="$(ls -1 "$NDK_BIN/$TARGET"*-clang 2>/dev/null | sort -V | tail -n 1)"
AR_PATH="$NDK_BIN/llvm-ar"
if [ -z "$CC_PATH" ] || [ ! -x "$CC_PATH" ]; then
  echo "Android NDK clang not found for $TARGET in $NDK_BIN" >&2
  exit 1
fi
TARGET_ENV="${TARGET//-/_}"
TARGET_UPPER="$(printf '%s' "$TARGET_ENV" | tr '[:lower:]' '[:upper:]')"
export "CC_${TARGET_ENV}=$CC_PATH"
export "AR_${TARGET_ENV}=$AR_PATH"
export "CARGO_TARGET_${TARGET_UPPER}_LINKER=$CC_PATH"

PKG="muninn-android"
LIB_STEM="muninn_android"
MANIFEST_TEMPLATE="$ROOT/crates/$PKG/AndroidManifest.xml"

# Play services identity API, vendored as AARs so the build needs no network
# and no Gradle. Versions are pinned together; `vendor/aar/SHA256SUMS` is the
# authority on bytes. The set is exactly the runtime closure of
# `Identity.getAuthorizationClient(Context).authorize(...)`:
#   play-services-auth       Identity, AuthorizationRequest/Result
#   play-services-base       Api/GoogleApiActivity/ConnectionResult
#   play-services-basement   Scope, SafeParcelable, Scopes
#   play-services-tasks      Task/OnCompleteListener
# plus androidx.collection's ArraySet/ArrayMap, which GoogleApiManager
# instantiates on the authorize path. The POM also names
# auth-api-phone/auth-base/fido/fragment/loader; those are outside the executed
# closure here and would pull a large AndroidX/Fragment tree into an activity
# that deliberately has no AndroidX dependency.
AAR_DIR="$ROOT/crates/$PKG/vendor/aar"
AAR_NAMES=(
  play-services-auth-21.2.0
  play-services-base-18.3.0
  play-services-basement-18.3.0
  play-services-tasks-18.1.0
)
# play-services-base's GoogleApiManager instantiates androidx.collection.ArraySet
# at runtime even though d8 only warns about it, so the collection jar is part
# of the executed closure. ArraySet has no Android resources and no further
# dependency; the jar is vendored next to the AARs.
JAR_DIR="$ROOT/crates/$PKG/vendor/jar"
JAR_NAMES=(
  androidx-collection-1.0.0
)
# Portable SHA-256 check: `sha256sum` is absent on stock macOS and the script
# already requires python3 for check_android_so.py.
verify_checksums() {
  local dir="$1"
  if [ ! -f "$dir/SHA256SUMS" ]; then
    echo "missing $dir/SHA256SUMS" >&2
    exit 1
  fi
  python3 - "$dir/SHA256SUMS" "$dir" <<'PY'
import hashlib
import pathlib
import sys

sums, root = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
failed = False
for line in sums.read_text(encoding="utf-8").splitlines():
    line = line.strip()
    if not line:
        continue
    digest, name = line.split(None, 1)
    name = name.lstrip("*")
    path = root / name
    if not path.is_file():
        print(f"missing vendored artifact: {path}", file=sys.stderr)
        failed = True
        continue
    actual = hashlib.sha256(path.read_bytes()).hexdigest()
    if actual != digest:
        print(f"checksum mismatch for {path}: {actual} != {digest}", file=sys.stderr)
        failed = True
if failed:
    sys.exit(1)
PY
}
verify_checksums "$AAR_DIR"
verify_checksums "$JAR_DIR"

echo "Building $PKG ($TARGET, $PROFILE)..."
cargo build --manifest-path "$ROOT/Cargo.toml" --target "$TARGET" -p "$PKG" "${CARGO_PROFILE_ARGS[@]}"

SO_PATH="$ROOT/target/$TARGET/$PROFILE/lib${LIB_STEM}.so"
if [ ! -f "$SO_PATH" ]; then
  echo "expected shared library not found: $SO_PATH" >&2
  exit 1
fi
python3 "$ROOT/scripts/check_android_so.py" \
  --so "$SO_PATH" \
  --clang "$CC_PATH" \
  --nm "$NDK_BIN/llvm-nm" \
  --readelf "$NDK_BIN/llvm-readelf" \
  --require-symbol JNI_OnLoad

OUT="$ROOT/target/android/$PKG/$ABI"
rm -rf "$OUT"
mkdir -p "$OUT/classes" "$OUT/dex" "$OUT/aar" "$OUT/apk/lib/$ABI"

# Extract the vendored AARs once. `classes.jar` joins the Kotlin classpath and
# the d8 inputs; the manifest and its `@integer/google_play_services_version`
# reference join the merged manifest. The AAR resource trees (sign-in button
# colours and translations) are deliberately not linked: no Muninn code renders
# them, and the only library resource a merged manifest references is the Play
# services version integer, which the merger inlines as a literal.
AAR_JARS=()
AAR_MANIFEST_DIRS=()
for name in "${AAR_NAMES[@]}"; do
  AAR_SRC="$AAR_DIR/$name.aar"
  AAR_OUT="$OUT/aar/$name"
  if [ ! -f "$AAR_SRC" ]; then
    echo "missing vendored $AAR_SRC" >&2
    exit 1
  fi
  mkdir -p "$AAR_OUT"
  unzip -qo "$AAR_SRC" -d "$AAR_OUT"
  if [ ! -f "$AAR_OUT/classes.jar" ] || [ ! -f "$AAR_OUT/AndroidManifest.xml" ]; then
    echo "$AAR_SRC is not an Android archive" >&2
    exit 1
  fi
  AAR_JARS+=("$AAR_OUT/classes.jar")
  AAR_MANIFEST_DIRS+=("$AAR_OUT")
done
EXTRA_JARS=()
for name in "${JAR_NAMES[@]}"; do
  jar="$JAR_DIR/$name.jar"
  if [ ! -f "$jar" ]; then
    echo "missing vendored $jar" >&2
    exit 1
  fi
  EXTRA_JARS+=("$jar")
done
LIB_JARS=("${AAR_JARS[@]}" "${EXTRA_JARS[@]}")

# aapt2 links the generated manifest, never the committed template: the APK's
# version fields always track Cargo.toml, and the library entries are merged
# from the pinned AARs rather than copied by hand.
MANIFEST_TEMPLATE_OUT="$OUT/AndroidManifest.template.xml"
MANIFEST="$OUT/AndroidManifest.xml"
sed -e "s/android:versionCode=\"[^\"]*\"/android:versionCode=\"$VERSION_CODE\"/" \
    -e "s/android:versionName=\"[^\"]*\"/android:versionName=\"$VERSION\"/" \
    "$MANIFEST_TEMPLATE" > "$MANIFEST_TEMPLATE_OUT"
MERGE_ARGS=()
for dir in "${AAR_MANIFEST_DIRS[@]}"; do MERGE_ARGS+=(--aar "$dir"); done
python3 "$ROOT/scripts/merge_android_manifests.py" \
  --app "$MANIFEST_TEMPLATE_OUT" "${MERGE_ARGS[@]}" --out "$MANIFEST"
echo "Manifest: versionName=$VERSION versionCode=$VERSION_CODE"

echo "Compiling the Kotlin host..."
KOTLIN_CP="$ANDROID_JAR"
for jar in "${LIB_JARS[@]}"; do KOTLIN_CP="$KOTLIN_CP:$jar"; done
kotlinc -cp "$KOTLIN_CP" -jvm-target 11 -d "$OUT/classes.jar" \
  "$ROOT"/crates/$PKG/android/java/dev/rune/*.kt

KOTLINC_BIN="$(command -v kotlinc)"
KOTLIN_HOME="$(cd "$(dirname "$KOTLINC_BIN")/.." && pwd)"
D8_INPUTS=("$OUT/classes.jar" "${LIB_JARS[@]}")
STDLIB_JARS=()
# The stdlib is not linked into classes.jar by kotlinc. Layouts differ:
# SDKMAN puts it under $KOTLIN_HOME/lib, distro packages under
# /usr/share/kotlin/lib. Include the jdk7/jdk8 bridges the host may call.
for stdlib in \
  "$KOTLIN_HOME/lib/kotlin-stdlib.jar" \
  "$KOTLIN_HOME/lib/kotlin-stdlib-jdk7.jar" \
  "$KOTLIN_HOME/lib/kotlin-stdlib-jdk8.jar" \
  "$KOTLIN_HOME/libexec/lib/kotlin-stdlib.jar" \
  "$KOTLIN_HOME/libexec/lib/kotlin-stdlib-jdk7.jar" \
  "$KOTLIN_HOME/libexec/lib/kotlin-stdlib-jdk8.jar" \
  /usr/share/kotlin/lib/kotlin-stdlib.jar \
  /usr/share/kotlin/lib/kotlin-stdlib-jdk7.jar \
  /usr/share/kotlin/lib/kotlin-stdlib-jdk8.jar
do
  if [ -f "$stdlib" ]; then STDLIB_JARS+=("$stdlib"); fi
done
if [ "${#STDLIB_JARS[@]}" -eq 0 ]; then
  echo "kotlin-stdlib.jar not found; the APK would crash with NoClassDefFoundError" >&2
  exit 1
fi
D8_INPUTS+=("${STDLIB_JARS[@]}")
"$BUILD_TOOLS/d8" --lib "$ANDROID_JAR" --min-api 26 --output "$OUT/dex" "${D8_INPUTS[@]}"

echo "Packaging APK..."
"$BUILD_TOOLS/aapt2" compile --dir "$ROOT/crates/$PKG/res" -o "$OUT/res.zip"
# `-R` treats resources as overlays; our new style has nothing to override, so
# let aapt2 add it to the table instead of failing the merge.
"$BUILD_TOOLS/aapt2" link -I "$ANDROID_JAR" --manifest "$MANIFEST" \
  -R "$OUT/res.zip" --auto-add-overlay -o "$OUT/unaligned.apk"
cp "$OUT/dex/classes.dex" "$OUT/apk/classes.dex"
cp "$SO_PATH" "$OUT/apk/lib/$ABI/lib${LIB_STEM}.so"
(cd "$OUT/apk" && zip -q -r "$OUT/unaligned.apk" classes.dex "lib/$ABI/lib${LIB_STEM}.so")
# `-P 16` selects 16 KB page alignment of native libraries; `-p` alone is the
# legacy 4 KB flag and its following number is byte alignment.
"$BUILD_TOOLS/zipalign" -P 16 -f -v 4 "$OUT/unaligned.apk" "$OUT/aligned.apk"
"$BUILD_TOOLS/zipalign" -c -P 16 -v 4 "$OUT/aligned.apk" >/dev/null

# Stable debug key outside $OUT (which is wiped every build): the SHA-1 must
# not change, or the Android OAuth client registered for this package breaks.
KEYSTORE="${HOME}/.android/muninn-debug.keystore"
mkdir -p "$(dirname "$KEYSTORE")"
if [ ! -f "$KEYSTORE" ]; then
  keytool -genkeypair -noprompt -keystore "$KEYSTORE" -storepass android -keypass android \
    -alias androiddebugkey -keyalg RSA -keysize 2048 -validity 10000 \
    -dname "CN=Muninn Debug,O=Muninn,C=US" >/dev/null 2>&1
fi

APK="$OUT/$PKG-$ABI.apk"
"$BUILD_TOOLS/apksigner" sign --ks "$KEYSTORE" --ks-pass pass:android --key-pass pass:android \
  --out "$APK" "$OUT/aligned.apk"
echo "Built APK: $APK"
echo "Debug SHA-1 for the Google OAuth client:"
keytool -list -v -keystore "$KEYSTORE" -storepass android 2>/dev/null | sed -n 's/^[[:space:]]*SHA1:[[:space:]]*//p'

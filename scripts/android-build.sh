#!/usr/bin/env bash
# Build a debug APK or a Play upload AAB for the native Muninn Android host
# without Gradle.
# Requires ANDROID_HOME (SDK platform + build-tools), an NDK, kotlinc and JDK.
#
#   scripts/android-build.sh [--release] [--abi arm64-v8a|x86_64]
#   scripts/android-build.sh [--release] --bundle
#   scripts/android-build.sh --print-version
#
# The APK output is target/android/muninn-android/<abi>/muninn-android-<abi>.apk.
# The AAB output is target/android/muninn-android/muninn-android-<version>.aab
# and is signed with the upload key, not the debug key. See docs/android.md.
# Rust and the Kotlin host come from the pinned Rune revision; see
# `docs/research/android/01-rune-android-capabilities.md`.
#
# Environment:
#   ANDROID_HOME / ANDROID_SDK_ROOT      SDK root (platform, build-tools 35+)
#   ANDROID_NDK_LATEST_HOME / ANDROID_NDK_HOME   NDK r28+ (else newest stable)
#   MUNINN_ANDROID_VERSION               optional version override (tag builds)
#   MUNINN_UPLOAD_KEYSTORE / _ALIAS / _PASS_FILE / _STOREPASS   upload key
#   SOURCE_DATE_EPOCH                    archive timestamps (defaults to HEAD)
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"

# Reproducible archives: zip records each entry's mtime, so pin it to the
# commit being built unless the caller chose an epoch. `zip -X` omits the
# per-host extra fields; together the two make the APK/AAB byte-stable across
# machines with the same toolchain.
if [ -z "${SOURCE_DATE_EPOCH:-}" ]; then
  SOURCE_DATE_EPOCH="$(git -C "$ROOT" log -1 --format=%ct 2>/dev/null || true)"
fi
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-0}"
PROFILE="debug"
CARGO_PROFILE_ARGS=()
ABI="x86_64"
ABI_SET=0
PRINT_VERSION=0
BUNDLE=0
while [ "$#" -gt 0 ]; do
  case "$1" in
    --release) PROFILE="release"; CARGO_PROFILE_ARGS=(--release) ;;
    --abi) shift; ABI="$1"; ABI_SET=1 ;;
    --bundle) BUNDLE=1 ;;
    --print-version) PRINT_VERSION=1 ;;
    --help|-h) sed -n '2,/^set -euo pipefail$/p' "$0" | sed '$d'; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
  shift
done
if [ "$BUNDLE" -eq 1 ] && [ "$ABI_SET" -eq 1 ]; then
  echo "--bundle builds both ABIs; do not combine it with --abi" >&2
  exit 2
fi

# The committed manifest is a template. Read the real version from the
# workspace package so an APK can never ship a stale versionName, and derive a
# monotonic integer versionCode from the same semver (0.15.0 -> 1500).
# MUNINN_ANDROID_VERSION overrides the read for a build from a tag/release
# rehearsal; it must name the same version as that tag.
VERSION="${MUNINN_ANDROID_VERSION:-}"
if [ -z "$VERSION" ]; then
  VERSION="$(awk '/^\[workspace\.package\]/{inside=1;next} /^\[/{inside=0} inside && /^version[[:space:]]*=/{sub(/^[^=]*=/, ""); gsub(/["[:space:]]/, ""); print; exit}' "$ROOT/Cargo.toml")"
fi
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
# A prerelease maps to the same integer as its release (0.16.1-rc1 and 0.16.1
# are both 1601), so Play would reject the second upload as a duplicate. A
# sideload APK may carry the prerelease name; a Play bundle must be the
# stable version, which is also what the listing should say.
if [ "$BUNDLE" -eq 1 ] && [ "$CORE_VERSION" != "$VERSION" ]; then
  echo "--bundle refuses the prerelease version $VERSION: its versionCode $VERSION_CODE" >&2
  echo "collides with ${CORE_VERSION}; build the bundle from the released version." >&2
  exit 1
fi
if [ "$PRINT_VERSION" -eq 1 ]; then
  printf 'versionName=%s\nversionCode=%s\n' "$VERSION" "$VERSION_CODE"
  exit 0
fi

if [ "$BUNDLE" -eq 1 ]; then
  ABIS=(arm64-v8a x86_64)
else
  ABIS=("$ABI")
fi
case "$ABI" in
  arm64-v8a) TARGET="aarch64-linux-android" ;;
  x86_64) TARGET="x86_64-linux-android" ;;
  *) echo "unsupported ABI: $ABI (expected arm64-v8a or x86_64)" >&2; exit 2 ;;
esac

# Pick the newest *stable* tool directory. `sort -V` ranks "36.0.0-rc1" above
# "36.0.0", so a preview installed beside a release would silently win; only
# plain dotted-numeric names (after the optional platform prefix) qualify.
newest_stable() {
  local prefix="$1" candidate name
  shift
  for candidate in "$@"; do
    name="${candidate##*/}"
    name="${name#"$prefix"}"
    case "$name" in
      ""|*[!0-9.]*|.*) continue ;;
    esac
    printf '%s\n' "$candidate"
  done | sort -V | tail -n 1
}

SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
if [ -z "$SDK" ] || [ ! -d "$SDK" ]; then
  echo "ANDROID_HOME (or ANDROID_SDK_ROOT) is not set" >&2
  exit 1
fi
NDK="${ANDROID_NDK_LATEST_HOME:-${ANDROID_NDK_HOME:-}}"
if [ -z "$NDK" ] && [ -d "$SDK/ndk" ]; then
  NDK="$(newest_stable "" "$SDK"/ndk/*)"
fi
if [ -z "$NDK" ] || [ ! -d "$NDK" ]; then
  echo "Android NDK not found (set ANDROID_NDK_LATEST_HOME or ANDROID_NDK_HOME)" >&2
  exit 1
fi
NDK_REV="$(sed -n 's/^Pkg\.Revision[[:space:]]*=[[:space:]]*//p' "$NDK/source.properties" 2>/dev/null | tr -d '[:space:]')"
if [ -z "$NDK_REV" ]; then
  # A revision we cannot read is not a revision we can vouch for: the 16 KB
  # alignment requirement below must never be skipped by an unparsed file.
  echo "could not read the NDK revision from $NDK/source.properties" >&2
  exit 1
fi
if [ "${NDK_REV%%.*}" -lt 28 ] 2>/dev/null; then
  echo "NDK r28+ required for 16 KB page alignment (found r$NDK_REV)" >&2
  exit 1
fi
PLATFORM_DIR="$(newest_stable "android-" "$SDK"/platforms/android-*)"
BUILD_TOOLS="$(newest_stable "" "$SDK"/build-tools/*)"
if [ -z "$PLATFORM_DIR" ] || [ -z "$BUILD_TOOLS" ]; then
  echo "Android SDK platform or build-tools missing under $SDK" >&2
  exit 1
fi
BUILD_TOOLS_REV="$(sed -n 's/^Pkg\.Revision[[:space:]]*=[[:space:]]*//p' "$BUILD_TOOLS/source.properties" 2>/dev/null | tr -d '[:space:]')"
if [ -z "$BUILD_TOOLS_REV" ]; then
  echo "could not read the build-tools revision from $BUILD_TOOLS/source.properties" >&2
  exit 1
fi
if [ "${BUILD_TOOLS_REV%%.*}" -lt 35 ] 2>/dev/null; then
  echo "build-tools 35+ required for 'zipalign -P' 16 KB alignment (found $BUILD_TOOLS_REV)" >&2
  exit 1
fi
ANDROID_JAR="$PLATFORM_DIR/android.jar"
if [ ! -f "$ANDROID_JAR" ] || [ ! -x "$BUILD_TOOLS/aapt2" ] || [ ! -x "$BUILD_TOOLS/d8" ] \
  || [ ! -x "$BUILD_TOOLS/zipalign" ] || [ ! -x "$BUILD_TOOLS/apksigner" ]; then
  echo "Android SDK platform or build-tools (aapt2, d8, zipalign, apksigner) missing under $SDK" >&2
  exit 1
fi

HOST_OS="$(uname -s)"
case "$HOST_OS" in
  Linux) PREBUILT="linux-x86_64" ;;
  Darwin) PREBUILT="darwin-x86_64" ;;
  *) echo "unsupported host OS: $HOST_OS" >&2; exit 1 ;;
esac
NDK_BIN="$NDK/toolchains/llvm/prebuilt/$PREBUILT/bin"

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
# bundled by `--bundle`; pinned bytes, no build-time network.
BUNDLETOOL_DIR="$ROOT/crates/$PKG/vendor/bundletool"
BUNDLETOOL_JAR_NAME="bundletool-all-1.18.3.jar"
BUNDLETOOL_JAR="$BUNDLETOOL_DIR/$BUNDLETOOL_JAR_NAME"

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
if [ "$BUNDLE" -eq 1 ]; then
  verify_checksums "$BUNDLETOOL_DIR"
  JAVA_BIN="${JAVA_HOME:+$JAVA_HOME/bin/java}"
  JAVA_BIN="${JAVA_BIN:-java}"
  if [ ! -f "$BUNDLETOOL_JAR" ]; then
    echo "missing vendored bundletool: $BUNDLETOOL_JAR" >&2
    exit 1
  fi
  if ! command -v "$JAVA_BIN" >/dev/null 2>&1; then
    echo "java is required for --bundle (bundletool)" >&2
    exit 1
  fi
  if ! command -v jarsigner >/dev/null 2>&1; then
    echo "jarsigner is required for --bundle; install a full JDK" >&2
    exit 1
  fi
fi

# Build one ABI and leave the validated shared library in $SO_PATH.
SO_PATH=""
build_rust_abi() {
  local abi="$1" target cc_path ar_path target_env target_upper
  case "$abi" in
    arm64-v8a) target="aarch64-linux-android" ;;
    x86_64) target="x86_64-linux-android" ;;
    *) echo "unsupported ABI: $abi (expected arm64-v8a or x86_64)" >&2; exit 2 ;;
  esac
  cc_path="$(ls -1 "$NDK_BIN/$target"*-clang 2>/dev/null | sort -V | tail -n 1)"
  ar_path="$NDK_BIN/llvm-ar"
  if [ -z "$cc_path" ] || [ ! -x "$cc_path" ]; then
    echo "Android NDK clang not found for $target in $NDK_BIN" >&2
    exit 1
  fi
  target_env="${target//-/_}"
  target_upper="$(printf '%s' "$target_env" | tr '[:lower:]' '[:upper:]')"
  export "CC_${target_env}=$cc_path"
  export "AR_${target_env}=$ar_path"
  export "CARGO_TARGET_${target_upper}_LINKER=$cc_path"

  echo "Building $PKG ($target, $PROFILE)..."
  cargo build --manifest-path "$ROOT/Cargo.toml" --target "$target" -p "$PKG" "${CARGO_PROFILE_ARGS[@]}"

  SO_PATH="$ROOT/target/$target/$PROFILE/lib${LIB_STEM}.so"
  if [ ! -f "$SO_PATH" ]; then
    echo "expected shared library not found: $SO_PATH" >&2
    exit 1
  fi
  python3 "$ROOT/scripts/check_android_so.py" \
    --so "$SO_PATH" \
    --clang "$cc_path" \
    --nm "$NDK_BIN/llvm-nm" \
    --readelf "$NDK_BIN/llvm-readelf" \
    --require-symbol JNI_OnLoad \
    --require-symbol Java_dev_muninn_SafVault_nativeInstall \
    --require-symbol Java_dev_muninn_SafVault_nativeTreePickResult
}

# Extract the vendored AARs and jars once. `classes.jar` joins the Kotlin
# classpath and the d8 inputs; the manifest and its
# `@integer/google_play_services_version` reference join the merged manifest.
# The AAR resource trees (sign-in button colours and translations) are
# deliberately not linked: no Muninn code renders them, and the only library
# resource a merged manifest references is the Play services version integer,
# which the merger inlines as a literal.
LIB_JARS=()
AAR_MANIFEST_DIRS=()
prepare_libraries() {
  local out="$1" name aar_src aar_out jar
  mkdir -p "$out/classes" "$out/dex" "$out/aar"
  AAR_JARS=()
  AAR_MANIFEST_DIRS=()
  for name in "${AAR_NAMES[@]}"; do
    aar_src="$AAR_DIR/$name.aar"
    aar_out="$out/aar/$name"
    if [ ! -f "$aar_src" ]; then
      echo "missing vendored $aar_src" >&2
      exit 1
    fi
    mkdir -p "$aar_out"
    unzip -qo "$aar_src" -d "$aar_out"
    if [ ! -f "$aar_out/classes.jar" ] || [ ! -f "$aar_out/AndroidManifest.xml" ]; then
      echo "$aar_src is not an Android archive" >&2
      exit 1
    fi
    AAR_JARS+=("$aar_out/classes.jar")
    AAR_MANIFEST_DIRS+=("$aar_out")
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
}

# aapt2 links the generated manifest, never the committed template: the APK's
# version fields always track Cargo.toml, and the library entries are merged
# from the pinned AARs rather than copied by hand.
generate_manifest() {
  local out="$1" dir
  MANIFEST_TEMPLATE_OUT="$out/AndroidManifest.template.xml"
  MANIFEST="$out/AndroidManifest.xml"
  sed -e "s/android:versionCode=\"[^\"]*\"/android:versionCode=\"$VERSION_CODE\"/" \
      -e "s/android:versionName=\"[^\"]*\"/android:versionName=\"$VERSION\"/" \
      "$MANIFEST_TEMPLATE" > "$MANIFEST_TEMPLATE_OUT"
  MERGE_ARGS=()
  for dir in "${AAR_MANIFEST_DIRS[@]}"; do MERGE_ARGS+=(--aar "$dir"); done
  python3 "$ROOT/scripts/merge_android_manifests.py" \
    --app "$MANIFEST_TEMPLATE_OUT" "${MERGE_ARGS[@]}" --out "$MANIFEST"
  if [ "$PROFILE" = "debug" ]; then
    # A debug APK is the local sideload build; mark it debuggable so adb
    # attach/run-as work. Release APKs and the Play bundle keep the default.
    awk '{ if (!done && sub(/<application/, "<application android:debuggable=\"true\"")) done = 1; print }' \
      "$MANIFEST" > "$MANIFEST.debuggable"
    mv "$MANIFEST.debuggable" "$MANIFEST"
  fi
  echo "Manifest: versionName=$VERSION versionCode=$VERSION_CODE"
}

# Pin every staged file's mtime to SOURCE_DATE_EPOCH so the archive depends on
# the commit, not the checkout time. Python is already a build prerequisite.
normalize_timestamps() {
  python3 - "$1" "$SOURCE_DATE_EPOCH" <<'PY'
import os
import pathlib
import sys

root = pathlib.Path(sys.argv[1])
epoch = int(sys.argv[2])
for path in root.rglob("*"):
    os.utime(path, (epoch, epoch), follow_symlinks=False)
os.utime(root, (epoch, epoch))
PY
}

compile_kotlin_and_dex() {
  local out="$1" kotlin_cp="$ANDROID_JAR" jar stdlib kotlinc_bin kotlin_home
  local stdlibs=()
  for jar in "${LIB_JARS[@]}"; do kotlin_cp="$kotlin_cp:$jar"; done
  echo "Compiling the Kotlin host..."
  kotlinc -cp "$kotlin_cp" -jvm-target 11 -d "$out/classes.jar" \
    "$ROOT"/crates/$PKG/android/java/dev/rune/*.kt \
    "$ROOT"/crates/$PKG/android/java/dev/muninn/*.kt

  kotlinc_bin="$(command -v kotlinc)"
  kotlin_home="$(cd "$(dirname "$kotlinc_bin")/.." && pwd)"
  D8_INPUTS=("$out/classes.jar" "${LIB_JARS[@]}")
  STDLIB_JARS=()
  # The stdlib is not linked into classes.jar by kotlinc. Layouts differ:
  # SDKMAN puts it under $KOTLIN_HOME/lib, distro packages under
  # /usr/share/kotlin/lib. Include the jdk7/jdk8 bridges the host may call.
  stdlibs=(
    "$kotlin_home/lib/kotlin-stdlib.jar"
    "$kotlin_home/lib/kotlin-stdlib-jdk7.jar"
    "$kotlin_home/lib/kotlin-stdlib-jdk8.jar"
    "$kotlin_home/libexec/lib/kotlin-stdlib.jar"
    "$kotlin_home/libexec/lib/kotlin-stdlib-jdk7.jar"
    "$kotlin_home/libexec/lib/kotlin-stdlib-jdk8.jar"
    /usr/share/kotlin/lib/kotlin-stdlib.jar
    /usr/share/kotlin/lib/kotlin-stdlib-jdk7.jar
    /usr/share/kotlin/lib/kotlin-stdlib-jdk8.jar
  )
  for stdlib in "${stdlibs[@]}"; do
    if [ -f "$stdlib" ]; then STDLIB_JARS+=("$stdlib"); fi
  done
  if [ "${#STDLIB_JARS[@]}" -eq 0 ]; then
    echo "kotlin-stdlib.jar not found; the APK would crash with NoClassDefFoundError" >&2
    exit 1
  fi
  D8_INPUTS+=("${STDLIB_JARS[@]}")
  "$BUILD_TOOLS/d8" --lib "$ANDROID_JAR" --min-api 26 --output "$out/dex" "${D8_INPUTS[@]}"
}

compile_resources() {
  local out="$1"
  "$BUILD_TOOLS/aapt2" compile --dir "$ROOT/crates/$PKG/res" -o "$out/res.zip"
}

# Stable debug key outside $OUT (which is wiped every build): the SHA-1 must
# not change, or the Android OAuth client registered for this package breaks.
debug_keystore() {
  KEYSTORE="${HOME}/.android/muninn-debug.keystore"
  mkdir -p "$(dirname "$KEYSTORE")"
  if [ ! -f "$KEYSTORE" ]; then
    keytool -genkeypair -noprompt -keystore "$KEYSTORE" -storepass android -keypass android \
      -alias androiddebugkey -keyalg RSA -keysize 2048 -validity 10000 \
      -dname "CN=Muninn Debug,O=Muninn,C=US" >/dev/null 2>&1
  fi
}

package_apk() {
  local abi="$1"
  OUT="$ROOT/target/android/$PKG/$abi"
  rm -rf "$OUT"
  mkdir -p "$OUT" "$OUT/apk/lib/$abi"
  prepare_libraries "$OUT"
  generate_manifest "$OUT"
  compile_kotlin_and_dex "$OUT"

  echo "Packaging APK..."
  compile_resources "$OUT"
  # `-R` treats resources as overlays; our new style has nothing to override, so
  # let aapt2 add it to the table instead of failing the merge.
  "$BUILD_TOOLS/aapt2" link -I "$ANDROID_JAR" --manifest "$MANIFEST" \
    -R "$OUT/res.zip" --auto-add-overlay -o "$OUT/unaligned.apk"
  cp "$OUT/dex/classes.dex" "$OUT/apk/classes.dex"
  cp "$SO_PATH" "$OUT/apk/lib/$abi/lib${LIB_STEM}.so"
  normalize_timestamps "$OUT/apk"
  # `-X` drops per-host zip extra fields. The native library must be *stored*,
  # not deflated: zipalign can only align uncompressed entries, so a deflated
  # lib would make `-P 16` a no-op and the APK unloadable on 16 KB-page
  # devices. classes.dex stays deflated.
  (cd "$OUT/apk" && zip -q -X "$OUT/unaligned.apk" classes.dex)
  (cd "$OUT/apk" && zip -q -X -0 "$OUT/unaligned.apk" "lib/$abi/lib${LIB_STEM}.so")
  # Assert the entry really is stored before trusting the alignment pass.
  local method
  method="$(unzip -v "$OUT/unaligned.apk" "lib/$abi/lib${LIB_STEM}.so" | awk 'NR > 3 && $NF ~ /\.so$/ { print $2; exit }')"
  if [ "$method" != "Stored" ]; then
    echo "native library is ${method:-missing} in the APK; zipalign -P 16 cannot align it" >&2
    exit 1
  fi
  # `-P 16` selects 16 KB page alignment of native libraries; `-p` alone is the
  # legacy 4 KB flag and its following number is byte alignment.
  "$BUILD_TOOLS/zipalign" -P 16 -f -v 4 "$OUT/unaligned.apk" "$OUT/aligned.apk"
  "$BUILD_TOOLS/zipalign" -c -P 16 -v 4 "$OUT/aligned.apk" >/dev/null

  debug_keystore
  APK="$OUT/$PKG-$abi.apk"
  "$BUILD_TOOLS/apksigner" sign --ks "$KEYSTORE" --ks-pass pass:android --key-pass pass:android \
    --out "$APK" "$OUT/aligned.apk"
  echo "Built APK: $APK"
  echo "Debug SHA-1 for the Google OAuth client:"
  keytool -list -v -keystore "$KEYSTORE" -storepass android 2>/dev/null | sed -n 's/^[[:space:]]*SHA1:[[:space:]]*//p'
}

# Write the upload password to its 0600 file. jar/keytool both read the file,
# so it must match however the password was supplied.
write_upload_pass_file() {
  (umask 077; printf '%s\n' "$1" > "$UPLOAD_PASS_FILE")
  chmod 600 "$UPLOAD_PASS_FILE"
}

# The upload keystore is long-lived and separate from the debug key. The first
# AAB uploaded to Play locks it as the upload key; it is not the Play
# app-signing key and it must be backed up.
upload_keystore() {
  UPLOAD_KEYSTORE="${MUNINN_UPLOAD_KEYSTORE:-$HOME/.android/muninn-upload.keystore}"
  UPLOAD_ALIAS="${MUNINN_UPLOAD_ALIAS:-muninn-upload}"
  UPLOAD_PASS_FILE="${MUNINN_UPLOAD_PASS_FILE:-$UPLOAD_KEYSTORE.pass}"
  mkdir -p "$(dirname "$UPLOAD_KEYSTORE")"
  if [ ! -f "$UPLOAD_KEYSTORE" ]; then
    local pass
    if [ -n "${MUNINN_UPLOAD_STOREPASS:-}" ]; then
      pass="$MUNINN_UPLOAD_STOREPASS"
    else
      pass="$(python3 -c 'import secrets; print(secrets.token_urlsafe(24))')"
    fi
    keytool -genkeypair -noprompt -keystore "$UPLOAD_KEYSTORE" -storepass "$pass" -keypass "$pass" \
      -alias "$UPLOAD_ALIAS" -keyalg RSA -keysize 4096 -validity 10000 \
      -dname "CN=Muninn Upload,O=Muninn,C=US" >/dev/null 2>&1
    write_upload_pass_file "$pass"
    echo "WARNING: created the Play upload key at $UPLOAD_KEYSTORE" >&2
    echo "WARNING: the first AAB uploaded to Google Play locks this upload key." >&2
    echo "WARNING: back up the keystore AND $UPLOAD_PASS_FILE; losing them blocks updates." >&2
    echo "WARNING: this upload key is NOT the Play app-signing key; do not register its SHA-1 as the Android OAuth client." >&2
  fi
  if [ -n "${MUNINN_UPLOAD_STOREPASS:-}" ]; then
    UPLOAD_PASS="$MUNINN_UPLOAD_STOREPASS"
    # jarsigner reads this from the environment, so the documented override
    # is really in effect. Keep the 0600 file in step: keytool has no `:env`
    # form, and a later run without the variable must still open the key.
    write_upload_pass_file "$UPLOAD_PASS"
    JARSIGNER_PASS_ARGS=(-storepass:env MUNINN_UPLOAD_STOREPASS -keypass:env MUNINN_UPLOAD_STOREPASS)
  elif [ -f "$UPLOAD_PASS_FILE" ]; then
    UPLOAD_PASS="$(cat "$UPLOAD_PASS_FILE")"
    JARSIGNER_PASS_ARGS=(-storepass:file "$UPLOAD_PASS_FILE" -keypass:file "$UPLOAD_PASS_FILE")
  else
    echo "upload keystore exists but $UPLOAD_PASS_FILE is missing; set MUNINN_UPLOAD_STOREPASS" >&2
    exit 1
  fi
}

package_bundle() {
  local abi so lines
  OUT="$ROOT/target/android/$PKG/bundle"
  rm -rf "$OUT"
  mkdir -p "$OUT"

  SO_PATHS=()
  for abi in "${ABIS[@]}"; do
    build_rust_abi "$abi"
    SO_PATHS+=("$abi:$SO_PATH")
  done

  prepare_libraries "$OUT"
  generate_manifest "$OUT"
  compile_kotlin_and_dex "$OUT"
  compile_resources "$OUT"

  echo "Assembling the base module..."
  MODULE="$OUT/base"
  rm -rf "$MODULE"
  mkdir -p "$MODULE/manifest" "$MODULE/dex"
  cp "$OUT/dex/classes.dex" "$MODULE/dex/classes.dex"
  for entry in "${SO_PATHS[@]}"; do
    abi="${entry%%:*}"
    so="${entry#*:}"
    mkdir -p "$MODULE/lib/$abi"
    cp "$so" "$MODULE/lib/$abi/lib${LIB_STEM}.so"
  done

  # bundletool needs the manifest and resources in protobuf form. build-tools
  # aapt2 in this repository's pinned toolchain supports `--proto-format`; the
  # old advice to download a separate AAPT2 predates it. The linked proto APK
  # carries AndroidManifest.xml, resources.pb and res/ at its root.
  "$BUILD_TOOLS/aapt2" link -I "$ANDROID_JAR" --manifest "$MANIFEST" \
    -R "$OUT/res.zip" --auto-add-overlay --proto-format -o "$OUT/proto.apk"
  unzip -qo "$OUT/proto.apk" -d "$OUT/proto"
  cp "$OUT/proto/AndroidManifest.xml" "$MODULE/manifest/AndroidManifest.xml"
  cp "$OUT/proto/resources.pb" "$MODULE/resources.pb"
  if [ -d "$OUT/proto/res" ]; then
    cp -R "$OUT/proto/res" "$MODULE/res"
  fi

  for required in manifest/AndroidManifest.xml resources.pb dex/classes.dex; do
    if [ ! -f "$MODULE/$required" ]; then
      echo "base module is missing $required" >&2
      exit 1
    fi
  done
  for abi in "${ABIS[@]}"; do
    if [ ! -f "$MODULE/lib/$abi/lib${LIB_STEM}.so" ]; then
      echo "base module is missing the $abi native library" >&2
      exit 1
    fi
  done

  normalize_timestamps "$MODULE"
  (cd "$MODULE" && zip -q -X -r "$OUT/base.zip" .)
  echo "Building AAB with vendored bundletool 1.18.3..."
  "$JAVA_BIN" -jar "$BUNDLETOOL_JAR" build-bundle \
    --modules="$OUT/base.zip" --output="$OUT/unsigned.aab"

  upload_keystore
  AAB="$ROOT/target/android/$PKG/$PKG-$VERSION.aab"
  cp "$OUT/unsigned.aab" "$AAB"
  echo "Signing AAB with the upload key..."
  # The pass phrases come from the environment when MUNINN_UPLOAD_STOREPASS is
  # set (jarsigner's :env form), else from the 0600 file that upload_keystore
  # keeps in step. `-keypass:env` uses the same variable: the upload key was
  # generated with one password for both.
  jarsigner -keystore "$UPLOAD_KEYSTORE" "${JARSIGNER_PASS_ARGS[@]}" \
    -sigalg SHA256withRSA -digestalg SHA-256 \
    "$AAB" "$UPLOAD_ALIAS" >/dev/null
  jarsigner -verify -keystore "$UPLOAD_KEYSTORE" -storepass:file "$UPLOAD_PASS_FILE" \
    "$AAB" 2>/dev/null | grep -q 'jar verified' || {
      echo "AAB signature did not verify: $AAB" >&2
      exit 1
    }
  "$JAVA_BIN" -jar "$BUNDLETOOL_JAR" validate --bundle="$AAB" >/dev/null

  echo "Built AAB: $AAB"
  lines="$(keytool -list -v -keystore "$UPLOAD_KEYSTORE" -storepass:file "$UPLOAD_PASS_FILE" -alias "$UPLOAD_ALIAS" 2>/dev/null)"
  echo "Upload key (record this; not the Play app-signing key):"
  printf '%s\n' "$lines" | sed -n -e 's/^[[:space:]]*SHA1:[[:space:]]*/  SHA-1:   /p' -e 's/^[[:space:]]*SHA256:[[:space:]]*/  SHA-256: /p'
  echo "Back up $UPLOAD_KEYSTORE and $UPLOAD_PASS_FILE."
}

if [ "$BUNDLE" -eq 1 ]; then
  package_bundle
else
  build_rust_abi "$ABI"
  package_apk "$ABI"
fi

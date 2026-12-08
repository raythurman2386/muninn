//! The APK build script's version fields must track `Cargo.toml` (#374).
//!
//! The script is a bash script, so the whole test crate is Unix-only.

#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;

fn workspace_version() -> String {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
    let text = std::fs::read_to_string(&manifest).expect("workspace Cargo.toml");
    let mut in_package = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[workspace.package]";
        } else if in_package && line.starts_with("version") {
            let value = line.split('=').nth(1).expect("version value").trim();
            return value.trim_matches('"').to_owned();
        }
    }
    panic!("workspace.package version missing");
}

fn expected_version_code(version: &str) -> u64 {
    let core = version.split(['-', '+']).next().unwrap_or(version);
    let mut numeric = core.split('.').map(|part| {
        part.chars()
            .filter(char::is_ascii_digit)
            .collect::<String>()
    });
    let major = numeric
        .next()
        .unwrap_or_default()
        .parse::<u64>()
        .unwrap_or(0);
    let minor = numeric
        .next()
        .unwrap_or_default()
        .parse::<u64>()
        .unwrap_or(0);
    let patch = numeric
        .next()
        .unwrap_or_default()
        .parse::<u64>()
        .unwrap_or(0);
    major * 10000 + minor * 100 + patch
}

/// The launch surface is painted by Android before Rune's first frame. Keep
/// the manifest, the resource file and the build script's overlay flag in step
/// so a future edit cannot silently restore the pure-black flash (#378).
#[test]
fn startup_theme_resources_are_wired() {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest = std::fs::read_to_string(crate_root.join("AndroidManifest.xml"))
        .expect("AndroidManifest.xml");
    assert!(
        manifest.contains("android:theme=\"@style/MuninnTheme\""),
        "manifest must use the Muninn launch theme"
    );

    let styles = std::fs::read_to_string(crate_root.join("res/values/styles.xml"))
        .expect("res/values/styles.xml");
    assert!(
        styles.contains("<style name=\"MuninnTheme\""),
        "MuninnTheme style is missing"
    );
    assert!(
        styles.contains("android:windowSplashScreenBackground"),
        "the system splash screen would stay pure black"
    );

    let launch =
        std::fs::read_to_string(crate_root.join("android/java/dev/rune/MuninnLaunchTheme.kt"))
            .expect("MuninnLaunchTheme.kt");
    assert!(
        launch.contains("\"dark\" -> true") && launch.contains("\"light\" -> false"),
        "saved theme modes must drive the activity window colour"
    );

    let view = std::fs::read_to_string(crate_root.join("android/java/dev/rune/RuneView.kt"))
        .expect("RuneView.kt");
    assert!(
        view.contains("onFirstFrame?.invoke()"),
        "the first-frame cover must be released after Rune draws"
    );
    assert!(
        !view.contains("setBackgroundColor(") && !view.contains("lockCanvas("),
        "view backgrounds and canvas locks break Rune's GPU surface"
    );

    let activity =
        std::fs::read_to_string(crate_root.join("android/java/dev/rune/RuneActivity.kt"))
            .expect("RuneActivity.kt");
    assert!(
        activity.contains("container.foreground") && activity.contains("onFirstFrame"),
        "the activity must cover the surface until the first frame"
    );

    let root = crate_root.join("../..");
    let script = std::fs::read_to_string(root.join("scripts/android-build.sh"))
        .expect("scripts/android-build.sh");
    assert!(
        script.contains("--auto-add-overlay"),
        "aapt2 must add the new style instead of treating it as an overlay"
    );
}

/// Stage 9b replaced the launch-intent trigger and the custom-scheme redirect
/// with Play services' `AuthorizationClient` called through JNI. The manifest
/// must not claim a redirect URI, and the Kotlin bridge, its JNI symbols and
/// the no-token logging rule must stay wired together.
#[test]
fn authorization_client_bridge_is_wired_and_the_redirect_is_gone() {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest =
        std::fs::read_to_string(crate_root.join("AndroidManifest.xml")).expect("AndroidManifest");
    for forbidden in [
        "com.googleusercontent.apps",
        "android.intent.action.VIEW",
        "android.intent.category.BROWSABLE",
        "/oauth2redirect",
    ] {
        assert!(
            !manifest.contains(forbidden),
            "the manifest must not register the old redirect ({forbidden})"
        );
    }
    assert!(manifest.contains(r#"android:launchMode="singleTop""#));

    let activity =
        std::fs::read_to_string(crate_root.join("android/java/dev/rune/RuneActivity.kt"))
            .expect("RuneActivity.kt");
    for needle in [
        "MuninnKeystore.install(this)",
        "MuninnAuthorization.install(this)",
        "MuninnAuthorization.onActivityResult(this, requestCode, resultCode, data)",
    ] {
        assert!(
            activity.contains(needle),
            "RuneActivity.kt is missing {needle}"
        );
    }
    assert!(
        !activity.contains("MuninnOAuth.deliver"),
        "the custom-scheme handshake must leave the runtime path"
    );
    assert!(
        !activity.contains("ACTION_AUTHORIZE_DRIVE"),
        "the launch-intent trigger must leave the runtime path"
    );

    let bridge =
        std::fs::read_to_string(crate_root.join("android/java/dev/rune/MuninnAuthorization.kt"))
            .expect("MuninnAuthorization.kt");
    for needle in [
        "Identity.getAuthorizationClient(activity.applicationContext)",
        "AuthorizationRequest.builder()",
        "setRequestedScopes(listOf(Scope(DRIVE_APPDATA_SCOPE)))",
        "https://www.googleapis.com/auth/drive.appdata",
        "startIntentSenderForResult",
        "getAuthorizationResultFromIntent",
        "nativeInstallAccessToken",
        "nativeAuthorizationFailed",
        "nativeInstallBridge",
        "requestFromNative",
        "AuthorizationResult",
    ] {
        assert!(
            bridge.contains(needle),
            "MuninnAuthorization.kt is missing {needle}"
        );
    }
    assert!(
        !bridge.contains("Log.") && !bridge.contains("println"),
        "the bridge must never log; the token would leak"
    );
    assert!(
        !bridge.contains("clientId") && !bridge.contains("redirectUri"),
        "AuthorizationClient identifies the app by package and signing SHA-1"
    );

    let script = std::fs::read_to_string(crate_root.join("../../scripts/android-build.sh"))
        .expect("scripts/android-build.sh");
    assert!(
        script.contains("android/java/dev/rune/*.kt"),
        "the APK build must compile every Kotlin host file"
    );
}

/// The Play services AARs are build inputs, not a Gradle download. Pin the
/// bytes, verify them before extraction, and keep both the Kotlin classpath and
/// the d8 inputs in step.
#[test]
fn vendored_play_services_aars_are_pinned_and_verified() {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let vendor = crate_root.join("vendor/aar");
    let sums = std::fs::read_to_string(vendor.join("SHA256SUMS")).expect("SHA256SUMS");
    let expected = [
        "play-services-auth-21.2.0.aar",
        "play-services-base-18.3.0.aar",
        "play-services-basement-18.3.0.aar",
        "play-services-tasks-18.1.0.aar",
    ];
    for name in expected {
        assert!(sums.contains(name), "SHA256SUMS must pin {name}");
        assert!(vendor.join(name).is_file(), "vendored AAR missing: {name}");
    }

    // The test shell may not have sha256sum (macOS); python3 is a build
    // prerequisite already (check_android_so.py).
    let output = Command::new("python3")
        .current_dir(&vendor)
        .args([
            "-c",
            r#"
import hashlib, pathlib, sys
bad = []
for line in pathlib.Path("SHA256SUMS").read_text().splitlines():
    if not line.strip():
        continue
    digest, name = line.split(None, 1)
    actual = hashlib.sha256(pathlib.Path(name).read_bytes()).hexdigest()
    if actual != digest:
        bad.append(name)
if bad:
    sys.exit("checksum mismatch: " + ", ".join(bad))
"#,
        ])
        .output()
        .expect("run the SHA-256 check");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let jars = crate_root.join("vendor/jar");
    let jar_sums = std::fs::read_to_string(jars.join("SHA256SUMS")).expect("jar SHA256SUMS");
    let collection_jar = "androidx-collection-1.0.0.jar";
    assert!(
        jar_sums.contains(collection_jar),
        "jar SHA256SUMS must pin {collection_jar}"
    );
    assert!(
        jars.join(collection_jar).is_file(),
        "vendored jar missing: {collection_jar}"
    );
    let output = Command::new("python3")
        .current_dir(&jars)
        .args([
            "-c",
            r#"
import hashlib, pathlib, sys
bad = []
for line in pathlib.Path("SHA256SUMS").read_text().splitlines():
    if not line.strip():
        continue
    digest, name = line.split(None, 1)
    actual = hashlib.sha256(pathlib.Path(name).read_bytes()).hexdigest()
    if actual != digest:
        bad.append(name)
if bad:
    sys.exit("checksum mismatch: " + ", ".join(bad))
"#,
        ])
        .output()
        .expect("run the jar SHA-256 check");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let readme = std::fs::read_to_string(vendor.join("README.md")).expect("vendor README");
    for needle in [
        "https://dl.google.com/dl/android/maven2/",
        "play-services-auth/21.2.0",
        "androidx.collection",
        "DriveScopes.DRIVE_APPDATA",
    ] {
        assert!(readme.contains(needle), "vendor README is missing {needle}");
    }

    let script = std::fs::read_to_string(crate_root.join("../../scripts/android-build.sh"))
        .expect("scripts/android-build.sh");
    for name in expected {
        let stem = name.trim_end_matches(".aar");
        assert!(
            script.contains(stem),
            "android-build.sh does not name {stem}"
        );
    }
    for needle in [
        "AAR_JARS",
        "JAR_DIR",
        "androidx-collection",
        "classes.jar",
        "merge_android_manifests.py",
        "SHA256SUMS",
    ] {
        assert!(
            script.contains(needle),
            "android-build.sh is missing {needle}"
        );
    }
}

/// The library manifests contribute `com.google.android.gms.version`, which
/// Play services checks before it will serve an authorization request. The
/// merger must inline the integer resource (the AAR resources are not linked)
/// and preserve the app's own entries.
#[test]
fn the_merged_manifest_gets_the_play_services_version_and_no_redirect() {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = crate_root.join("../..");
    let temp = std::env::temp_dir().join(format!("muninn-manifest-merge-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).expect("temp dir");

    let vendor = crate_root.join("vendor/aar");
    let mut merge = Command::new("python3");
    merge
        .arg(root.join("scripts/merge_android_manifests.py"))
        .arg("--app")
        .arg(crate_root.join("AndroidManifest.xml"));
    for name in [
        "play-services-auth-21.2.0",
        "play-services-base-18.3.0",
        "play-services-basement-18.3.0",
        "play-services-tasks-18.1.0",
    ] {
        let dir = temp.join("aar").join(name);
        std::fs::create_dir_all(&dir).expect("aar dir");
        let status = Command::new("unzip")
            .arg("-qo")
            .arg(vendor.join(format!("{name}.aar")))
            .arg("-d")
            .arg(&dir)
            .status()
            .expect("unzip vendored AAR");
        assert!(status.success(), "could not extract {name}.aar");
        merge.arg("--aar").arg(&dir);
    }
    let merged = temp.join("AndroidManifest.xml");
    merge.arg("--out").arg(&merged);
    let output = merge.output().expect("run the manifest merger");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = std::fs::read_to_string(&merged).expect("merged manifest");
    for needle in [
        r#"android:name="com.google.android.gms.version""#,
        r#"android:value="12451000""#,
        r#"android:name="dev.rune.RuneActivity""#,
        r#"android:name="dev.rune.RuneClipboardProvider""#,
    ] {
        assert!(text.contains(needle), "merged manifest is missing {needle}");
    }
    assert!(
        !text.contains("googleusercontent.apps") && !text.contains("oauth2redirect"),
        "the merged manifest reintroduced the removed redirect"
    );
    assert!(!text.contains("@integer/"), "unresolved resource reference");
    let _ = std::fs::remove_dir_all(&temp);
}

/// The merger must refuse anything it cannot reproduce, instead of shipping a
/// manifest that silently lost a library entry: an unsupported attribute, an
/// element outside the documented subset, or another namespace all fail with
/// the file and item named.
#[test]
fn manifest_merger_rejects_unsupported_library_markup() {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = crate_root.join("../..");
    let temp = std::env::temp_dir().join(format!("muninn-manifest-reject-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    let aar = temp.join("aar");
    std::fs::create_dir_all(&aar).expect("aar dir");

    let cases = [
        (
            r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="x"><application><activity android:name="X" android:hardwareAccelerated="true" /></application></manifest>"#,
            "android:hardwareAccelerated",
        ),
        (
            r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="x"><queries /></manifest>"#,
            "<queries>",
        ),
        (
            r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" xmlns:tools="http://schemas.android.com/tools" package="x"><application><activity android:name="X" tools:ignore="ExportedActivity" /></application></manifest>"#,
            "tools:ignore",
        ),
        (
            r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="x"><application><activity android:name="X" android:theme="@style/Theme" /></application></manifest>"#,
            "@style/Theme",
        ),
    ];

    let manifest = aar.join("AndroidManifest.xml");
    for (index, (body, needle)) in cases.iter().enumerate() {
        std::fs::write(&manifest, body).expect("write library manifest");
        let output = Command::new("python3")
            .arg(root.join("scripts/merge_android_manifests.py"))
            .arg("--app")
            .arg(crate_root.join("AndroidManifest.xml"))
            .arg("--aar")
            .arg(&aar)
            .arg("--out")
            .arg(temp.join("merged.xml"))
            .output()
            .expect("run the manifest merger");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success(),
            "case {index} was accepted instead of rejected"
        );
        assert!(
            stderr.contains("AndroidManifest.xml") && stderr.contains(needle),
            "case {index} did not name the file and {needle}: {stderr}"
        );
    }
    let _ = std::fs::remove_dir_all(&temp);
}

/// Each Kotlin `object NAME` + `external fun METHOD` pair must have a matching
/// `Java_dev_rune_NAME_METHOD` in `src/jni.rs`, with no extra JNI symbol left
/// behind, and authorization must not reuse the document-picker request code.
#[test]
fn kotlin_jni_bridge_symbols_and_request_codes_stay_in_step() {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let kotlin_dir = crate_root.join("android/java/dev/rune");
    let mut pairs = Vec::new();
    let mut sources = 0;
    for entry in std::fs::read_dir(&kotlin_dir).expect("Kotlin host dir") {
        let path = entry.expect("Kotlin host entry").path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("kt") {
            continue;
        }
        sources += 1;
        let text = std::fs::read_to_string(&path).expect("Kotlin source");
        let mut current: Option<String> = None;
        for line in text.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("object ") {
                current = Some(
                    rest.chars()
                        .take_while(|character| {
                            character.is_ascii_alphanumeric() || *character == '_'
                        })
                        .collect(),
                );
            }
            let Some(index) = line.find("external fun ") else {
                continue;
            };
            let method: String = line[index + "external fun ".len()..]
                .chars()
                .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
                .collect();
            if let Some(object) = current.as_deref().filter(|_| !method.is_empty()) {
                pairs.push((object.to_owned(), method));
            }
        }
    }
    assert!(sources > 0, "no Kotlin sources found");
    assert!(
        pairs.contains(&(
            "MuninnKeystore".to_owned(),
            "nativeInstallDataKey".to_owned()
        )),
        "the Keystore handshake declaration disappeared: {pairs:?}"
    );
    assert!(
        pairs.contains(&(
            "MuninnAuthorization".to_owned(),
            "nativeInstallAccessToken".to_owned()
        )),
        "the token handshake declaration disappeared: {pairs:?}"
    );

    let jni = std::fs::read_to_string(crate_root.join("src/jni.rs")).expect("src/jni.rs");
    for (object, method) in &pairs {
        let symbol = format!("Java_dev_rune_{object}_{method}");
        assert!(
            jni.contains(&format!("fn {symbol}(")),
            "src/jni.rs is missing the JNI symbol for {object}.{method} ({symbol})"
        );
    }
    let defined: Vec<&str> = jni
        .lines()
        .filter_map(|line| line.trim().strip_prefix("pub extern \"system\" fn "))
        .filter_map(|rest| rest.split('(').next())
        .filter(|name| name.starts_with("Java_"))
        .collect();
    assert_eq!(
        defined.len(),
        pairs.len(),
        "JNI symbols and Kotlin externals disagree: defined={defined:?} kotlin={pairs:?}"
    );

    let activity =
        std::fs::read_to_string(kotlin_dir.join("RuneActivity.kt")).expect("RuneActivity.kt");
    let bridge =
        std::fs::read_to_string(kotlin_dir.join("MuninnAuthorization.kt")).expect("auth bridge");
    let request_code = |text: &str, name: &str| -> u64 {
        let marker = format!("{name}: Int =");
        let rest = text
            .split(&marker)
            .nth(1)
            .unwrap_or_else(|| panic!("{name} missing"));
        let literal = rest
            .trim_start()
            .split(|character: char| !character.is_ascii_alphanumeric() && character != 'x')
            .next()
            .expect("literal");
        if let Some(hex) = literal.strip_prefix("0x") {
            u64::from_str_radix(hex, 16).expect("hex request code")
        } else {
            literal.parse().expect("decimal request code")
        }
    };
    let authorization = request_code(&bridge, "REQUEST_CODE");
    let document_pick = request_code(&activity, "REQUEST_CODE_DOCUMENT_PICK");
    assert_ne!(
        authorization, document_pick,
        "authorization and document-picker request codes must not collide"
    );
}

/// `init()` captures the credential store and installs the sync hooks once.
/// Both Kotlin hand-offs must be registered before the RuneView constructor
/// triggers native init: a late Keystore key leaves every Connect reporting
/// "credentials unavailable", and a late authorization bridge leaves the
/// first Connect unable to reach Play services on a cold start (#393/#395).
#[test]
fn keystore_key_and_authorization_bridge_are_installed_before_native_init() {
    let activity = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("android/java/dev/rune/RuneActivity.kt"),
    )
    .expect("RuneActivity.kt");
    let native_init = activity
        .find("RuneView(this, nativeLibraryName())")
        .expect("RuneView constructor");
    let keystore = activity
        .find("MuninnKeystore.install(this)")
        .expect("Keystore install call");
    assert!(
        keystore < native_init,
        "the Keystore key must be installed before nativeInit captures the credential store"
    );
    let authorization = activity
        .find("MuninnAuthorization.install(this)")
        .expect("authorization bridge install call");
    assert!(
        authorization < native_init,
        "the authorization bridge must be registered before nativeInit installs the sync hooks"
    );
}

/// The Kotlin in-flight debounce must wake the Rust worker through `fail`;
/// a silent return leaves `android_authorize_hook` blocked until its 90 s
/// backstop. A deliberate `requestFromNative` also clears the marker.
#[test]
fn kotlin_debounce_reports_a_failure_and_the_rust_timeout_is_a_backstop() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let kotlin =
        std::fs::read_to_string(manifest.join("android/java/dev/rune/MuninnAuthorization.kt"))
            .expect("MuninnAuthorization.kt");
    let debounce = kotlin
        .find("IN_FLIGHT_TIMEOUT_MILLIS) {")
        .expect("in-flight debounce branch");
    let branch = &kotlin[debounce..(debounce + 500).min(kotlin.len())];
    assert!(
        branch.contains("fail("),
        "the debounced request must fail() so last_error() aborts the wait"
    );
    let native_entry = kotlin
        .find("fun requestFromNative()")
        .expect("requestFromNative");
    let entry_body = &kotlin[native_entry..(native_entry + 400).min(kotlin.len())];
    assert!(
        entry_body.contains("inFlightSince = 0L"),
        "a deliberate native request must reset the debounce marker"
    );

    let lib = std::fs::read_to_string(manifest.join("src/lib.rs")).expect("lib.rs");
    assert!(
        lib.contains("from_secs(90)"),
        "AUTHORIZE_TIMEOUT stays a short backstop, not five minutes"
    );
}

#[test]
fn apk_version_fields_track_the_workspace_version() {
    let version = workspace_version();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let script = root.join("scripts/android-build.sh");
    let output = Command::new("bash")
        .arg(script)
        .arg("--print-version")
        .current_dir(&root)
        .output()
        .expect("run android-build.sh --print-version");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let printed = String::from_utf8(output.stdout).expect("script output is UTF-8");
    assert!(
        printed.contains(&format!("versionName={version}")),
        "unexpected versionName: {printed}"
    );
    assert!(
        printed.contains(&format!("versionCode={}", expected_version_code(&version))),
        "unexpected versionCode: {printed}"
    );
}

/// The bundle mode must stay a real build path, not a docs-only promise.
#[test]
fn aab_bundle_mode_uses_the_upload_key_and_pinned_bundletool() {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = crate_root.join("../..");
    let script = std::fs::read_to_string(root.join("scripts/android-build.sh"))
        .expect("scripts/android-build.sh");

    // The bundle path is a real mode, not a docs-only promise: both ABIs, a
    // proto-format base module, the vendored bundletool and jarsigner.
    for needle in [
        "--bundle",
        "--proto-format",
        "build-bundle",
        "jarsigner",
        "bundletool-all-1.18.3.jar",
        "vendor/bundletool",
        "muninn-upload.keystore",
        "muninn-debug.keystore",
        "manifest/AndroidManifest.xml",
        "resources.pb",
        "dex/classes.dex",
        "lib/$abi/lib${LIB_STEM}.so",
        "SHA256SUMS",
    ] {
        assert!(
            script.contains(needle),
            "android-build.sh is missing the bundle wiring for {needle}"
        );
    }
    assert!(
        script.contains("ABIS=(arm64-v8a x86_64)")
            || (script.contains("arm64-v8a") && script.contains("x86_64")),
        "the bundle mode must build both supported ABIs"
    );
    assert!(
        script.contains("apksigner"),
        "the APK sideload path must keep its existing apksigner signing"
    );
    assert!(
        script.find("muninn-upload.keystore") != script.find("muninn-debug.keystore"),
        "the upload key path must stay distinct from the debug key"
    );

    // The jar is vendored, pinned, and verified before use; no build-time
    // network. The README records the provenance URL and hash.
    let vendor = crate_root.join("vendor/bundletool");
    let sums_text =
        std::fs::read_to_string(vendor.join("SHA256SUMS")).expect("bundletool SHA256SUMS");
    let jar = "bundletool-all-1.18.3.jar";
    let expected = "a099cfa1543f55593bc2ed16a70a7c67fe54b1747bb7301f37fdfd6d91028e29";
    assert!(
        sums_text.contains(expected),
        "SHA256SUMS must pin the bundletool hash"
    );
    assert!(sums_text.contains(jar), "SHA256SUMS must pin {jar}");
    let path = vendor.join(jar);
    assert!(
        path.is_file(),
        "vendored bundletool missing: {}",
        path.display()
    );
    let magic = std::fs::read(&path).expect("read bundletool jar");
    assert_eq!(
        &magic[..2],
        b"PK",
        "bundletool must be a jar/zip, not an HTML error page"
    );

    let output = Command::new("python3")
        .current_dir(&vendor)
        .args([
            "-c",
            r#"
import hashlib, pathlib, sys
bad = []
for line in pathlib.Path("SHA256SUMS").read_text().splitlines():
    if not line.strip():
        continue
    digest, name = line.split(None, 1)
    actual = hashlib.sha256(pathlib.Path(name).read_bytes()).hexdigest()
    if actual != digest:
        bad.append(name)
if bad:
    sys.exit("checksum mismatch: " + ", ".join(bad))
"#,
        ])
        .output()
        .expect("run the bundletool SHA-256 check");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let readme = std::fs::read_to_string(vendor.join("README.md")).expect("bundletool README");
    for needle in [
        "https://github.com/google/bundletool/releases/download/1.18.3/bundletool-all-1.18.3.jar",
        "1.18.3",
        expected,
        "jarsigner",
        "16 KB",
    ] {
        assert!(
            readme.contains(needle),
            "vendor/bundletool/README.md is missing {needle}"
        );
    }
}

#[test]
fn android_docs_describe_play_aab_distribution() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let docs = std::fs::read_to_string(root.join("docs/android.md")).expect("docs/android.md");
    for needle in [
        "Android App Bundle",
        "scripts/android-build.sh --release --bundle",
        "target/android/muninn-android/muninn-android-",
        ".aab",
        "muninn-upload.keystore",
        "upload key",
        "Play App Signing",
        "back up",
        "internal app sharing",
        "first AAB",
        "16 KB",
    ] {
        assert!(docs.contains(needle), "docs/android.md is missing {needle}");
    }
}

/// The device checklist in `docs/android.md` must stay on the authorization
/// bridge, both registered Android clients and the token-free logging rule so a
/// copy-paste command cannot drift from the build.
#[test]
fn android_docs_keep_the_authorization_checklist_in_step() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let docs = std::fs::read_to_string(root.join("docs/android.md")).expect("docs/android.md");
    for needle in [
        "39034215624-5eh3qto7g11571gj713u26de8su27nuq",
        "39034215624-furjncah4pkc2d54idfgmuvdi0oqr7sm",
        "F0:E5:69:79:CC:A3:D3:E4:B7:BD:AB:74:0E:6F:01:F5:F9:62:EE:09",
        "A3:2B:68:6C:3D:C8:7C:9C:84:E6:9F:3E:96:71:6C:26:BF:3F:D4:F3",
        "AuthorizationClient",
        "drive.appdata",
        "DEVELOPER_ERROR",
        "Play App Signing",
        "files/muninn-state/credentials",
        "requestFromNative",
        "silently",
    ] {
        assert!(docs.contains(needle), "docs/android.md is missing {needle}");
    }
    assert!(
        docs.contains("## Sync"),
        "the permanent Sync section is missing"
    );
    for removed in [
        "state=bogus&code=fake",
        "dev.rune.action.AUTHORIZE_DRIVE",
        "assetlinks.json",
        "MUNINN_GOOGLE_ANDROID_CLIENT_ID",
        "seven days",
        "100 test users",
        "test user",
        "Testing",
    ] {
        assert!(
            !docs.contains(removed),
            "docs/android.md still carries stale copy ({removed})"
        );
    }
}

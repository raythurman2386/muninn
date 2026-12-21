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
    assert!(
        launch.contains("fun isDark(context: Context)"),
        "the activity must be able to resolve the saved app darkness for its bars"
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

/// The SAF bridge is a wire protocol: Kotlin writes NUL-separated rows and the
/// Rust store calls fixed method names through JNI. Pin the row shape, the
/// method pairs and the limits on both sides so a reordered field, a renamed
/// method, a dropped `@Volatile` or a removed cap fails here instead of on a
/// phone with a note folder.
#[test]
fn saf_bridge_wire_rows_match_the_rust_reader() {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let saf = std::fs::read_to_string(crate_root.join("android/java/dev/muninn/SafVault.kt"))
        .expect("SafVault.kt");
    let rust = std::fs::read_to_string(crate_root.join("../muninn-saf/src/lib.rs"))
        .expect("muninn-saf/src/lib.rs");
    let jni = std::fs::read_to_string(crate_root.join("../muninn-android-saf/src/jni.rs"))
        .expect("muninn-android-saf/src/jni.rs");

    // Field counts are Rust constants; Kotlin must write one separator fewer.
    assert!(rust.contains("pub const SAF_ENTRY_FIELDS: usize = 6"));
    assert!(rust.contains("pub const SAF_STAT_FIELDS: usize = 4"));
    let entry_row = saf
        .lines()
        .find(|line| line.contains("= \"$id\\u0000$name"))
        .expect("SafVault.encode");
    assert_eq!(
        entry_row.matches("\\u0000").count(),
        5,
        "encode must write six fields: {entry_row}"
    );
    let stat_row = saf
        .lines()
        .find(|line| line.contains("return \"${if (stat.isDir)"))
        .expect("SafVault.Tree.stat");
    assert_eq!(
        stat_row.matches("\\u0000").count(),
        3,
        "stat must write four fields: {stat_row}"
    );

    // The Rust parser reads those fields in the same order.
    for needle in [
        "id: fields[0].to_owned()",
        "name: fields[1].to_owned()",
        "mime: fields[2].to_owned()",
        "flags: fields[3].parse()",
        "size: fields[4].parse()",
        "modified_ms: fields[5].parse::<i64>()",
    ] {
        assert!(
            rust.contains(needle),
            "SafEntry::from_row is missing {needle}"
        );
    }

    // Every method the bridge calls exists under the same name in Kotlin.
    for (called, kotlin) in [
        ("rootDocumentId", "fun rootDocumentId("),
        ("list", "fun list("),
        ("read", "fun read("),
        ("write", "fun write("),
        ("create", "fun create("),
        ("rename", "fun rename("),
        ("delete", "fun delete("),
        ("stat", "fun stat("),
        ("openTree", "fun openTree("),
        ("grantStatus", "fun grantStatus("),
        ("release", "fun release("),
        // #471: the folder picker and attachment viewer. The JNI call name and
        // the Kotlin function are one pair, like the store methods above.
        ("pickTree", "fun pickTree("),
        ("viewDocument", "fun viewDocument("),
    ] {
        assert!(
            jni.contains(&format!("\"{called}\"")),
            "jni.rs lost {called}"
        );
        assert!(saf.contains(kotlin), "SafVault.kt lost {kotlin}");
    }

    // #488: Android providers can append an extension for a known MIME type,
    // so create verifies the provider's actual display name, renames to the
    // requested name and fails cleanly rather than returning a ghost row. The
    // board MIME stays opaque so providers do not append ".json" in the first
    // place; a blank stat MIME falls back to the requested MIME so a folder is
    // still classified as a folder; and cleanup covers malformed created URIs.
    let create_start = saf.find("fun create(").expect("SafVault.Tree.create");
    let create_end = saf[create_start..]
        .find("fun rename(")
        .map(|offset| create_start + offset)
        .expect("SafVault.Tree.rename");
    let create_body = &saf[create_start..create_end];
    let try_at = create_body
        .find("try {")
        .expect("SafVault.create cleanup try");
    let id_at = create_body
        .find("DocumentsContract.getDocumentId(created)")
        .expect("SafVault.create getDocumentId(created)");
    let catch_at = create_body
        .find("} catch (e: Exception)")
        .expect("SafVault.create cleanup catch");
    assert!(
        try_at < id_at && id_at < catch_at,
        "getDocumentId(created) must be inside the protected cleanup block"
    );
    for needle in [
        "if (stat.name != name)",
        "DocumentsContract.renameDocument(",
        "the folder provider named $name as",
        "var cleanupUri = created",
        "cleanupUri = renamed",
        "DocumentsContract.deleteDocument(resolver, cleanupUri)",
        "\"excalidraw\" -> \"application/octet-stream\"",
        "val storedMime = if (stat.mime.isBlank()) mime else stat.mime",
        "encode(id, stat.name, storedMime, stat.flags, stat.size, stat.modified)",
    ] {
        assert!(
            saf.contains(needle),
            "SafVault.create lost the created-name/MIME/cleanup check: {needle}"
        );
    }
    assert!(
        !saf.contains("\"excalidraw\" -> \"application/json\""),
        "the board MIME must not force providers to append .json"
    );
    assert!(
        rust.contains("Android created '{name}' as '{}'"),
        "SafStore.accept_created must reject a provider-renamed document"
    );

    // #471: the picker answer crosses back through one JNI entry point, and the
    // activity routes `ACTION_OPEN_DOCUMENT_TREE` results to it.
    assert!(
        jni.contains("Java_dev_muninn_SafVault_nativeTreePickResult"),
        "the picker-result entry point must stay exported"
    );
    for needle in [
        "nativeTreePickResult(",
        "fun onTreePickResult(",
        "ACTION_OPEN_DOCUMENT_TREE",
        "DocumentsContract.EXTRA_LOADING",
        "takePersistable(context, uri)",
        "Activity.RESULT_OK",
    ] {
        assert!(saf.contains(needle), "SafVault.kt is missing {needle}");
    }
    let activity =
        std::fs::read_to_string(crate_root.join("android/java/dev/rune/RuneActivity.kt"))
            .expect("RuneActivity.kt");
    for needle in [
        "SafVault.attachTreePicker",
        "ACTION_OPEN_DOCUMENT_TREE",
        "REQUEST_CODE_TREE_PICK",
        "SafVault.onTreePickResult",
    ] {
        assert!(
            activity.contains(needle),
            "RuneActivity.kt is missing {needle}"
        );
    }

    // The safety fixes this slice depends on.
    assert!(
        saf.contains("@Volatile"),
        "installedContext is read from Rust worker threads"
    );
    assert!(
        saf.contains("cursor.getColumnIndex("),
        "projection columns must be looked up by name, not position"
    );
    assert!(
        !saf.contains("cursor.getString(COLUMN_"),
        "positional cursor reads must not return"
    );
    assert!(
        !saf.contains("if (flags and DocumentsContract.Document.FLAG_PARTIAL"),
        "the Rust store owns FLAG_PARTIAL filtering"
    );
    assert!(
        saf.contains("if (!nativeInstall(this))"),
        "a failed bridge install must be reported"
    );
    assert!(
        saf.contains("return persistedGrant(context, uri)"),
        "takePersistable must report the grants Android actually kept"
    );
    assert!(
        saf.contains("(persisted and GRANT_READ) == 0"),
        "openTree must refuse success without a persisted grant"
    );

    // The build refuses an APK whose cdylib dropped the new picker entry point.
    let script = std::fs::read_to_string(crate_root.join("../../scripts/android-build.sh"))
        .expect("scripts/android-build.sh");
    assert!(
        script.contains("Java_dev_muninn_SafVault_nativeTreePickResult"),
        "android-build.sh must require the picker-result symbol"
    );

    // The caps are mirrored constants, so neither half can silently grow them.
    for limit in ["MAX_LIST_ROWS", "MAX_ROW_BYTES", "MAX_DOCUMENT_BYTES"] {
        assert!(saf.contains(limit), "SafVault.kt lost {limit}");
        assert!(jni.contains(limit), "jni.rs lost {limit}");
    }
    for value in ["65_536", "64 * 1024"] {
        assert!(
            saf.contains(value) && jni.contains(value),
            "cap {value} drifted"
        );
    }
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

/// Issue #512: Android's `Configuration.fontScale` must reach the shared view
/// even though the pinned Rune Android host reports 1.0. Pin the manifest
/// in-place handler, the Kotlin sanitization/bridge, the JNI entry point, and
/// the shared-UI host override and poll invalidation so a rename cannot leave
/// Android silently stuck at 100%.
#[test]
fn android_font_scale_bridge_is_wired_at_startup_and_on_config_change() {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest =
        std::fs::read_to_string(crate_root.join("AndroidManifest.xml")).expect("AndroidManifest");
    let config_changes = manifest
        .lines()
        .find(|line| line.contains("android:configChanges="))
        .expect("activity configChanges");
    assert!(
        config_changes.contains("fontScale"),
        "fontScale must be handled in place by onConfigurationChanged: {config_changes}"
    );

    let activity =
        std::fs::read_to_string(crate_root.join("android/java/dev/rune/RuneActivity.kt"))
            .expect("RuneActivity.kt");
    let native_init = activity
        .find("RuneView(this, nativeLibraryName())")
        .expect("RuneView constructor");
    let install = activity
        .find("MuninnTextScale.install(this)")
        .expect("startup font scale install");
    assert!(
        install > native_init,
        "startup font scale forwarding must run after RuneView loads the native library"
    );
    for needle in [
        "override fun onConfigurationChanged(newConfig: Configuration)",
        "MuninnTextScale.update(newConfig)",
        "runeViewOrNull()?.scheduleFrame()",
    ] {
        assert!(
            activity.contains(needle),
            "RuneActivity.kt is missing {needle}"
        );
    }

    let text_scale =
        std::fs::read_to_string(crate_root.join("android/java/dev/rune/MuninnTextScale.kt"))
            .expect("MuninnTextScale.kt");
    for needle in [
        "object MuninnTextScale",
        "resources.configuration.fontScale",
        "config.fontScale",
        "raw.isFinite() && raw > 0f",
        "DEFAULT_SCALE",
        "nativeSetHostTextScale",
        "runCatching",
    ] {
        assert!(
            text_scale.contains(needle),
            "MuninnTextScale.kt is missing {needle}"
        );
    }

    let jni = std::fs::read_to_string(crate_root.join("src/jni.rs")).expect("src/jni.rs");
    for needle in [
        "Java_dev_rune_MuninnTextScale_nativeSetHostTextScale",
        "muninn_ui::system_text_scale::set_host_scale(scale)",
    ] {
        assert!(jni.contains(needle), "src/jni.rs is missing {needle}");
    }

    let root = crate_root.join("../muninn-ui/src");
    let module =
        std::fs::read_to_string(root.join("system_text_scale.rs")).expect("system_text_scale.rs");
    for needle in [
        "pub fn sanitize(scale: f32) -> f32",
        "scale.is_finite() && scale > 0.0",
        "pub fn set_host_scale(scale: f32) -> bool",
        "pub fn pending_change(rendered: f32) -> bool",
        "scale.clamp(1.0, 2.0)",
    ] {
        assert!(
            module.contains(needle),
            "system_text_scale.rs is missing {needle}"
        );
    }
    let view = std::fs::read_to_string(root.join("view.rs")).expect("view.rs");
    assert!(
        view.contains("system_text_scale::effective(cx.system_text_scale()).clamp(1.0, 2.0)"),
        "the shared view must consult the host override and keep its 1.0-2.0 clamp"
    );
    let poll = std::fs::read_to_string(root.join("poll.rs")).expect("poll.rs");
    assert!(
        poll.contains("system_text_scale::pending_change(s.system_text_scale.get())"),
        "poll must rebuild the view after a host text-scale change"
    );
}

/// The Kotlin in-flight debounce must wake the Rust worker through `fail`;
/// a silent return leaves `android_authorize_hook` blocked until its backstop
/// expires. The backstop must be *longer* than Kotlin's five-minute window, or
/// a slow consent approval is reported as a timeout while it is still open.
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
    let entry_body = &kotlin[native_entry..(native_entry + 600).min(kotlin.len())];
    assert!(
        entry_body.contains("runOnUiThread {") && entry_body.contains("inFlightSince = 0L"),
        "a deliberate native request must reset the debounce marker on the UI thread"
    );
    assert!(
        kotlin.contains("IN_FLIGHT_TIMEOUT_MILLIS: Long = 5L * 60L * 1000L"),
        "Kotlin's in-flight window is five minutes"
    );
    assert!(
        kotlin.contains("attemptId"),
        "the bridge must track attempts so a stale callback cannot fail the newer one"
    );

    let lib = std::fs::read_to_string(manifest.join("src/lib.rs")).expect("lib.rs");
    assert!(
        lib.contains("from_secs(360)"),
        "the Rust backstop must exceed Kotlin's five-minute in-flight window"
    );
    assert!(
        !lib.contains("from_secs(90)"),
        "a 90 s backstop fires while a legitimate consent screen is still open"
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
        .env_remove("MUNINN_ANDROID_VERSION")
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

/// Extract one step block from ci.yml (from its `- name:` line to the next
/// step or job) so assertions can bind properties to the right step.
fn ci_step<'a>(workflow: &'a str, name: &str) -> &'a str {
    let marker = format!("- name: {name}");
    let start = workflow
        .find(&marker)
        .unwrap_or_else(|| panic!("ci.yml is missing step {name}"));
    let rest = &workflow[start..];
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if offset > 0
            && (line.starts_with("      - ")
                || (line.starts_with("  ")
                    && !line.starts_with("    ")
                    && line.trim_end().ends_with(':')))
        {
            return &rest[..offset];
        }
        offset += line.len();
    }
    rest
}

/// CI may use the persistent upload key only on trusted pushes to main with
/// complete, verified secrets; PR and merge-group runs must never read those
/// secrets and must always produce the labelled internal-only ephemeral
/// artifact. The docs must name the same secrets and signing modes.
#[test]
fn ci_android_signing_documents_persistent_and_ephemeral_modes() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let workflow = std::fs::read_to_string(root.join(".github/workflows/ci.yml")).expect("ci.yml");
    let android_docs =
        std::fs::read_to_string(root.join("docs/android.md")).expect("docs/android.md");
    let admin_docs =
        std::fs::read_to_string(root.join("docs/release-admin.md")).expect("docs/release-admin.md");

    let persistent = ci_step(
        &workflow,
        "Prepare persistent upload keystore (trusted main push only)",
    );
    let ephemeral = ci_step(&workflow, "Prepare ephemeral upload keystore");
    let build = ci_step(&workflow, "Build signed AAB");
    let label = ci_step(&workflow, "Label AAB artifact");
    let upload = ci_step(&workflow, "Upload AAB artifact");
    let cleanup = ci_step(&workflow, "Clean up temporary signing material");

    // Persistent secrets are exposed only to the trusted push-to-main step.
    let trusted_gate = "if: github.event_name == 'push' && github.ref == 'refs/heads/main'";
    assert!(
        persistent.contains(trusted_gate),
        "persistent signing must be gated to push on refs/heads/main"
    );
    assert!(
        workflow.contains("  pull_request:\n") && workflow.contains("  merge_group:\n"),
        "the workflow must still run for pull_request and merge_group"
    );
    for line in workflow.lines() {
        if let Some(condition) = line.trim_start().strip_prefix("if:") {
            assert!(
                !condition.contains("secrets."),
                "GitHub Actions cannot use secrets in an if expression: {line}"
            );
        }
    }
    for secret in [
        "secrets.MUNINN_UPLOAD_KEYSTORE_BASE64",
        "secrets.MUNINN_UPLOAD_KEYSTORE_PASS",
        "secrets.MUNINN_UPLOAD_KEYSTORE_ALIAS",
    ] {
        assert!(
            persistent.contains(secret),
            "persistent step must reference {secret}"
        );
        let occurrences = workflow.matches(secret).count();
        assert_eq!(
            occurrences, 1,
            "{secret} must be referenced only by the trusted persistent step, found {occurrences}"
        );
        assert!(
            !ephemeral.contains(secret),
            "the ephemeral step must never read {secret}"
        );
        assert!(
            !build.contains(secret),
            "Build signed AAB must never reference {secret}"
        );
    }
    assert!(
        !ephemeral.contains("${{ secrets."),
        "the ephemeral path must run without any repository secrets"
    );
    assert!(
        ephemeral.contains("if: steps.persistent.outputs.signing_mode != 'persistent'"),
        "ephemeral prep must run whenever persistent signing was not selected (including skipped persistent step)"
    );

    // Persistent validation: strict portable decoding, no secret echo, alias
    // and certificate checks, and no GITHUB_ENV export of signing material.
    for needle in [
        "base64.b64decode",
        "validate=True",
        "is not valid base64",
        "LC_ALL=C keytool -list -v",
        "Entry type:",
        r#""$entry_type" != "PrivateKeyEntry""#,
        "E0:28:8B:3E:7F:94:2B:9D:7E:26:9A:71:9D:5D:5C:04:E4:EA:E1:CF",
        "expected_sha1",
        "Both MUNINN_UPLOAD_KEYSTORE_BASE64 and MUNINN_UPLOAD_KEYSTORE_PASS repository secrets are required for persistent CI signing.",
        "MUNINN_UPLOAD_KEYSTORE_ALIAS is set without MUNINN_UPLOAD_KEYSTORE_BASE64 and MUNINN_UPLOAD_KEYSTORE_PASS",
        "keystore_path=$keystore",
        "pass_file_path=$pass_file",
        "keystore_alias=$alias",
        "signing_mode=persistent",
        "artifact_name=muninn-android-aab",
        "signing_mode=ephemeral",
    ] {
        assert!(
            persistent.contains(needle),
            "persistent step is missing the hardening for {needle}"
        );
    }
    assert!(
        !workflow.contains("base64 -d"),
        "decode must not depend on the GNU-only base64 -d flag"
    );
    assert!(
        !persistent.contains("echo \"$UPLOAD_KEYSTORE_BASE64\"")
            && !persistent.contains("echo \"$UPLOAD_KEYSTORE_PASS\""),
        "the persistent prep step must never echo the base64 keystore or password"
    );
    for step in [persistent, ephemeral] {
        assert!(
            !step.contains("$GITHUB_ENV"),
            "signing prep must pass paths via outputs, not GITHUB_ENV"
        );
        assert!(
            !step.contains("GITHUB_STEP_SUMMARY"),
            "step summary metadata belongs to the Label AAB artifact step"
        );
    }
    for stale in [
        "steps.signing.outputs",
        "MUNINN_UPLOAD_KEYSTORE=$keystore",
        "MUNINN_UPLOAD_PASS_FILE=$pass_file",
        "MUNINN_UPLOAD_ALIAS=$alias",
    ] {
        assert!(
            !workflow.contains(stale),
            "ci.yml still exports stale signing wiring {stale}"
        );
    }

    for needle in [
        "keytool -genkeypair",
        "keystore_path=$keystore",
        "pass_file_path=$pass_file",
        "keystore_alias=$alias",
        "signing_mode=ephemeral",
        "artifact_name=muninn-android-aab-internal-only",
    ] {
        assert!(
            ephemeral.contains(needle),
            "ephemeral step is missing the throwaway key wiring for {needle}"
        );
    }

    // Only Build signed AAB receives the signing paths in its environment.
    for needle in [
        "MUNINN_UPLOAD_KEYSTORE: ${{ steps.persistent.outputs.keystore_path || steps.ephemeral.outputs.keystore_path }}",
        "MUNINN_UPLOAD_PASS_FILE: ${{ steps.persistent.outputs.pass_file_path || steps.ephemeral.outputs.pass_file_path }}",
        "MUNINN_UPLOAD_ALIAS: ${{ steps.persistent.outputs.keystore_alias || steps.ephemeral.outputs.keystore_alias }}",
        "bash scripts/android-build.sh --release --bundle",
    ] {
        assert!(
            build.contains(needle),
            "Build signed AAB is missing wiring for {needle}"
        );
    }
    for step in [label, upload, cleanup] {
        for env_key in [
            "MUNINN_UPLOAD_KEYSTORE:",
            "MUNINN_UPLOAD_PASS_FILE:",
            "MUNINN_UPLOAD_ALIAS:",
        ] {
            assert!(
                !step.contains(env_key),
                "signing paths must be scoped to Build signed AAB, not leaked to {env_key}"
            );
        }
    }

    // Notice and step summary carry commit/ref and distinguish the non-tag
    // main persistent build from both tagged releases and ephemeral bundles.
    for needle in [
        "SIGNING-NOTICE.txt",
        "commit=\"$GITHUB_SHA\"",
        "ref=\"$GITHUB_REF\"",
        "Commit: $commit",
        "Ref: $ref",
        "non-tag main build (not a tagged release)",
        "non-tag CI build (not a tagged release)",
        "Signing: persistent upload key from repository secrets.",
        "Signing: ephemeral throwaway upload key generated in this CI run.",
        "INTERNAL / APP-SHARING ONLY",
        "Play internal app sharing",
        ">> \"$GITHUB_STEP_SUMMARY\"",
        "SIGNING_MODE: ${{ steps.persistent.outputs.signing_mode || steps.ephemeral.outputs.signing_mode }}",
    ] {
        assert!(
            label.contains(needle),
            "Label AAB artifact is missing the metadata wiring for {needle}"
        );
    }
    assert!(
        upload.contains(
            "name: ${{ steps.persistent.outputs.artifact_name || steps.ephemeral.outputs.artifact_name }}"
        ),
        "upload artifact name must come from the selected signing mode outputs"
    );
    assert!(
        upload.contains("target/android/muninn-android/*.aab")
            && upload.contains("target/android/muninn-android/SIGNING-NOTICE.txt")
            && upload.contains("if-no-files-found: error"),
        "the AAB and signing notice must still be uploaded"
    );

    assert!(
        cleanup.contains("if: always()"),
        "temporary signing cleanup must run even when earlier steps fail"
    );
    assert!(
        cleanup.contains(
            "rm -f \"$RUNNER_TEMP/muninn-upload.keystore\" \"$RUNNER_TEMP/muninn-upload.pass\""
        ),
        "cleanup must remove the temporary keystore and password files"
    );
    assert!(
        !cleanup.contains("${{ secrets."),
        "cleanup must not reference repository secrets"
    );

    assert!(
        !workflow.contains("Build signed Play AAB"),
        "an ephemeral CI build must not be named as a Play AAB"
    );
    assert!(
        workflow.contains("muninn-android-aab-internal-only")
            && workflow.contains("SIGNING-NOTICE.txt"),
        "ephemeral artifact naming and notice must stay wired"
    );

    for docs in [&android_docs, &admin_docs] {
        for needle in [
            "MUNINN_UPLOAD_KEYSTORE_BASE64",
            "MUNINN_UPLOAD_KEYSTORE_PASS",
            "MUNINN_UPLOAD_KEYSTORE_ALIAS",
            "muninn-android-aab-internal-only",
            "internal app sharing",
        ] {
            assert!(
                docs.contains(needle),
                "Android release docs are missing {needle}"
            );
        }
    }
    for needle in [
        "E0:28:8B:3E:7F:94:2B:9D:7E:26:9A:71:9D:5D:5C:04:E4:EA:E1:CF",
        "first upload",
        "back up",
    ] {
        assert!(
            android_docs.contains(needle),
            "docs/android.md is missing the upload-key requirement {needle}"
        );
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

/// Extract one top-level bash function from the build script so a test can run
/// it in isolation with stubs. The script's functions are self-contained; the
/// closing brace must be at column zero.
fn extract_bash_function(script: &str, name: &str) -> String {
    let header = format!("{name}() {{");
    let start = script
        .find(&header)
        .unwrap_or_else(|| panic!("{name} not found in android-build.sh"));
    let rest = &script[start..];
    let end = rest
        .find("\n}\n")
        .unwrap_or_else(|| panic!("{name} has no closing brace"));
    rest[..end + 3].to_owned()
}

/// `MUNINN_UPLOAD_STOREPASS` must actually reach `jarsigner`. Hardcoding
/// `-storepass:file` made the documented override dead: the file kept a
/// different password, or was missing, while the environment value was ignored.
/// Also exercise the env branch offline: the keystore already exists, so the
/// stub environment never invokes keytool.
#[test]
fn upload_password_env_override_reaches_jarsigner_and_is_kept_private() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let script = std::fs::read_to_string(root.join("scripts/android-build.sh"))
        .expect("scripts/android-build.sh");

    for needle in [
        "-storepass:env MUNINN_UPLOAD_STOREPASS",
        "-keypass:env MUNINN_UPLOAD_STOREPASS",
        "\"${JARSIGNER_PASS_ARGS[@]}\"",
        "write_upload_pass_file",
        "chmod 600 \"$UPLOAD_PASS_FILE\"",
    ] {
        assert!(
            script.contains(needle),
            "android-build.sh is missing the upload-password wiring for {needle}"
        );
    }
    assert!(
        !script.contains("jarsigner -keystore \"$UPLOAD_KEYSTORE\" -storepass:file"),
        "a hardcoded -storepass:file makes MUNINN_UPLOAD_STOREPASS dead again"
    );

    let functions = format!(
        "{}\n{}\n",
        extract_bash_function(&script, "write_upload_pass_file"),
        extract_bash_function(&script, "upload_keystore"),
    );
    let home = std::env::temp_dir().join(format!("muninn-upload-env-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    // The default keystore path is $HOME/.android/muninn-upload.keystore; create
    // it so upload_keystore() takes the existing-key branch and never runs
    // keytool.
    let android_dir = home.join(".android");
    std::fs::create_dir_all(&android_dir).expect("temp home");
    std::fs::write(android_dir.join("muninn-upload.keystore"), b"stub keystore")
        .expect("stub keystore");

    let harness = format!(
        "set -euo pipefail\n{functions}\nupload_keystore\nprintf 'args=%s\\n' \"${{JARSIGNER_PASS_ARGS[*]}}\"\nprintf 'pass=%s\\n' \"$UPLOAD_PASS\"\n"
    );
    let output = Command::new("bash")
        .arg("-c")
        .arg(&harness)
        .env_clear()
        .env("HOME", &home)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("MUNINN_UPLOAD_STOREPASS", "env-only-secret")
        .output()
        .expect("run the upload-keystore helpers");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("UTF-8 output");
    assert!(
        stdout.contains(
            "args=-storepass:env MUNINN_UPLOAD_STOREPASS -keypass:env MUNINN_UPLOAD_STOREPASS"
        ),
        "jarsigner must read the password from the environment: {stdout}"
    );

    let pass_file = android_dir.join("muninn-upload.keystore.pass");
    assert_eq!(
        std::fs::read_to_string(&pass_file).expect("pass file"),
        "env-only-secret\n",
        "the 0600 pass file must mirror the environment value"
    );
    let mode = Command::new("python3")
        .args([
            "-c",
            "import os,sys; print(oct(os.stat(sys.argv[1]).st_mode & 0o777))",
        ])
        .arg(&pass_file)
        .output()
        .expect("stat the pass file");
    assert_eq!(
        String::from_utf8_lossy(&mode.stdout).trim(),
        "0o600",
        "the pass file must stay owner-only"
    );
    let _ = std::fs::remove_dir_all(&home);
}

/// A prerelease and its release share one integer versionCode, so a Play
/// bundle cannot be built from both. The APK path may keep the prerelease name;
/// `--bundle` must refuse it instead of shipping a duplicate code.
#[test]
fn bundle_refuses_a_prerelease_version_whose_code_collides() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let script = root.join("scripts/android-build.sh");

    let bundle = Command::new("bash")
        .arg(&script)
        .args(["--bundle", "--print-version"])
        .current_dir(&root)
        .env("MUNINN_ANDROID_VERSION", "0.16.1-rc1")
        .output()
        .expect("run --bundle --print-version");
    assert!(
        !bundle.status.success(),
        "a prerelease bundle must fail instead of reusing the release code"
    );
    let stderr = String::from_utf8_lossy(&bundle.stderr);
    assert!(
        stderr.contains("prerelease") && stderr.contains("0.16.1-rc1"),
        "the refusal must name the version: {stderr}"
    );

    let apk = Command::new("bash")
        .arg(&script)
        .arg("--print-version")
        .current_dir(&root)
        .env("MUNINN_ANDROID_VERSION", "0.16.1-rc1")
        .output()
        .expect("run --print-version");
    assert!(
        apk.status.success(),
        "{}",
        String::from_utf8_lossy(&apk.stderr)
    );
    let printed = String::from_utf8_lossy(&apk.stdout).to_string();
    assert!(printed.contains("versionName=0.16.1-rc1"), "{printed}");
    assert_eq!(
        expected_version_code("0.16.1-rc1"),
        expected_version_code("0.16.1"),
        "the collision this test guards is real"
    );
}

/// A deflated `lib/*.so` is invisible to `zipalign -P 16`: the alignment pass
/// has nothing to move. The APK path must store the library and the manifest
/// must disable extraction so the loader maps it from the APK.
#[test]
fn apk_stores_native_libraries_and_disables_extraction() {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest = std::fs::read_to_string(crate_root.join("AndroidManifest.xml"))
        .expect("AndroidManifest.xml");
    assert!(
        manifest.contains(r#"android:extractNativeLibs="false""#),
        "the application must map native libraries from the APK, not extract them"
    );
    assert!(
        !manifest.contains("android.intent.action.VIEW") && !manifest.contains("oauth2redirect"),
        "the native-library change must not reintroduce the removed redirect"
    );

    let script = std::fs::read_to_string(crate_root.join("../../scripts/android-build.sh"))
        .expect("scripts/android-build.sh");
    assert!(
        script.contains("zip -q -X -0 \"$OUT/unaligned.apk\" \"lib/$abi/lib${LIB_STEM}.so\""),
        "native libraries must be added with `zip -0` (stored), not deflated"
    );
    assert!(
        !script.contains("zip -q -r \"$OUT/unaligned.apk\" classes.dex \"lib/"),
        "classes and native libraries must not share one deflating zip call"
    );

    // When a local build exists, check the bytes rather than the script text.
    let apk = crate_root
        .join("../../target/android/muninn-android/arm64-v8a/muninn-android-arm64-v8a.apk");
    if apk.is_file() {
        let output = Command::new("unzip")
            .arg("-v")
            .arg(&apk)
            .arg("lib/arm64-v8a/libmuninn_android.so")
            .output()
            .expect("inspect the built APK");
        assert!(output.status.success(), "APK has no arm64 native library");
        let listing = String::from_utf8_lossy(&output.stdout);
        let stored = listing.lines().any(|line| {
            line.split_whitespace().nth(1) == Some("Stored")
                && line.contains("lib/arm64-v8a/libmuninn_android.so")
        });
        assert!(
            stored,
            "the native library is not stored uncompressed in {}:\n{listing}",
            apk.display()
        );
    }
}

/// The splash theme follows the device night mode, and the activity sets the
/// system-bar icon appearance from the *app* theme. Without both, dark icons
/// stay on Muninn's dark surface on a light device.
#[test]
fn night_splash_and_system_bar_appearance_follow_the_theme() {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let day = std::fs::read_to_string(crate_root.join("res/values/styles.xml"))
        .expect("res/values/styles.xml");
    let night = std::fs::read_to_string(crate_root.join("res/values-night/styles.xml"))
        .expect("res/values-night/styles.xml");
    for (name, styles) in [("day", &day), ("night", &night)] {
        assert!(
            styles.contains("<style name=\"MuninnTheme\""),
            "the {name} splash theme is missing"
        );
        assert!(
            styles.contains("android:windowSplashScreenBackground"),
            "the {name} splash keeps the system background"
        );
        assert!(
            !styles.contains("<item name=\"android:windowActionBar\">true</item>"),
            "the {name} theme must keep no action bar"
        );
    }
    assert!(
        night.contains("#161616") && day.contains("#ffffff"),
        "the night splash must be the dark surface and the day splash the light one"
    );

    let activity =
        std::fs::read_to_string(crate_root.join("android/java/dev/rune/RuneActivity.kt"))
            .expect("RuneActivity.kt");
    for needle in [
        "setSystemBarsAppearance(",
        "WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS",
        "WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS",
        "View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR",
        "MuninnLaunchTheme.isDark(this)",
        "applySystemBarAppearance(lastDark)",
    ] {
        assert!(
            activity.contains(needle),
            "RuneActivity.kt is missing the system-bar wiring for {needle}"
        );
    }
}

/// The Keystore wrapper must not throw a valid wrapping key away on a
/// transient IO error, and a real discard must remove the ciphertext too.
/// `runeView` is built in `onCreate`; lifecycle/delayed callbacks must tolerate
/// it never existing and cancel the cover posts on destroy.
#[test]
fn keystore_discard_policy_and_runeview_lifecycle_guards() {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let keystore =
        std::fs::read_to_string(crate_root.join("android/java/dev/rune/MuninnKeystore.kt"))
            .expect("MuninnKeystore.kt");
    for needle in [
        "KeyPermanentlyInvalidatedException",
        "AEADBadTagException",
        "BadPaddingException",
        "BlobVersionMismatch",
        "isPermanentKeyFailure",
        "CREDENTIAL_EXT = \".cred\"",
        "dir.listFiles",
    ] {
        assert!(
            keystore.contains(needle),
            "MuninnKeystore.kt is missing the discard policy for {needle}"
        );
    }
    assert!(
        !keystore.contains("catch (_: IOException)"),
        "an IOException must reach install(), which keeps the alias"
    );
    let discard = keystore
        .find("private fun discard(dir: File) {")
        .expect("discard()");
    let discard_body = &keystore[discard..(discard + 700).min(keystore.len())];
    assert!(
        discard_body.contains(".cred") && discard_body.contains("deleteEntry(KEY_ALIAS)"),
        "discard() must delete the account ciphertext and the alias"
    );

    let activity =
        std::fs::read_to_string(crate_root.join("android/java/dev/rune/RuneActivity.kt"))
            .expect("RuneActivity.kt");
    for needle in [
        "::runeView.isInitialized",
        "removeCallbacks(removeCoverAfterFrame)",
        "removeCallbacks(removeCoverFallback)",
        "coverContainer = null",
    ] {
        assert!(
            activity.contains(needle),
            "RuneActivity.kt is missing the lifecycle guard {needle}"
        );
    }
    assert!(
        activity.contains("runeViewOrNull()?.onResume()"),
        "lifecycle callbacks must not dereference the lateinit view directly"
    );
}

/// #513 (C14): Android `onPause`/`onStop` must reach the shared
/// `State::flush_before_quit` path through the host's poll before process death,
/// not `onDestroy`. Pin the Kotlin lifecycle -> JNI flag -> poll flush wiring so
/// a Rune re-vendor or edit cannot silently drop the save point.
#[test]
fn android_lifecycle_flush_is_wired_through_jni_to_poll() {
    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let activity =
        std::fs::read_to_string(crate_root.join("android/java/dev/rune/RuneActivity.kt"))
            .expect("RuneActivity.kt");
    assert!(activity.contains("runeViewOrNull()?.onPause()"));
    let on_stop = activity.find("override fun onStop()").expect("onStop");
    let stop_body = &activity[on_stop..(on_stop + 500).min(activity.len())];
    assert!(
        stop_body.contains("runeViewOrNull()?.onStop()"),
        "the activity's onStop must forward to RuneView"
    );

    let view = std::fs::read_to_string(crate_root.join("android/java/dev/rune/RuneView.kt"))
        .expect("RuneView.kt");
    assert!(
        view.contains("Muninn patch (#513)"),
        "the RuneView lifecycle patch must be marked as a Muninn patch"
    );
    let on_pause = view.find("fun onPause()").expect("RuneView.onPause");
    let pause_body = &view[on_pause..(on_pause + 600).min(view.len())];
    let flush = pause_body
        .find("flushBeforeBackground()")
        .expect("onPause flushes before pausing");
    let native_pause = pause_body.find("nativePause()").expect("nativePause call");
    assert!(
        flush < native_pause,
        "the flush frame must run before nativePause cancels frames"
    );
    let on_stop = view.find("fun onStop()").expect("RuneView.onStop exists");
    let stop_body = &view[on_stop..(on_stop + 400).min(view.len())];
    assert!(
        stop_body.contains("flushBeforeBackground()"),
        "RuneView.onStop must use the same flush hook"
    );
    let flush_fn = view
        .find("private fun flushBeforeBackground()")
        .expect("flushBeforeBackground");
    let flush_body = &view[flush_fn..(flush_fn + 900).min(view.len())];
    let finish = flush_body
        .find("nativeFinishComposingText()")
        .expect("composition commit");
    let first_frame = flush_body.find("nativeFrame()").expect("first frame");
    let request = flush_body
        .find("MuninnLifecycle.requestFlush()")
        .expect("JNI flush request");
    let second_frame = flush_body[request..]
        .find("nativeFrame()")
        .map(|offset| request + offset)
        .expect("second flush frame");
    assert!(
        finish < first_frame && first_frame < request && request < second_frame,
        "composition becomes text before the frame that drains the flush request"
    );

    let lifecycle =
        std::fs::read_to_string(crate_root.join("android/java/dev/rune/MuninnLifecycle.kt"))
            .expect("MuninnLifecycle.kt");
    for needle in [
        "object MuninnLifecycle",
        "fun requestFlush()",
        "runCatching { nativeRequestFlush() }",
        "external fun nativeRequestFlush()",
    ] {
        assert!(
            lifecycle.contains(needle),
            "MuninnLifecycle.kt is missing {needle}"
        );
    }

    let jni = std::fs::read_to_string(crate_root.join("src/jni.rs")).expect("src/jni.rs");
    for needle in [
        "Java_dev_rune_MuninnLifecycle_nativeRequestFlush",
        "static FLUSH_REQUESTED: AtomicBool",
        "pub(crate) fn request_flush()",
        "FLUSH_REQUESTED.swap(false, Ordering::AcqRel)",
    ] {
        assert!(jni.contains(needle), "src/jni.rs is missing {needle}");
    }

    let lib = std::fs::read_to_string(crate_root.join("src/lib.rs")).expect("src/lib.rs");
    let poll = lib.find("fn poll(s: &mut State").expect("poll");
    let poll_body = &lib[poll..(poll + 1200).min(lib.len())];
    let take = poll_body
        .find("jni::take_flush_request()")
        .expect("poll drains the lifecycle flag");
    let flush = poll_body
        .find("s.flush_before_quit()")
        .expect("poll reuses the shared close flush");
    assert!(
        take < flush,
        "poll must check the lifecycle flag before calling the shared flush"
    );
}

/// The NDK/build-tools guards must fail loudly rather than silently skip the
/// 16 KB checks: an unreadable NDK revision is an error, build-tools older than
/// 35 cannot `zipalign -P`, and `sort -V` must not promote a preview toolchain.
#[test]
fn release_toolchain_guards_fail_loudly() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let script = std::fs::read_to_string(root.join("scripts/android-build.sh"))
        .expect("scripts/android-build.sh");
    let needles = [
        "could not read the NDK revision",
        "build-tools 35+ required for 'zipalign -P'",
        "newest_stable",
        "Pkg\\.Revision",
        "SOURCE_DATE_EPOCH",
        "zip -q -X",
        "normalize_timestamps",
    ];
    let missing: Vec<&str> = needles
        .into_iter()
        .filter(|needle| !script.contains(needle))
        .collect();
    assert!(
        missing.is_empty(),
        "android-build.sh is missing release-path guards: {missing:?}"
    );
}

/// `check_android_so.py` must reject a 4 KB `PT_LOAD` alignment even when the
/// library otherwise passes symbol resolution, and accept 16 KB. The checker's
/// pure logic runs with a fake tool runner, so no NDK is needed.
#[test]
fn check_android_so_requires_16kb_load_alignment() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let checker = root.join("scripts/check_android_so.py");
    let program = r#"
import importlib.util
import pathlib
import sys

spec = importlib.util.spec_from_file_location("check_android_so", sys.argv[1])
checker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(checker)
alignment = sys.argv[2]

def runner(command):
    if len(command) > 1 and command[1] == "-l":
        return (
            "  Type Offset VirtAddr PhysAddr FileSiz MemSiz Flg Align\n"
            f"  LOAD 0x000000 0x000000 0x000000 0x000100 0x000100 R E {alignment}\n"
        )
    return ""

errors, _, _ = checker.verify_android_so(
    pathlib.Path("libmuninn_android.so"), "clang", "nm", "readelf", runner=runner
)
print("\n".join(errors))
sys.exit(0 if not errors else 1)
"#;
    for (alignment, accepted) in [("0x4000", true), ("0x10000", true), ("0x1000", false)] {
        let output = Command::new("python3")
            .arg("-c")
            .arg(program)
            .arg(&checker)
            .arg(alignment)
            .output()
            .expect("run the checker logic");
        assert_eq!(
            output.status.success(),
            accepted,
            "alignment {alignment}: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        if !accepted {
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("below 16 KB"),
                "the rejection must explain the 16 KB requirement"
            );
        }
    }
}

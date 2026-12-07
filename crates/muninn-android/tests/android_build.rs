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

/// The custom-scheme redirect is split between the manifest, the Rust
/// redirect flow and the Kotlin host. Pin all three to one scheme and one
/// app-private file so a rename cannot silently break sign-in.
#[test]
fn oauth_redirect_intent_and_handshake_files_are_wired() {
    use muninn_android::ANDROID_REDIRECT_SCHEME;
    use muninn_android::oauth::{OAUTH_DIR, REDIRECT_FILE, REDIRECT_PATH};

    let crate_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest =
        std::fs::read_to_string(crate_root.join("AndroidManifest.xml")).expect("AndroidManifest");
    for needle in [
        format!(r#"android:scheme="{ANDROID_REDIRECT_SCHEME}""#),
        format!(r#"android:path="{REDIRECT_PATH}""#),
        r#"android:launchMode="singleTop""#.to_owned(),
        r#"android.intent.action.VIEW"#.to_owned(),
        r#"android.intent.category.BROWSABLE"#.to_owned(),
    ] {
        assert!(manifest.contains(&needle), "manifest is missing {needle}");
    }

    let activity =
        std::fs::read_to_string(crate_root.join("android/java/dev/rune/RuneActivity.kt"))
            .expect("RuneActivity.kt");
    for needle in [
        "onNewIntent",
        "MuninnOAuth.deliver(this, intent)",
        "MuninnKeystore.install(this)",
    ] {
        assert!(
            activity.contains(needle),
            "RuneActivity.kt is missing {needle}"
        );
    }

    let oauth = std::fs::read_to_string(crate_root.join("android/java/dev/rune/MuninnOAuth.kt"))
        .expect("MuninnOAuth.kt");
    for needle in [ANDROID_REDIRECT_SCHEME, OAUTH_DIR, REDIRECT_FILE, "0x180"] {
        assert!(oauth.contains(needle), "MuninnOAuth.kt is missing {needle}");
    }

    let script = std::fs::read_to_string(crate_root.join("../../scripts/android-build.sh"))
        .expect("scripts/android-build.sh");
    assert!(
        script.contains("android/java/dev/rune/*.kt"),
        "the APK build must compile every Kotlin host file"
    );
}

/// `init()` captures the credential store once. If the Keystore key is
/// installed after the RuneView constructor, every Connect fails with
/// "credentials unavailable" on a cold start (#393 follow-up).
#[test]
fn keystore_key_is_installed_before_native_init() {
    let activity = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("android/java/dev/rune/RuneActivity.kt"),
    )
    .expect("RuneActivity.kt");
    let install = activity
        .find("MuninnKeystore.install(this)")
        .expect("Keystore install call");
    let native_init = activity
        .find("RuneView(this, nativeLibraryName())")
        .expect("RuneView constructor");
    assert!(
        install < native_init,
        "the Keystore key must be installed before nativeInit captures the credential store"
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

/// The device checklist in `docs/android.md` must stay on the registered
/// redirect scheme and client id: a rename would otherwise leave a copy-paste
/// command that silently misses the manifest's intent filter.
#[test]
fn android_docs_keep_the_sync_setup_and_redirect_checklist_in_step() {
    use muninn_android::{ANDROID_GOOGLE_CLIENT_ID, ANDROID_REDIRECT_SCHEME};

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let docs = std::fs::read_to_string(root.join("docs/android.md")).expect("docs/android.md");
    for needle in [
        ANDROID_GOOGLE_CLIENT_ID,
        ANDROID_REDIRECT_SCHEME,
        "100 test users",
        "DEVELOPER_ERROR",
        "Play App Signing",
        "files/muninn-state/credentials",
        "state=bogus&code=fake",
    ] {
        assert!(docs.contains(needle), "docs/android.md is missing {needle}");
    }
    assert!(
        docs.contains("## Sync"),
        "the permanent Sync section is missing"
    );
}

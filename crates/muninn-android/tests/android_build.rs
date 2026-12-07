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

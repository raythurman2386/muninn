//! OCR settings, headless. No network and no model download.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::TempVault;
use muninn_ui::{Settings, SettingsTab, State, poll, view};
use rune::{Env, Runtime};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-ocr-ui-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

#[test]
fn the_toggle_is_off_by_default_and_off_means_no_work() {
    assert!(!Settings::default().recognize_text_in_images);
    let vault = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    fs::write(vault.path().join("pic.png"), b"not-a-real-png").expect("attachment");
    let config = unique_dir("off-config");
    let state_home = unique_dir("off-state");
    let mut state = State::with_settings(
        vault.path().to_path_buf(),
        state_home.clone(),
        config.clone(),
        Settings::default(),
    );
    assert!(!state.recognize_text_in_images());
    assert!(!state.ocr_busy());
    state.set_recognize_text_in_images(false);
    assert!(!state.ocr_busy());
    let _ = fs::remove_dir_all(config);
    let _ = fs::remove_dir_all(state_home);
}

#[test]
fn settings_shows_the_ocr_toggle() {
    let vault = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let config = unique_dir("ui-config");
    let state_home = unique_dir("ui-state");
    let mut rt = Runtime::new(
        State::with_settings(
            vault.path().to_path_buf(),
            state_home.clone(),
            config.clone(),
            Settings::default(),
        ),
        view,
        (1180.0, 780.0),
        Env::new(true, 1.0),
    );
    rt.poll = Some(poll);
    rt.frame(0.0);
    rt.update(|s, _| {
        s.open_settings();
        s.set_settings_tab(SettingsTab::Editor);
    });
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.find("settings-ocr-toggle").is_some());
    let _ = fs::remove_dir_all(config);
    let _ = fs::remove_dir_all(state_home);
}

#[test]
fn model_health_is_rechecked_when_a_catalog_file_changes() {
    let vault = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let config = unique_dir("health-config");
    let state_home = unique_dir("health-state");
    let state = State::with_settings(
        vault.path().to_path_buf(),
        state_home.clone(),
        config.clone(),
        Settings::default(),
    );
    let missing = state.ocr_model_health();
    assert_eq!(missing, state.ocr_model_health());
    assert_ne!(missing, muninn_ocr::ModelHealth::Ok);

    let dir = state_home.join("muninn").join("models").join("ocr");
    fs::create_dir_all(&dir).expect("model dir");
    fs::write(dir.join("text-detection.onnx"), b"short").expect("stub model");
    let changed = state.ocr_model_health();
    assert_ne!(changed, missing);
    assert_eq!(changed, state.ocr_model_health());

    let _ = fs::remove_dir_all(config);
    let _ = fs::remove_dir_all(state_home);
}

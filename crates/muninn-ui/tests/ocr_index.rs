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

fn vault_id(root: &std::path::Path) -> String {
    let canonical = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in canonical.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn write_cache(
    state_home: &std::path::Path,
    vault: &std::path::Path,
    rel: &str,
    bytes: &[u8],
    text: &str,
) {
    let cache =
        muninn_ocr::DerivedCache::open(state_home, &vault_id(vault), Some(vault)).expect("cache");
    let entry = muninn_ocr::CacheEntry {
        schema: muninn_ocr::CACHE_SCHEMA,
        source_rel: rel.to_owned(),
        source_sha256: muninn_ocr::sha256_hex(bytes),
        producer: "fake@1".to_owned(),
        page: None,
        text: text.to_owned(),
        lines: vec![muninn_ocr::OcrLine {
            text: text.to_owned(),
            quad: [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)],
            confidence: None,
        }],
    };
    cache.write(&entry).expect("write");
}

#[test]
fn ocr_off_hides_image_hits_and_on_shows_them() {
    let vault = TempVault::new(&[("Alpha.md", "# Alpha\n\n![[pic.png]]\n")]);
    let bytes = b"image-bytes";
    fs::write(vault.path().join("pic.png"), bytes).expect("image");
    let config = unique_dir("search-config");
    let state_home = unique_dir("search-state");
    write_cache(
        &state_home,
        vault.path(),
        "pic.png",
        bytes,
        "hidden orchard",
    );
    let mut state = State::with_settings(
        vault.path().to_path_buf(),
        state_home.clone(),
        config.clone(),
        Settings::default(),
    );
    assert!(state.search_image_hits_for("orchard").is_empty());
    assert_eq!(
        state.search_results_for("orchard"),
        state.vault.search("orchard")
    );
    state.set_recognize_text_in_images(true);
    let hits = state.search_image_hits_for("orchard");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].name, "pic.png");
    assert!(hits[0].snippet.contains("orchard"));
    assert_eq!(hits[0].lines.len(), 1);
    let _ = fs::remove_dir_all(config);
    let _ = fs::remove_dir_all(state_home);
}

#[test]
fn android_ocr_waits_for_charging_unless_asked_now() {
    use muninn_ui::ocr_may_run;
    assert!(ocr_may_run(false, false, 5, false));
    assert!(!ocr_may_run(true, false, 80, false));
    assert!(!ocr_may_run(true, true, 19, false));
    assert!(ocr_may_run(true, true, 20, false));
    assert!(ocr_may_run(true, false, 5, true));
}

#[test]
fn models_download_into_the_app_state_home() {
    let state_home = unique_dir("models");
    let dir = muninn_ocr::model_dir(&state_home);
    assert!(dir.starts_with(&state_home));
    assert!(dir.ends_with("muninn/models/ocr"));
    let _ = fs::remove_dir_all(state_home);
}

#[test]
fn ocr_reads_image_bytes_through_the_vault_store() {
    use std::sync::Arc;
    let store = muninn_core::MemoryStore::new("/saf-vault");
    store.put_file("Home.md", b"# Home\n\n![[pic.png]]\n");
    store.put_file("pic.png", b"saf-image-bytes");
    let vault = muninn_core::Vault::open(Arc::new(store)).expect("vault");
    let home = unique_dir("saf-cache");
    let cache = muninn_ocr::DerivedCache::open(&home, "saf", Some(&vault.root)).expect("cache");
    let jobs = muninn_ui::ocr_plan_jobs(&vault, &cache);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].rel, "pic.png");
    assert_eq!(jobs[0].bytes, b"saf-image-bytes");
    let _ = fs::remove_dir_all(home);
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

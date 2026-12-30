//! Daily notes (KM-17): idempotent `YYYY-MM-DD.md` open/create, templates,
//! atomic store writes and configurable folders.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::TempVault;
use muninn_core::{CivilDate, CivilTime, MemoryStore, VaultStore};
use muninn_ui::{Settings, State};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-daily-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    muninn_core::testing::remove_on_thread_exit(&dir);
    dir
}

fn date(year: i64, month: u32, day: u32) -> CivilDate {
    CivilDate::new(year, month, day).expect("valid date")
}

fn time(hour: u8, minute: u8) -> CivilTime {
    CivilTime::new(hour, minute, 0).expect("valid time")
}

#[test]
fn daily_note_uses_daily_template_expands_variables_and_records_caret() {
    let tmp = TempVault::new(&[(
        "Templates/Daily.md",
        "# {{title}}\n\nDate: {{date}} Time: {{time}}\n\n{{cursor}}Focus\n{{unknown}}\n",
    )]);
    let config = unique_dir("config");
    let state_home = unique_dir("state");
    let settings = Settings {
        daily_notes_folder: "Journal".to_owned(),
        templates_folder: "Templates".to_owned(),
        ..Settings::default()
    };
    let mut state = State::with_settings(tmp.path().to_path_buf(), state_home, config, settings);
    state.open_daily_note_at(date(2026, 12, 30), time(9, 5));
    assert_eq!(state.error, None);

    let path = tmp.path().join("Journal/2026-12-30.md");
    let expected = "# 2026-12-30\n\nDate: 2026-12-30 Time: 09:05\n\nFocus\n{{unknown}}\n";
    assert_eq!(fs::read_to_string(&path).expect("daily note"), expected);
    assert_eq!(state.editor.text, expected, "the new daily note is open");
    assert_eq!(
        state.selected_path.as_deref(),
        Some(path.as_path()),
        "the daily note is selected by path"
    );
    let selected = state.selected.expect("selected note");
    assert_eq!(state.vault.notes[selected].rel, "Journal/2026-12-30.md");
    let caret = expected.find("Focus").expect("cursor marker target");
    assert_eq!((state.editor.anchor, state.editor.focus), (caret, caret));

    let entries: Vec<_> = fs::read_dir(tmp.path().join("Journal"))
        .expect("daily folder")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name())
        .collect();
    assert_eq!(entries.len(), 1, "one daily note file only: {entries:?}");
}

#[test]
fn opening_today_again_is_idempotent_and_keeps_existing_bytes() {
    let tmp = TempVault::new(&[
        ("Alpha.md", "# Alpha\n"),
        ("Templates/Daily.md", "# {{title}}\n"),
    ]);
    let config = unique_dir("idempotent-config");
    let state_home = unique_dir("idempotent-state");
    let mut state = State::with_settings(
        tmp.path().to_path_buf(),
        state_home,
        config,
        Settings::default(),
    );
    let today = date(2026, 2, 3);
    state.open_daily_note_at(today, time(8, 0));
    let path = tmp.path().join("Daily/2026-02-03.md");
    let original = fs::read_to_string(&path).expect("daily note");
    assert_eq!(original, "# 2026-02-03\n");

    // Leave the daily note, change it on disk, re-index, then open it again:
    // the command must open the existing note, never create a duplicate.
    let alpha = state.vault.resolve("Alpha").expect("Alpha");
    state.open_note(alpha);
    let edited = format!("{original}Edited by hand\n");
    fs::write(&path, &edited).expect("edit daily note");
    let store = state.vault.store();
    state.install_store(store).expect("re-index");
    state.open_daily_note_at(today, time(8, 0));
    assert_eq!(
        fs::read_to_string(&path).expect("daily note"),
        edited,
        "the existing note is not overwritten"
    );
    assert_eq!(state.editor.text, edited, "the existing note opens");
    let entries = fs::read_dir(tmp.path().join("Daily"))
        .expect("daily folder")
        .count();
    assert_eq!(entries, 1, "no dated duplicate was created");
}

#[test]
fn daily_note_falls_back_when_template_folder_is_missing() {
    let tmp = TempVault::new(&[("Home.md", "# Home\n")]);
    let config = unique_dir("fallback-config");
    let state_home = unique_dir("fallback-state");
    let settings = Settings {
        note_template: "---\ntags: []\n---".to_owned(),
        ..Settings::default()
    };
    let mut state = State::with_settings(tmp.path().to_path_buf(), state_home, config, settings);
    assert!(state.template_notes().is_empty(), "no templates folder yet");
    state.open_daily_note_at(date(2026, 1, 2), time(7, 30));
    assert_eq!(state.error, None, "a missing templates folder is tolerated");
    let path = tmp.path().join("Daily/2026-01-02.md");
    assert_eq!(
        fs::read_to_string(&path).expect("daily note"),
        "---\ntags: []\n---\n# 2026-01-02\n\n",
        "the configured note_template plus the date heading is the fallback"
    );
}

#[test]
fn daily_note_is_written_through_the_vault_store_atomically() {
    let tmp = TempVault::new(&[]);
    let root = tmp.path().to_path_buf();
    let store = Arc::new(MemoryStore::new(&root));
    store.put_file("Templates/Daily.md", b"# {{title}}\n\nStored {{date}}\n");
    let handle: Arc<dyn VaultStore> = store.clone();
    let state_home = unique_dir("store-state");
    let mut state = State::with_state_home(root.clone(), state_home);
    state.install_store(handle).expect("store installs");

    state.open_daily_note_at(date(2026, 12, 30), time(10, 15));
    assert_eq!(state.error, None);
    assert_eq!(
        store
            .read_to_string(&root.join("Daily/2026-12-30.md"))
            .expect("daily note in the store"),
        "# 2026-12-30\n\nStored 2026-12-30\n"
    );
}

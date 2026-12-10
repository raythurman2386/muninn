//! #439: the read-only Vault index page.
//!
//! These drive the real runtime: a nested note row shows its name and full
//! path, clicking it opens the note and closes the page, a board row enters
//! Board, Refresh picks up a file added on disk, and an empty vault shows the
//! empty copy.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::TempVault;
use muninn_ui::{Mode, State, on_key, poll, view};
use rune::{Env, Runtime};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-vault-index-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    muninn_core::testing::remove_on_thread_exit(&dir);
    dir
}

fn runtime(tmp: &TempVault) -> Runtime<State> {
    let state = State::with_settings(
        tmp.path().to_path_buf(),
        unique_dir("state"),
        unique_dir("config"),
        muninn_ui::Settings::default(),
    );
    let mut rt = Runtime::new(state, view, (1180.0, 780.0), Env::new(false, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt
}

fn frame(rt: &mut Runtime<State>) {
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
}

fn text_of(rt: &Runtime<State>, key: &str) -> String {
    rt.elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some(key))
        .and_then(|element| element.text)
        .unwrap_or_else(|| panic!("missing text {key}"))
}

fn key_starting_with(rt: &Runtime<State>, prefix: &str) -> String {
    rt.elements()
        .into_iter()
        .filter_map(|element| element.key)
        .find(|key| key.starts_with(prefix))
        .unwrap_or_else(|| panic!("missing a key starting with {prefix}"))
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frame(rt);
}

#[test]
fn nested_note_row_shows_name_and_full_path_and_opens_it() {
    let tmp = TempVault::new(&[("projects/alpha/Note.md", "# Note\n")]);
    let mut rt = runtime(&tmp);
    let id = rt.state.vault.resolve("Note").expect("Note");

    rt.update(|s, _| s.open_vault_index());
    frame(&mut rt);
    assert!(rt.find("vault-index-panel").is_some());

    let row = format!("vault-index-note-{id}");
    assert_eq!(text_of(&rt, &format!("{row}-name")), "Note.md");
    assert_eq!(
        text_of(&rt, &format!("{row}-path")),
        "projects/alpha/Note.md",
        "the row shows the full vault-relative path"
    );
    click(&mut rt, &row);
    assert!(
        !rt.state.vault_index_open,
        "opening the note closes the page"
    );
    assert_eq!(rt.state.selected, Some(id));
    assert_eq!(rt.state.mode, Mode::Editor);
    assert!(rt.find("vault-index-panel").is_none());
}

#[test]
fn board_row_enters_board() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n"), ("Board.excalidraw", "{}")]);
    let mut rt = runtime(&tmp);
    rt.update(|s, _| s.open_vault_index());
    frame(&mut rt);

    let board = key_starting_with(&rt, "vault-index-board-");
    click(&mut rt, &board);
    assert_eq!(rt.state.mode, Mode::Board);
    assert!(!rt.state.vault_index_open, "Board replaces the page");
}

#[test]
fn refresh_picks_up_a_file_added_on_disk() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let mut rt = runtime(&tmp);
    rt.update(|s, _| s.open_vault_index());
    frame(&mut rt);
    assert_eq!(rt.state.vault_index_rows.len(), 1);

    fs::write(tmp.path().join("Later.txt"), "new").expect("write");
    click(&mut rt, "vault-index-refresh");
    assert_eq!(
        rt.state.vault_index_rows.len(),
        2,
        "Refresh re-walks the vault"
    );
    let file = key_starting_with(&rt, "vault-index-file-later");
    assert!(rt.find(&file).is_some(), "the new file has a row");
}

#[test]
fn empty_vault_shows_the_empty_copy() {
    let tmp = TempVault::new(&[]);
    let mut rt = runtime(&tmp);
    rt.update(|s, _| s.open_vault_index());
    frame(&mut rt);
    assert!(rt.state.vault_index_rows.is_empty());
    assert_eq!(
        text_of(&rt, "vault-index-empty"),
        "No files in this vault yet."
    );
}

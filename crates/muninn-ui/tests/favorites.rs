//! Favorites/pins + persistent per-vault recents (U3).

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::TempVault;
use muninn_ui::{PaletteAction, PaletteItem, Settings, State, on_key, poll, view};
use rune::{Env, Runtime};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-favorites-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    muninn_core::testing::remove_on_thread_exit(&dir);
    dir
}

fn runtime(tmp: &TempVault) -> Runtime<State> {
    let mut rt = Runtime::new(
        State::with_state_home(
            tmp.path().to_path_buf(),
            muninn_core::testing::cleaned_up(tmp.path().with_extension("state")),
        ),
        view,
        (1180.0, 780.0),
        Env::new(true, 2.0),
    );
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt
}

fn frame(rt: &mut Runtime<State>) {
    rt.frame(1.0 / 60.0);
}

fn frames(rt: &mut Runtime<State>, n: usize) {
    for _ in 0..n {
        frame(rt);
    }
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(rt, 4);
}

fn focused(rt: &Runtime<State>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|element| element.focused && !element.exiting)
        .and_then(|element| element.key)
}

#[test]
fn pins_and_recents_persist_per_vault_and_prune_missing_notes() {
    let tmp = TempVault::new(&[
        ("Alpha.md", "# Alpha\n"),
        ("folder/Beta.md", "# Beta\n"),
        ("Gamma.md", "# Gamma\n"),
    ]);
    let config = unique_dir("persist-config");
    let state_home = unique_dir("persist-state");
    let mut state = State::with_settings(
        tmp.path().to_path_buf(),
        state_home,
        config.clone(),
        Settings::default(),
    );
    let alpha = state.vault.resolve("Alpha").expect("Alpha");
    let beta = state.vault.resolve("folder/Beta").expect("Beta");
    let before = fs::read_to_string(tmp.path().join("Alpha.md")).expect("Alpha bytes");

    assert!(state.pin_note(alpha));
    assert!(!state.pin_note(alpha), "pinning twice is idempotent");
    assert!(state.is_pinned(alpha));
    assert_eq!(state.pinned_note_ids(), vec![alpha]);
    state.load_note(beta, false);
    state.load_note(alpha, false);
    state.save_settings();

    let key = state.current_vault_key();
    let saved = Settings::load_from(&config);
    assert_eq!(saved.pinned_for(&key), ["Alpha.md"]);
    let recents = saved.recents_for(&key);
    assert_eq!(&recents[0], "Alpha.md", "newest note is first");
    assert!(recents.contains(&"folder/Beta.md".to_owned()));
    assert_eq!(
        fs::read_to_string(tmp.path().join("Alpha.md")).expect("Alpha bytes"),
        before,
        "pinning never changes note bytes"
    );

    // Unpin persists too.
    assert!(state.unpin_note(alpha));
    assert!(!state.is_pinned(alpha));
    assert!(Settings::load_from(&config).pinned_for(&key).is_empty());

    // A missing note is pruned from both lists on the next index install.
    state.pin_note(beta);
    fs::remove_file(tmp.path().join("folder/Beta.md")).expect("remove Beta");
    let store = state.vault.store();
    state.install_store(store).expect("re-index");
    let saved = Settings::load_from(&config);
    assert!(
        !saved
            .pinned_for(&key)
            .contains(&"folder/Beta.md".to_owned()),
        "missing pinned path was pruned: {:?}",
        saved.pinned_for(&key)
    );
    assert!(
        !saved
            .recents_for(&key)
            .contains(&"folder/Beta.md".to_owned()),
        "missing recent path was pruned: {:?}",
        saved.recents_for(&key)
    );
}

#[test]
fn persistent_recents_cap_at_twenty_and_survive_a_restart_in_the_palette() {
    let names: Vec<String> = (0..25).map(|index| format!("Note{index:02}.md")).collect();
    let notes: Vec<(&str, &str)> = names
        .iter()
        .map(|name| (name.as_str(), "# Note\n"))
        .collect();
    let tmp = TempVault::new(&notes);
    let config = unique_dir("recents-config");
    let state_home = unique_dir("recents-state");
    let mut state = State::with_settings(
        tmp.path().to_path_buf(),
        state_home.clone(),
        config.clone(),
        Settings::default(),
    );
    for index in 0..25 {
        let id = state
            .vault
            .resolve(&format!("Note{index:02}"))
            .expect("fixture note");
        state.load_note(id, false);
    }
    state.save_settings();
    let key = state.current_vault_key();
    let saved = Settings::load_from(&config);
    let recents = saved.recents_for(&key);
    assert_eq!(recents.len(), 20, "recents cap at 20");
    assert_eq!(recents[0], "Note24.md");
    assert_eq!(recents[19], "Note05.md");

    // A fresh State over the same vault/config has empty session history but
    // still offers the persistent recents in the empty palette.
    let mut restarted = State::with_settings(
        tmp.path().to_path_buf(),
        state_home,
        config.clone(),
        Settings::load_from(&config),
    );
    restarted.history.clear();
    restarted.history_index = 0;
    restarted.open_palette();
    let items = restarted.palette_items();
    let newest = restarted.vault.resolve("Note24").expect("Note24");
    assert!(
        items.contains(&PaletteItem::Recent(newest)),
        "persistent recents feed the empty palette across restarts: {items:?}"
    );
    let recents: Vec<_> = items
        .iter()
        .filter(|item| matches!(item, PaletteItem::Recent(_)))
        .collect();
    assert!(recents.len() <= 6, "palette stays compact: {recents:?}");
}

#[test]
fn palette_toggles_pin_and_context_menu_pins_and_unpins() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n"), ("Beta.md", "# Beta\n")]);
    let mut rt = runtime(&tmp);
    let alpha = rt.state.vault.resolve("Alpha").expect("Alpha");
    rt.update(|s, _| s.open_note(alpha));
    frame(&mut rt);

    // Palette: TogglePin is offered for a selected note and toggles both ways.
    rt.update(|s, _| s.open_palette());
    frame(&mut rt);
    let items = rt.state.palette_items();
    let index = items
        .iter()
        .position(|item| *item == PaletteItem::Action(PaletteAction::TogglePin))
        .expect("TogglePin offered for the selected note");
    rt.update(|s, tx| s.palette_run_index(index, tx));
    frame(&mut rt);
    assert!(rt.state.is_pinned(alpha));
    assert!(rt.find("sidebar-pinned").is_some(), "pinned section at top");
    assert!(
        rt.find(&format!("pinned-note-row-{alpha}")).is_some(),
        "pinned row uses the helper row and is mounted"
    );

    // Pinned rows stay visible while a filter hides the ordinary list.
    rt.update(|s, _| {
        s.search.replace_text("zzzz-no-match");
    });
    frames(&mut rt, 2);
    assert!(
        rt.find(&format!("pinned-note-row-{alpha}")).is_some(),
        "pinned note remains reachable while filtering"
    );
    rt.update(|s, _| {
        s.search.replace_text("");
    });
    frames(&mut rt, 2);

    rt.update(|s, _| s.open_palette());
    frame(&mut rt);
    let items = rt.state.palette_items();
    let index = items
        .iter()
        .position(|item| *item == PaletteItem::Action(PaletteAction::TogglePin))
        .expect("TogglePin still offered");
    rt.update(|s, tx| s.palette_run_index(index, tx));
    frame(&mut rt);
    assert!(!rt.state.is_pinned(alpha), "second palette run unpins");

    // Context menu offers Pin note, then Unpin note once pinned.
    rt.update(|s, _| s.open_note_menu(alpha, 200.0, 200.0));
    frames(&mut rt, 2);
    assert!(
        rt.find("menu-pin").is_some(),
        "context menu offers Pin note"
    );
    rt.update(|s, _| s.pick_menu("pin"));
    frames(&mut rt, 2);
    assert!(rt.state.is_pinned(alpha));

    rt.update(|s, _| s.open_note_menu(alpha, 200.0, 200.0));
    frames(&mut rt, 2);
    assert!(
        rt.find("menu-unpin").is_some(),
        "context menu offers Unpin note for a pinned note"
    );
    rt.update(|s, _| s.pick_menu("unpin"));
    frames(&mut rt, 2);
    assert!(!rt.state.is_pinned(alpha));

    // With no selected note, TogglePin is hidden.
    rt.update(|s, _| {
        s.selected = None;
        s.open_palette();
    });
    frame(&mut rt);
    assert!(
        !rt.state
            .palette_items()
            .contains(&PaletteItem::Action(PaletteAction::TogglePin)),
        "contextual pin action is hidden without a selected note"
    );
}

#[test]
fn a_locked_note_can_be_pinned_by_title_without_touching_bytes() {
    let password = "correct horse battery staple";
    let envelope =
        muninn_core::lock("# Secret\n", password, "Secret").expect("lock a fixture note");
    let tmp = TempVault::new(&[("Secret.md", envelope.as_str()), ("Plain.md", "# Plain\n")]);
    let before = fs::read_to_string(tmp.path().join("Secret.md")).expect("locked bytes");
    let mut rt = runtime(&tmp);
    let secret = rt.state.vault.resolve("Secret").expect("Secret");
    let title = rt.state.vault.notes[secret].title.clone();
    rt.update(|s, _| {
        assert!(s.pin_note(secret));
    });
    frame(&mut rt);
    assert_eq!(title, "Secret");
    assert!(rt.state.is_pinned(secret));
    assert_eq!(rt.state.pinned_note_ids(), vec![secret]);
    assert_eq!(
        fs::read_to_string(tmp.path().join("Secret.md")).expect("locked bytes"),
        before,
        "pinning a locked note leaves its envelope untouched"
    );
    assert!(
        rt.find(&format!("pinned-note-row-{secret}")).is_some(),
        "the locked note is listed by its title in the pinned section"
    );
}

#[test]
fn rename_move_and_folder_rename_keep_pins_and_recents_pointing_at_the_note() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n"), ("Folder/Beta.md", "# Beta\n")]);
    let config = unique_dir("retarget-config");
    let mut state = State::with_settings(
        tmp.path().to_path_buf(),
        unique_dir("retarget-state"),
        config.clone(),
        Settings::default(),
    );
    let alpha = state.vault.resolve("Alpha").unwrap();
    state.load_note(alpha, false);
    assert!(state.pin_note(alpha));
    state.begin_rename_note(alpha);
    state.rename_field.replace_text("Renamed");
    state.submit_rename_note();
    let renamed = state.vault.resolve("Renamed").unwrap();
    assert!(state.is_pinned(renamed), "rename moves the pin");
    let key = state.current_vault_key();
    let saved = Settings::load_from(&config);
    let recents = saved.recents_for(&key);
    assert!(
        recents.iter().any(|rel| rel == "Renamed.md"),
        "rename moves the recent entry: {recents:?}"
    );
    assert!(!recents.iter().any(|rel| rel == "Alpha.md"));

    state.begin_move_note(renamed);
    state.move_note_to(renamed, "Folder");
    let moved = state.vault.resolve("Folder/Renamed").unwrap();
    assert!(state.is_pinned(moved), "move keeps the pin");
    assert!(
        Settings::load_from(&config)
            .recents_for(&key)
            .contains(&"Folder/Renamed.md".to_owned()),
        "move keeps the recent entry"
    );

    state.begin_rename_folder("Folder");
    state.rename_folder_field.replace_text("Moved");
    state.submit_rename_folder();
    let folder_moved = state.vault.resolve("Moved/Renamed").unwrap();
    assert!(state.is_pinned(folder_moved), "folder rename moves the pin");
    assert!(
        Settings::load_from(&config)
            .recents_for(&key)
            .contains(&"Moved/Renamed.md".to_owned()),
        "folder rename moves the recent entry"
    );
}

#[test]
fn pinned_rows_highlight_only_the_search_pick_not_every_match() {
    let tmp = TempVault::new(&[
        ("Alpha.md", "# Alpha\n"),
        ("Beta.md", "# Beta\n"),
        ("Open.md", "# Open\n"),
    ]);
    let mut rt = runtime(&tmp);
    let alpha = rt.state.vault.resolve("Alpha").expect("Alpha");
    let beta = rt.state.vault.resolve("Beta").expect("Beta");
    let open = rt.state.vault.resolve("Open").expect("Open");
    rt.update(|s, _| {
        assert!(s.pin_note(alpha));
        assert!(s.pin_note(beta));
        s.open_note(open);
        s.search.replace_text("a");
    });
    frames(&mut rt, 2);
    let results = rt.state.search_results();
    assert!(
        results.contains(&alpha) && results.contains(&beta),
        "{results:?}"
    );
    let index = results
        .iter()
        .position(|id| *id == beta)
        .expect("Beta is a search result");
    rt.update(|s, _| s.search_selected = Some(index));
    frames(&mut rt, 2);

    let fill = |key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing element {key}"))
            .fill
    };
    assert_ne!(
        fill(&format!("pinned-note-row-{beta}")),
        rune::Color::TRANSPARENT,
        "the picked pinned result is highlighted"
    );
    assert_eq!(
        fill(&format!("pinned-note-row-{alpha}")),
        rune::Color::TRANSPARENT,
        "another matching pinned row is not highlighted"
    );
}

#[test]
fn unpinning_from_the_menu_returns_focus_to_the_unpinned_row() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let mut rt = runtime(&tmp);
    let alpha = rt.state.vault.resolve("Alpha").expect("Alpha");
    rt.update(|s, _| {
        s.open_note(alpha);
        assert!(s.pin_note(alpha));
    });
    frames(&mut rt, 2);

    rt.update(|s, _| s.open_note_menu(alpha, 200.0, 200.0));
    frames(&mut rt, 2);
    click(&mut rt, "menu-cancel");
    let pinned = format!("pinned-note-row-{alpha}");
    assert_eq!(
        focused(&rt),
        Some(pinned.clone()),
        "Cancel returns to the unchanged pinned row"
    );

    rt.update(|s, _| s.open_note_menu(alpha, 200.0, 200.0));
    frames(&mut rt, 2);
    click(&mut rt, "menu-unpin");
    let row = format!("note-row-{alpha}");
    assert_eq!(
        focused(&rt),
        Some(row.clone()),
        "Unpin returns focus to the note's new folder row"
    );
    assert!(rt.find(&pinned).is_none());
    assert!(rt.find(&row).is_some());
}

#[test]
fn unpinning_expands_a_collapsed_folder_and_falls_back_when_filtered() {
    let tmp = TempVault::new(&[("Folder/Alpha.md", "# Alpha\n")]);
    let mut rt = runtime(&tmp);
    let alpha = rt.state.vault.resolve("Folder/Alpha").expect("Alpha");
    rt.update(|s, _| {
        assert!(s.pin_note(alpha));
        s.toggle_folder("Folder");
        assert!(s.is_collapsed("Folder"));
    });
    frames(&mut rt, 2);

    rt.update(|s, _| s.open_note_menu(alpha, 200.0, 200.0));
    frames(&mut rt, 2);
    click(&mut rt, "menu-unpin");
    let row = format!("note-row-{alpha}");
    assert!(!rt.state.is_collapsed("Folder"), "unpin expands the folder");
    assert_eq!(
        focused(&rt),
        Some(row.clone()),
        "focus reaches the unpinned row inside the expanded folder"
    );
    assert!(rt.find(&row).is_some());

    rt.update(|s, _| assert!(s.pin_note(alpha)));
    frames(&mut rt, 2);
    rt.update(|s, _| s.open_note_menu(alpha, 200.0, 200.0));
    frames(&mut rt, 2);
    rt.update(|s, _| s.search.replace_text("zzzz-no-match"));
    frames(&mut rt, 2);
    click(&mut rt, "menu-unpin");
    assert!(
        rt.find(&row).is_none(),
        "the filter still excludes the unpinned row"
    );
    assert!(
        matches!(focused(&rt).as_deref(), Some("search" | "search-box")),
        "a filtered-out row falls back to the visible search control: {:?}",
        focused(&rt)
    );
}

//! Phone shell: below 600 pt the notes sidebar becomes a drawer and the
//! five modes move to a thumb-reachable bottom bar. The desktop shell at
//! 1180 pt must be unchanged.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::TempVault;
use muninn_ui::{Mode, Settings, State, on_key, poll, view};
use rune::{Env, Key, KeyEvent, Mods, Runtime, TouchPhase};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-phone-shell-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    muninn_core::testing::remove_on_thread_exit(&dir);
    dir
}

fn runtime(size: (f32, f32)) -> (TempVault, Runtime<State>) {
    let vault = TempVault::new(&[
        ("Alpha.md", "# Alpha\n\nA note.\n"),
        (
            "Board.md",
            "---\nkanban-plugin: board\n---\n\n## To do\n\n- [ ] Ship\n",
        ),
    ]);
    let state = State::with_settings(
        vault.path().to_path_buf(),
        unique_dir("state"),
        unique_dir("config"),
        Settings::default(),
    );
    let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    // The breakpoint must be right on the first frame: a post-draw size report
    // would flash the desktop shell before the phone one (#378).
    if size.0 < 600.0 {
        assert!(
            rt.state.compact(),
            "first frame must be compact at {size:?}"
        );
        assert!(
            rt.find("phone-nav").is_some(),
            "first frame must mount the phone nav"
        );
        assert!(
            rt.find("sidebar").is_none(),
            "first frame must not mount the desktop sidebar"
        );
    }
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    (vault, rt)
}

fn runtime_with_notes(size: (f32, f32), count: usize) -> (TempVault, Runtime<State>) {
    let mut notes = Vec::new();
    for i in 0..count {
        notes.push((format!("Note {i:02}.md"), format!("# Note {i:02}\n")));
    }
    let owned: Vec<(String, String)> = notes;
    let refs: Vec<(&str, &str)> = owned
        .iter()
        .map(|(name, body)| (name.as_str(), body.as_str()))
        .collect();
    let vault = TempVault::new(&refs);
    let state = State::with_settings(
        vault.path().to_path_buf(),
        unique_dir("state"),
        unique_dir("config"),
        Settings::default(),
    );
    let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    (vault, rt)
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
}

fn open_drawer(rt: &mut Runtime<State>) {
    click(rt, "phone-notes");
    assert!(rt.find("phone-drawer").is_some(), "drawer is open");
}

fn assert_drawer_closed(rt: &Runtime<State>) {
    assert!(rt.find("phone-drawer").is_none(), "the drawer closed");
    assert!(!rt.state.phone_drawer, "the drawer state is dismissed");
}

#[test]
fn phone_shell_hides_the_desktop_sidebar_and_shows_a_bottom_bar() {
    let (_vault, rt) = runtime((390.0, 780.0));
    assert!(rt.state.compact());
    assert!(
        rt.find("phone-nav").is_some(),
        "bottom navigation is mounted"
    );
    assert!(
        rt.find("phone-notes").is_some(),
        "notes drawer entry is mounted"
    );
    assert!(
        rt.find("sidebar").is_none(),
        "the permanent sidebar is gone"
    );
    for key in [
        "mode-editor",
        "mode-preview",
        "mode-graph",
        "mode-board",
        "mode-kanban",
    ] {
        let button = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"));
        assert!(
            button.rect[2] >= 48.0,
            "{key} is too narrow: {:?}",
            button.rect
        );
        assert!(
            button.rect[3] >= 48.0,
            "{key} is too short: {:?}",
            button.rect
        );
    }
}

#[test]
fn phone_nav_switches_modes() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    click(&mut rt, "mode-graph");
    assert_eq!(rt.state.mode, Mode::Graph);
    click(&mut rt, "mode-kanban");
    assert_eq!(rt.state.mode, Mode::Kanban);
    assert!(
        rt.state.kanban.is_some(),
        "Kanban mode opens the sample board"
    );
    click(&mut rt, "mode-editor");
    assert_eq!(rt.state.mode, Mode::Editor);
}

#[test]
fn notes_button_opens_and_closes_the_drawer() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    assert!(rt.find("phone-drawer").is_none(), "drawer starts closed");
    click(&mut rt, "phone-notes");
    assert!(
        rt.find("phone-drawer").is_some(),
        "notes button opens the drawer"
    );
    assert!(
        rt.find("search").is_some(),
        "the notes list is in the drawer"
    );
    click(&mut rt, "phone-drawer-close");
    assert!(
        rt.find("phone-drawer").is_none(),
        "close control hides it again"
    );
}

#[test]
fn opening_a_note_from_the_drawer_closes_it() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    open_drawer(&mut rt);
    // A field in the drawer must not keep the keyboard once the page shows.
    click(&mut rt, "search-box");
    assert!(
        rt.state.search.focused,
        "the drawer's search has the keyboard"
    );
    let id = rt.state.vault.notes[0].id;
    click(&mut rt, &format!("note-row-{id}"));
    assert_drawer_closed(&rt);
    assert!(
        !rt.state.search.focused,
        "the hidden search let go of the keyboard"
    );
    assert_eq!(rt.state.selected, Some(id), "the picked note is loaded");
}

#[test]
fn opening_help_from_the_drawer_closes_it() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    open_drawer(&mut rt);
    click(&mut rt, "help-open");
    assert_drawer_closed(&rt);
    assert!(rt.state.help, "Help is up");
    assert!(
        rt.find("help-panel").is_some(),
        "the Help page is on screen, not behind the drawer"
    );
}

#[test]
fn opening_settings_from_the_drawer_closes_it() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    open_drawer(&mut rt);
    click(&mut rt, "settings-open");
    assert_drawer_closed(&rt);
    assert!(rt.state.settings_open, "Settings is up");
    assert!(
        rt.find("settings-panel").is_some(),
        "the Settings page is on screen, not behind the drawer"
    );
}

#[test]
fn opening_a_search_result_from_the_drawer_closes_it() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    open_drawer(&mut rt);
    click(&mut rt, "search-box");
    for ch in "Alpha".chars() {
        rt.key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    }
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    assert_drawer_closed(&rt);
    let alpha = rt
        .state
        .vault
        .resolve("Alpha")
        .expect("Alpha is a fixture note");
    assert_eq!(rt.state.selected, Some(alpha), "the search result opened");
}

#[test]
fn desktop_shell_is_unchanged() {
    let (_vault, rt) = runtime((1180.0, 780.0));
    assert!(!rt.state.compact());
    assert!(
        rt.find("sidebar").is_some(),
        "desktop keeps its sidebar column"
    );
    assert!(rt.find("phone-nav").is_none(), "no bottom bar on desktop");
}

#[test]
fn desktop_navigation_keeps_the_permanent_sidebar() {
    let (_vault, mut rt) = runtime((1180.0, 780.0));
    let id = rt.state.vault.notes[0].id;
    for key in [
        format!("note-row-{id}"),
        "help-open".into(),
        "settings-open".into(),
    ] {
        click(&mut rt, &key);
        assert!(
            rt.find("sidebar").is_some(),
            "{key} is not a drawer on desktop"
        );
    }
    assert!(rt.state.settings_open, "Settings opened on desktop");
}

#[test]
fn sidebar_overflow_opens_the_note_menu() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    click(&mut rt, "phone-notes");
    let id = rt.state.vault.notes[0].id;
    click(&mut rt, &format!("note-menu-{id}"));
    assert!(rt.state.menu.is_some(), "overflow button opened the menu");
    assert!(rt.find("context-menu").is_some());
}

#[test]
fn insets_keep_the_bottom_bar_above_the_keyboard() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    let before = rt.presented("phone-nav").expect("bottom bar").0;
    rt.set_safe_area([12.0, 8.0, 16.0, 4.0]);
    rt.set_keyboard_inset(200.0);
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(rt.state.safe_area.get(), [12.0, 8.0, 16.0, 4.0]);
    assert_eq!(rt.state.keyboard_inset.get(), 200.0);
    let after = rt.presented("phone-nav").expect("bottom bar").0;
    assert!(
        after[1] + after[3] <= before[1] + before[3] - 40.0,
        "the bar lifts above the IME: before {before:?} after {after:?}"
    );
}

#[test]
fn notes_drawer_scrolls_with_a_finger_drag() {
    let (_vault, mut rt) = runtime_with_notes((390.0, 780.0), 30);
    click(&mut rt, "phone-notes");
    let rect = rt.presented("note-scroll").expect("note list").0;
    let before_first = rt.presented("note-row-0").expect("first row").0[1];
    let x = rect[0] + rect[2] / 2.0;
    let mut y = rect[1] + rect[3] / 2.0;
    rt.touch(1, TouchPhase::Started, x, y, 0.0);
    for step in 1..=8 {
        y -= 24.0;
        rt.touch(1, TouchPhase::Moved, x, y, step as f64 * 0.016);
        rt.frame(0.016);
    }
    rt.touch(1, TouchPhase::Ended, x, y, 0.144);
    for _ in 0..10 {
        rt.frame(1.0 / 60.0);
    }
    let first_row = rt.presented("note-row-0").expect("first row").0[1];
    assert!(
        first_row < before_first - 40.0,
        "finger drag scrolled the list: before {before_first} after {first_row}"
    );
}

#[test]
fn settings_has_touch_sized_controls_on_a_phone() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    click(&mut rt, "phone-settings");
    assert!(rt.find("settings-panel").is_some());
    for key in ["settings-close", "segment0"] {
        let e = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"));
        assert!(
            e.rect[2] >= 48.0 && e.rect[3] >= 48.0,
            "{key}: {:?}",
            e.rect
        );
    }
    for e in rt.elements() {
        if e.key.as_deref().is_some_and(|k| k.starts_with("settings-")) {
            assert!(e.rect[0] + e.rect[2] <= 391.0, "{:?} overflows", e.key);
        }
    }
}

#[test]
fn compact_topbar_puts_title_before_actions() {
    let (_vault, rt) = runtime((390.0, 780.0));
    let title = rt.presented("topbar-title").expect("title").0;
    let actions = rt.presented("phone-palette").expect("actions").0;
    assert!(
        title[0] + title[2] <= actions[0] + 1.0,
        "title must not overlap the compact action icons: {title:?} {actions:?}"
    );
}

#[test]
fn landscape_phone_also_gets_the_compact_shell() {
    let (_vault, rt) = runtime((800.0, 360.0));
    assert!(
        rt.state.compact(),
        "a 360 pt-high landscape phone is compact"
    );
    assert!(rt.find("phone-nav").is_some());
    assert!(rt.find("sidebar").is_none());
}

#[test]
fn keyboard_modes_still_work_on_a_phone_sized_window() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    rt.key(KeyEvent {
        key: Key::Command('3'),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    });
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(rt.state.mode, Mode::Graph);
}

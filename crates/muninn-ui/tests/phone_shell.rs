//! Phone shell: below 600 pt the notes sidebar becomes a drawer and the
//! five modes move to a thumb-reachable bottom bar. The desktop shell at
//! 1180 pt must be unchanged.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::TempVault;
use muninn_i18n::{Key as TextKey, t};
use muninn_ui::{
    Density, Mode, Settings, SettingsTab, State, TEXT, ThemeMode, meets, on_key, poll, resolve_kit,
    view,
};
use rune::{ElementInfo, Env, Key, KeyEvent, Mods, Runtime, TouchPhase};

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

/// The shared phone fixture: one plain note that links to a second, and a
/// board. Every runtime below starts from it so the first-frame assertions are
/// the same everywhere.
fn runtime_with(
    size: (f32, f32),
    settings: Settings,
    env: Env,
    tag: &str,
) -> (TempVault, Runtime<State>) {
    let vault = TempVault::new(&[
        ("Alpha.md", "# Alpha\n\nSee [[Beta]].\n"),
        ("Beta.md", "# Beta\n"),
        (
            "Board.md",
            "---\nkanban-plugin: board\n---\n\n## To do\n\n- [ ] Ship\n",
        ),
    ]);
    let state = State::with_settings(
        vault.path().to_path_buf(),
        unique_dir(&format!("{tag}-state")),
        unique_dir(&format!("{tag}-config")),
        settings,
    );
    let mut rt = Runtime::new(state, view, size, env);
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

fn runtime(size: (f32, f32)) -> (TempVault, Runtime<State>) {
    runtime_with(size, Settings::default(), Env::new(true, 1.0), "shell")
}

fn runtime_with_density(size: (f32, f32), density: Density) -> (TempVault, Runtime<State>) {
    runtime_with(
        size,
        Settings {
            density,
            // A followed Omarchy palette replaces the theme segments with a
            // note; pin the theme so this page always renders the control the
            // target audit measures.
            theme: ThemeMode::Dark,
            ..Settings::default()
        },
        Env::new(true, 1.0),
        "density",
    )
}

/// Issue #382: the light kit paints the drawer's title with `text_base` on
/// `bg_base`, not the inherited ink, so the header stays readable.
fn light_runtime(size: (f32, f32)) -> (TempVault, Runtime<State>) {
    runtime_with(
        size,
        Settings {
            theme: ThemeMode::Light,
            ..Settings::default()
        },
        Env::new(false, 1.0),
        "light",
    )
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

fn runtime_with_links(size: (f32, f32)) -> (TempVault, Runtime<State>) {
    let (vault, mut rt) = runtime_with(size, Settings::default(), Env::new(true, 1.0), "links");
    let alpha = rt.state.vault.resolve("Alpha").expect("Alpha");
    rt.update(|s, _| s.load_note(alpha, false));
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

fn is_descendant(elements: &[ElementInfo], index: usize, ancestor: usize) -> bool {
    let mut parent = elements[index].parent;
    while let Some(i) = parent {
        if i == ancestor {
            return true;
        }
        parent = elements[i].parent;
    }
    false
}

fn text_descendants(elements: &[ElementInfo], ancestor: usize) -> Vec<ElementInfo> {
    elements
        .iter()
        .enumerate()
        .filter(|(index, element)| {
            !element.exiting
                && element.role == "text"
                && element.text.is_some()
                && is_descendant(elements, *index, ancestor)
        })
        .map(|(_, element)| element.clone())
        .collect()
}

fn assert_drawer_closed(rt: &Runtime<State>) {
    assert!(rt.find("phone-drawer").is_none(), "the drawer closed");
    assert!(!rt.state.phone_drawer, "the drawer state is dismissed");
}

fn key_and_settle(rt: &mut Runtime<State>, key: KeyEvent) {
    rt.key(key);
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
}

fn type_text(rt: &mut Runtime<State>, text: &str) {
    for ch in text.chars() {
        rt.key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    }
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
fn the_drawer_title_is_readable_on_the_light_kit() {
    let (_vault, mut rt) = light_runtime((390.0, 780.0));
    open_drawer(&mut rt);
    assert_eq!(rt.state.theme, ThemeMode::Light, "the light kit is in use");
    let kit = resolve_kit(&rt.state, false);
    let elements = rt.elements();
    let drawer = elements
        .iter()
        .find(|e| e.key.as_deref() == Some("phone-drawer"))
        .expect("the drawer is drawn");
    let title = elements
        .iter()
        .find(|e| e.key.as_deref() == Some("phone-drawer-title"))
        .expect("the drawer title is drawn");
    assert_eq!(drawer.fill, kit.c.bg_base, "the drawer keeps its surface");
    let ink = title.text_color.expect("the title paints a colour");
    assert_eq!(ink, kit.c.text_base, "the title uses the kit's text colour");
    assert_ne!(ink, drawer.fill, "the title is not the drawer background");
    assert!(
        meets(ink, drawer.fill, TEXT),
        "the title {} on {} is {:.2}:1",
        ink.hex(),
        drawer.fill.hex(),
        muninn_ui::contrast_ratio(ink, drawer.fill)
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
    type_text(&mut rt, "Alpha");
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
fn insets_keep_the_notes_drawer_and_its_footer_on_screen() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    rt.set_safe_area([24.0, 0.0, 24.0, 0.0]);
    // The root's inset padding settles over a few frames; 30 is deterministic.
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    open_drawer(&mut rt);
    let drawer = rt.presented("phone-drawer").expect("drawer").0;
    assert!(
        drawer[1] >= 23.5,
        "drawer starts below the top inset: {drawer:?}"
    );
    assert!(
        drawer[1] + drawer[3] <= 756.5,
        "drawer ends above the bottom inset: {drawer:?}"
    );
    let close = rt.presented("phone-drawer-close").expect("drawer close").0;
    assert!(
        close[1] >= 23.5 && close[1] + close[3] <= 756.5,
        "the close control is inside the safe area: {close:?}"
    );
    let footer = rt.presented("broken-chip").expect("sidebar footer").0;
    assert!(
        footer[1] >= 23.5 && footer[1] + footer[3] <= 756.5,
        "the sidebar footer is on screen: {footer:?}"
    );
}

#[test]
fn asymmetric_insets_keep_the_notes_drawer_inside_the_safe_rect() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    rt.set_safe_area([24.0, 32.0, 24.0, 16.0]);
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    open_drawer(&mut rt);
    let drawer = rt.presented("phone-drawer").expect("drawer").0;
    assert!(drawer[0] >= 15.5, "left inset holds: {drawer:?}");
    assert!(
        drawer[0] + drawer[2] <= 390.0 - 32.0 + 0.5,
        "right inset holds: {drawer:?}"
    );
}

#[test]
fn top_inset_pushes_the_compact_title_below_the_status_bar() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    rt.set_safe_area([24.0, 0.0, 24.0, 0.0]);
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    let title = rt.presented("topbar-title").expect("title").0;
    assert!(
        title[1] >= 23.5,
        "the title clears the top inset: {title:?}"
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
fn settings_editor_insert_help_wraps_on_a_phone() {
    let help = [
        (TextKey::SettingsEditorInsertDateFormatHelp, false),
        (TextKey::SettingsEditorInsertTimeFormatHelp, false),
        (TextKey::SettingsEditorWeekdayNamesHelp, true),
        (TextKey::SettingsEditorMonthNamesHelp, true),
    ];
    for (size, text_scale) in [
        ((320.0, 700.0), 1.0),
        ((360.0, 780.0), 1.0),
        ((390.0, 780.0), 1.0),
        ((360.0, 780.0), 2.0),
    ] {
        let (_vault, mut rt) = runtime(size);
        rt.set_system_text_scale(text_scale);
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        click(&mut rt, "phone-settings");
        click(&mut rt, "settings-tabs/segment1");
        assert_eq!(rt.state.settings_tab, SettingsTab::Editor);
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
        for (key, must_wrap) in help {
            let copy = t(key);
            let element = rt
                .elements()
                .into_iter()
                .find(|e| !e.exiting && e.text.as_deref() == Some(copy))
                .unwrap_or_else(|| panic!("missing {copy:?} at {size:?} {text_scale}x"));
            let [x, _, width, height] = element.rect;
            assert!(
                x >= -1.0 && x + width <= size.0 + 1.0,
                "{copy:?} overflows the phone at {size:?} {text_scale}x: {:?}",
                element.rect
            );
            let line = element
                .text_style
                .as_ref()
                .map_or(16.0, |style| style.line_height);
            if must_wrap {
                assert!(
                    height > line * 1.5,
                    "{copy:?} did not wrap at {size:?} {text_scale}x: {:?}",
                    element.rect
                );
            }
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
fn desktop_shell_is_unchanged_at_every_width() {
    // #393: `compact` used to fire on height alone, so a 1440x470 desktop
    // window (or an 800x360 landscape tablet) got the phone bar and lost its
    // sidebar. The phone shell is a narrow-window breakpoint; the ordinary
    // desktop stays the reference.
    for size in [(1180.0, 780.0), (1440.0, 470.0), (800.0, 360.0)] {
        let (_vault, rt) = runtime(size);
        assert!(!rt.state.compact(), "{size:?} is not a phone width");
        assert!(
            rt.find("phone-nav").is_none(),
            "{size:?} keeps desktop chrome"
        );
        assert!(rt.find("sidebar").is_some(), "{size:?} keeps its sidebar");
    }
}

#[test]
fn phone_landscape_on_touch_keeps_the_compact_shell() {
    // A phone rotated into landscape is ~800x360 dp: wide but short. A short
    // touch window is still a phone; a short desktop window is not.
    let vault = TempVault::new(&[("Alpha.md", "# Alpha\n\nA note.\n")]);
    let state = State::with_settings(
        vault.path().to_path_buf(),
        unique_dir("landscape-state"),
        unique_dir("landscape-config"),
        Settings::default(),
    );
    let mut rt = Runtime::new(state, view, (800.0, 360.0), Env::new(true, 1.0));
    rt.set_touch_controls(true);
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    assert!(rt.state.compact(), "a short touch window is a phone");
    assert!(
        rt.find("phone-nav").is_some(),
        "bottom bar survives rotation"
    );
    assert!(
        rt.find("sidebar").is_none(),
        "no desktop sidebar on a phone"
    );

    let (_vault, rt) = runtime((800.0, 360.0));
    assert!(!rt.state.compact(), "a short non-touch window is desktop");
}

#[test]
fn phone_drawer_overlays_without_changing_the_main_column() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    let before = rt.presented("main").expect("main column").0;
    open_drawer(&mut rt);
    let after = rt.presented("main").expect("main column").0;
    assert!(
        (after[2] - before[2]).abs() < 1.0,
        "drawer is an overlay, not a flex sibling: before {before:?} after {after:?}"
    );
}

#[test]
fn escape_closes_the_phone_drawer() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    open_drawer(&mut rt);
    key_and_settle(
        &mut rt,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    assert_drawer_closed(&rt);
}

/// The drawer's search belongs to the phone surface: Escape closes it and the
/// typed filter must not greet the next open. Android Back routes through the
/// same Escape path (`RuneView.handleBack`).
#[test]
fn closing_the_drawer_drops_the_typed_filter() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    open_drawer(&mut rt);
    click(&mut rt, "search-box");
    type_text(&mut rt, "Board");
    assert_eq!(rt.state.search.text, "Board", "the drawer filters as typed");
    assert_eq!(rt.state.sidebar_notes().len(), 1, "only Board matches");

    // The first Escape gives the field back; the second dismisses the drawer.
    key_and_settle(
        &mut rt,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    key_and_settle(
        &mut rt,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    assert_drawer_closed(&rt);
    assert_eq!(
        rt.state.search.text, "",
        "the closed drawer dropped its filter"
    );

    open_drawer(&mut rt);
    assert_eq!(
        rt.state.search.text, "",
        "reopening starts from an empty search"
    );
    assert_eq!(
        rt.state.sidebar_notes().len(),
        rt.state.vault.notes.len(),
        "every note is listed again"
    );
}

#[test]
fn the_close_control_also_drops_the_typed_filter() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    open_drawer(&mut rt);
    click(&mut rt, "search-box");
    type_text(&mut rt, "Beta");
    assert_eq!(rt.state.search.text, "Beta");
    click(&mut rt, "phone-drawer-close");
    assert_drawer_closed(&rt);
    assert_eq!(rt.state.search.text, "", "the drawer dropped its filter");
}

/// Desktop keeps the sidebar's ordinary search through Escape: only the phone
/// drawer is a surface whose dismissal resets its filter.
#[test]
fn desktop_escape_keeps_the_sidebar_search() {
    let (_vault, mut rt) = runtime((1180.0, 780.0));
    click(&mut rt, "search-box");
    type_text(&mut rt, "Alpha");
    assert_eq!(rt.state.search.text, "Alpha");
    key_and_settle(
        &mut rt,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    assert!(!rt.state.search.focused, "Escape releases the field");
    assert_eq!(
        rt.state.search.text, "Alpha",
        "desktop keeps the sidebar query"
    );
    assert_eq!(
        rt.state.sidebar_notes().len(),
        1,
        "the filter still applies"
    );
}

#[test]
fn vault_index_opens_from_the_phone_palette_with_touch_rows() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    click(&mut rt, "phone-palette");
    assert!(rt.state.palette_open(), "the phone palette opens");
    for ch in "vault index".chars() {
        key_and_settle(
            &mut rt,
            KeyEvent {
                key: Key::Text(ch.to_string()),
                mods: Mods::default(),
            },
        );
    }
    key_and_settle(
        &mut rt,
        KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        },
    );
    assert!(rt.state.vault_index_open, "the index page opens");
    assert!(rt.find("vault-index-panel").is_some());

    let row = rt
        .elements()
        .into_iter()
        .find(|element| {
            element
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with("vault-index-note-"))
        })
        .expect("a note row");
    assert!(
        row.rect[3] >= 48.0,
        "a phone row is a touch target: {:?}",
        row.rect
    );

    for key in [
        "mode-editor",
        "mode-preview",
        "mode-graph",
        "mode-board",
        "mode-kanban",
    ] {
        assert!(rt.find(key).is_some(), "bottom bar keeps {key}");
    }
}

#[test]
fn phone_palette_dismissal_returns_the_keyboard_to_write() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    let assert_editor_takes_typing = |rt: &mut Runtime<State>, label: &str| {
        assert!(rt.state.editor.focused, "the editor regains focus {label}");
        let before = rt.state.editor.text.clone();
        rt.key(KeyEvent {
            key: Key::Text("Q".to_owned()),
            mods: Mods::default(),
        });
        for _ in 0..2 {
            rt.frame(1.0 / 60.0);
        }
        assert_ne!(
            rt.state.editor.text, before,
            "typing still reaches the note {label}"
        );
    };

    // A touch outside the palette card.
    click(&mut rt, "phone-palette");
    assert!(rt.state.palette_open());
    rt.pointer_down(4.0, 4.0);
    rt.pointer_up(4.0, 4.0);
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.state.palette_open(), "outside touch closes the palette");
    assert_editor_takes_typing(&mut rt, "after an outside touch");

    // Escape on the palette input.
    click(&mut rt, "phone-palette");
    assert!(rt.state.palette_open());
    key_and_settle(
        &mut rt,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    assert!(!rt.state.palette_open(), "Escape closes the palette");
    assert_editor_takes_typing(&mut rt, "after Escape");

    // Read (Preview) mode has no Write editor to hand the keyboard back to.
    rt.update(|s, _| s.set_mode(Mode::Preview));
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    click(&mut rt, "phone-palette");
    assert!(rt.state.palette_open());
    rt.pointer_down(4.0, 4.0);
    rt.pointer_up(4.0, 4.0);
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.state.palette_open());
    assert!(
        !rt.state.editor.focused,
        "dismissing over Read does not force editor focus"
    );

    // The broken-links panel replaces the editor; dismissing the palette must
    // not focus the unmounted Write buffer behind it.
    rt.update(|s, _| {
        s.set_mode(Mode::Editor);
        s.open_broken_links();
    });
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.state.broken_panel);
    click(&mut rt, "phone-palette");
    assert!(rt.state.palette_open());
    rt.pointer_down(4.0, 4.0);
    rt.pointer_up(4.0, 4.0);
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.state.palette_open());
    assert!(
        !rt.state.editor.focused,
        "dismissing over the broken-links panel must not focus the hidden editor"
    );
}

#[test]
fn phone_bottom_bar_has_five_readable_destinations_at_320() {
    let (_vault, rt) = runtime((320.0, 700.0));
    let modes = [
        "mode-editor",
        "mode-preview",
        "mode-graph",
        "mode-board",
        "mode-kanban",
    ];
    for key in modes {
        let e = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"));
        assert!(e.rect[2] >= 48.0, "{key} too narrow: {:?}", e.rect);
        assert!(
            e.rect[0] + e.rect[2] <= 321.0,
            "{key} leaves the window: {:?}",
            e.rect
        );
    }
    assert!(
        rt.find("phone-notes").is_some(),
        "Notes moved to the top bar"
    );
}

#[test]
fn mode_bar_fits_between_600_and_840() {
    // 600-840 keeps the desktop shell, and a kanban note adds its "Open as
    // kanban" action to the same title bar. At 900 and 940 the title bar is
    // at its tightest: the words return to the mode switch but the action is
    // still icon-only, and both must stay inside the window. The action keeps
    // its icon-only form until 1100, where the labelled mode switch fits even
    // in the pseudo locale.
    for width in [
        600.0, 601.0, 700.0, 840.0, 900.0, 940.0, 1000.0, 1100.0, 1180.0,
    ] {
        let (_vault, mut rt) = runtime((width, 780.0));
        assert!(!rt.state.compact());
        let board = rt.state.vault.resolve("Board").expect("Board");
        rt.update(move |s, _| s.load_note(board, false));
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        let mut chip = false;
        for e in rt.elements() {
            let Some(key) = e.key.as_deref() else {
                continue;
            };
            if !key.starts_with("mode-") && key != "open-as-kanban" {
                continue;
            }
            chip |= key == "open-as-kanban";
            assert!(
                e.rect[0] >= -1.0 && e.rect[0] + e.rect[2] <= width + 1.0,
                "{key} at {width}: {:?}",
                e.rect
            );
        }
        assert!(chip, "a kanban note offers Open as kanban at {width}");
    }
}

#[test]
fn phone_kanban_controls_are_touch_sized() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    click(&mut rt, "mode-kanban");
    for key in ["kanban-view-board", "kanban-card-0-0-mark"] {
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
}

#[test]
fn phone_drawer_controls_are_touch_sized() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    open_drawer(&mut rt);
    for key in [
        "note-menu-0",
        "folder-new-root",
        "folder-create-root",
        "help-open",
        "settings-open",
        "search-box",
        "new-note",
    ] {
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
}

#[test]
fn system_text_scale_reaches_the_type_scale() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    let base = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("topbar-title"))
        .and_then(|e| e.text_style)
        .expect("title text style")
        .size;
    rt.set_system_text_scale(2.0);
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    assert!((rt.state.system_text_scale.get() - 2.0).abs() < 1e-6);
    let scaled = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("topbar-title"))
        .and_then(|e| e.text_style)
        .expect("title text style")
        .size;
    assert!(
        scaled >= base * 1.8,
        "200% text scale grew the type: {base} -> {scaled}"
    );
}

#[test]
fn phone_links_sheet_replaces_the_missing_rail() {
    let vault = TempVault::new(&[
        ("Alpha.md", "# Alpha\n\nSee [[Beta]].\n"),
        ("Beta.md", "# Beta\n"),
    ]);
    let state = State::with_settings(
        vault.path().to_path_buf(),
        unique_dir("links-state"),
        unique_dir("links-config"),
        Settings::default(),
    );
    let mut rt = Runtime::new(state, view, (390.0, 780.0), Env::new(true, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    let alpha = rt.state.vault.resolve("Alpha").expect("Alpha");
    rt.update(|s, _| s.load_note(alpha, false));
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.find("rail").is_none(), "the rail has no room on a phone");
    click(&mut rt, "phone-links");
    assert!(rt.find("links-sheet").is_some(), "the links sheet is open");
    assert!(
        rt.elements().iter().any(|e| e
            .key
            .as_deref()
            .is_some_and(|k| k.starts_with("rail-link-"))),
        "the sheet lists the outgoing link"
    );
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.find("links-sheet").is_none(), "Escape closes the sheet");
}

#[test]
fn links_sheet_and_close_fit_a_landscape_phone() {
    let (_vault, mut rt) = runtime_with_links((568.0, 320.0));
    assert!(rt.state.compact(), "568x320 is the phone shell");
    click(&mut rt, "phone-links");
    let sheet = rt.presented("links-sheet").expect("links sheet").0;
    assert!(sheet[1] >= -0.5, "sheet top is on screen: {sheet:?}");
    assert!(
        sheet[1] + sheet[3] <= 320.5,
        "sheet bottom is on screen: {sheet:?}"
    );
    let close = rt.presented("links-sheet-close").expect("sheet close").0;
    assert!(
        close[1] >= -0.5 && close[1] + close[3] <= 320.5,
        "Close is fully on screen: {close:?}"
    );
    let bar = rt.presented("phone-nav").expect("bottom bar").0;
    assert!(
        sheet[1] + sheet[3] <= bar[1] + 0.5,
        "the sheet stays above the bottom bar: {sheet:?} {bar:?}"
    );
}

#[test]
fn navigating_away_from_the_links_sheet_closes_it() {
    let (_vault, mut rt) = runtime_with_links((390.0, 780.0));
    click(&mut rt, "phone-links");
    assert!(rt.find("links-sheet").is_some(), "the sheet opens");
    let link = rt
        .elements()
        .into_iter()
        .find_map(|e| e.key.filter(|k| k.starts_with("rail-link-")))
        .expect("the outgoing link row");
    click(&mut rt, &link);
    assert!(
        !rt.state.links_sheet,
        "a link pick dismisses the sheet state"
    );
    assert!(rt.find("links-sheet").is_none(), "and the sheet is gone");

    click(&mut rt, "phone-links");
    assert!(rt.find("links-sheet").is_some(), "the sheet reopens");
    click(&mut rt, "phone-settings");
    assert!(!rt.state.links_sheet, "Settings dismisses the sheet state");
    assert!(rt.state.settings_open, "Settings is up");
}

#[test]
fn links_sheet_state_does_not_leak_past_its_surface() {
    let (_vault, mut rt) = runtime_with_links((390.0, 780.0));
    click(&mut rt, "phone-links");
    assert!(rt.state.links_sheet);
    rt.update(|s, _| s.selected = None);
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    assert!(!rt.state.links_sheet, "a vanished note clears the sheet");

    let (_vault, mut rt) = runtime((1180.0, 780.0));
    rt.update(|s, _| s.links_sheet = true);
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        !rt.state.links_sheet,
        "a desktop-width window does not keep the phone sheet armed"
    );
}

#[test]
fn lock_surfaces_fit_a_360dp_phone() {
    const BODY: &str = "# Secret\n\nTOP SECRET\n";
    let secret = muninn_core::lock(BODY, "correct horse", "Secret").expect("lock");
    let vault = TempVault::new(&[("Plain.md", "# Plain\n"), ("Secret.md", secret.as_str())]);
    let state = State::with_settings(
        vault.path().to_path_buf(),
        unique_dir("lock-state"),
        unique_dir("lock-config"),
        Settings::default(),
    );
    let mut rt = Runtime::new(state, view, (360.0, 780.0), Env::new(true, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    // A phone with the IME up: the card and every field/action must stay
    // inside the safe rect and above the software keyboard.
    rt.set_safe_area([24.0, 24.0, 16.0, 24.0]);
    rt.set_keyboard_inset(300.0);
    let plain = rt.state.vault.resolve("Plain").expect("Plain");
    rt.update(|s, _| s.begin_lock_note(plain));
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    let keyboard_top = 780.0 - 300.0;
    let card = rt.presented("lock-prompt").expect("lock prompt").0;
    assert!(
        card[0] >= 23.5 && card[0] + card[2] <= 360.0 - 24.0 + 0.5,
        "lock prompt is inside the safe left/right: {card:?}"
    );
    assert!(
        card[1] >= -1.0 && card[1] + card[3] <= keyboard_top + 0.5,
        "lock prompt is above the keyboard: {card:?}"
    );
    for key in [
        "lock-password-box",
        "lock-confirm-box",
        "lock-prompt-cancel",
        "lock-prompt-submit",
    ] {
        let field = rt
            .presented(key)
            .unwrap_or_else(|| panic!("missing {key}"))
            .0;
        assert!(
            field[0] >= 23.5
                && field[0] + field[2] <= 360.0 - 24.0 + 0.5
                && field[1] >= -1.0
                && field[1] + field[3] <= keyboard_top + 0.5,
            "{key} is inside the safe rect and above the keyboard: {field:?}"
        );
        assert!(
            field[2] >= 48.0 && field[3] >= 48.0,
            "{key} is thumb-sized on a phone: {field:?}"
        );
    }
    rt.update(|s, _| s.cancel_lock_prompt());
    let secret = rt.state.vault.resolve("Secret").expect("Secret");
    rt.update(|s, _| s.load_note(secret, false));
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    let card = rt
        .presented("locked-note-card")
        .expect("locked note card")
        .0;
    assert!(
        card[0] >= -1.0 && card[0] + card[2] <= 361.0,
        "locked note card is inside 360dp: {card:?}"
    );
    let unlock = rt
        .presented("locked-note-unlock")
        .expect("locked note unlock")
        .0;
    assert!(
        unlock[2] >= 48.0 && unlock[3] >= 48.0,
        "the unlock button is thumb-sized on a phone: {unlock:?}"
    );
}

#[test]
fn lock_prompt_keeps_its_desktop_targets() {
    let (_vault, mut rt) = runtime((1180.0, 780.0));
    let plain = rt.state.vault.resolve("Alpha").expect("Alpha");
    rt.update(|s, _| s.begin_lock_note(plain));
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    for key in ["lock-password-box", "lock-confirm-box"] {
        let field = rt
            .presented(key)
            .unwrap_or_else(|| panic!("missing {key}"))
            .0;
        assert!(
            (field[3] - 30.0).abs() < 0.5,
            "{key} stays 30 pt on desktop: {field:?}"
        );
    }
    for key in ["lock-prompt-cancel", "lock-prompt-submit"] {
        let button = rt
            .presented(key)
            .unwrap_or_else(|| panic!("missing {key}"))
            .0;
        assert!(
            (button[3] - 28.0).abs() < 0.5,
            "{key} stays 28 pt on desktop: {button:?}"
        );
    }
}

#[test]
fn keyboard_modes_still_work_on_a_phone_sized_window() {
    let (_vault, mut rt) = runtime((390.0, 780.0));
    key_and_settle(
        &mut rt,
        KeyEvent {
            key: Key::Command('3'),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        },
    );
    assert_eq!(rt.state.mode, Mode::Graph);
}

/// Issue #432: density changes content spacing only. Every choice keeps the
/// 48 pt phone floor, the safe area and the keyboard lift, and the desktop
/// shell at 1180 pt has the same frame in every density.
#[test]
fn every_density_keeps_phone_targets_and_insets_and_the_desktop_shell() {
    for density in Density::ALL {
        for size in [(320.0, 700.0), (360.0, 780.0), (568.0, 320.0)] {
            let (_vault, mut rt) = runtime_with_density(size, density);

            // The safe area and keyboard own the bottom bar before Settings
            // replaces the main column (the page has no phone nav of its own).
            rt.set_safe_area([12.0, 8.0, 16.0, 4.0]);
            rt.set_keyboard_inset(80.0);
            for _ in 0..30 {
                rt.frame(1.0 / 60.0);
            }
            let nav = rt.presented("phone-nav").expect("bottom bar").0;
            assert!(
                nav[1] + nav[3] <= size.1 - 80.0 + 1.0,
                "the bar ignores the IME at {size:?} {density:?}: {nav:?}"
            );
            rt.set_safe_area([0.0; 4]);
            rt.set_keyboard_inset(0.0);
            for _ in 0..10 {
                rt.frame(1.0 / 60.0);
            }

            click(&mut rt, "phone-settings");
            let (x, y) = rt
                .find("settings-tabs/segment2")
                .unwrap_or_else(|| panic!("Appearance tab at {size:?} {density:?}"));
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            for _ in 0..4 {
                rt.frame(1.0 / 60.0);
            }
            for key in [
                "settings-close",
                "settings-tabs/segment0",
                // #461: the Appearance controls join the 48 pt floor: the
                // inline Select trigger (24 pt in the kit) and the theme
                // segmented control (28 pt in the kit) both carry it on a
                // phone, beside the Density rows.
                "settings-language",
                "settings-theme/segment0",
                "settings-theme/segment1",
                "settings-theme/segment2",
                "settings-density/option0",
                "settings-density/option1",
                "settings-density/option2",
            ] {
                let rect = rt
                    .presented(key)
                    .unwrap_or_else(|| panic!("{key} at {size:?} {density:?}"))
                    .0;
                assert!(
                    rect[2] >= 47.5 && rect[3] >= 47.5,
                    "{key} lost its 48 pt target at {size:?} {density:?}: {rect:?}"
                );
            }
            for element in rt.elements() {
                if element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("settings-"))
                {
                    assert!(
                        element.rect[0] + element.rect[2] <= size.0 + 1.0,
                        "{:?} overflows at {size:?} {density:?}: {:?}",
                        element.key,
                        element.rect
                    );
                }
            }
        }
    }

    // The desktop frame is the reference; density scales content inside it,
    // never the sidebar or main column.
    let mut baseline = None;
    for density in Density::ALL {
        let (_vault, rt) = runtime_with_density((1180.0, 780.0), density);
        assert!(!rt.state.compact(), "1180 pt is not a phone width");
        assert!(rt.find("phone-nav").is_none(), "desktop keeps its chrome");
        assert!(rt.find("sidebar").is_some(), "desktop keeps its sidebar");
        let frame = (
            rt.presented("sidebar").expect("sidebar").0,
            rt.presented("main").expect("main column").0,
        );
        match baseline {
            None => baseline = Some(frame),
            Some(expected) => {
                assert_eq!(frame, expected, "the desktop shell moved under {density:?}")
            }
        }
    }
}

/// Issue #519: the phone Notes drawer rows themselves respond to density, not
/// only the header and horizontal insets. Compact is a single-line smaller
/// title, Comfortable keeps the two-line row, and Spacious grows both the row
/// height and the typography; every row keeps the 48 pt touch floor.
#[test]
fn density_changes_phone_notes_drawer_rows_and_keeps_48pt_targets() {
    let mut samples = Vec::new();
    for density in Density::ALL {
        let (_vault, mut rt) = runtime_with_density((390.0, 780.0), density);
        open_drawer(&mut rt);
        let alpha = rt.state.vault.resolve("Alpha").expect("Alpha note");
        let elements = rt.elements();

        let alpha_key = format!("note-row-{alpha}");
        let row_index = elements
            .iter()
            .position(|e| !e.exiting && e.key.as_deref() == Some(alpha_key.as_str()))
            .unwrap_or_else(|| panic!("missing Alpha note row under {density:?}"));
        let row = elements[row_index].rect;

        let mut rows: Vec<[f32; 4]> = elements
            .iter()
            .filter(|e| !e.exiting)
            .filter_map(|e| {
                e.key
                    .as_deref()?
                    .strip_prefix("note-row-")?
                    .parse::<usize>()
                    .ok()
                    .map(|_| e.rect)
            })
            .collect();
        rows.sort_by(|a, b| a[1].total_cmp(&b[1]));
        assert!(rows.len() >= 2, "need two rows to measure the gap");
        let row_gap = rows[1][1] - (rows[0][1] + rows[0][3]);
        for rect in &rows {
            assert!(
                rect[3] >= 47.5,
                "note row lost the 48 pt touch floor under {density:?}: {rect:?}"
            );
        }

        let texts = text_descendants(&elements, row_index);
        assert!(!texts.is_empty(), "note row has no title under {density:?}");
        let title = &texts[0];
        let title_size = title
            .text_style
            .as_ref()
            .unwrap_or_else(|| panic!("title style under {density:?}"))
            .size;
        let subtitle_size = texts.get(1).map(|e| {
            e.text_style
                .as_ref()
                .unwrap_or_else(|| panic!("subtitle style under {density:?}"))
                .size
        });
        samples.push((
            density,
            row[3],
            title_size,
            subtitle_size,
            texts.len(),
            row_gap,
        ));
    }

    let find = |density: Density| {
        samples
            .iter()
            .find(|sample| sample.0 == density)
            .unwrap_or_else(|| panic!("missing {density:?} sample"))
    };
    let compact = find(Density::Compact);
    let comfortable = find(Density::Comfortable);
    let spacious = find(Density::Spacious);

    assert_eq!(compact.4, 1, "Compact row is not single-line: {compact:?}");
    assert_eq!(
        comfortable.4, 2,
        "Comfortable row lost its subtitle: {comfortable:?}"
    );
    assert_eq!(
        spacious.4, 2,
        "Spacious row lost its subtitle: {spacious:?}"
    );
    assert_eq!(compact.3, None, "Compact kept the subtitle: {compact:?}");
    assert!(
        (compact.2 - 12.0).abs() <= 0.1,
        "Compact title size: {compact:?}"
    );
    assert!(
        (comfortable.2 - 13.0).abs() <= 0.1,
        "Comfortable title size: {comfortable:?}"
    );
    assert!(
        (spacious.2 - 14.0).abs() <= 0.1,
        "Spacious title size: {spacious:?}"
    );
    assert!(
        (comfortable.3.expect("Comfortable subtitle") - 11.0).abs() <= 0.1,
        "Comfortable subtitle size: {comfortable:?}"
    );
    assert!(
        (spacious.3.expect("Spacious subtitle") - 11.0).abs() <= 0.1,
        "Spacious subtitle size: {spacious:?}"
    );
    assert!(
        compact.2 < comfortable.2 && comfortable.2 < spacious.2,
        "title size did not grow across densities: {compact:?} {comfortable:?} {spacious:?}"
    );

    assert!(
        (compact.1 - 48.0).abs() <= 0.5,
        "Compact row height: {}",
        compact.1
    );
    assert!(
        (comfortable.1 - 48.0).abs() <= 0.5,
        "Comfortable row height: {}",
        comfortable.1
    );
    assert!(
        (spacious.1 - Density::Spacious.spacing(48.0)).abs() <= 0.5,
        "Spacious row height: {}",
        spacious.1
    );
    assert!(
        compact.1 < spacious.1 && comfortable.1 < spacious.1,
        "Spacious did not grow the row height: {} {} {}",
        compact.1,
        comfortable.1,
        spacious.1
    );

    for sample in &samples {
        assert!(
            (sample.5 - sample.0.spacing(2.0)).abs() <= 0.25,
            "row gap under {:?}: {}",
            sample.0,
            sample.5
        );
    }
    let pitch = |sample: &(Density, f32, f32, Option<f32>, usize, f32)| sample.1 + sample.5;
    assert!(
        pitch(compact) < pitch(comfortable) && pitch(comfortable) < pitch(spacious),
        "row pitch did not grow: {} {} {}",
        pitch(compact),
        pitch(comfortable),
        pitch(spacious)
    );
}

#[test]
fn palette_fits_the_safe_area_above_the_keyboard_on_phone_and_landscape() {
    for size in [(390.0, 780.0), (780.0, 360.0)] {
        let (_vault, mut rt) = runtime(size);
        rt.set_safe_area([24.0, 16.0, 24.0, 16.0]);
        rt.set_keyboard_inset(220.0);
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        rt.update(|s, _| s.open_palette());
        for _ in 0..12 {
            rt.frame(1.0 / 60.0);
        }

        let card = rt.presented("palette").expect("palette card").0;
        let safe_left = 16.0;
        let safe_right = size.0 - 16.0;
        let safe_top = 24.0;
        let keyboard_top = size.1 - 220.0;
        assert!(
            card[0] >= safe_left - 0.5 && card[0] + card[2] <= safe_right + 0.5,
            "palette stays inside the safe left/right at {size:?}: {card:?}"
        );
        assert!(
            card[1] >= safe_top - 0.5 && card[1] + card[3] <= keyboard_top + 0.5,
            "palette stays below the status bar and above the keyboard at {size:?}: {card:?}"
        );

        let search = rt.presented("palette-search").expect("search row").0;
        let input = rt.presented("palette-input").expect("search input").0;
        let scroll = rt.presented("palette-scroll").expect("results").0;
        let footer = rt.presented("palette-footer").map(|p| p.0);
        for (key, rect) in [
            ("palette-search", Some(search)),
            ("palette-input", Some(input)),
            ("palette-scroll", Some(scroll)),
            ("palette-footer", footer),
        ] {
            let Some(rect) = rect else { continue };
            assert!(
                rect[0] >= card[0] - 0.5
                    && rect[0] + rect[2] <= card[0] + card[2] + 0.5
                    && rect[1] >= card[1] - 0.5
                    && rect[1] + rect[3] <= card[1] + card[3] + 0.5,
                "{key} stays inside the palette card at {size:?}: {rect:?} in {card:?}"
            );
        }
        assert!(
            search[1] + search[3] <= scroll[1] + 0.5
                && footer.is_none_or(|f| scroll[1] + scroll[3] <= f[1] + 0.5),
            "search, results and footer keep their order at {size:?}: \
             search {search:?} scroll {scroll:?} footer {footer:?}"
        );
        if let Some(footer) = footer {
            assert!(
                footer[1] + footer[3] <= keyboard_top + 0.5,
                "the palette footer stays above the keyboard at {size:?}: {footer:?}"
            );
        }
        assert!(
            scroll[3] > 0.0,
            "the results viewport gets the remaining height at {size:?}: {scroll:?}"
        );

        let mut visible_rows = 0;
        for element in rt.elements() {
            if element.exiting
                || !element
                    .key
                    .as_deref()
                    .is_some_and(|key| key.starts_with("palette-item-"))
            {
                continue;
            }
            let visible = element.visible;
            if visible[2] <= 0.01 || visible[3] <= 0.01 {
                continue;
            }
            visible_rows += 1;
            assert!(
                visible[0] >= card[0] - 0.5
                    && visible[0] + visible[2] <= card[0] + card[2] + 0.5
                    && visible[1] >= card[1] - 0.5
                    && visible[1] + visible[3] <= card[1] + card[3] + 0.5,
                "a result row draws outside the palette card at {size:?}: \
                 visible {visible:?} in {card:?}"
            );
        }
        assert!(
            visible_rows > 0,
            "the palette still shows a result row at {size:?}"
        );
    }
}

#[test]
fn palette_keeps_its_desktop_centering_and_outside_dismissal() {
    let (_vault, mut rt) = runtime((1180.0, 780.0));
    rt.update(|s, _| s.open_palette());
    for _ in 0..40 {
        rt.frame(1.0 / 60.0);
    }
    let card = rt.presented("palette").expect("palette card").0;
    assert!(
        (card[2] - 560.0).abs() <= 0.5,
        "desktop palette keeps its 560 pt max width: {card:?}"
    );
    assert!(
        ((card[0] + card[2] / 2.0) - 590.0).abs() <= 0.5
            && ((card[1] + card[3] / 2.0) - 390.0).abs() <= 1.0,
        "desktop palette stays centered in the window: {card:?}"
    );
    assert!(
        card[1] >= -0.5
            && card[1] + card[3] <= 780.5
            && card[0] >= -0.5
            && card[0] + card[2] <= 1180.5,
        "desktop palette stays inside the window: {card:?}"
    );

    // A press on the full-window scrim outside the card still dismisses it.
    rt.pointer_down(8.0, 8.0);
    rt.pointer_up(8.0, 8.0);
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    assert!(
        !rt.state.palette_open(),
        "an outside press closes the palette"
    );
}

#[test]
fn page_gutters_share_the_desktop_and_compact_scale() {
    let rect = |rt: &Runtime<State>, key: &str| {
        rt.presented(key)
            .unwrap_or_else(|| panic!("missing {key}"))
            .0
    };
    let assert_gutter = |rt: &Runtime<State>, parent: &str, child: &str, want: f32, page: &str| {
        let p = rect(rt, parent);
        let c = rect(rt, child);
        let got = c[0] - p[0];
        assert!(
            (got - want).abs() <= 0.75,
            "{page} gutter: {child} at {got} from {parent}, want {want}"
        );
    };
    let settle = |rt: &mut Runtime<State>| {
        for _ in 0..6 {
            rt.frame(1.0 / 60.0);
        }
    };
    for (size, want) in [((1180.0, 780.0), 28.0), ((390.0, 780.0), 12.0)] {
        let compact = size.0 < 600.0;
        let (_vault, mut rt) = runtime(size);
        rt.update(|s, _| s.open_settings());
        settle(&mut rt);
        assert_gutter(
            &rt,
            "settings-panel",
            "settings-tab-vaults",
            want,
            "settings body",
        );
        assert_gutter(
            &rt,
            "settings-panel",
            "settings-title",
            want,
            "settings header",
        );

        let (_vault, mut rt) = runtime(size);
        rt.update(|s, _| s.open_help());
        settle(&mut rt);
        assert_gutter(
            &rt,
            "help-panel",
            "help-section-navigation",
            want,
            "help body",
        );

        let (_vault, mut rt) = runtime(size);
        rt.update(|s, _| s.open_vault_index());
        settle(&mut rt);
        assert_gutter(
            &rt,
            "vault-index-panel",
            "vault-index-subtitle",
            want,
            "vault index body",
        );

        let (_vault, mut rt) = runtime(size);
        rt.update(|s, _| s.set_mode(Mode::Board));
        settle(&mut rt);
        assert_gutter(&rt, "board-page", "board-picker", want, "board header");

        let (_vault, mut rt) = runtime(size);
        rt.update(|s, _| s.set_mode(Mode::Kanban));
        settle(&mut rt);
        assert_gutter(&rt, "kanban-page", "kanban-title", want, "kanban header");
        let elements = rt.elements();
        let body_index = elements
            .iter()
            .position(|e| e.key.as_deref() == Some("kanban-body") && !e.exiting)
            .expect("kanban body");
        let body = elements[body_index].rect;
        let child = elements
            .iter()
            .find(|e| {
                e.parent == Some(body_index) && !e.exiting && e.rect[2] > 0.0 && e.rect[3] > 0.0
            })
            .expect("kanban body child");
        assert!(
            (child.rect[0] - body[0] - want).abs() <= 0.75,
            "kanban body gutter: {:?} vs {want}",
            child.rect
        );

        if compact {
            let (_vault, mut rt) = runtime(size);
            rt.update(|s, _| s.set_mode(Mode::Graph));
            settle(&mut rt);
            assert_gutter(&rt, "graph-canvas", "scope-global", want, "graph chrome");
        }
    }
}

//! Kanban slice 15: list and table views.
//!
//! The file's `kanban-plugin` value picks the view, `basic` and unknown values
//! stay the board, the header's switcher shows any of the three without
//! writing, and both views draw the same parsed cards and lanes as the board.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::KanbanView;
use muninn_core::testing::TempVault;
use muninn_ui::{Density, Mode, Settings, State, on_key, poll, view};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-kanban-views-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    muninn_core::testing::remove_on_thread_exit(&dir);
    dir
}

/// A board with cards that exercise text, a link, a date, a tag, a checklist,
/// an empty lane and a long multibyte line.
fn board(value: &str) -> String {
    let long = format!("{} end", "漢字 😀 long line ".repeat(40));
    format!(
        "---\n\nkanban-plugin: {value}\n\n---\n\n\
         ## To do\n\n\
         - [ ] Write [[Roadmap]] #release @{{2026-11-11}}\n  with a second line\n\
         - [ ] {long}\n\n\
         ## Empty\n\n\n\
         ## Done\n\n\
         **Complete**\n\
         - [x] Ship it\n  - [x] one\n  - [ ] two\n"
    )
}

fn views_vault() -> TempVault {
    let board_md = board("board");
    let list_md = board("list");
    let table_md = board("table");
    let basic_md = board("basic");
    let odd_md = board("something-newer");
    TempVault::new(&[
        ("Agenda.md", "# Agenda\n\nA plain note.\n"),
        ("Roadmap.md", "# Roadmap\n\nPlans.\n"),
        ("Board.md", board_md.as_str()),
        ("List.md", list_md.as_str()),
        ("Table.md", table_md.as_str()),
        ("Basic.md", basic_md.as_str()),
        ("Odd.md", odd_md.as_str()),
        (
            "Collapsed.md",
            "---\n\nkanban-plugin: list\n\n---\n\n\
             ## To do\n\n- [ ] one\n\n\
             ## Done\n\n- [x] old\n\n\
             %% kanban:settings\n```\n\
             {\"kanban-plugin\":\"list\",\"list-collapse\":[false,true]}\n\
             ```\n%%\n",
        ),
        ("Empty.md", "---\n\nkanban-plugin: list\n\n---\n\n"),
        (
            "TwoEmpty.md",
            "---\n\nkanban-plugin: table\n\n---\n\n## First\n\n## Second\n",
        ),
    ])
}

fn state_at(root: &Path, config: &Path, state_home: &Path) -> State {
    State::with_settings(
        root.to_path_buf(),
        state_home.to_path_buf(),
        config.to_path_buf(),
        Settings::load_from(config),
    )
}

fn runtime(state: State, width: f32) -> Runtime<State> {
    let mut rt = Runtime::new(state, view, (width, 780.0), Env::new(true, 2.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt
}

fn fresh(tmp: &TempVault, width: f32) -> (Runtime<State>, PathBuf, PathBuf) {
    let config = unique_dir("config");
    let state_home = unique_dir("state");
    let rt = runtime(state_at(tmp.path(), &config, &state_home), width);
    (rt, config, state_home)
}

fn fresh_density(tmp: &TempVault, width: f32, density: Density) -> Runtime<State> {
    let config = unique_dir("config");
    let state_home = unique_dir("state");
    let mut settings = Settings::load_from(&config);
    settings.density = density;
    let state = State::with_settings(tmp.path().to_path_buf(), state_home, config, settings);
    runtime(state, width)
}

fn assert_close(actual: f32, expected: f32, what: &str) {
    assert!(
        (actual - expected).abs() <= 0.75,
        "{what}: got {actual}, want {expected}"
    );
}

/// A keyed element's laid-out rect, as Rune presented it.
fn rect(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    rt.presented(key)
        .unwrap_or_else(|| panic!("missing {key}"))
        .0
}

fn frame(rt: &mut Runtime<State>) {
    rt.frame(1.0 / 60.0);
}

/// Enter transitions settle before a press is placed on the card text; the
/// other kanban tests do the same.
fn settle(rt: &mut Runtime<State>) {
    for _ in 0..30 {
        frame(rt);
    }
}

fn command(c: char) -> KeyEvent {
    KeyEvent {
        key: Key::Command(c),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    }
}

fn plain(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        mods: Mods::default(),
    }
}

fn press(rt: &mut Runtime<State>, key: Key) {
    rt.key(plain(key));
    frame(rt);
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
}

/// Select `title` in Write, then ⌘5.
fn show(rt: &mut Runtime<State>, title: &str) {
    let id = rt.state.vault.resolve(title).expect(title);
    rt.state.open_from_list(id);
    rt.key(command('5'));
    frame(rt);
}

/// [`show`], then force `view`: a board keeps the session's switcher choice
/// while it stays open, so a second look at the same note needs this.
fn show_view(rt: &mut Runtime<State>, title: &str, view: KanbanView) {
    show(rt, title);
    rt.update(|s, _| s.set_kanban_view(view));
    settle(rt);
}

fn has(rt: &Runtime<State>, key: &str) -> bool {
    rt.find(key).is_some()
}

fn text_of(rt: &Runtime<State>, key: &str) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .and_then(|e| e.text)
}

fn page_text(rt: &Runtime<State>) -> String {
    rt.elements()
        .into_iter()
        .filter_map(|e| e.text)
        .collect::<Vec<_>>()
        .join("\n")
}

fn label_of(rt: &Runtime<State>, key: &str) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .and_then(|e| e.label)
}

/// The row labels of one view's cards: the list's `listitem` rows and the
/// table's `row` rows.
fn card_rows(rt: &Runtime<State>, prefix: &str, role: &str) -> Vec<String> {
    let mut rows: Vec<String> = rt
        .elements()
        .into_iter()
        .filter(|e| {
            e.role == role
                && e.key.as_deref() != Some("kanban-table-head")
                && e.key.as_deref().is_some_and(|key| key.starts_with(prefix))
        })
        .filter_map(|e| e.label)
        .collect();
    rows.sort();
    rows
}

/// Every `.md` file's bytes, by name.
fn snapshot(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<_> = fs::read_dir(root)
        .expect("vault")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, fs::read(&path).expect("bytes"))
        })
        .collect();
    files.sort();
    files
}

#[test]
fn the_files_plugin_value_picks_the_view() {
    let tmp = views_vault();
    let (mut rt, _, _) = fresh(&tmp, 1180.0);

    show(&mut rt, "List");
    assert!(has(&rt, "kanban-list"), "list opens as a list");
    assert!(has(&rt, "kanban-list-scroll"));
    assert!(!has(&rt, "kanban-scroll"), "not the board");
    assert!(!has(&rt, "kanban-table-scroll"), "not the table");

    show(&mut rt, "Table");
    assert!(has(&rt, "kanban-table"));
    assert!(has(&rt, "kanban-table-scroll"));
    assert!(!has(&rt, "kanban-scroll"));

    // `basic` and a value with no rule keep slice 1's F-1 decision: the board.
    for title in ["Basic", "Odd"] {
        show(&mut rt, title);
        assert!(has(&rt, "kanban-scroll"), "{title} is the board");
        assert!(!has(&rt, "kanban-list"));
        assert!(!has(&rt, "kanban-table"));
    }
}

#[test]
fn list_and_table_show_the_same_lanes_and_cards() {
    let tmp = views_vault();
    let (mut rt, _, _) = fresh(&tmp, 1180.0);

    show(&mut rt, "List");
    assert_eq!(
        text_of(&rt, "kanban-list-lane-0-title").as_deref(),
        Some("To do")
    );
    assert_eq!(
        text_of(&rt, "kanban-list-lane-1-title").as_deref(),
        Some("Empty")
    );
    assert_eq!(
        text_of(&rt, "kanban-list-lane-2-title").as_deref(),
        Some("Done")
    );
    assert_eq!(
        text_of(&rt, "kanban-list-lane-0-count").as_deref(),
        Some("2")
    );
    assert_eq!(
        text_of(&rt, "kanban-list-lane-1-count").as_deref(),
        Some("0")
    );
    assert_eq!(
        text_of(&rt, "kanban-list-lane-1-empty").as_deref(),
        Some("No cards")
    );
    assert!(has(&rt, "kanban-list-lane-2-complete"), "a done lane");
    let list = page_text(&rt);
    for needle in [
        "Write",
        "with a second line",
        "Ship it",
        "漢字 😀 long line",
    ] {
        assert!(list.contains(needle), "list shows {needle:?}: {list}");
    }

    show(&mut rt, "Table");
    assert_eq!(
        text_of(&rt, "kanban-table-0-0-lane").as_deref(),
        Some("To do")
    );
    assert_eq!(
        text_of(&rt, "kanban-table-2-0-lane").as_deref(),
        Some("Done")
    );
    assert_eq!(
        text_of(&rt, "kanban-table-0-0-date").as_deref(),
        Some("2026-11-11")
    );
    assert!(
        has(&rt, "kanban-table-0-0-tag-0"),
        "the Tags column draws the same chips as the board"
    );
    assert_eq!(
        label_of(&rt, "kanban-table-0-0-tag-0").as_deref(),
        Some("Filter by #release")
    );
    assert_eq!(
        text_of(&rt, "kanban-table-2-0-progress").as_deref(),
        Some("1/2"),
        "the checklist's done/total"
    );
    assert_eq!(
        text_of(&rt, "kanban-table-lane-1-title").as_deref(),
        Some("Empty")
    );
    assert_eq!(
        text_of(&rt, "kanban-table-lane-1-empty").as_deref(),
        Some("No cards")
    );
    let flattened = text_of(&rt, "kanban-table-0-0-text").expect("card text");
    assert!(
        flattened.contains("with a second line"),
        "a multi-line card keeps both lines on one row: {flattened:?}"
    );
    assert!(!flattened.contains('\n'), "the row is one line");
    let long = text_of(&rt, "kanban-table-0-1-text").expect("long card");
    assert!(long.contains("漢字 😀"), "multibyte text is intact");
    assert!(!long.contains('\n'));
    // The table's header names every column.
    for (key, label) in [
        ("kanban-table-head-lane", "Lane"),
        ("kanban-table-head-card", "Card"),
        ("kanban-table-head-date", "Date"),
        ("kanban-table-head-tags", "Tags"),
        ("kanban-table-head-progress", "Progress"),
    ] {
        assert_eq!(text_of(&rt, key).as_deref(), Some(label), "{key}");
    }
}

#[test]
fn switching_views_keeps_every_byte_and_the_boards_cards() {
    let tmp = views_vault();
    let before = snapshot(tmp.path());
    let (mut rt, _, _) = fresh(&tmp, 1180.0);
    show(&mut rt, "Board");
    assert!(has(&rt, "kanban-scroll"));
    settle(&mut rt);

    click(&mut rt, "kanban-view-list");
    frame(&mut rt);
    assert!(has(&rt, "kanban-list"));
    assert!(page_text(&rt).contains("Write"), "the same cards");

    click(&mut rt, "kanban-view-table");
    frame(&mut rt);
    assert!(has(&rt, "kanban-table"));
    assert!(page_text(&rt).contains("Write"));

    click(&mut rt, "kanban-view-board");
    frame(&mut rt);
    assert!(has(&rt, "kanban-scroll"));
    assert!(has(&rt, "kanban-lane-0-title"), "the board is back");

    assert_eq!(
        rt.state.kanban_view(),
        muninn_core::KanbanView::Board,
        "the switcher shows the board"
    );
    assert!(
        !rt.state.kanban.as_ref().unwrap().dirty(),
        "switching views is not an edit"
    );
    // The other header controls are still there.
    for key in [
        "kanban-open-markdown",
        "kanban-archive",
        "kanban-filter-toggle",
    ] {
        assert!(has(&rt, key), "{key}");
    }
    drop(rt);
    assert_eq!(snapshot(tmp.path()), before, "no file changed");
}

#[test]
fn a_collapsed_lane_keeps_its_header_and_hides_its_cards() {
    let tmp = views_vault();
    let (mut rt, _, _) = fresh(&tmp, 1180.0);
    show(&mut rt, "Collapsed");
    assert!(has(&rt, "kanban-list-lane-1-title"));
    assert_eq!(
        text_of(&rt, "kanban-list-lane-1-collapsed").as_deref(),
        Some("Collapsed · 1 cards")
    );
    assert!(
        !has(&rt, "kanban-card-1-0"),
        "a collapsed lane's cards are hidden"
    );
    assert!(has(&rt, "kanban-card-0-0"), "the open lane still shows");

    click(&mut rt, "kanban-view-table");
    frame(&mut rt);
    assert!(has(&rt, "kanban-table-lane-1"));
    assert!(!has(&rt, "kanban-table-1-0"));
    assert!(
        text_of(&rt, "kanban-table-lane-1-note").is_some_and(|note| note.contains("Collapsed")),
        "the table says the lane is collapsed"
    );
}

#[test]
fn a_table_row_selects_its_card_and_its_link_opens_the_note() {
    let tmp = views_vault();
    let (mut rt, _, _) = fresh(&tmp, 1180.0);
    show(&mut rt, "Table");
    settle(&mut rt);
    click(&mut rt, "kanban-table-0-0");
    frame(&mut rt);
    assert_eq!(rt.state.kanban_selected, Some((0, 0)));
    assert_eq!(rt.state.mode, Mode::Kanban, "selecting stays on the table");

    click(&mut rt, "kanban-table-0-0-open");
    frame(&mut rt);
    assert_eq!(
        rt.state.selected_path,
        Some(tmp.path().join("Roadmap.md")),
        "the row's link opens the note"
    );
    assert_ne!(rt.state.mode, Mode::Kanban);
}

#[test]
fn the_checkbox_still_toggles_done_from_the_table() {
    let tmp = views_vault();
    let before = snapshot(tmp.path());
    let (mut rt, _, _) = fresh(&tmp, 1180.0);
    show(&mut rt, "Table");
    settle(&mut rt);
    click(&mut rt, "kanban-card-0-0-mark");
    frame(&mut rt);
    let board = rt.state.kanban.as_ref().unwrap().board.as_ref().unwrap();
    assert!(board.lanes()[0].cards()[0].is_done());
    assert!(rt.state.kanban.as_ref().unwrap().dirty());
    assert_eq!(snapshot(tmp.path()), before, "nothing is written yet");
}

#[test]
fn an_empty_board_says_so_in_both_views() {
    let tmp = views_vault();
    let (mut rt, _, _) = fresh(&tmp, 1180.0);
    show(&mut rt, "Empty");
    assert_eq!(
        text_of(&rt, "kanban-list-empty-text").as_deref(),
        Some("No lanes on this board")
    );
    click(&mut rt, "kanban-view-table");
    frame(&mut rt);
    assert_eq!(
        text_of(&rt, "kanban-table-empty-text").as_deref(),
        Some("No lanes on this board")
    );
}

#[test]
fn another_board_opens_in_its_own_view_and_the_switcher_is_not_saved() {
    let tmp = views_vault();
    let (mut rt, config, state_home) = fresh(&tmp, 1180.0);
    show(&mut rt, "Board");
    click(&mut rt, "kanban-view-list");
    frame(&mut rt);
    assert!(has(&rt, "kanban-list"));

    // Another kanban opens in its file's view, not the one just picked.
    show(&mut rt, "Table");
    assert!(has(&rt, "kanban-table"));
    show(&mut rt, "Board");
    assert!(has(&rt, "kanban-scroll"));

    // A restart forgets the switch too: Board.md is a board.
    drop(rt);
    let rt = runtime(state_at(tmp.path(), &config, &state_home), 1180.0);
    assert_eq!(rt.state.mode, Mode::Kanban);
    assert!(has(&rt, "kanban-scroll"));
    assert!(!has(&rt, "kanban-list"));
}

/// Open a card's menu in the current view, then pick `action`.
fn card_menu(rt: &mut Runtime<State>, row: &str, action: &str) {
    let (x, y) = rt.find(row).unwrap_or_else(|| panic!("missing {row}"));
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    frame(rt);
    assert!(has(rt, action), "the card menu opens from {row}");
    // Let the menu's insertion settle before pressing an item.
    for _ in 0..20 {
        frame(rt);
    }
    click(rt, action);
    frame(rt);
}

/// Open a lane's menu in the list, then pick `action`.
fn lane_menu(rt: &mut Runtime<State>, lane: usize, action: &str) {
    click(rt, &format!("kanban-list-lane-{lane}-menu"));
    frame(rt);
    for _ in 0..20 {
        frame(rt);
    }
    click(rt, action);
    frame(rt);
}

#[test]
fn a_list_card_menu_starts_editors_on_the_board() {
    let tmp = views_vault();
    let (mut rt, _, _) = fresh(&tmp, 1180.0);
    show(&mut rt, "List");
    settle(&mut rt);
    click(&mut rt, "kanban-card-0-0");
    frame(&mut rt);
    assert_eq!(rt.state.kanban_selected, Some((0, 0)));

    // Edit: the board is drawn, with its editor, instead of a hidden focus
    // owner in the list.
    card_menu(&mut rt, "kanban-card-0-0-menu", "menu-edit");
    assert_eq!(rt.state.kanban_view(), KanbanView::Board);
    assert!(has(&rt, "kanban-scroll"));
    assert!(has(&rt, "kanban-card-editor"), "the editor is drawn");
    assert!(!has(&rt, "kanban-list"));

    // Esc closes the field, and the page's arrows still move the selection.
    press(&mut rt, Key::Escape);
    assert!(!has(&rt, "kanban-card-editor"));
    assert_eq!(rt.state.kanban_selected, Some((0, 0)));
    press(&mut rt, Key::Down);
    assert_eq!(
        rt.state.kanban_selected,
        Some((0, 1)),
        "the board has the keyboard again"
    );
}

#[test]
fn a_list_lane_menu_starts_its_editors_on_the_board() {
    let tmp = views_vault();
    let (mut rt, _, _) = fresh(&tmp, 1180.0);

    // Add card.
    show_view(&mut rt, "List", KanbanView::List);
    lane_menu(&mut rt, 0, "menu-add_card");
    assert_eq!(rt.state.kanban_view(), KanbanView::Board);
    assert!(has(&rt, "kanban-card-editor"));
    press(&mut rt, Key::Escape);

    // Insert lane before.
    show_view(&mut rt, "List", KanbanView::List);
    lane_menu(&mut rt, 0, "menu-insert_lane_before");
    assert_eq!(rt.state.kanban_view(), KanbanView::Board);
    assert!(has(&rt, "kanban-lane-field"));
    press(&mut rt, Key::Escape);

    // Rename lane.
    show_view(&mut rt, "List", KanbanView::List);
    lane_menu(&mut rt, 0, "menu-rename_lane");
    assert_eq!(rt.state.kanban_view(), KanbanView::Board);
    assert!(has(&rt, "kanban-lane-field"));
    press(&mut rt, Key::Escape);

    // Card limit….
    show_view(&mut rt, "List", KanbanView::List);
    lane_menu(&mut rt, 0, "menu-lane_limit");
    assert_eq!(rt.state.kanban_view(), KanbanView::Board);
    assert!(has(&rt, "kanban-lane-field"));
}

#[test]
fn a_list_card_menu_add_date_switches_to_the_board_picker() {
    let tmp = views_vault();
    let (mut rt, _, _) = fresh(&tmp, 1180.0);
    show(&mut rt, "List");
    settle(&mut rt);
    card_menu(&mut rt, "kanban-card-0-0-menu", "menu-add_date");
    assert_eq!(rt.state.kanban_view(), KanbanView::Board);
    assert!(has(&rt, "kanban-picker"), "the picker is drawn");
    assert!(has(&rt, "kanban-scroll"));
}

#[test]
fn a_table_card_right_click_edits_on_the_board() {
    let tmp = views_vault();
    let (mut rt, _, _) = fresh(&tmp, 1180.0);
    show(&mut rt, "Table");
    settle(&mut rt);
    card_menu(&mut rt, "kanban-table-0-0", "menu-edit");
    assert_eq!(rt.state.kanban_view(), KanbanView::Board);
    assert!(has(&rt, "kanban-card-editor"));
    assert!(has(&rt, "kanban-scroll"));
}

#[test]
fn switching_views_with_an_open_changed_editor_commits_it_and_writes_nothing() {
    let tmp = views_vault();
    let before = snapshot(tmp.path());
    let (mut rt, _, _) = fresh(&tmp, 1180.0);
    show(&mut rt, "Board");
    settle(&mut rt);
    card_menu(&mut rt, "kanban-card-0-0-menu", "menu-edit");
    assert!(has(&rt, "kanban-card-editor"));
    rt.state.kanban_card_field.replace_text("Edited in place");
    rt.state.kanban_card_field.set_caret(15);
    frame(&mut rt);

    click(&mut rt, "kanban-view-list");
    frame(&mut rt);
    assert!(has(&rt, "kanban-list"));
    assert!(!has(&rt, "kanban-card-editor"), "the editor closed");
    assert!(
        rt.state.kanban.as_ref().unwrap().dirty(),
        "the edit is kept"
    );
    let board = rt.state.kanban.as_ref().unwrap().board.as_ref().unwrap();
    assert_eq!(board.lanes()[0].cards()[0].text(), "Edited in place");
    assert!(
        page_text(&rt).contains("Edited in place"),
        "the list shows it"
    );
    drop(rt);
    assert_eq!(snapshot(tmp.path()), before, "no file is written");
}

#[test]
fn find_marks_every_match_in_the_list_and_the_table() {
    let tmp = views_vault();
    let (mut rt, _, _) = fresh(&tmp, 1180.0);
    show(&mut rt, "List");
    rt.key(command('f'));
    frame(&mut rt);
    rt.update(|s, _| {
        let find = s.kanban_find.as_mut().expect("Board Find");
        find.field.replace_text("line");
        find.field.set_caret(4);
        find.field.focused = true;
    });
    frame(&mut rt);
    assert_eq!(
        rt.state.kanban_find.as_ref().map(|f| f.matches.len()),
        Some(41),
        "every occurrence matches (both cards hold the query)"
    );
    assert_eq!(rt.state.kanban_find_mark(0, 0), (true, true));
    assert_eq!(
        rt.state.kanban_find_mark(0, 1),
        (true, false),
        "the other match is marked too"
    );
    assert!(has(&rt, "kanban-find-bar"));

    click(&mut rt, "kanban-view-table");
    frame(&mut rt);
    assert!(has(&rt, "kanban-table"));
    assert_eq!(rt.state.kanban_find_mark(0, 0), (true, true));
    assert_eq!(rt.state.kanban_find_mark(0, 1), (true, false));
    assert!(has(&rt, "kanban-find-bar"), "Find stays open across views");
}

#[test]
fn filters_and_tag_chips_work_in_the_list_and_the_table() {
    let tmp = views_vault();
    let before = snapshot(tmp.path());
    let (mut rt, _, _) = fresh(&tmp, 1180.0);

    // List: the text filter hides the other lane's card.
    show(&mut rt, "List");
    rt.update(|s, _| s.kanban_filter.text.replace_text("Ship"));
    frame(&mut rt);
    assert!(has(&rt, "kanban-filter-summary"));
    assert!(!has(&rt, "kanban-card-0-0"), "the filtered card is hidden");
    assert!(has(&rt, "kanban-card-2-0"), "the matching card stays");
    assert_eq!(
        text_of(&rt, "kanban-list-lane-0-empty").as_deref(),
        Some("No matching cards")
    );

    // Table: a tag chip sets the tag filter, as on the board.
    rt.state.clear_kanban_filter();
    show(&mut rt, "Table");
    settle(&mut rt);
    click(&mut rt, "kanban-table-0-0-tag-0");
    frame(&mut rt);
    assert_eq!(rt.state.kanban_filter.tag_text(), Some("release"));
    assert!(has(&rt, "kanban-table-0-0"));
    assert!(
        !has(&rt, "kanban-table-2-0"),
        "the chip filters other cards"
    );
    drop(rt);
    assert_eq!(snapshot(tmp.path()), before, "filtering writes nothing");
}

#[test]
fn two_empty_lanes_get_their_own_table_keys() {
    let tmp = views_vault();
    let (mut rt, _, _) = fresh(&tmp, 1180.0);
    show(&mut rt, "TwoEmpty");
    assert!(has(&rt, "kanban-table"));
    assert_eq!(
        text_of(&rt, "kanban-table-lane-0-empty").as_deref(),
        Some("No cards")
    );
    assert_eq!(
        text_of(&rt, "kanban-table-lane-1-empty").as_deref(),
        Some("No cards")
    );
    let keys: Vec<String> = rt
        .elements()
        .into_iter()
        .filter_map(|e| e.key)
        .filter(|key| key.starts_with("kanban-table-lane-"))
        .collect();
    let mut unique = keys.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(keys.len(), unique.len(), "every key is unique: {keys:?}");
}

#[test]
fn the_list_and_table_draw_the_same_card_rows() {
    let tmp = views_vault();
    let (mut rt, _, _) = fresh(&tmp, 1180.0);
    show(&mut rt, "List");
    let list = card_rows(&rt, "kanban-card-", "listitem");
    assert!(!list.is_empty(), "the list draws card rows");

    click(&mut rt, "kanban-view-table");
    frame(&mut rt);
    let table = card_rows(&rt, "kanban-table-", "row");
    // The list shows a card's first line in its label; the table flattens a
    // multi-line card, so compare the first line of the card part.
    let first_line = |label: &str| {
        label
            .split_once(": ")
            .map_or(label, |(_, card)| card)
            .split(" · ")
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let list: Vec<String> = list.iter().map(|label| first_line(label)).collect();
    let table: Vec<String> = table.iter().map(|label| first_line(label)).collect();
    assert_eq!(table, list, "the same cards in the same order");
}

/// Issue #386: the table is a horizontal viewport whose rows name their own
/// width. At a phone's 320–390 dp that width used to stay 1080, so the Card
/// column began at x≈168 and ran past the right edge. Compact now sizes the
/// table to the body and keeps only the columns a scanner needs — Card and
/// Date — so the card and its text are wholly inside the window.
#[test]
fn the_table_keeps_the_card_and_its_text_inside_a_phone() {
    for width in [320.0, 360.0, 390.0] {
        let tmp = views_vault();
        let (mut rt, _, _) = fresh(&tmp, width);
        show(&mut rt, "Table");
        settle(&mut rt);

        let table = rect(&rt, "kanban-table");
        assert!(
            (table[2] - (width - 24.0)).abs() < 1.0,
            "the table fills the padded body at {width}: {table:?}"
        );
        // The compact columns are Card and Date, in that order.
        assert!(has(&rt, "kanban-table-head-card"), "card header at {width}");
        let card_head = rect(&rt, "kanban-table-head-card");
        let date_head = rect(&rt, "kanban-table-head-date");
        assert!(
            card_head[0] < date_head[0],
            "Card comes before Date at {width}: {card_head:?} {date_head:?}"
        );
        for key in [
            "kanban-table-head-lane",
            "kanban-table-head-tags",
            "kanban-table-head-progress",
        ] {
            assert!(!has(&rt, key), "{key} is dropped at {width}");
        }
        for key in [
            "kanban-table-0-0-lane",
            "kanban-table-0-0-tags",
            "kanban-table-0-0-progress",
        ] {
            assert!(!has(&rt, key), "{key} is dropped at {width}");
        }
        assert!(has(&rt, "kanban-table-0-0-date"), "date stays at {width}");

        let card = rect(&rt, "kanban-table-0-0");
        assert!(
            card[0] >= 0.0 && card[0] + card[2] <= width + 0.5,
            "the card row is inside the {width} dp window: {card:?}"
        );
        let text = rect(&rt, "kanban-table-0-0-text");
        assert!(
            text[0] >= 0.0 && text[0] + text[2] <= width + 0.5,
            "the card text is inside the {width} dp window: {text:?}"
        );
        assert!(
            text[2] >= 60.0,
            "the card text keeps a readable width at {width}: {text:?}"
        );
        let date = rect(&rt, "kanban-table-0-0-date");
        assert!(
            date[0] + date[2] <= width + 0.5,
            "the date is inside the {width} dp window: {date:?}"
        );
        assert!(
            text_of(&rt, "kanban-table-0-0-text").is_some_and(|text| text.contains("Write")),
            "the card still draws its text at {width}"
        );
    }
}

/// The phone branch must not leak into the desktop and tablet tables: 840 and
/// 1180 keep the original five columns at the original widths.
#[test]
fn the_desktop_table_columns_are_unchanged_at_840_and_1180() {
    for width in [840.0, 1180.0] {
        let tmp = views_vault();
        let (mut rt, _, _) = fresh(&tmp, width);
        show(&mut rt, "Table");
        settle(&mut rt);

        let table = rect(&rt, "kanban-table");
        assert!(
            (table[2] - 1080.0).abs() < 0.5,
            "the desktop table keeps TABLE_W at {width}: {table:?}"
        );
        for (key, column) in [
            ("kanban-table-head-lane", 150.0),
            ("kanban-table-head-date", 150.0),
            ("kanban-table-head-tags", 180.0),
            ("kanban-table-head-progress", 76.0),
        ] {
            let cell = rect(&rt, key);
            assert!(
                (cell[2] - column).abs() < 0.5,
                "{key} keeps its {column} pt width at {width}: {cell:?}"
            );
        }
        assert!(has(&rt, "kanban-table-0-0-lane"), "lane at {width}");
        assert!(has(&rt, "kanban-table-0-0-date"), "date at {width}");
        assert!(has(&rt, "kanban-table-0-0-tag-0"), "tags at {width}");
        assert!(has(&rt, "kanban-table-0-0-progress"), "progress at {width}");
        // Same content origin inside the table at both widths: only the empty
        // right side of the viewport differs, so the cards have not shifted.
        let offset = rect(&rt, "kanban-table-head-card")[0] - table[0];
        assert!(
            (offset - 168.0).abs() < 1.0,
            "the card column keeps its offset from the table at {width}: {offset}"
        );
    }
}

#[test]
fn density_scales_list_spacing_and_keeps_checkbox_targets() {
    let tmp = views_vault();
    for width in [1180.0, 390.0] {
        let phone = width < 500.0;
        let mut fixed = Vec::new();
        for density in [Density::Compact, Density::Comfortable, Density::Spacious] {
            let mut rt = fresh_density(&tmp, width, density);
            show(&mut rt, "List");
            settle(&mut rt);

            let lane0 = rect(&rt, "kanban-list-lane-0");
            let lane1 = rect(&rt, "kanban-list-lane-1");
            let card0 = rect(&rt, "kanban-card-0-0");
            let card1 = rect(&rt, "kanban-card-0-1");
            let mark = rect(&rt, "kanban-card-0-0-mark");

            assert_close(
                lane1[1] - (lane0[1] + lane0[3]),
                density.spacing(14.0),
                &format!("{density:?} list lane gap at {width}"),
            );
            assert_close(
                card0[0] - lane0[0],
                density.spacing(12.0),
                &format!("{density:?} list lane padding at {width}"),
            );
            assert_close(
                mark[0] - card0[0],
                density.spacing(10.0),
                &format!("{density:?} list card padding at {width}"),
            );
            assert_close(
                card1[1] - (card0[1] + card0[3]),
                density.spacing(6.0),
                &format!("{density:?} list card gap at {width}"),
            );

            let target = if phone { 48.0 } else { 14.0 };
            assert_close(
                mark[2],
                target,
                &format!("{density:?} list checkbox width at {width}"),
            );
            assert_close(
                mark[3],
                target,
                &format!("{density:?} list checkbox height at {width}"),
            );
            fixed.push((mark[2], mark[3]));
        }
        for pair in fixed.windows(2) {
            assert_close(
                pair[1].0,
                pair[0].0,
                &format!("list checkbox width at {width}"),
            );
            assert_close(
                pair[1].1,
                pair[0].1,
                &format!("list checkbox height at {width}"),
            );
        }
    }
}

#[test]
fn density_scales_table_spacing_and_keeps_widths_and_targets() {
    let tmp = views_vault();
    for width in [1180.0, 390.0] {
        let phone = width < 500.0;
        let mut fixed = Vec::new();
        for density in [Density::Compact, Density::Comfortable, Density::Spacious] {
            let mut rt = fresh_density(&tmp, width, density);
            show(&mut rt, "Table");
            settle(&mut rt);

            let table = rect(&rt, "kanban-table");
            let head = rect(&rt, "kanban-table-head");
            let row = rect(&rt, "kanban-table-0-0");
            let mark = rect(&rt, "kanban-card-0-0-mark");
            let text = rect(&rt, "kanban-table-0-0-text");

            let table_width = if phone { width - 24.0 } else { 1080.0 };
            assert_close(
                table[2],
                table_width,
                &format!("{density:?} table width at {width}"),
            );
            assert_close(
                head[3],
                32.0,
                &format!("{density:?} table head height at {width}"),
            );
            assert_close(
                text[0] - (mark[0] + mark[2]),
                density.spacing(6.0),
                &format!("{density:?} table card-cell gap at {width}"),
            );

            let target = if phone { 48.0 } else { 14.0 };
            assert_close(
                mark[2],
                target,
                &format!("{density:?} table checkbox width at {width}"),
            );
            assert_close(
                mark[3],
                target,
                &format!("{density:?} table checkbox height at {width}"),
            );
            if phone {
                assert_close(
                    mark[0] - row[0],
                    density.spacing(10.0),
                    &format!("{density:?} table row padding at {width}"),
                );
                let date = rect(&rt, "kanban-table-0-0-date");
                let date_head = rect(&rt, "kanban-table-head-date");
                assert_close(
                    date[2],
                    72.0,
                    &format!("{density:?} compact date column at {width}"),
                );
                assert_close(
                    date_head[2],
                    72.0,
                    &format!("{density:?} compact date header at {width}"),
                );
            } else {
                let lane = rect(&rt, "kanban-table-0-0-lane");
                assert_close(
                    lane[0] - row[0],
                    density.spacing(10.0),
                    &format!("{density:?} table row padding at {width}"),
                );
                assert_close(
                    mark[0] - (lane[0] + lane[2]),
                    density.spacing(8.0),
                    &format!("{density:?} table row gap at {width}"),
                );
                for (key, column) in [
                    ("kanban-table-head-lane", 150.0),
                    ("kanban-table-head-date", 150.0),
                    ("kanban-table-head-tags", 180.0),
                    ("kanban-table-head-progress", 76.0),
                ] {
                    assert_close(
                        rect(&rt, key)[2],
                        column,
                        &format!("{density:?} {key} width at {width}"),
                    );
                }
            }
            fixed.push((table[2], head[3], row[3], mark[2], mark[3]));
        }
        for pair in fixed.windows(2) {
            assert_close(pair[1].0, pair[0].0, &format!("table width at {width}"));
            assert_close(
                pair[1].1,
                pair[0].1,
                &format!("table head height at {width}"),
            );
            assert_close(
                pair[1].2,
                pair[0].2,
                &format!("table row height at {width}"),
            );
            assert_close(
                pair[1].3,
                pair[0].3,
                &format!("table checkbox width at {width}"),
            );
            assert_close(
                pair[1].4,
                pair[0].4,
                &format!("table checkbox height at {width}"),
            );
        }
    }
}

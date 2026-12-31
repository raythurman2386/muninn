//! U4 palette completeness: daily note, template picker, settings deep
//! links, sidebar toggle, help and copy-as-Markdown actions.

use std::fs;

use muninn_core::testing::TempVault;
use muninn_ui::{PaletteAction, PaletteItem, SettingsTab, State, on_key, poll, view};
use rune::{Env, Runtime};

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

fn run_action(rt: &mut Runtime<State>, action: PaletteAction) {
    rt.update(|s, _| s.open_palette());
    frame(rt);
    let items = rt.state.palette_items();
    let index = items
        .iter()
        .position(|item| *item == PaletteItem::Action(action))
        .unwrap_or_else(|| panic!("{action:?} is in the palette: {items:?}"));
    rt.update(|s, tx| s.palette_run_index(index, tx));
    frame(rt);
}

#[test]
fn settings_deep_links_open_the_requested_tab() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n")]);

    for (action, tab) in [
        (PaletteAction::OpenSettingsVaults, SettingsTab::Vaults),
        (PaletteAction::OpenSettingsEditor, SettingsTab::Editor),
        (
            PaletteAction::OpenSettingsAppearance,
            SettingsTab::Appearance,
        ),
    ] {
        let mut rt = runtime(&tmp);
        run_action(&mut rt, action);
        assert!(rt.state.settings_open, "{action:?} opens Settings");
        assert_eq!(rt.state.settings_tab, tab, "{action:?} lands on its tab");
        assert!(rt.find("settings-panel").is_some());
    }
}

#[test]
fn toggle_sidebar_help_copy_and_daily_palette_actions_run() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n\nBody text.\n")]);
    let mut rt = runtime(&tmp);
    assert!(rt.state.sidebar_open);

    run_action(&mut rt, PaletteAction::ToggleSidebar);
    assert!(!rt.state.sidebar_open, "Toggle sidebar hides the sidebar");
    run_action(&mut rt, PaletteAction::ToggleSidebar);
    assert!(rt.state.sidebar_open, "running it again shows the sidebar");

    run_action(&mut rt, PaletteAction::CopyNoteAsMarkdown);
    assert!(
        rt.state.notice.is_some(),
        "copying a readable plain note reports a notice"
    );

    run_action(&mut rt, PaletteAction::OpenDailyNote);
    assert!(!rt.state.settings_open);
    let daily_files: Vec<_> = fs::read_dir(tmp.path().join("Daily"))
        .expect("daily folder was created")
        .filter_map(Result::ok)
        .collect();
    assert_eq!(daily_files.len(), 1, "today's daily note exists");

    run_action(&mut rt, PaletteAction::OpenHelp);
    assert!(rt.state.help, "Open help shows the help overlay");
}

#[test]
fn new_from_template_palette_action_opens_the_template_picker() {
    let tmp = TempVault::new(&[
        ("Alpha.md", "# Alpha\n"),
        ("Templates/Meeting.md", "# {{title}}\n"),
    ]);
    let mut rt = runtime(&tmp);
    let alpha = rt.state.vault.resolve("Alpha").expect("Alpha");
    rt.update(|s, _| s.open_note(alpha));
    frame(&mut rt);
    run_action(&mut rt, PaletteAction::NewFromTemplate);
    assert!(
        rt.state.palette_open(),
        "the picker stays open as the palette"
    );
    assert_eq!(
        rt.state.palette_items(),
        vec![PaletteItem::Template("Templates/Meeting.md".to_owned())]
    );
    rt.update(|s, _| s.palette_field.replace_text("zzz"));
    frame(&mut rt);
    assert!(rt.state.palette_items().is_empty());
    assert!(
        rt.elements()
            .into_iter()
            .any(|element| element.key.as_deref() == Some("palette-empty")),
        "an empty template folder shows the picker empty state"
    );
}

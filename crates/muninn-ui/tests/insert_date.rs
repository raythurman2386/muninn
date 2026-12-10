//! #433: the Insert date and Insert time commands.
//!
//! Both are note commands: they are offered only over a readable note, write
//! at the caret as one undo step, switch Preview to Write, and use Settings ›
//! Editor for their formats and names. The clock is the host's, so the tests
//! read the same local date the command does.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use muninn_core::testing::TempVault;
use muninn_core::{CivilDate, InsertDateSettings, lock};
use muninn_i18n::{self, Lang, date_names};
use muninn_ui::{Mode, PaletteAction, PaletteItem, Settings, State, on_key, poll, view};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

static NEXT: AtomicUsize = AtomicUsize::new(0);

const PW: &str = "correct horse battery staple";
const NOTE: &str = "# Home\n\nBody\n";

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-insert-date-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    muninn_core::testing::remove_on_thread_exit(&dir);
    dir
}

struct Fixture {
    rt: Runtime<State>,
    config: PathBuf,
    _vault: TempVault,
}

fn fixture(tag: &str, notes: &[(&str, &str)], settings: Settings) -> Fixture {
    let vault = TempVault::new(notes);
    let config = unique_dir(&format!("{tag}-config"));
    let state_home = unique_dir(&format!("{tag}-state"));
    let mut state = State::with_settings(
        vault.path().to_path_buf(),
        state_home,
        config.clone(),
        settings,
    );
    // A fresh vault selects nothing until the session's note is opened.
    if let Some(id) = state.vault.notes.first().map(|note| note.id) {
        state.load_note(id, false);
    }
    let mut rt = Runtime::new(state, view, (1400.0, 900.0), Env::new(true, 2.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    Fixture {
        rt,
        config,
        _vault: vault,
    }
}

fn open_default(tag: &str) -> Fixture {
    fixture(tag, &[("Home.md", NOTE)], Settings::default())
}

fn frame(rt: &mut Runtime<State>) {
    rt.frame(1.0 / 60.0);
}

fn today() -> CivilDate {
    // The command reads the host clock through Rune's `LocalTime`; mirror it
    // so the expected text is the same local date.
    let epoch_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(0));
    let local = rune::LocalTime::at(epoch_ms);
    CivilDate::new(i64::from(local.year), local.month, local.day).expect("a local date")
}

fn chord(key: char) -> KeyEvent {
    KeyEvent {
        key: Key::Command(key),
        mods: Mods {
            cmd: true,
            shift: true,
            ..Mods::default()
        },
    }
}

fn plain_command(key: char) -> KeyEvent {
    KeyEvent {
        key: Key::Command(key),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    }
}

fn press(rt: &mut Runtime<State>, event: KeyEvent) {
    rt.key(event);
    frame(rt);
}

fn text(rt: &Runtime<State>) -> String {
    rt.state.editor.text.clone()
}

#[test]
fn the_palette_offers_both_commands_only_over_a_readable_note() {
    let mut f = open_default("palette");
    f.rt.update(|s, _| s.open_palette());
    let items = f.rt.state.palette_items();
    assert!(items.contains(&PaletteItem::Action(PaletteAction::InsertDate)));
    assert!(items.contains(&PaletteItem::Action(PaletteAction::InsertTime)));
    assert!(
        !PaletteAction::ALL.contains(&PaletteAction::InsertDate),
        "a note command is not in the always-on list"
    );

    // No selected note: nothing to write into.
    f.rt.update(|s, _| s.selected = None);
    let items = f.rt.state.palette_items();
    assert!(!items.contains(&PaletteItem::Action(PaletteAction::InsertDate)));
    assert!(!items.contains(&PaletteItem::Action(PaletteAction::InsertTime)));

    // A locked note is not readable until its password arrives.
    let envelope = lock("# Secret\n", PW, "Secret").expect("lock");
    let mut locked = fixture(
        "palette-locked",
        &[("Secret.md", envelope.as_str())],
        Settings::default(),
    );
    let id = locked.rt.state.vault.resolve("Secret").expect("Secret");
    locked.rt.update(|s, _| {
        s.selected = Some(id);
        s.open_palette();
    });
    let items = locked.rt.state.palette_items();
    assert!(!items.contains(&PaletteItem::Action(PaletteAction::InsertDate)));
    assert!(!items.contains(&PaletteItem::Action(PaletteAction::InsertTime)));
}

#[test]
fn the_palette_runs_the_insert_at_the_caret() {
    let mut f = open_default("palette-run");
    f.rt.update(|s, _| s.editor.set_caret(2));
    f.rt.update(|s, _| s.open_palette());
    let index =
        f.rt.state
            .palette_items()
            .iter()
            .position(|item| *item == PaletteItem::Action(PaletteAction::InsertDate))
            .expect("Insert date row");
    f.rt.update(|s, tx| s.palette_run_index(index, tx));
    frame(&mut f.rt);
    let want = Settings::default().insert_dates.date_text(today());
    assert_eq!(
        text(&f.rt),
        format!("# {want}Home\n\nBody\n"),
        "the stamp lands at the caret"
    );
    assert!(!f.rt.state.palette_open());
}

#[test]
fn shift_command_d_and_t_insert_one_undo_step_and_focus_the_editor() {
    let mut f = open_default("chord");
    let before = text(&f.rt);
    f.rt.update(|s, _| s.editor.set_caret(2));

    // The unshifted chord is not ours.
    press(&mut f.rt, plain_command('d'));
    assert_eq!(text(&f.rt), before, "⌘D is not Insert date");

    press(&mut f.rt, chord('d'));
    let date = Settings::default().insert_dates.date_text(today());
    assert_eq!(text(&f.rt), format!("# {date}Home\n\nBody\n"));
    assert!(f.rt.state.editor.focused, "the editor keeps the keyboard");
    assert!(f.rt.state.dirty_at.is_some(), "the note is marked dirty");

    // One undo restores the whole stamp.
    f.rt.update(|s, _| s.editor.undo());
    assert_eq!(text(&f.rt), before, "the insertion is one undo step");

    // The time chord shares the path.
    f.rt.update(|s, _| s.editor.set_caret(2));
    press(&mut f.rt, chord('t'));
    let time = Settings::default()
        .insert_dates
        .time_text(muninn_core::CivilTime::new(0, 0, 0).expect("midnight"));
    assert!(
        text(&f.rt).starts_with("# ") && !text(&f.rt).is_empty(),
        "Insert time wrote at the caret: {}",
        text(&f.rt)
    );
    assert_ne!(text(&f.rt), before, "the time text landed ({time})");
}

#[test]
fn insert_date_switches_preview_to_write_and_closes_settings() {
    let mut f = open_default("preview");
    f.rt.update(|s, _| s.set_mode(Mode::Preview));
    assert_eq!(f.rt.state.mode, Mode::Preview);
    press(&mut f.rt, chord('d'));
    assert_eq!(f.rt.state.mode, Mode::Editor, "Preview switched to Write");
    assert!(text(&f.rt).contains(&Settings::default().insert_dates.date_text(today())));

    let mut f = open_default("settings");
    f.rt.update(|s, _| s.open_settings());
    assert!(f.rt.state.settings_open);
    press(&mut f.rt, chord('d'));
    assert!(
        !f.rt.state.settings_open,
        "Settings closed before inserting"
    );
    assert!(text(&f.rt).contains(&Settings::default().insert_dates.date_text(today())));
}

#[test]
fn a_custom_weekday_name_and_the_locale_fallback_both_reach_the_note() {
    let date = today();
    let weekday = date.weekday() as usize;
    let mut names: Vec<String> = (0..7).map(|slot| format!("Wday{slot}")).collect();
    names[weekday] = "Customday".to_owned();

    let mut f = fixture(
        "custom",
        &[("Home.md", NOTE)],
        Settings {
            insert_dates: InsertDateSettings {
                date_format: "dddd".to_owned(),
                weekday_names: names.join(", "),
                ..InsertDateSettings::default()
            },
            ..Settings::default()
        },
    );
    f.rt.update(|s, _| s.editor.set_caret(0));
    press(&mut f.rt, chord('d'));
    assert!(
        text(&f.rt).starts_with("Customday# Home"),
        "the supplied name for today's weekday: {}",
        text(&f.rt)
    );

    let before = muninn_i18n::Lang::current();
    let mut f = fixture(
        "locale",
        &[("Home.md", NOTE)],
        Settings {
            insert_dates: InsertDateSettings {
                date_format: "dddd".to_owned(),
                ..InsertDateSettings::default()
            },
            ..Settings::default()
        },
    );
    // The fixture applies the saved language, so switch after it is built.
    muninn_i18n::set_lang(Lang::Es);
    f.rt.update(|s, _| s.editor.set_caret(0));
    press(&mut f.rt, chord('d'));
    let expected = date_names(Lang::Es).weekdays[weekday];
    assert!(
        text(&f.rt).starts_with(&format!("{expected}# Home")),
        "empty names follow the app language: {}",
        text(&f.rt)
    );
    muninn_i18n::set_lang(before);
}

#[test]
fn a_locked_note_ignores_the_chord() {
    let envelope = lock("# Secret\n", PW, "Secret").expect("lock");
    let mut f = fixture(
        "locked",
        &[("Secret.md", envelope.as_str())],
        Settings::default(),
    );
    let id = f.rt.state.vault.resolve("Secret").expect("Secret");
    f.rt.update(|s, _| {
        s.selected = Some(id);
        s.editor.set_caret(0);
    });
    let before = text(&f.rt);
    press(&mut f.rt, chord('d'));
    assert_eq!(text(&f.rt), before, "a locked note gets no plaintext date");
    assert!(f.rt.state.dirty_at.is_none(), "and is not marked dirty");
}

#[test]
fn the_settings_fields_persist_the_insert_formats_and_names() {
    let mut f = open_default("persist");
    f.rt.update(|s, _| {
        s.set_insert_date_format("DD.MM.YYYY");
        s.set_insert_time_format("hh:mm A");
        s.set_insert_weekday_names("Sonntag, Montag");
        s.set_insert_month_names("Januar, Februar");
    });
    // The idle write saves on close, as for any Settings text field.
    f.rt.update(|s, _| {
        s.save_settings();
    });
    let saved = Settings::load_from(&f.config);
    assert_eq!(saved.insert_dates.date_format, "DD.MM.YYYY");
    assert_eq!(saved.insert_dates.time_format, "hh:mm A");
    assert_eq!(saved.insert_dates.weekday_names, "Sonntag, Montag");
    assert_eq!(saved.insert_dates.month_names, "Januar, Februar");

    // The Editor tab draws one field per setting.
    f.rt.update(|s, _| {
        s.open_settings();
        s.set_settings_tab(muninn_ui::SettingsTab::Editor);
    });
    for _ in 0..3 {
        frame(&mut f.rt);
    }
    for key in [
        "settings-insert-date-format",
        "settings-insert-time-format",
        "settings-insert-weekday-names",
        "settings-insert-month-names",
    ] {
        assert!(
            f.rt.elements()
                .iter()
                .any(|element| element.key.as_deref() == Some(key)),
            "the Editor tab draws {key}"
        );
    }
}

#[test]
fn the_help_page_lists_both_chords() {
    let mut f = open_default("help");
    f.rt.update(|s, _| s.open_help());
    for _ in 0..6 {
        frame(&mut f.rt);
    }
    let texts: Vec<String> =
        f.rt.elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
    for copy in [
        muninn_i18n::t(muninn_i18n::Key::HelpEditInsertDate),
        muninn_i18n::t(muninn_i18n::Key::HelpEditInsertTime),
    ] {
        assert!(
            texts.iter().any(|text| text == copy),
            "the Help page lists {copy:?}"
        );
    }
}

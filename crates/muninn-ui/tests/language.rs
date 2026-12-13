//! #192: the UI language setting, its persistence, the live switch and the
//! picker/tray surfaces that follow it.
//!
//! These tests change the process-wide language, so each takes one mutex.
//! The rest of the suite runs in other binaries (a separate process) and does
//! not depend on this default.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use muninn_core::testing::TempVault;
use muninn_i18n::{
    Key, Lang, PSEUDO_CLOSE, PSEUDO_OPEN, clear_lang, process_lang, set_lang, set_process_lang, t,
    t_in,
};
use muninn_ui::{
    LanguageChoice, Settings, SettingsTab, State, TRAY_SHOW, TrayFactory, TrayPort, on_key, poll,
    tray_supported, view,
};
use rune::{Env, Key as RuneKey, KeyEvent, Mods, Runtime, TrayItem};

static NEXT: AtomicUsize = AtomicUsize::new(0);
static LANGUAGE: Mutex<()> = Mutex::new(());

/// Whether `index` sits inside the language Select's listbox. The page now has
/// a second radiogroup (Density), so its `optionN` keys share the same local
/// spelling as the Select's; only this subtree is the language list.
fn under_language_listbox(elements: &[rune::ElementInfo], index: usize) -> bool {
    let mut parent = elements[index].parent;
    while let Some(i) = parent {
        if elements[i].key.as_deref() == Some("settings-language-content") {
            return true;
        }
        parent = elements[i].parent;
    }
    false
}

/// #459: the listbox hangs under its trigger, not off to its right. The
/// Appearance card's column stretches its children, so the Select's anchor
/// wrapper used to be card-wide while the trigger sits at the card's left
/// edge; the kit's default `BottomEnd` then right-aligned a 160-368 pt
/// listbox against that stretched wrapper, dropping it hundreds of points to
/// the right of the visible trigger and over the Density card on a phone.
fn assert_listbox_hangs_under_its_trigger(rt: &Runtime<State>, size: (f32, f32)) {
    let trigger = rt
        .presented("settings-language")
        .unwrap_or_else(|| panic!("the trigger is drawn at {size:?}"))
        .0;
    let popup = rt
        .presented("settings-language-content")
        .unwrap_or_else(|| panic!("the listbox is drawn at {size:?}"))
        .0;
    assert!(
        (popup[0] - trigger[0]).abs() <= 1.0,
        "the listbox starts under the trigger at {size:?}: {popup:?} vs {trigger:?}"
    );
    assert!(
        popup[0] >= -1.0 && popup[0] + popup[2] <= size.0 + 1.0,
        "the listbox stays inside the window at {size:?}: {popup:?}"
    );
    assert!(
        popup[1] >= trigger[1] + trigger[3] - 1.0,
        "the listbox sits below the trigger at {size:?}: {popup:?} vs {trigger:?}"
    );
    assert!(
        popup[1] + popup[3] <= size.1 + 1.0,
        "the listbox stays inside the window at {size:?}: {popup:?}"
    );
}

/// Ties every test that reads or writes the language globals to one at a time,
/// and restores both seams afterwards (including after a panic).
struct LanguageGuard {
    process: Lang,
    thread: Lang,
    _lock: MutexGuard<'static, ()>,
}

impl LanguageGuard {
    fn enter() -> Self {
        let lock = LANGUAGE.lock().unwrap_or_else(|error| error.into_inner());
        Self {
            process: process_lang(),
            thread: Lang::current(),
            _lock: lock,
        }
    }
}

impl Drop for LanguageGuard {
    fn drop(&mut self) {
        set_process_lang(self.process);
        set_lang(self.thread);
    }
}

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-language-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    muninn_core::testing::remove_on_thread_exit(&dir);
    dir
}

fn fixture(tag: &str) -> (TempVault, PathBuf, PathBuf, State) {
    let vault = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let config = unique_dir(&format!("{tag}-config"));
    let state_home = unique_dir(&format!("{tag}-state"));
    let state = State::with_settings(
        vault.path().to_path_buf(),
        state_home.clone(),
        config.clone(),
        Settings::default(),
    );
    (vault, config, state_home, state)
}

fn frame(rt: &mut Runtime<State>) {
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }
}

fn drawn(rt: &Runtime<State>) -> Vec<String> {
    rt.elements()
        .into_iter()
        .flat_map(|element| [element.text, element.label])
        .flatten()
        .collect()
}

fn is_bracketed(text: &str) -> bool {
    text.starts_with(PSEUDO_OPEN) && text.ends_with(PSEUDO_CLOSE)
}

#[test]
fn the_language_setting_round_trips_and_loads_forgivingly() {
    let home = unique_dir("setting");
    let write = |json: &str| {
        let dir = home.join("muninn");
        fs::create_dir_all(&dir).expect("config dir");
        fs::write(dir.join("settings.json"), json).expect("write settings");
    };

    // Default and a pre-feature file (no key).
    assert_eq!(Settings::default().ui_language, LanguageChoice::System);
    write(r#"{"theme":"dark"}"#);
    assert_eq!(
        Settings::load_from(&home).ui_language,
        LanguageChoice::System
    );

    // Explicit choice round-trips through the file.
    write(r#"{"ui_language":"en-US"}"#);
    let loaded = Settings::load_from(&home);
    assert_eq!(loaded.ui_language, LanguageChoice::Language(Lang::EnUs));
    loaded.save_to(&home).expect("save");
    let text = fs::read_to_string(home.join("muninn/settings.json")).expect("read");
    assert!(text.contains("\"ui_language\": \"en-US\""), "{text}");

    // The first non-English pack round-trips the same way, and an OS spelling
    // of it loads and is written back in canonical form.
    write(r#"{"ui_language":"es-ES"}"#);
    let loaded = Settings::load_from(&home);
    assert_eq!(loaded.ui_language, LanguageChoice::Language(Lang::Es));
    loaded.save_to(&home).expect("save");
    let text = fs::read_to_string(home.join("muninn/settings.json")).expect("read");
    assert!(text.contains("\"ui_language\": \"es-ES\""), "{text}");
    write(r#"{"ui_language":"es_MX.UTF-8"}"#);
    let loaded = Settings::load_from(&home);
    assert_eq!(loaded.ui_language, LanguageChoice::Language(Lang::Es));
    loaded.save_to(&home).expect("save");
    let text = fs::read_to_string(home.join("muninn/settings.json")).expect("read");
    assert!(
        text.contains("\"ui_language\": \"es-ES\""),
        "a detected region is persisted as the shipped tag: {text}"
    );

    // French round-trips too, and a Canadian OS spelling is canonicalised to
    // the shipped fr-FR tag.
    write(r#"{"ui_language":"fr-FR"}"#);
    let loaded = Settings::load_from(&home);
    assert_eq!(loaded.ui_language, LanguageChoice::Language(Lang::Fr));
    loaded.save_to(&home).expect("save");
    let text = fs::read_to_string(home.join("muninn/settings.json")).expect("read");
    assert!(text.contains("\"ui_language\": \"fr-FR\""), "{text}");
    write(r#"{"ui_language":"fr_CA.UTF-8"}"#);
    let loaded = Settings::load_from(&home);
    assert_eq!(loaded.ui_language, LanguageChoice::Language(Lang::Fr));
    loaded.save_to(&home).expect("save");
    let text = fs::read_to_string(home.join("muninn/settings.json")).expect("read");
    assert!(
        text.contains("\"ui_language\": \"fr-FR\""),
        "a detected region is persisted as the shipped tag: {text}"
    );

    // German round-trips too; an Austrian OS spelling is canonicalised to
    // the shipped de-DE tag.
    write(r#"{"ui_language":"de-DE"}"#);
    let loaded = Settings::load_from(&home);
    assert_eq!(loaded.ui_language, LanguageChoice::Language(Lang::De));
    loaded.save_to(&home).expect("save");
    let text = fs::read_to_string(home.join("muninn/settings.json")).expect("read");
    assert!(text.contains("\"ui_language\": \"de-DE\""), "{text}");
    write(r#"{"ui_language":"de_AT.UTF-8"}"#);
    let loaded = Settings::load_from(&home);
    assert_eq!(loaded.ui_language, LanguageChoice::Language(Lang::De));
    loaded.save_to(&home).expect("save");
    let text = fs::read_to_string(home.join("muninn/settings.json")).expect("read");
    assert!(
        text.contains("\"ui_language\": \"de-DE\""),
        "a detected region is persisted as the shipped tag: {text}"
    );

    // Brazilian Portuguese round-trips too; a bare `pt` or a pt_BR spelling
    // is canonicalised to the shipped pt-BR tag.
    write(r#"{"ui_language":"pt-BR"}"#);
    let loaded = Settings::load_from(&home);
    assert_eq!(loaded.ui_language, LanguageChoice::Language(Lang::PtBr));
    loaded.save_to(&home).expect("save");
    let text = fs::read_to_string(home.join("muninn/settings.json")).expect("read");
    assert!(text.contains("\"ui_language\": \"pt-BR\""), "{text}");
    write(r#"{"ui_language":"pt_BR.UTF-8"}"#);
    let loaded = Settings::load_from(&home);
    assert_eq!(loaded.ui_language, LanguageChoice::Language(Lang::PtBr));
    loaded.save_to(&home).expect("save");
    let text = fs::read_to_string(home.join("muninn/settings.json")).expect("read");
    assert!(
        text.contains("\"ui_language\": \"pt-BR\""),
        "a detected region is persisted as the shipped tag: {text}"
    );

    // System stays the word "system", never a tag.
    Settings::default().save_to(&home).expect("save system");
    let text = fs::read_to_string(home.join("muninn/settings.json")).expect("read");
    assert!(text.contains("\"ui_language\": \"system\""), "{text}");

    // A tag this build does not ship, and a malformed value, are System.
    for json in [
        r#"{"ui_language":"it-IT"}"#,
        r#"{"ui_language":"klingon"}"#,
        r#"{"ui_language":3}"#,
        r#"{"ui_language":null}"#,
    ] {
        write(json);
        assert_eq!(
            Settings::load_from(&home).ui_language,
            LanguageChoice::System,
            "{json}"
        );
    }

    // Corrupt JSON is still the startup defaults, now including System.
    write("{not json");
    assert_eq!(Settings::load_from(&home), Settings::default());

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn system_resolution_uses_the_detected_locale_and_falls_back_to_english() {
    use muninn_i18n::LocaleTag;

    // A stubbed detector: no process-environment mutation needed.
    assert_eq!(LanguageChoice::System.resolve(None), Lang::EnUs);
    assert_eq!(
        LanguageChoice::System.resolve(Some(LocaleTag::EnUs)),
        Lang::EnUs
    );
    // A shipped pack is resolved, so a Spanish desktop starts in Spanish.
    assert_eq!(
        LanguageChoice::System.resolve(Some(LocaleTag::Es)),
        Lang::Es
    );
    assert_eq!(
        LanguageChoice::Language(Lang::Es).resolve(Some(LocaleTag::EnUs)),
        Lang::Es,
        "an explicit choice ignores detection"
    );
    // French is the second shipped pack, so a French desktop starts in French.
    assert_eq!(
        LanguageChoice::System.resolve(Some(LocaleTag::Fr)),
        Lang::Fr,
        "a shipped French locale resolves to the French pack"
    );
    assert_eq!(
        LanguageChoice::Language(Lang::EnUs).resolve(Some(LocaleTag::Fr)),
        Lang::EnUs,
        "an explicit choice ignores detection"
    );
    // German is the third shipped pack, so a German desktop starts in German.
    assert_eq!(
        LanguageChoice::System.resolve(Some(LocaleTag::De)),
        Lang::De,
        "a shipped German locale resolves to the German pack"
    );
    // Portuguese is the fourth shipped pack.
    assert_eq!(
        LanguageChoice::System.resolve(Some(LocaleTag::PtBr)),
        Lang::PtBr,
        "a shipped Portuguese locale resolves to the Portuguese pack"
    );
    assert_eq!(
        LanguageChoice::Language(Lang::De).resolve(Some(LocaleTag::EnUs)),
        Lang::De,
        "an explicit choice ignores detection"
    );
    assert_eq!(
        LanguageChoice::Language(Lang::PtBr).resolve(Some(LocaleTag::EnUs)),
        Lang::PtBr,
        "an explicit choice ignores detection"
    );
}

#[test]
fn set_ui_language_flips_both_seams_persists_and_redraws() {
    let _guard = LanguageGuard::enter();
    let (_vault, config, _state_home, state) = fixture("switch");
    let mut rt = Runtime::new(state, view, (1180.0, 780.0), Env::new(true, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    frame(&mut rt);

    // Explicit English: the process default, thread override and file agree.
    rt.update(|s, _| s.set_ui_language(LanguageChoice::Language(Lang::EnUs)));
    assert_eq!(Lang::current(), Lang::EnUs);
    assert_eq!(process_lang(), Lang::EnUs);
    assert_eq!(
        Settings::load_from(&config).ui_language,
        LanguageChoice::Language(Lang::EnUs)
    );

    // Switch to Pseudo: the next frame draws bracketed catalog copy.
    rt.update(|s, _| s.set_ui_language(LanguageChoice::Language(Lang::Pseudo)));
    assert_eq!(Lang::current(), Lang::Pseudo);
    clear_lang();
    assert_eq!(
        process_lang(),
        Lang::Pseudo,
        "the process default follows the switch for the tray and workers"
    );
    assert_eq!(Lang::current(), Lang::Pseudo);
    frame(&mut rt);
    let texts = drawn(&rt);
    assert!(
        texts.iter().any(|text| is_bracketed(text)),
        "a switched frame should draw Pseudo copy: {texts:?}"
    );

    // Restore English; the redraw loses the brackets.
    rt.update(|s, _| s.set_ui_language(LanguageChoice::Language(Lang::EnUs)));
    frame(&mut rt);
    let texts = drawn(&rt);
    assert!(
        !texts.iter().any(|text| is_bracketed(text)),
        "English still draws English: {texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|text| text == t_in(Lang::EnUs, Key::CommonNewNote)),
        "the English chrome is back: {texts:?}"
    );

    // Explicit Spanish: the same seams follow the pack, the file keeps the
    // canonical tag, and the next frame draws Spanish, not English.
    rt.update(|s, _| s.set_ui_language(LanguageChoice::Language(Lang::Es)));
    assert_eq!(Lang::current(), Lang::Es);
    assert_eq!(process_lang(), Lang::Es);
    assert_eq!(
        Settings::load_from(&config).ui_language,
        LanguageChoice::Language(Lang::Es)
    );
    let text = fs::read_to_string(config.join("muninn/settings.json")).expect("read settings");
    assert!(text.contains("\"ui_language\": \"es-ES\""), "{text}");
    frame(&mut rt);
    let texts = drawn(&rt);
    assert!(
        texts
            .iter()
            .any(|text| text == t_in(Lang::Es, Key::CommonNewNote)),
        "a Spanish frame draws the Spanish catalog: {texts:?}"
    );
    assert!(
        !texts
            .iter()
            .any(|text| text == t_in(Lang::EnUs, Key::CommonNewNote)),
        "no English fallback in the Spanish chrome: {texts:?}"
    );

    // Explicit French: the third catalog follows the same seams, persists the
    // canonical tag and redraws French copy.
    rt.update(|s, _| s.set_ui_language(LanguageChoice::Language(Lang::Fr)));
    assert_eq!(Lang::current(), Lang::Fr);
    assert_eq!(process_lang(), Lang::Fr);
    assert_eq!(
        Settings::load_from(&config).ui_language,
        LanguageChoice::Language(Lang::Fr)
    );
    let text = fs::read_to_string(config.join("muninn/settings.json")).expect("read settings");
    assert!(text.contains("\"ui_language\": \"fr-FR\""), "{text}");
    frame(&mut rt);
    let texts = drawn(&rt);
    assert!(
        texts
            .iter()
            .any(|text| text == t_in(Lang::Fr, Key::CommonNewNote)),
        "a French frame draws the French catalog: {texts:?}"
    );
    assert!(
        !texts
            .iter()
            .any(|text| text == t_in(Lang::EnUs, Key::CommonNewNote)),
        "no English fallback in the French chrome: {texts:?}"
    );

    // Explicit German: the third catalog follows the same seams, persists
    // the canonical tag and redraws German copy.
    rt.update(|s, _| s.set_ui_language(LanguageChoice::Language(Lang::De)));
    assert_eq!(Lang::current(), Lang::De);
    assert_eq!(process_lang(), Lang::De);
    assert_eq!(
        Settings::load_from(&config).ui_language,
        LanguageChoice::Language(Lang::De)
    );
    let text = fs::read_to_string(config.join("muninn/settings.json")).expect("read settings");
    assert!(text.contains("\"ui_language\": \"de-DE\""), "{text}");
    frame(&mut rt);
    let texts = drawn(&rt);
    assert!(
        texts
            .iter()
            .any(|text| text == t_in(Lang::De, Key::CommonNewNote)),
        "a German frame draws the German catalog: {texts:?}"
    );
    assert!(
        !texts
            .iter()
            .any(|text| text == t_in(Lang::EnUs, Key::CommonNewNote)),
        "no English fallback in the German chrome: {texts:?}"
    );

    // Explicit Brazilian Portuguese: the fourth catalog follows the same
    // seams, persists the canonical tag and redraws Portuguese copy.
    rt.update(|s, _| s.set_ui_language(LanguageChoice::Language(Lang::PtBr)));
    assert_eq!(Lang::current(), Lang::PtBr);
    assert_eq!(process_lang(), Lang::PtBr);
    assert_eq!(
        Settings::load_from(&config).ui_language,
        LanguageChoice::Language(Lang::PtBr)
    );
    let text = fs::read_to_string(config.join("muninn/settings.json")).expect("read settings");
    assert!(text.contains("\"ui_language\": \"pt-BR\""), "{text}");
    frame(&mut rt);
    let texts = drawn(&rt);
    assert!(
        texts
            .iter()
            .any(|text| text == t_in(Lang::PtBr, Key::CommonNewNote)),
        "a Portuguese frame draws the Portuguese catalog: {texts:?}"
    );
    assert!(
        !texts
            .iter()
            .any(|text| text == t_in(Lang::EnUs, Key::CommonNewNote)),
        "no English fallback in the Portuguese chrome: {texts:?}"
    );

    // And back, so the guard's restore matches the last switch.
    rt.update(|s, _| s.set_ui_language(LanguageChoice::Language(Lang::EnUs)));
    frame(&mut rt);
    assert_eq!(Lang::current(), Lang::EnUs);
}

#[test]
fn the_picker_lists_system_and_every_shipped_endonym() {
    let _guard = LanguageGuard::enter();
    let (_vault, config, _state_home, state) = fixture("picker");
    let mut rt = Runtime::new(state, view, (1180.0, 780.0), Env::new(true, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.update(|s, _| {
        s.open_settings();
        s.set_settings_tab(SettingsTab::Appearance);
    });
    frame(&mut rt);

    assert!(
        rt.find("settings-language").is_some(),
        "the Appearance tab has a language dropdown trigger"
    );
    assert!(
        rt.find("settings-language-trigger").is_some(),
        "the trigger carries the Select's anchor key"
    );
    let (x, y) = rt.find("settings-language").expect("language trigger");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frame(&mut rt);
    assert!(
        rt.state.language_select_open,
        "pressing the trigger opens the listbox"
    );
    assert!(
        rt.find("settings-language-content").is_some(),
        "the listbox is mounted at the root"
    );
    assert_listbox_hangs_under_its_trigger(&rt, (1180.0, 780.0));
    let texts = drawn(&rt);
    assert!(
        texts
            .iter()
            .any(|text| text == t(Key::SettingsAppearanceLanguageSystem)),
        "System is listed: {texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|text| text == t(Key::SettingsAppearanceLanguageTitle)),
        "the section title is drawn"
    );
    for &lang in Lang::SHIPPED {
        assert!(
            texts.iter().any(|text| text == lang.endonym()),
            "{} is listed by its endonym: {texts:?}",
            lang.tag()
        );
    }
    assert!(
        texts.iter().any(|text| text == "Español"),
        "the Spanish pack is listed: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| text == "Français"),
        "the French pack is listed: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| text == "Deutsch"),
        "the German pack is listed: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| text == "Português (Brasil)"),
        "the Portuguese pack is listed: {texts:?}"
    );

    // The control has a usable size for the longer endonym, and the list is
    // System followed by the shipped endonyms in order.
    let control = rt
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some("settings-language"))
        .expect("language control");
    assert!(control.visible[2] > 0.0 && control.visible[3] > 0.0);
    let elements = rt.elements();
    let options: Vec<String> = elements
        .iter()
        .enumerate()
        .filter(|(index, element)| {
            element
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with("option"))
                && under_language_listbox(&elements, *index)
        })
        .filter_map(|(_, element)| element.label.clone())
        .collect();
    assert_eq!(
        options.first().map(String::as_str),
        Some(t(Key::SettingsAppearanceLanguageSystem)),
        "System leads the list: {options:?}"
    );
    assert_eq!(
        options.iter().skip(1).cloned().collect::<Vec<_>>(),
        Lang::SHIPPED
            .iter()
            .map(|lang| lang.endonym().to_owned())
            .collect::<Vec<_>>(),
        "the shipped endonyms follow in order: {options:?}"
    );

    // Picking an option persists it and closes the listbox.
    let spanish = rt
        .elements()
        .into_iter()
        .find(|element| {
            element
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with("option"))
                && element.label.as_deref() == Some("Español")
        })
        .expect("Spanish option");
    let (x, y) = (
        spanish.rect[0] + spanish.rect[2] / 2.0,
        spanish.rect[1] + spanish.rect[3] / 2.0,
    );
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frame(&mut rt);
    assert_eq!(rt.state.ui_language(), LanguageChoice::Language(Lang::Es));
    assert_eq!(
        Settings::load_from(&config).ui_language,
        LanguageChoice::Language(Lang::Es),
        "a dropdown choice is written straight to settings.json"
    );
    assert!(
        !rt.state.language_select_open,
        "choosing closes the listbox"
    );
    assert!(rt.find("settings-language-content").is_none());

    // Escape dismisses a reopened listbox without changing the choice.
    let (x, y) = rt.find("settings-language").expect("language trigger");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frame(&mut rt);
    assert!(rt.state.language_select_open);
    rt.key(KeyEvent {
        key: RuneKey::Escape,
        mods: Mods::default(),
    });
    frame(&mut rt);
    assert!(!rt.state.language_select_open, "Escape closes the listbox");
    assert!(
        rt.state.settings_open,
        "Escape peels the listbox, not the Settings page under it"
    );
    assert_eq!(
        rt.state.ui_language(),
        LanguageChoice::Language(Lang::Es),
        "Escape keeps the previous choice"
    );

    // The phone frame is where the old card-wide anchor was most visible: the
    // listbox overlapped the Density card below it.
    let (_vault, phone_config, _state_home, state) = fixture("picker-phone");
    let mut phone = Runtime::new(state, view, (360.0, 780.0), Env::new(true, 1.0));
    phone.poll = Some(poll);
    phone.on_key = Some(on_key);
    phone.frame(0.0);
    phone.update(|s, _| {
        s.open_settings();
        s.set_settings_tab(SettingsTab::Appearance);
    });
    frame(&mut phone);
    let (x, y) = phone.find("settings-language").expect("language trigger");
    phone.pointer_down(x, y);
    phone.pointer_up(x, y);
    frame(&mut phone);
    assert!(phone.state.language_select_open);
    assert_listbox_hangs_under_its_trigger(&phone, (360.0, 780.0));
    let _ = fs::remove_dir_all(phone_config);
}

#[test]
fn leaving_appearance_never_leaves_a_stale_language_listbox() {
    let _guard = LanguageGuard::enter();
    let (_vault, config, _state_home, state) = fixture("picker-lifecycle");
    let mut rt = Runtime::new(state, view, (1180.0, 780.0), Env::new(true, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.update(|s, _| {
        s.open_settings();
        s.set_settings_tab(SettingsTab::Appearance);
    });
    frame(&mut rt);

    let open = |rt: &mut Runtime<State>| {
        let (x, y) = rt.find("settings-language").expect("language trigger");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        frame(rt);
        assert!(rt.state.language_select_open);
    };

    // Switching tabs closes the listbox with the page that owned it.
    open(&mut rt);
    rt.update(|s, _| s.set_settings_tab(SettingsTab::Vaults));
    frame(&mut rt);
    assert!(
        !rt.state.language_select_open,
        "tab switch closes the listbox"
    );

    // Closing Settings closes it too, and reopening Appearance does not
    // resurrect it from a stale flag.
    rt.update(|s, _| s.set_settings_tab(SettingsTab::Appearance));
    frame(&mut rt);
    open(&mut rt);
    rt.update(|s, _| s.close_settings());
    frame(&mut rt);
    assert!(
        !rt.state.language_select_open,
        "closing Settings closes the listbox"
    );
    rt.update(|s, _| {
        s.open_settings();
        s.set_settings_tab(SettingsTab::Appearance);
    });
    frame(&mut rt);
    assert!(
        rt.find("settings-language-content").is_none(),
        "the listbox stays closed when Appearance is reopened"
    );

    let _ = fs::remove_dir_all(config);
}

#[test]
fn the_tray_menu_relabels_on_a_language_switch() {
    if !tray_supported() {
        return;
    }
    let _guard = LanguageGuard::enter();
    let (_vault, _config, _state_home, mut state) = fixture("tray-language");
    let log = Rc::new(RefCell::new(Vec::<Vec<TrayItem>>::new()));
    let menus = Rc::clone(&log);
    let factory: TrayFactory = Box::new(move |menu| {
        menus.borrow_mut().push(menu);
        Ok(Box::new(RecordingTray(Rc::clone(&menus))) as Box<dyn TrayPort>)
    });
    state.install_tray(factory);
    state.set_tray_icon(true);
    let mut rt = Runtime::new(state, view, (1180.0, 780.0), Env::new(true, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    frame(&mut rt);

    let english = show_label(log.borrow().last().expect("first tray menu"));
    assert_eq!(english, t(Key::TrayShow));
    assert!(!is_bracketed(&english), "English menu: {english:?}");

    rt.update(|s, _| s.set_ui_language(LanguageChoice::Language(Lang::Pseudo)));
    frame(&mut rt);
    let pseudo = show_label(
        log.borrow()
            .last()
            .expect("a rebuilt menu after the switch"),
    );
    assert!(
        is_bracketed(&pseudo),
        "the tray menu must be rebuilt in the new language: {pseudo:?}"
    );

    rt.update(|s, _| s.set_ui_language(LanguageChoice::Language(Lang::EnUs)));
    frame(&mut rt);
    assert_eq!(
        show_label(log.borrow().last().expect("restored English menu")),
        english
    );
}

#[test]
fn system_language_uses_runes_locale_before_the_environment() {
    let _guard = LanguageGuard::enter();
    let (vault, _config, _state_home, state) = fixture("cx-locale");
    let mut rt = Runtime::new(state, view, (1180.0, 780.0), Env::new(true, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    // The web/Android host reports this, with no environment to read.
    rt.set_languages(["fr-FR"]);
    frame(&mut rt);
    let texts = drawn(&rt);
    assert!(
        texts
            .iter()
            .any(|text| text == t_in(Lang::Fr, Key::CommonNewNote)),
        "System follows Cx::locale: {texts:?}"
    );
    assert_eq!(Lang::current(), Lang::Fr);
    drop(vault);
}

#[test]
fn kanban_lanes_redraw_in_the_new_language() {
    let _guard = LanguageGuard::enter();
    let vault = TempVault::new(&[
        ("Agenda.md", "# Agenda\n"),
        (
            "Board.md",
            "---\nkanban-plugin: board\n---\n\n## To do\n\n- [ ] Ship\n",
        ),
    ]);
    let state = State::with_settings(
        vault.path().to_path_buf(),
        unique_dir("kanban-lang-state"),
        unique_dir("kanban-lang-config"),
        Settings::default(),
    );
    let mut rt = Runtime::new(state, view, (1180.0, 780.0), Env::new(true, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.update(|s, _| s.set_ui_language(LanguageChoice::Language(Lang::EnUs)));
    let id = rt.state.vault.resolve("Board").expect("Board");
    rt.update(|s, _| s.open_kanban(id));
    frame(&mut rt);
    assert!(
        drawn(&rt)
            .iter()
            .any(|text| text == t_in(Lang::EnUs, Key::AddCard)),
        "the English lane footer is drawn"
    );
    rt.update(|s, _| s.set_ui_language(LanguageChoice::Language(Lang::De)));
    frame(&mut rt);
    let texts = drawn(&rt);
    assert!(
        texts
            .iter()
            .any(|text| text == t_in(Lang::De, Key::AddCard)),
        "the memo rebuilt in German: {texts:?}"
    );
    assert!(
        !texts
            .iter()
            .any(|text| text == t_in(Lang::EnUs, Key::AddCard)),
        "no cached English lane copy survives: {texts:?}"
    );
}

#[test]
fn a_cached_sync_status_follows_the_language_switch() {
    let _guard = LanguageGuard::enter();
    let (_vault, _config, _state_home, state) = fixture("sync-status-language");
    let mut rt = Runtime::new(state, view, (1180.0, 780.0), Env::new(true, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.update(|s, _| s.set_ui_language(LanguageChoice::Language(Lang::EnUs)));
    rt.update(|s, _| s.set_sync_provider(0));
    let english = rt.state.sync_status().to_owned();
    rt.update(|s, _| s.set_ui_language(LanguageChoice::Language(Lang::De)));
    assert_ne!(rt.state.sync_status(), english);
    assert_eq!(
        rt.state.sync_status(),
        t_in(Lang::De, Key::SyncStatusNotConnected)
    );
}

#[test]
fn a_long_bottom_bar_label_stays_inside_a_320pt_phone() {
    let _guard = LanguageGuard::enter();
    let (_vault, _config, _state_home, state) = fixture("phone-nav-language");
    let mut rt = Runtime::new(state, view, (320.0, 700.0), Env::new(true, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    frame(&mut rt);
    rt.update(|s, _| s.set_ui_language(LanguageChoice::Language(Lang::De)));
    frame(&mut rt);
    for e in rt.elements() {
        if e.key.as_deref().is_some_and(|key| key.starts_with("mode-")) {
            assert!(
                e.rect[0] + e.rect[2] <= 321.0,
                "German label overflowed at 320: {:?} {:?}",
                e.key,
                e.rect
            );
        }
    }
}

struct RecordingTray(Rc<RefCell<Vec<Vec<TrayItem>>>>);

impl TrayPort for RecordingTray {
    fn set_menu(&self, menu: Vec<TrayItem>) {
        self.0.borrow_mut().push(menu);
    }
}

fn show_label(menu: &[TrayItem]) -> String {
    menu.iter()
        .find_map(|item| match item {
            TrayItem::Action { id, label, .. } if id == TRAY_SHOW => Some(label.clone()),
            _ => None,
        })
        .expect("the tray has a Show item")
}

//! v0.6: the Settings page is split into tabs (Vaults, Editor, Appearance,
//! Graph, Sync, Kanban). Each tab mounts only its own section; the selected
//! tab is ephemeral and resets when Settings reopens.
//!
//! Tests use explicit config/state roots so the user's real
//! `~/.config/muninn/settings.json` is never touched.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::TempVault;
use muninn_i18n::Lang;
use muninn_ui::{
    AppPrivateVaults, Density, Settings, SettingsTab, State, display_path, on_key, poll,
    resolve_kit, view,
};
use rune::{Color, ElementInfo, Env, Key, KeyEvent, Mods, Runtime};
use serde_json::Value;

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-tabs-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

struct Fixture {
    rt: Runtime<State>,
    config: PathBuf,
    state_home: PathBuf,
    _vault: TempVault,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.config);
        let _ = fs::remove_dir_all(&self.state_home);
    }
}

fn fixture(tag: &str) -> Fixture {
    let vault = TempVault::new(&[
        ("Alpha.md", "# Alpha\n\nSee [[Beta]].\n"),
        ("Beta.md", "# Beta\n"),
    ]);
    let config = unique_dir(&format!("{tag}-config"));
    let state_home = unique_dir(&format!("{tag}-state"));
    let settings = Settings {
        last_vault: Some(vault.path().to_path_buf()),
        ..Settings::default()
    };
    let mut rt = Runtime::new(
        State::with_settings(
            vault.path().to_path_buf(),
            state_home.clone(),
            config.clone(),
            settings,
        ),
        view,
        (1180.0, 780.0),
        Env::new(true, 2.0),
    );
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    Fixture {
        rt,
        config,
        state_home,
        _vault: vault,
    }
}

fn frames(rt: &mut Runtime<State>, n: usize) {
    for _ in 0..n {
        rt.frame(1.0 / 60.0);
    }
}

fn open_settings(rt: &mut Runtime<State>) {
    rt.key(KeyEvent {
        key: Key::Command(','),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    });
    frames(rt, 8);
    assert!(rt.state.settings_open, "Ctrl/Cmd+, opens Settings");
    assert!(
        rt.find("settings-panel").is_some(),
        "Settings is the main-column page, not a dialog"
    );
    assert!(rt.find("settings-dialog").is_none());
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is on screen"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(rt, 4);
}

fn open_settings_screen(rt: &mut Runtime<State>) {
    if rt.state.compact() {
        click(rt, "phone-settings");
        frames(rt, 8);
    } else {
        open_settings(rt);
    }
    assert!(rt.state.settings_open, "Settings is open");
    assert!(rt.find("settings-panel").is_some());
}

fn element<'a>(elements: &'a [ElementInfo], key: &str) -> &'a ElementInfo {
    elements
        .iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element {key}"))
}

fn a11y_find<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    if value["key"] == key {
        return Some(value);
    }
    value["children"]
        .as_array()?
        .iter()
        .find_map(|child| a11y_find(child, key))
}

fn a11y_selected(value: &Value) -> bool {
    value["states"].as_array().is_some_and(|states| {
        states
            .iter()
            .filter_map(Value::as_str)
            .any(|state| state == "selected")
    })
}

fn drawn_text(rt: &Runtime<State>, wanted: &str) -> bool {
    rt.elements()
        .into_iter()
        .any(|element| !element.exiting && element.text.as_deref() == Some(wanted))
}

/// Every tab's body key, in tab-bar order.
const BODIES: [&str; 6] = [
    "settings-tab-vaults",
    "settings-tab-editor",
    "settings-tab-appearance",
    "settings-tab-graph",
    "settings-tab-sync",
    "settings-tab-kanban",
];

#[test]
fn tab_bar_lists_every_tab_in_order() {
    let labels: Vec<&str> = SettingsTab::ALL.iter().map(|tab| tab.label()).collect();
    assert_eq!(
        labels,
        ["Vaults", "Editor", "Appearance", "Graph", "Sync", "Kanban"]
    );
    for (index, tab) in SettingsTab::ALL.iter().enumerate() {
        assert_eq!(tab.index(), index);
    }
    assert_eq!(SettingsTab::default(), SettingsTab::Vaults);
}

#[test]
fn each_tab_mounts_only_its_own_section() {
    let mut f = fixture("mount");
    open_settings(&mut f.rt);
    assert!(
        f.rt.find("settings-tabs").is_some(),
        "the tab bar is mounted"
    );
    assert!(f.rt.find("settings-close").is_some());
    assert!(
        f.rt.find("settings-scroll").is_some(),
        "the page body is the one inner scroll"
    );

    // Signature controls per tab, so a section that moves tabs fails loudly.
    let signatures: [&[&str]; 6] = [
        &["vault-prompt", "vault-path", "settings-recents"],
        &["settings-autosave-plus", "settings-autosave-value"],
        // The theme picker, or its "Following Omarchy" note on an Omarchy
        // desktop; checked separately below.
        &[],
        &["settings-reduce-motion", "settings-reduced-motion-status"],
        &[
            "settings-sync",
            "settings-sync-status",
            "settings-sync-connect",
            "settings-sync-now",
            "settings-sync-disconnect",
        ],
        &[
            "kanban-setting-date-trigger",
            "kanban-setting-lane-width",
            "kanban-setting-kanban_autosave",
        ],
    ];
    for (index, tab) in SettingsTab::ALL.iter().enumerate() {
        click(&mut f.rt, &format!("settings-tabs/segment{index}"));
        assert_eq!(
            f.rt.state.settings_tab, *tab,
            "segment{index} selects {tab:?}"
        );
        for (other, body) in BODIES.iter().enumerate() {
            assert_eq!(
                f.rt.find(body).is_some(),
                other == index,
                "{body} mounted on the {tab:?} tab"
            );
        }
        if *tab == SettingsTab::Appearance {
            assert!(
                f.rt.find("settings-theme").is_some() || f.rt.find("settings-theme-note").is_some(),
                "the theme control lives on the Appearance tab"
            );
        }
        for key in signatures[index] {
            assert!(f.rt.find(key).is_some(), "{key} lives on the {tab:?} tab");
        }
        assert!(
            f.rt.find("settings-close").is_some(),
            "Close stays visible on the {tab:?} tab"
        );
    }
}

#[test]
fn selected_tab_resets_on_reopen_and_is_not_persisted() {
    let mut f = fixture("reset");
    open_settings(&mut f.rt);
    assert_eq!(f.rt.state.settings_tab, SettingsTab::Vaults);
    click(&mut f.rt, "settings-tabs/segment4");
    assert_eq!(f.rt.state.settings_tab, SettingsTab::Sync);

    f.rt.update(|s, _| s.close_settings());
    frames(&mut f.rt, 4);
    open_settings(&mut f.rt);
    assert_eq!(
        f.rt.state.settings_tab,
        SettingsTab::Vaults,
        "Settings reopens on the first tab"
    );

    // The tab is session UI only: settings.json never carries it.
    f.rt.state.save_settings();
    let path = f.config.join("muninn").join("settings.json");
    let raw = fs::read_to_string(&path).expect("settings.json was written");
    let json: serde_json::Value = serde_json::from_str(&raw).expect("settings.json is JSON");
    let keys: Vec<&String> = json.as_object().expect("a JSON object").keys().collect();
    assert!(!keys.is_empty(), "settings.json has fields: {raw}");
    for key in &keys {
        assert!(
            *key != "tab" && *key != "settings_tab",
            "settings.json does not persist the selected tab: {raw}"
        );
    }
}

#[test]
fn leaving_the_vaults_tab_drops_path_field_focus() {
    let mut f = fixture("focus");
    open_settings(&mut f.rt);
    click(&mut f.rt, "vault-path");
    assert!(f.rt.state.vault_field.focused, "the path field owns typing");

    click(&mut f.rt, "settings-tabs/segment1");
    assert_eq!(f.rt.state.settings_tab, SettingsTab::Editor);
    assert!(
        !f.rt.state.vault_field.focused,
        "a hidden path field must not keep typing focus"
    );
}

#[test]
fn escape_closes_settings_from_any_tab() {
    let mut f = fixture("escape");
    for index in 0..SettingsTab::ALL.len() {
        open_settings(&mut f.rt);
        click(&mut f.rt, &format!("settings-tabs/segment{index}"));
        f.rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        frames(&mut f.rt, 4);
        assert!(!f.rt.state.settings_open, "Escape closes from tab {index}");
        assert!(f.rt.find("settings-panel").is_none());
    }
}

/// A phone-shaped fixture: one seeded default vault and two named siblings
/// below the app-private parent, with a stale and an outside recent entry.
struct PhoneFixture {
    rt: Runtime<State>,
    base: PathBuf,
    files: PathBuf,
    ideas: PathBuf,
    work: PathBuf,
}

impl Drop for PhoneFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn phone_fixture(tag: &str) -> PhoneFixture {
    phone_fixture_at(tag, (1180.0, 780.0))
}

fn phone_fixture_at(tag: &str, size: (f32, f32)) -> PhoneFixture {
    let base = unique_dir(&format!("phone-{tag}"));
    let files = base.join("files");
    let default = files.join("Muninn");
    let parent = files.join("vaults");
    let ideas = parent.join("Ideas");
    let work = parent.join("Work");
    let outside = files.join("notes");
    for dir in [&default, &ideas, &work, &outside] {
        fs::create_dir_all(dir).expect("vault folder");
        fs::write(dir.join("Note.md"), "# Note\n").expect("note");
    }
    let config = base.join("config");
    fs::create_dir_all(config.join("muninn")).expect("config root");
    let state_home = base.join("state");
    fs::create_dir_all(&state_home).expect("state root");
    let settings = Settings {
        last_vault: Some(default.clone()),
        recent_vaults: vec![parent.join("Gone"), outside, default.clone()],
        ..Settings::default()
    };
    let mut state = State::with_settings(default.clone(), state_home, config, settings);
    state.install_app_private_vaults(AppPrivateVaults::new(default.clone(), parent));
    // The host prunes on boot; do the same so the list reflects a real launch.
    assert!(state.prune_recent_vaults(), "the stale recents are removed");
    let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    frames(&mut rt, 4);
    PhoneFixture {
        rt,
        base,
        files,
        ideas,
        work,
    }
}

#[test]
fn phone_vaults_tab_lists_switches_and_creates_app_private_vaults() {
    let mut f = phone_fixture("vaults");
    open_settings(&mut f.rt);

    assert!(
        f.rt.find("settings-vault-storage").is_some(),
        "the phone draws its storage explanation, not the desktop path card"
    );
    assert!(f.rt.find("vault-prompt").is_none());
    assert!(
        f.rt.find("vault-hint").is_none(),
        "no desktop path hint on the phone"
    );
    assert!(
        f.rt.find("settings-recents").is_none(),
        "the app-private list replaces the recent folder list"
    );
    assert!(f.rt.find("settings-app-vaults").is_some());
    for index in 0..3 {
        assert!(
            f.rt.find(&format!("settings-app-vault-{index}")).is_some(),
            "default plus two named vaults are listed"
        );
    }

    // Names, not paths: a `~` row would be desktop-only copy.
    let texts: Vec<String> =
        f.rt.elements()
            .into_iter()
            .filter_map(|element| element.text)
            .collect();
    for name in ["Default vault", "Ideas", "Work", "Current"] {
        assert!(
            texts.iter().any(|drawn| drawn == name),
            "{name} is drawn: {texts:?}"
        );
    }
    assert!(
        texts.iter().all(|drawn| !drawn.starts_with('~')),
        "no home-relative path reaches the phone: {texts:?}"
    );
    assert!(
        f.rt.find("settings-app-vault-0-current").is_some(),
        "the default is marked as current"
    );

    // Ideas sorts before Work: row 1 and row 2.
    click(&mut f.rt, "settings-app-vault-2");
    assert_eq!(f.rt.state.vault.root, f.work, "the tapped vault is open");
    assert!(!f.rt.state.settings_open, "switching closes Settings");

    let raw =
        fs::read_to_string(f.base.join("config/muninn/settings.json")).expect("settings.json");
    let json: serde_json::Value = serde_json::from_str(&raw).expect("JSON");
    assert_eq!(
        json["last_vault"].as_str(),
        Some(f.work.to_string_lossy().as_ref()),
        "the chosen vault is persisted for the next boot"
    );
    let recents = json["recent_vaults"].as_array().expect("recent list");
    assert!(
        recents
            .iter()
            .all(|path| !path.as_str().is_some_and(|path| path.ends_with("Gone"))),
        "a deleted vault is not a recent entry: {raw}"
    );
    assert!(
        recents.iter().all(|path| {
            !path
                .as_str()
                .is_some_and(|path| path.ends_with("files/notes"))
        }),
        "a folder outside the layout is not a recent entry: {raw}"
    );
    assert!(
        f.rt.state
            .app_private_vault_list()
            .iter()
            .any(|vault| vault.path == f.ideas),
        "both named vaults remain listed"
    );

    // Reopen: the chosen vault carries the marker.
    open_settings(&mut f.rt);
    assert!(f.rt.find("settings-app-vault-2-current").is_some());
    assert!(f.rt.find("settings-app-vault-0-current").is_none());

    // The name field creates a folder below the app-private parent and opens
    // it; the default stays listed as the way back.
    f.rt.update(|s, _| s.vault_field.replace_text("Journal"));
    click(&mut f.rt, "app-vault-create");
    let journal = f.files.join("vaults").join("Journal");
    assert!(journal.is_dir(), "the folder is created below the parent");
    assert_eq!(f.rt.state.vault.root, journal);
    assert!(!f.rt.state.settings_open, "creating closes Settings");
    assert!(
        f.rt.state.recent_vaults().contains(&journal),
        "the new vault becomes a recent entry"
    );
    open_settings(&mut f.rt);
    assert!(
        f.rt.find("settings-app-vault-0").is_some(),
        "the default vault is still offered"
    );
    assert_eq!(
        f.rt.state.app_private_vault_list().len(),
        4,
        "the new vault joins the list"
    );

    // A path-like name is refused without creating anything or switching.
    f.rt.update(|s, _| s.vault_field.replace_text("../escape"));
    click(&mut f.rt, "app-vault-create");
    assert_eq!(
        f.rt.state.vault.root, journal,
        "a refused name does not switch vaults"
    );
    assert!(
        !f.files.join("vaults").join("../escape").exists(),
        "no folder escapes the app-private parent"
    );
    assert!(
        f.rt.find("app-vault-error").is_some(),
        "the refusal is drawn in the Vaults tab"
    );
    assert_eq!(
        f.rt.state.app_private_vault_list().len(),
        4,
        "no vault was added"
    );
}

/// #484: at 320 and 360 pt the app-private list marks the current vault with
/// a selected fill, a strong edge, a check marker and an accessibility
/// selection, while every row keeps its 48 pt touch target and safe inset.
#[test]
fn phone_app_private_current_row_is_touch_sized_selected_and_marked() {
    for size in [(320.0, 700.0), (360.0, 780.0)] {
        let mut f = phone_fixture_at("app-current", size);
        let safe = [12.0, 8.0, 16.0, 4.0];
        f.rt.set_safe_area(safe);
        f.rt.set_keyboard_inset(0.0);
        frames(&mut f.rt, 6);
        open_settings_screen(&mut f.rt);
        assert!(f.rt.state.compact(), "{size:?} is a phone width");
        let kit = resolve_kit(&f.rt.state, true);
        let elements = f.rt.elements();
        let row = element(&elements, "settings-app-vault-0");
        assert_eq!(row.role, "option");
        assert_eq!(row.label.as_deref(), Some("Default vault"));
        assert!(row.item_selected, "the current row is selected at {size:?}");
        assert!(
            row.rect[3] >= 47.5,
            "current row lost its 48 pt target at {size:?}: {:?}",
            row.rect
        );
        assert_eq!(row.fill, kit.c.layer_03);
        assert_eq!(row.border_color, Some(kit.c.border_strong));
        assert!(
            row.rect[0] >= safe[3] - 0.5 && row.rect[0] + row.rect[2] <= size.0 - safe[1] + 0.5,
            "current row leaves the safe area at {size:?}: {:?}",
            row.rect
        );
        let other = element(&elements, "settings-app-vault-1");
        assert_eq!(other.role, "option");
        assert!(!other.item_selected, "an inactive row is not selected");
        assert_eq!(other.fill, Color::TRANSPARENT);
        assert_eq!(other.border_color, None);
        assert!(other.rect[3] >= 47.5);
        let marker = element(&elements, "settings-app-vault-0-current");
        assert!(!marker.focusable, "the current marker is non-interactive");
        assert_ne!(marker.role, "button");
        assert!(
            f.rt.find("settings-app-vault-1-current").is_none(),
            "only the current row carries the marker"
        );
        assert!(drawn_text(&f.rt, "Current"));
        let tree = f.rt.accessibility_json();
        let current_node =
            a11y_find(&tree, "settings-app-vault-0").expect("current row in the a11y tree");
        assert!(a11y_selected(current_node), "{current_node}");
        let other_node =
            a11y_find(&tree, "settings-app-vault-1").expect("other row in the a11y tree");
        assert!(!a11y_selected(other_node), "{other_node}");

        for density in Density::ALL {
            f.rt.update(|s, _| s.set_density(density));
            frames(&mut f.rt, 12);
            let elements = f.rt.elements();
            let row = element(&elements, "settings-app-vault-0");
            assert!(
                row.rect[3] >= 47.5,
                "current row lost its target under {density:?} at {size:?}: {:?}",
                row.rect
            );
            assert!(row.item_selected);
            assert_eq!(row.fill, kit.c.layer_03);
            assert!(
                row.rect[0] >= safe[3] - 0.5 && row.rect[0] + row.rect[2] <= size.0 - safe[1] + 0.5,
                "current row left the safe area under {density:?} at {size:?}: {:?}",
                row.rect
            );
            assert!(
                elements.iter().any(|element| {
                    !element.exiting
                        && element.key.as_deref() == Some("settings-app-vault-0-current")
                }),
                "the marker left the current row under {density:?}"
            );
        }
    }
}

/// #484: the desktop Recent vaults list marks the current folder the same way,
/// as a 30 pt option on desktop and a 48 pt touch row on a narrow window.
#[test]
fn recent_vaults_mark_and_select_the_current_folder() {
    let current = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let other = TempVault::new(&[("Beta.md", "# Beta\n")]);
    for (size, expected_height) in [
        ((1180.0, 780.0), 30.0),
        ((360.0, 780.0), 48.0),
        ((320.0, 700.0), 48.0),
    ] {
        let config = unique_dir("recent-current-config");
        let state_home = unique_dir("recent-current-state");
        let settings = Settings {
            last_vault: Some(current.path().to_path_buf()),
            recent_vaults: vec![other.path().to_path_buf(), current.path().to_path_buf()],
            ..Settings::default()
        };
        let state =
            State::with_settings(current.path().to_path_buf(), state_home, config, settings);
        let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
        rt.poll = Some(poll);
        rt.on_key = Some(on_key);
        rt.frame(0.0);
        frames(&mut rt, 4);
        open_settings_screen(&mut rt);
        let kit = resolve_kit(&rt.state, true);
        let expected_label = display_path(current.path());
        let elements = rt.elements();
        // State::with_settings records the open vault first in the MRU list.
        let row = element(&elements, "settings-recent-0");
        assert_eq!(row.role, "option");
        assert_eq!(row.label.as_deref(), Some(expected_label.as_str()));
        assert!(row.item_selected, "the current recent entry is selected");
        assert!(
            (row.rect[3] - expected_height).abs() <= 0.5,
            "current recent row height at {size:?}: {:?}",
            row.rect
        );
        assert_eq!(row.fill, kit.c.layer_03);
        assert_eq!(row.border_color, Some(kit.c.border_strong));
        let other_row = element(&elements, "settings-recent-1");
        assert_eq!(other_row.role, "option");
        assert!(!other_row.item_selected);
        assert_eq!(other_row.fill, Color::TRANSPARENT);
        assert_eq!(other_row.border_color, None);
        assert!(
            (other_row.rect[3] - expected_height).abs() <= 0.5,
            "inactive recent row height at {size:?}: {:?}",
            other_row.rect
        );
        let marker = element(&elements, "settings-recent-0-current");
        assert!(!marker.focusable, "the current marker is non-interactive");
        assert_ne!(marker.role, "button");
        assert!(rt.find("settings-recent-1-current").is_none());
        assert!(drawn_text(&rt, "Current"));
        let tree = rt.accessibility_json();
        let current_node =
            a11y_find(&tree, "settings-recent-0").expect("current recent row in a11y tree");
        assert!(a11y_selected(current_node), "{current_node}");
        let other_node =
            a11y_find(&tree, "settings-recent-1").expect("other recent row in a11y tree");
        assert!(!a11y_selected(other_node), "{other_node}");
    }
}

/// #484: the current vault marker keeps its translated word in every shipped
/// language, including the five catalogs this build ships.
#[test]
fn current_vault_marker_copy_is_localised() {
    use muninn_i18n::{Key as TextKey, t_in};
    for (lang, expected) in [
        (Lang::EnUs, "Current"),
        (Lang::Es, "Actual"),
        (Lang::Fr, "Actuel"),
        (Lang::De, "Aktuell"),
        (Lang::PtBr, "Atual"),
    ] {
        assert_eq!(
            t_in(lang, TextKey::SettingsVaultsPrivateCurrent),
            expected,
            "{} current-vault marker",
            lang.tag()
        );
    }
}

// ---- #471: Android folder vaults in Settings › Vaults ----------------------

fn saf_grant(uri: &str) -> u32 {
    if uri.contains("lost") {
        0
    } else {
        muninn_ui::SAF_GRANT_READ | muninn_ui::SAF_GRANT_WRITE
    }
}

fn saf_pick() -> Result<(), String> {
    Ok(())
}

fn saf_open(
    uri: &str,
    _persist: bool,
) -> Result<Arc<dyn muninn_core::VaultStore>, muninn_ui::SafOpenError> {
    let store = muninn_core::MemoryStore::new(saf_root_of(uri));
    store.put_file("Note.md", b"# Note\n");
    Ok(Arc::new(store))
}

fn saf_release(_uri: &str) -> bool {
    true
}

fn saf_root_of(uri: &str) -> PathBuf {
    PathBuf::from(format!("/android-saf/{}", uri.len()))
}

fn saf_invalidate(_root: &std::path::Path) -> bool {
    true
}

fn saf_view(_root: &std::path::Path, _path: &std::path::Path) -> bool {
    true
}

fn saf_current_runtime(size: (f32, f32)) -> Runtime<State> {
    let live_uri = "content://com.android.externalstorage.documents/tree/primary%3AMuninn";
    let base = unique_dir("saf-current");
    let default = base.join("files/Muninn");
    let parent = base.join("files/vaults");
    for dir in [&default, &parent] {
        fs::create_dir_all(dir).expect("vault folder");
        fs::write(dir.join("Note.md"), "# Note\n").expect("note");
    }
    let config = base.join("config");
    fs::create_dir_all(config.join("muninn")).expect("config root");
    let state_home = base.join("state");
    fs::create_dir_all(&state_home).expect("state root");
    let settings = Settings {
        last_vault: Some(default.clone()),
        saf_vaults: vec![muninn_ui::SafVault {
            uri: live_uri.to_owned(),
            label: "Muninn folder".to_owned(),
            provider: "com.android.externalstorage.documents".to_owned(),
            grant: muninn_ui::SAF_GRANT_READ | muninn_ui::SAF_GRANT_WRITE,
            last_opened: Some(2),
        }],
        ..Settings::default()
    };
    let mut state = State::with_settings(default.clone(), state_home, config, settings);
    state.install_app_private_vaults(AppPrivateVaults::new(default, parent));
    state.install_saf_vault_surface();
    assert!(
        state.open_saf_vault(live_uri),
        "the live folder vault opens"
    );
    let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    frames(&mut rt, 4);
    rt.set_safe_area([12.0, 8.0, 16.0, 4.0]);
    rt.set_keyboard_inset(0.0);
    frames(&mut rt, 6);
    open_settings_screen(&mut rt);
    rt
}

fn assert_saf_current_row(rt: &mut Runtime<State>, size: (f32, f32), kit: &rune_kit::Kit) {
    let safe = [12.0, 8.0, 16.0, 4.0];
    let elements = rt.elements();
    let row = element(&elements, "settings-saf-vault-0");
    assert_eq!(row.role, "listitem");
    assert_eq!(row.label.as_deref(), Some("Muninn folder"));
    assert!(row.item_selected, "the current folder vault is selected");
    assert!(
        row.rect[3] >= 47.5,
        "current folder row target: {:?}",
        row.rect
    );
    assert_eq!(row.fill, kit.c.layer_03);
    assert_eq!(row.border_color, Some(kit.c.border_strong));
    assert!(row.rect[0] >= safe[3] - 0.5 && row.rect[0] + row.rect[2] <= size.0 - safe[1] + 0.5);
    let marker = element(&elements, "settings-saf-vault-0-current");
    assert!(!marker.focusable && marker.role != "button");
    assert!(drawn_text(rt, "Current"));
    let label = element(&elements, "settings-saf-vault-0-label");
    assert!(label.truncate, "the folder label truncates");
    assert!(label.rect[0] + label.rect[2] <= row.rect[0] + row.rect[2] + 0.5);
    let remove = element(&elements, "settings-saf-vault-0-remove");
    assert!(remove.rect[3] >= 47.5, "Remove target: {:?}", remove.rect);
    assert_eq!(remove.border_color, Some(kit.c.border_muted));
    assert!(rt.find("settings-saf-vault-0-open").is_none());
    let tree = rt.accessibility_json();
    let current_node = a11y_find(&tree, "settings-saf-vault-0").expect("current folder row");
    assert!(a11y_selected(current_node), "{current_node}");
    for density in Density::ALL {
        rt.update(|s, _| s.set_density(density));
        frames(rt, 12);
        let elements = rt.elements();
        let row = element(&elements, "settings-saf-vault-0");
        assert!(row.rect[3] >= 47.5 && row.item_selected);
        assert_eq!(row.fill, kit.c.layer_03);
        assert_eq!(row.border_color, Some(kit.c.border_strong));
        assert!(
            row.rect[0] >= safe[3] - 0.5 && row.rect[0] + row.rect[2] <= size.0 - safe[1] + 0.5
        );
        assert!(
            elements.iter().any(|e| {
                !e.exiting && e.key.as_deref() == Some("settings-saf-vault-0-current")
            })
        );
    }
}

/// The folder section lists both kinds of phone vault, says which grant is
/// live, and offers Reconnect instead of a silent open for a lost one.
#[test]
fn phone_vaults_tab_lists_folder_vaults_with_grant_state_and_actions() {
    let base = unique_dir("saf-vaults-tab");
    let default = base.join("files/Muninn");
    let parent = base.join("files/vaults");
    for dir in [&default, &parent] {
        fs::create_dir_all(dir).expect("vault folder");
        fs::write(dir.join("Note.md"), "# Note\n").expect("note");
    }
    let config = base.join("config");
    fs::create_dir_all(config.join("muninn")).expect("config root");
    let state_home = base.join("state");
    fs::create_dir_all(&state_home).expect("state root");
    let settings = Settings {
        last_vault: Some(default.clone()),
        saf_vaults: vec![
            muninn_ui::SafVault {
                uri: "content://com.android.externalstorage.documents/tree/primary%3Alost"
                    .to_owned(),
                label: "Lost notes".to_owned(),
                provider: "com.android.externalstorage.documents".to_owned(),
                grant: 0,
                last_opened: Some(1),
            },
            muninn_ui::SafVault {
                uri: "content://com.android.externalstorage.documents/tree/primary%3AMuninn"
                    .to_owned(),
                label: "Muninn folder".to_owned(),
                provider: "com.android.externalstorage.documents".to_owned(),
                grant: muninn_ui::SAF_GRANT_READ | muninn_ui::SAF_GRANT_WRITE,
                last_opened: Some(2),
            },
        ],
        ..Settings::default()
    };
    let mut state = State::with_settings(default.clone(), state_home, config, settings);
    state.install_app_private_vaults(AppPrivateVaults::new(default, parent));
    state.install_saf_vault_surface();
    muninn_ui::saf_vaults::install(muninn_ui::SafVaultHooks {
        pick: saf_pick,
        open: saf_open,
        grant: saf_grant,
        release: saf_release,
        root_of: saf_root_of,
        invalidate: saf_invalidate,
        view: saf_view,
    });
    let mut rt = Runtime::new(state, view, (1180.0, 780.0), Env::new(true, 2.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    open_settings(&mut rt);

    assert!(
        rt.find("settings-saf-vaults").is_some(),
        "the phone lists folder vaults beside the app-private ones"
    );
    assert!(rt.find("settings-saf-open").is_some(), "Open folder");
    assert!(rt.find("settings-saf-refresh").is_some(), "Refresh");
    assert!(rt.find("settings-saf-vault-0").is_some());
    assert!(rt.find("settings-saf-vault-1").is_some());
    assert!(
        rt.find("settings-saf-vault-0-reconnect").is_some(),
        "a lost grant offers Reconnect"
    );
    assert!(
        rt.find("settings-saf-vault-1-open").is_some(),
        "a live grant offers Open"
    );
    assert!(
        rt.find("settings-saf-vault-1-reconnect").is_none(),
        "a live grant does not ask to reconnect"
    );
    assert!(rt.find("settings-saf-vault-0-remove").is_some());
    assert!(
        rt.find("settings-saf-remove-hint").is_some(),
        "Remove says it never deletes files"
    );

    let texts: Vec<String> = rt
        .elements()
        .into_iter()
        .filter_map(|element| element.text)
        .collect();
    for needle in [
        "Device storage",
        "Lost notes",
        "Muninn folder",
        "Permission lost",
    ] {
        assert!(
            texts.iter().any(|text| text.contains(needle)),
            "the row is missing {needle}: {texts:?}"
        );
    }
    assert!(
        texts.iter().any(|text| text.contains("Read and write")),
        "the live grant state is drawn: {texts:?}"
    );

    // Reconnect is the picker, with the waiting state visible.
    click(&mut rt, "settings-saf-vault-0-reconnect");
    assert!(rt.state.saf_picking());
    assert!(
        rt.find("settings-saf-picking").is_some(),
        "the row says the system picker is open"
    );

    // #484: open a live folder vault and check the current row at both phone
    // widths: selected item, 48 pt target, shared marker and bordered Remove.
    for size in [(320.0, 700.0), (360.0, 780.0)] {
        let mut rt = saf_current_runtime(size);
        let kit = resolve_kit(&rt.state, true);
        assert_saf_current_row(&mut rt, size, &kit);
    }
    muninn_ui::saf_vaults::uninstall_for_tests();
}

fn has_outline(rt: &Runtime<State>, key: &str, color: Color) -> bool {
    let rect = element(&rt.elements(), key).rect;
    let scale = rt.window_scale();
    let enc: fn(f32) -> f32 = if rune::theme::blends_srgb() {
        rune::theme::srgb_encode
    } else {
        |v| v
    };
    let want = [enc(color.r), enc(color.g), enc(color.b), color.a];
    let scaled = [
        rect[0] * scale,
        rect[1] * scale,
        rect[2] * scale,
        rect[3] * scale,
    ];
    rt.instances.iter().any(|instance| {
        instance
            .rect
            .iter()
            .zip(scaled.iter())
            .all(|(a, b)| (a - b).abs() <= 0.5)
            && instance
                .border
                .iter()
                .zip(want.iter())
                .all(|(a, b)| (a - b).abs() <= 0.002)
            && instance.fill == [0.0; 4]
    })
}

/// #539: Sync and Vaults text fields use the kit's boxed `TextInput` shell,
/// keep their element keys, draw a non-transparent fill, and show the kit focus
/// ring while focused on desktop.
#[test]
fn settings_text_fields_are_boxed_and_focus_ringed() {
    let mut f = fixture("inputs-desktop");
    let kit = resolve_kit(&f.rt.state, true);
    open_settings(&mut f.rt);

    let elements = f.rt.elements();
    let path = element(&elements, "vault-path");
    assert_eq!(path.role, "textbox");
    assert_ne!(path.fill, Color::TRANSPARENT);
    assert_eq!(path.fill, kit.c.bg_base);
    assert!(
        (path.rect[3] - 28.0).abs() <= 1.0,
        "desktop vault path height: {:?}",
        path.rect
    );
    assert!(drawn_text(&f.rt, "Vault folder path"));

    click(&mut f.rt, "vault-path");
    assert!(f.rt.state.vault_field.focused);
    assert!(
        has_outline(&f.rt, "vault-path", kit.c.border_focus),
        "the focused vault path draws the kit outline"
    );

    click(&mut f.rt, "settings-tabs/segment4");
    f.rt.update(|s, _| s.set_sync_provider(0));
    frames(&mut f.rt, 4);
    for key in [
        "sync-field-github-owner",
        "sync-field-repository",
        "sync-field-branch",
        "sync-field-prefix",
        "sync-field-github-client-id",
    ] {
        let elements = f.rt.elements();
        let field = element(&elements, key);
        assert_eq!(field.role, "textbox", "{key}");
        assert_eq!(field.fill, kit.c.bg_base, "{key}");
        assert!(
            (field.rect[3] - 28.0).abs() <= 1.0,
            "{key} desktop height: {:?}",
            field.rect
        );
    }
    click(&mut f.rt, "sync-field-github-owner");
    assert!(f.rt.state.sync_ui.github_owner.focused);
    assert!(
        has_outline(&f.rt, "sync-field-github-owner", kit.c.border_focus),
        "the focused Sync field draws the kit outline"
    );
}

/// #539: the Vaults tab now uses `touch_kit`, so its app-private name field
/// takes the 48 pt touch field floor; desktop touch tablets also get 48 pt
/// fields in Vaults and Sync.
#[test]
fn settings_fields_take_touch_metrics_on_touch_layouts() {
    let mut f = phone_fixture_at("inputs-touch", (360.0, 780.0));
    open_settings_screen(&mut f.rt);
    let kit = resolve_kit(&f.rt.state, true);
    {
        let elements = f.rt.elements();
        let field = element(&elements, "app-vault-name");
        assert_eq!(field.role, "textbox");
        assert_eq!(field.fill, kit.c.bg_base);
        assert!(
            (field.rect[3] - 48.0).abs() <= 1.0,
            "phone app-private name field height: {:?}",
            field.rect
        );
    }
    assert!(drawn_text(&f.rt, "New vault name"));
    click(&mut f.rt, "app-vault-name");
    assert!(f.rt.state.vault_field.focused);
    assert!(has_outline(&f.rt, "app-vault-name", kit.c.border_focus));

    let mut d = fixture("inputs-touch-tablet");
    d.rt.set_touch_controls(true);
    frames(&mut d.rt, 8);
    open_settings(&mut d.rt);
    {
        let elements = d.rt.elements();
        let path = element(&elements, "vault-path");
        assert!(
            (path.rect[3] - 48.0).abs() <= 1.0,
            "tablet touch vault path height: {:?}",
            path.rect
        );
    }
    // Switch by state so a mouse click doesn't drop the touch posture.
    d.rt.update(|s, _| {
        s.set_settings_tab(SettingsTab::Sync);
        s.set_sync_provider(0);
    });
    frames(&mut d.rt, 4);
    let elements = d.rt.elements();
    let sync = element(&elements, "sync-field-github-owner");
    assert!(
        (sync.rect[3] - 48.0).abs() <= 1.0,
        "tablet touch Sync field height: {:?}",
        sync.rect
    );
}

/// #539: the Editor's insert date/time fields draw their labels visibly above
/// the boxed inputs, not only as accessibility-only names.
#[test]
fn insert_date_fields_have_visible_labels_above_them() {
    let mut f = fixture("insert-date-labels");
    open_settings(&mut f.rt);
    click(&mut f.rt, "settings-tabs/segment1");

    for (label_key, field_key, label) in [
        (
            "settings-insert-date-format-label",
            "settings-insert-date-format",
            "Date format",
        ),
        (
            "settings-insert-time-format-label",
            "settings-insert-time-format",
            "Time format",
        ),
        (
            "settings-insert-weekday-names-label",
            "settings-insert-weekday-names",
            "Weekday names",
        ),
        (
            "settings-insert-month-names-label",
            "settings-insert-month-names",
            "Month names",
        ),
    ] {
        let elements = f.rt.elements();
        let label_el = element(&elements, label_key);
        assert_eq!(label_el.text.as_deref(), Some(label), "{label_key}");
        let field = element(&elements, field_key);
        assert!(
            label_el.rect[1] + label_el.rect[3] <= field.rect[1] + 0.5,
            "{label_key} sits above {field_key}: label {:?}, field {:?}",
            label_el.rect,
            field.rect
        );
    }
}

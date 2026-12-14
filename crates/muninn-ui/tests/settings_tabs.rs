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
use muninn_ui::{AppPrivateVaults, Settings, SettingsTab, State, on_key, poll, view};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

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
    let mut rt = Runtime::new(state, view, (1180.0, 780.0), Env::new(true, 2.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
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
    for name in ["Default vault", "Ideas", "Work", "Open"] {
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
        "the default is marked as open"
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
    _uri: &str,
    _persist: bool,
) -> Result<Arc<dyn muninn_core::VaultStore>, muninn_ui::SafOpenError> {
    Err(muninn_ui::SafOpenError::Grant)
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
    muninn_ui::saf_vaults::uninstall_for_tests();
}

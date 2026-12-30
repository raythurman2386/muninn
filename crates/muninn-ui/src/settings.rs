//! Small, human-readable preferences persisted outside the vault.
//!
//! Muninn keeps notes as files. The only cross-session UI state besides the
//! crash-recovery copies and the sync journal (also outside the vault) is this
//! JSON file:
//!
//! ```text
//! $XDG_CONFIG_HOME/muninn/settings.json      (fallback: ~/.config/muninn/)
//! ```
//!
//! It stores the theme choice, the interface language, collapsed sidebar
//! folders, the last vault, the last note and mode/scope, the recent-vault MRU
//! list, the autosave delay, the default body inserted into new notes, the
//! Reduce motion choice, the interface density, and the graph effect preset
//! with its intensity, plus the notify-only update check's schedule and ETag.
//! Decoding is intentionally forgiving:
//! a corrupt or partially-written file falls back to defaults instead of
//! failing startup. Writes use the same temp-file-then-rename pattern as note
//! saves, so a crash leaves either the old complete file or the new one.

use std::collections::BTreeMap;
#[cfg(feature = "native")]
use std::env;
#[cfg(feature = "native")]
use std::fs::{self, File};
use std::io;
#[cfg(feature = "native")]
use std::io::Write as _;
use std::path::{Path, PathBuf};
#[cfg(feature = "native")]
use std::sync::atomic::{AtomicU64, Ordering};

use muninn_core::{InsertDateSettings, KanbanDefaults, StateHome};
use serde_json::{Value, json};

use muninn_i18n::{Key as TextKey, Lang, LocaleTag, t};

use crate::BoardSession;
use crate::BoardView;
use crate::accent::AccentChoice;

use crate::{Mode, Scope};

/// Default idle window before autosave, in seconds. The Settings page can
/// tune it between 0.05 and 10 seconds.
pub const DEFAULT_AUTOSAVE_DELAY: f64 = 0.55;

/// Shortest autosave idle window, in seconds.
pub const AUTOSAVE_MIN_DELAY: f64 = 0.05;

/// Longest autosave idle window, in seconds.
pub const AUTOSAVE_MAX_DELAY: f64 = 10.0;

/// How many recently opened vaults are remembered (MRU, newest first).
pub const RECENT_VAULTS_MAX: usize = 5;

/// How many Android SAF tree vaults a settings file remembers (MRU, newest
/// first). A descriptor is small (a URI and a label), so the cap is generous;
/// it only stops a file that keeps a record of every pick from growing.
pub const SAF_VAULTS_MAX: usize = 8;

/// Bit: the persisted Android grant allows reading a SAF tree. Mirrors
/// `GRANT_READ` in `muninn-saf`.
pub const SAF_GRANT_READ: u32 = 1;

/// Bit: the persisted Android grant allows writing a SAF tree. Mirrors
/// `GRANT_WRITE` in `muninn-saf`.
pub const SAF_GRANT_WRITE: u32 = 2;

/// One Android Storage Access Framework vault: a persisted tree grant, not a
/// local folder path.
///
/// `uri` is the `content://` tree URI Android handed back from
/// `ACTION_OPEN_DOCUMENT_TREE`; `label` is the display name the picker
/// reported; `provider` is the URI authority (which document provider owns the
/// tree); `last_opened` is Unix seconds of the last successful open.
///
/// `grant` is the last grant state this app observed, as `SAF_GRANT_READ` /
/// `SAF_GRANT_WRITE` bits. It is a diagnostic, not an authority: Android can
/// drop a tree grant while the app is not running (the folder moved or was
/// deleted), so the settings surface asks Kotlin's `SafVault.grantStatus`
/// again when it draws. A stale read/write bit must never be treated as
/// permission to write. Removing a descriptor releases the grant and never
/// deletes a document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SafVault {
    /// The `content://…/tree/…` URI.
    pub uri: String,
    /// The display name shown in Settings › Vaults.
    pub label: String,
    /// The document provider authority (the URI host).
    pub provider: String,
    /// The last observed `SAF_GRANT_*` bits; re-checked before use.
    pub grant: u32,
    /// Unix seconds of the last successful open, when it has been opened.
    pub last_opened: Option<u64>,
}

impl SafVault {
    /// Whether the last observed grant included reading.
    #[must_use]
    pub fn can_read(&self) -> bool {
        self.grant & SAF_GRANT_READ != 0
    }

    /// Whether the last observed grant included writing.
    #[must_use]
    pub fn can_write(&self) -> bool {
        self.grant & SAF_GRANT_WRITE != 0
    }

    fn to_json(&self) -> Value {
        json!({
            "uri": self.uri,
            "label": self.label,
            "provider": self.provider,
            "grant": self.grant & (SAF_GRANT_READ | SAF_GRANT_WRITE),
            "last_opened": self.last_opened,
        })
    }

    /// One stored descriptor, or `None` when it is not a SAF tree.
    fn from_json(value: &Value) -> Option<SafVault> {
        let uri = value
            .get("uri")
            .and_then(Value::as_str)
            .filter(|uri| uri.starts_with("content://"))?;
        // Mask, do not clamp: clamping would turn an out-of-range value such as
        // 4 into read+write (3), granting permission the descriptor never had.
        let grant = value.get("grant").and_then(Value::as_u64).unwrap_or(0)
            & u64::from(SAF_GRANT_READ | SAF_GRANT_WRITE);
        Some(SafVault {
            uri: uri.to_owned(),
            label: value
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            provider: value
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            grant: grant as u32,
            last_opened: value.get("last_opened").and_then(Value::as_u64),
        })
    }
}

/// The JSON array for [`Settings::saf_vaults`].
fn saf_vaults_json(vaults: &[SafVault]) -> Value {
    Value::Array(vaults.iter().map(SafVault::to_json).collect())
}

/// Serialise a per-vault note-path map (`pinned_notes`, `recent_notes`).
fn vault_lists_json(lists: &BTreeMap<String, Vec<String>>) -> Value {
    let mut object = serde_json::Map::new();
    for (vault, paths) in lists {
        object.insert(vault.clone(), json!(paths));
    }
    Value::Object(object)
}

/// Decode a per-vault note-path map, ignoring corrupt keys/entries, unsafe
/// paths, duplicates and entries past the recent cap. Pinned lists are left
/// uncapped because they are an explicit user choice.
fn load_vault_lists(value: Option<&Value>, cap: Option<usize>) -> BTreeMap<String, Vec<String>> {
    let Some(object) = value.and_then(Value::as_object) else {
        return BTreeMap::new();
    };
    let mut lists = BTreeMap::new();
    for (vault, paths) in object {
        if vault.trim().is_empty() {
            continue;
        }
        let Some(items) = paths.as_array() else {
            continue;
        };
        let mut list: Vec<String> = Vec::new();
        for item in items {
            let Some(rel) = item.as_str().and_then(normalise_note_rel) else {
                continue;
            };
            if !list.contains(&rel) {
                list.push(rel);
                if cap.is_some_and(|cap| list.len() >= cap) {
                    break;
                }
            }
        }
        if !list.is_empty() {
            lists.insert(vault.clone(), list);
        }
    }
    lists
}

/// Load the stored SAF descriptors, dropping anything that is not a
/// `content://` tree, duplicate URIs, and entries past [`SAF_VAULTS_MAX`].
///
/// A file with more than [`SAF_VAULTS_MAX`] entries (hand-edited, or written by
/// a build that knew a larger cap) is not truncated silently: the tail comes
/// back as the second value so [`Settings::saf_vaults_overflow`] can hand it to
/// the host, which releases each Android grant once its bridge is installed
/// ([`State::release_saf_overflow`](crate::State::release_saf_overflow)).
/// Loading is a pure settings-file operation with no Android call, so the
/// release cannot happen here.
fn load_saf_vaults(value: Option<&Value>) -> (Vec<SafVault>, Vec<SafVault>) {
    let Some(items) = value.and_then(Value::as_array) else {
        return (Vec::new(), Vec::new());
    };
    let mut vaults: Vec<SafVault> = Vec::new();
    for item in items {
        if let Some(vault) = SafVault::from_json(item)
            && !vaults.iter().any(|known| known.uri == vault.uri)
        {
            vaults.push(vault);
        }
    }
    let overflow = if vaults.len() > SAF_VAULTS_MAX {
        vaults.split_off(SAF_VAULTS_MAX)
    } else {
        Vec::new()
    };
    (vaults, overflow)
}

/// Default vault-relative folder for daily notes (`YYYY-MM-DD.md`).
pub const DEFAULT_DAILY_NOTES_FOLDER: &str = "Daily";

/// Default vault-relative folder searched for file-based note templates.
pub const DEFAULT_TEMPLATES_FOLDER: &str = "Templates";

/// How many recent notes a vault remembers (newest first).
pub const RECENT_NOTES_MAX: usize = 20;

/// Normalise a vault-relative folder setting. A missing, blank, absolute or
/// escaping value falls back to `default`; `.` and repeated slashes are
/// dropped and Windows separators become `/`.
#[must_use]
pub(crate) fn normalise_note_folder(value: Option<&str>, default: &str) -> String {
    let Some(raw) = value else {
        return default.to_owned();
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return default.to_owned();
    }
    let mut parts = Vec::new();
    let normalised = trimmed.replace('\\', "/");
    for part in normalised.split('/') {
        // Hidden folders are skipped by the vault scan, and `..` would escape
        // the vault, so neither is a useful configured location.
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.starts_with('.')
            || part.chars().any(char::is_control)
        {
            if part == ".." {
                return default.to_owned();
            }
            continue;
        }
        parts.push(part);
    }
    if parts.is_empty() {
        return default.to_owned();
    }
    let folder = parts.join("/");
    if folder.chars().count() > 200 {
        return default.to_owned();
    }
    folder
}

/// Normalise a stored vault-relative note path for the pin/recent lists.
fn normalise_note_rel(rel: &str) -> Option<String> {
    let rel = rel.trim().replace('\\', "/");
    let rel = rel.trim_start_matches('/');
    if rel.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    for part in rel.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.chars().any(char::is_control) {
            return None;
        }
        parts.push(part);
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

/// Longest default note template kept, in characters. The Settings page and
/// the loader both clamp to this so a runaway paste cannot bloat
/// `settings.json` or every note created from it.
pub(crate) const NOTE_TEMPLATE_MAX_CHARS: usize = 4096;

/// Truncate `template` to [`NOTE_TEMPLATE_MAX_CHARS`] without splitting a
/// multi-byte character.
#[must_use]
pub(crate) fn clamp_note_template(template: &str) -> String {
    if template.len() <= NOTE_TEMPLATE_MAX_CHARS {
        return template.to_owned();
    }
    template.chars().take(NOTE_TEMPLATE_MAX_CHARS).collect()
}

/// Distinguishes temp files written by the same process.
#[cfg(feature = "native")]
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Which palette the window follows. `Omarchy` (the default) tracks the
/// shared Omarchy system theme (`~/.local/state/omarchy/current/theme/colors.toml`)
/// and falls back to the system appearance when that file is absent, so
/// non-Omarchy systems see no change. `Follow` is the old "follow the system"
/// behaviour. `Dark`/`Light` pin the appearance.
///
/// Serialized as `"omarchy"` / `"system"` / `"dark"` / `"light"`; a bare
/// boolean (`"true"`/`"false"`) still parses as dark/light for old files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
    #[default]
    Omarchy,
    Follow,
    Dark,
    Light,
}

impl ThemeMode {
    /// Every choice in the order the settings segmented control shows them.
    pub const ALL: [ThemeMode; 4] = [
        ThemeMode::Omarchy,
        ThemeMode::Follow,
        ThemeMode::Dark,
        ThemeMode::Light,
    ];

    #[must_use]
    pub fn id(self) -> u8 {
        match self {
            ThemeMode::Omarchy => 0,
            ThemeMode::Follow => 1,
            ThemeMode::Dark => 2,
            ThemeMode::Light => 3,
        }
    }

    /// Choices when no Omarchy palette is available: the shared file is just
    /// the system appearance in that case, so Omarchy is not a switcher stop.
    pub const WITHOUT_OMARCHY: [ThemeMode; 3] =
        [ThemeMode::Follow, ThemeMode::Dark, ThemeMode::Light];

    /// The next stop for the theme button, from the same table the Settings
    /// segmented control shows. When no Omarchy palette exists, Omarchy is
    /// absent from the table, so the first click reaches a real choice (Dark)
    /// instead of a no-op System stop.
    #[must_use]
    pub fn next_visible(self, omarchy_available: bool) -> ThemeMode {
        let stops: &[ThemeMode] = if omarchy_available {
            &Self::ALL
        } else {
            &Self::WITHOUT_OMARCHY
        };
        let at = stops.iter().position(|mode| *mode == self).unwrap_or(0);
        stops[(at + 1) % stops.len()]
    }

    #[must_use]
    pub fn as_key(self) -> &'static str {
        match self {
            ThemeMode::Omarchy => "omarchy",
            ThemeMode::Follow => "system",
            ThemeMode::Dark => "dark",
            ThemeMode::Light => "light",
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::Omarchy => t(TextKey::SettingsThemeOmarchy),
            ThemeMode::Follow => t(TextKey::SettingsThemeSystem),
            ThemeMode::Dark => t(TextKey::SettingsThemeDark),
            ThemeMode::Light => t(TextKey::SettingsThemeLight),
        }
    }
}

/// The stored spelling for a persisted `theme` value. A bare boolean is
/// accepted for forward/backward compatibility.
fn parse_theme_mode(value: Option<&str>) -> ThemeMode {
    match value {
        Some("dark") => ThemeMode::Dark,
        Some("light") => ThemeMode::Light,
        Some("omarchy") => ThemeMode::Omarchy,
        Some("system") => ThemeMode::Follow,
        Some(other) => match other.parse::<bool>() {
            Ok(true) => ThemeMode::Dark,
            Ok(false) => ThemeMode::Light,
            Err(_) => ThemeMode::default(),
        },
        None => ThemeMode::default(),
    }
}

/// The UI language choice (Settings › Appearance).
///
/// Serialized as `"ui_language": "system" | "<bcp47 tag>"`, such as
/// `"system"` or `"en-US"`. [`LanguageChoice::System`] is the default and
/// follows the OS locale; only an explicit choice is persisted as a tag, so a
/// settings file written by an older build (no key) loads as System.
///
/// Loading is deliberately forgiving: an unknown spelling, a tag for a
/// language this build does not ship (a settings file copied from a newer
/// build (for example a future tag), a number, or a malformed value
/// all load as System. Falling back to the OS or English is safer than
/// refusing to start, and matches how the other settings enums decode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LanguageChoice {
    /// Follow the OS locale, falling back to English.
    #[default]
    System,
    /// An explicit language, which stays selected across restarts.
    Language(Lang),
}

impl LanguageChoice {
    /// The stored spelling: `"system"`, else the language's BCP 47 tag.
    #[must_use]
    pub const fn as_key(self) -> &'static str {
        match self {
            LanguageChoice::System => "system",
            LanguageChoice::Language(lang) => lang.tag(),
        }
    }

    /// Parse the `ui_language` value. Missing and unknown values are
    /// [`LanguageChoice::System`]; a known tag must name a shipped language,
    /// otherwise it is unknown too (see the type docs).
    #[must_use]
    pub fn from_key(value: Option<&str>) -> LanguageChoice {
        match value {
            Some(tag) if tag != "system" => Lang::from_tag(tag)
                .map_or(LanguageChoice::System, |lang| {
                    LanguageChoice::Language(lang)
                }),
            _ => LanguageChoice::System,
        }
    }

    /// The picker's label: catalog copy for System, the endonym otherwise.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            LanguageChoice::System => t(TextKey::SettingsAppearanceLanguageSystem),
            LanguageChoice::Language(lang) => lang.endonym(),
        }
    }

    /// Position in the picker: System, then [`Lang::SHIPPED`] in order.
    #[must_use]
    pub fn index(self) -> usize {
        match self {
            LanguageChoice::System => 0,
            LanguageChoice::Language(lang) => Lang::SHIPPED
                .iter()
                .position(|shipped| *shipped == lang)
                .map_or(0, |index| index + 1),
        }
    }

    /// The choice at a picker position. Out-of-range positions, and a
    /// non-shipped language (only reachable from a test), are System.
    #[must_use]
    pub fn from_index(index: usize) -> LanguageChoice {
        index
            .checked_sub(1)
            .and_then(|position| Lang::SHIPPED.get(position))
            .map_or(LanguageChoice::System, |lang| {
                LanguageChoice::Language(*lang)
            })
    }

    /// The language to draw in: an explicit choice as-is, System as the
    /// detected locale when this build ships it, else English.
    ///
    /// `detected` is a parameter rather than an environment read so tests can
    /// exercise System without mutating the process environment. The app
    /// passes [`muninn_i18n::system_locale`].
    #[must_use]
    pub fn resolve(self, detected: Option<LocaleTag>) -> Lang {
        match self {
            LanguageChoice::System => detected
                .and_then(|tag| Lang::from_tag(tag.tag()))
                .unwrap_or(Lang::EnUs),
            LanguageChoice::Language(lang) => lang,
        }
    }
}

/// How much space the interface uses (Settings › Appearance).
///
/// Serialized as `"compact"` / `"comfortable"` / `"spacious"`. A missing or
/// unknown value, including every file written before this setting existed,
/// loads as [`Density::Comfortable`] — the spacing every screen had before the
/// setting existed — so an upgrade never changes the layout by itself.
///
/// [`Density::scale`] is applied only to content spacing (padding and gaps),
/// never to touch targets, safe areas, reading widths or graph geometry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Density {
    /// Tighter padding and gaps. Touch targets keep their 48 pt floor.
    Compact,
    /// The original spacing, and the default for old files.
    #[default]
    Comfortable,
    /// Roomier padding and gaps.
    Spacious,
}

impl Density {
    /// Every choice in the order the settings radiogroup shows them.
    pub const ALL: [Density; 3] = [Density::Compact, Density::Comfortable, Density::Spacious];

    #[must_use]
    pub fn as_key(self) -> &'static str {
        match self {
            Density::Compact => "compact",
            Density::Comfortable => "comfortable",
            Density::Spacious => "spacious",
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Density::Compact => t(TextKey::SettingsDensityCompact),
            Density::Comfortable => t(TextKey::SettingsDensityComfortable),
            Density::Spacious => t(TextKey::SettingsDensitySpacious),
        }
    }

    /// Position in [`Density::ALL`], for the radiogroup.
    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|density| *density == self)
            .unwrap_or(1)
    }

    /// Parse a persisted `density` value. Unknown values fall back to
    /// [`Density::Comfortable`], as a missing key does.
    #[must_use]
    pub fn from_key(value: Option<&str>) -> Density {
        match value {
            Some("compact") => Density::Compact,
            Some("spacious") => Density::Spacious,
            _ => Density::Comfortable,
        }
    }

    /// The multiplier content spacing uses. [`Density::Comfortable`] is
    /// exactly 1.0, so today's spacing is byte-identical. Compact is 0.65 so
    /// its note page gutters and list insets are clearly tighter.
    #[must_use]
    pub fn scale(self) -> f32 {
        match self {
            Density::Compact => 0.65,
            Density::Comfortable => 1.0,
            Density::Spacious => 1.2,
        }
    }

    /// `base` scaled to this density. Comfortable returns `base` unchanged,
    /// so call sites that adopt it keep their old numbers exactly. The result
    /// stays fractional: rounding used to make every 1 pt and 2 pt gap
    /// identical across all three choices, so small content rhythm never
    /// changed on most pages.
    #[must_use]
    pub fn spacing(self, base: f32) -> f32 {
        base * self.scale()
    }
}

/// Non-secret sync preferences. Access tokens never belong in this struct.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncPrefs {
    /// Set when the stored object cannot be trusted. Sync stays off.
    pub disabled_reason: Option<String>,
    pub github_client_id: String,
    pub google_client_id: String,
    pub vaults: Vec<VaultSyncBinding>,
}

/// One provider binding for one canonical vault. The credential store key is
/// `provider + binding_id`; the secret itself is not here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VaultSyncBinding {
    pub identity: String,
    pub provider: String,
    pub binding_id: String,
    pub account: String,
    pub github_owner: String,
    pub github_repo: String,
    pub github_branch: String,
    pub github_prefix: String,
    /// Store name inside the app's Drive data folder. Devices that share a
    /// vault use the same name.
    pub drive_store: String,
    /// `host` or `peer`. Empty for other providers.
    pub tailnet_role: String,
    /// Peer: the host's full MagicDNS name, for example `minis.tail1234.ts.net`.
    pub tailnet_host: String,
    /// Host: loopback port that `tailscale serve` proxies to.
    pub tailnet_port: u16,
    /// Host: optional comma-separated `Tailscale-User-Login` allow-list.
    pub tailnet_allowed: String,
    pub last_success_unix_ms: Option<u64>,
    pub last_head: String,
}

impl SyncPrefs {
    fn to_json(&self) -> Value {
        json!({
            "version": 1,
            "disabled_reason": self.disabled_reason,
            "github_client_id": self.github_client_id,
            "google_client_id": self.google_client_id,
            "vaults": self.vaults.iter().map(VaultSyncBinding::to_json).collect::<Vec<_>>(),
        })
    }

    fn from_value(value: Option<&Value>) -> Self {
        let Some(value) = value else {
            return Self::default();
        };
        if !value.is_object() {
            return Self::invalid(t(TextKey::SyncErrorSettingsNotObject));
        }
        if value.get("version").and_then(Value::as_u64) != Some(1) {
            return Self::invalid(t(TextKey::SyncErrorSettingsVersion));
        }
        let mut prefs = Self {
            disabled_reason: value
                .get("disabled_reason")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_owned),
            github_client_id: value
                .get("github_client_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            google_client_id: value
                .get("google_client_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            vaults: Vec::new(),
        };
        let Some(vaults) = value.get("vaults").and_then(Value::as_array) else {
            return Self::invalid(t(TextKey::SyncErrorSettingsVaultList));
        };
        for item in vaults {
            match VaultSyncBinding::from_value(item) {
                Some(binding) => prefs.vaults.push(binding),
                None => {
                    prefs.disabled_reason =
                        Some(t(TextKey::SyncErrorSettingsBindingInvalid).to_owned());
                    prefs.vaults.clear();
                    return prefs;
                }
            }
        }
        prefs
    }

    fn invalid(reason: &str) -> Self {
        Self {
            disabled_reason: Some(reason.to_owned()),
            ..Self::default()
        }
    }
}

impl VaultSyncBinding {
    fn to_json(&self) -> Value {
        json!({
            "identity": self.identity,
            "provider": self.provider,
            "binding_id": self.binding_id,
            "account": self.account,
            "github_owner": self.github_owner,
            "github_repo": self.github_repo,
            "github_branch": self.github_branch,
            "github_prefix": self.github_prefix,
            "drive_store": self.drive_store,
            "tailnet_role": self.tailnet_role,
            "tailnet_host": self.tailnet_host,
            "tailnet_port": self.tailnet_port,
            "tailnet_allowed": self.tailnet_allowed,
            "last_success_unix_ms": self.last_success_unix_ms,
            "last_head": self.last_head,
        })
    }

    fn from_value(value: &Value) -> Option<Self> {
        let provider = value.get("provider").and_then(Value::as_str)?;
        if provider != "github" && provider != "google_drive" && provider != "tailscale" {
            return None;
        }
        let text = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned()
        };
        let tailnet_role = text("tailnet_role");
        if provider == "tailscale" && tailnet_role != "host" && tailnet_role != "peer" {
            return None;
        }
        let binding_id = value.get("binding_id").and_then(Value::as_str)?;
        if binding_id.len() < 8 {
            return None;
        }
        Some(Self {
            identity: value.get("identity").and_then(Value::as_str)?.to_owned(),
            provider: provider.to_owned(),
            binding_id: binding_id.to_owned(),
            account: value
                .get("account")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            github_owner: value
                .get("github_owner")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            github_repo: value
                .get("github_repo")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            github_branch: value
                .get("github_branch")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            github_prefix: value
                .get("github_prefix")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            drive_store: value
                .get("drive_store")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            tailnet_role,
            tailnet_host: text("tailnet_host"),
            tailnet_port: value
                .get("tailnet_port")
                .and_then(Value::as_u64)
                .and_then(|port| u16::try_from(port).ok())
                .unwrap_or(0),
            tailnet_allowed: text("tailnet_allowed"),
            last_success_unix_ms: value.get("last_success_unix_ms").and_then(Value::as_u64),
            last_head: value
                .get("last_head")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
        })
    }
}

/// The Reduce motion preference (Settings › Graph).
///
/// Serialized as `"system"` / `"on"` / `"off"`. A missing or unknown value,
/// including every file written before this setting existed, loads as
/// [`ReduceMotion::System`].
///
/// [`ReduceMotion::resolve`] is the one rule for whether motion is reduced:
/// `MUNINN_REDUCED_MOTION` forces it on (for tests, CI and scripted demos)
/// whatever is chosen here; otherwise `On` and `Off` pin it and `System`
/// follows the operating system's reduce-motion preference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReduceMotion {
    #[default]
    System,
    On,
    Off,
}

impl ReduceMotion {
    /// Every choice in the order the settings segmented control shows them.
    pub const ALL: [ReduceMotion; 3] = [ReduceMotion::System, ReduceMotion::On, ReduceMotion::Off];

    #[must_use]
    pub fn as_key(self) -> &'static str {
        match self {
            ReduceMotion::System => "system",
            ReduceMotion::On => "on",
            ReduceMotion::Off => "off",
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            ReduceMotion::System => t(TextKey::SettingsMotionSystem),
            ReduceMotion::On => t(TextKey::SettingsMotionOn),
            ReduceMotion::Off => t(TextKey::SettingsMotionOff),
        }
    }

    /// Position in [`ReduceMotion::ALL`].
    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|mode| *mode == self).unwrap_or(0)
    }

    #[must_use]
    pub fn from_key(value: Option<&str>) -> ReduceMotion {
        match value {
            Some("on") => ReduceMotion::On,
            Some("off") => ReduceMotion::Off,
            _ => ReduceMotion::System,
        }
    }

    /// Whether motion is reduced, given `env_forced` (`MUNINN_REDUCED_MOTION`
    /// is set) and `system` (the OS preference). The environment flag can
    /// only force reduced motion on; it never turns motion back on.
    #[must_use]
    pub fn resolve(self, env_forced: bool, system: bool) -> bool {
        env_forced
            || match self {
                ReduceMotion::System => system,
                ReduceMotion::On => true,
                ReduceMotion::Off => false,
            }
    }
}

/// The knowledge-graph effect preset (Settings › Graph).
///
/// The preset picks one `rune-fx` family for **both** treatments the graph
/// needs: the node border (selection and direct neighbours) and the active
/// edge line. Keeping the two in one family is what makes a preset read as a
/// single style rather than two unrelated effects.
///
/// Serialized as `"classic"` / `"electric"` / `"off"` (`"minimal"` is accepted
/// on load and written back as `"off"`). A missing or unknown value, including
/// every file written before this setting existed, loads as
/// [`GraphEffects::Classic`] — today's graph look — so an upgrade never
/// changes the picture by itself.
///
/// A `Glow` preset is deliberately absent: `rune-fx`'s glow family only draws
/// a rounded-rect bloom, so it can treat the node border but not an arbitrary
/// (diagonal) edge segment. Offering it would mean faking one of the pair.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GraphEffects {
    /// Solid lines and the accent card: the original graph look.
    #[default]
    Classic,
    /// Electric arcs on edges and an electric border on the selection and its
    /// direct neighbours, all from `rune_fx::ElectricStyle`.
    Electric,
    /// Plain lines, no effect layers (`"off"` in `settings.json`, also
    /// accepted as the legacy key `"minimal"`).
    Off,
}

impl GraphEffects {
    /// Every choice in the order the settings segmented control shows them.
    pub const ALL: [GraphEffects; 3] = [
        GraphEffects::Classic,
        GraphEffects::Electric,
        GraphEffects::Off,
    ];

    #[must_use]
    pub fn as_key(self) -> &'static str {
        match self {
            GraphEffects::Classic => "classic",
            GraphEffects::Electric => "electric",
            GraphEffects::Off => "off",
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            GraphEffects::Classic => t(TextKey::SettingsEffectsClassic),
            GraphEffects::Electric => t(TextKey::SettingsEffectsElectric),
            GraphEffects::Off => t(TextKey::SettingsEffectsOff),
        }
    }

    /// Position in [`GraphEffects::ALL`], for the segmented control.
    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|mode| *mode == self).unwrap_or(0)
    }

    /// Parse a persisted `graph_effects` value. Unknown values fall back to
    /// [`GraphEffects::Classic`], as a missing key does.
    #[must_use]
    pub fn from_key(value: Option<&str>) -> GraphEffects {
        match value {
            Some("electric") => GraphEffects::Electric,
            Some("off") | Some("minimal") => GraphEffects::Off,
            _ => GraphEffects::Classic,
        }
    }
}

/// How strong the graph effects are (Settings › Graph).
///
/// The graph effect preset ([`GraphEffects`]) picks the effect family; this
/// picks how much of it to draw. The compositor scales the arc's amplitude,
/// glow, forks and strand count with [`GraphEffectIntensity::scale`], so the
/// same preset reads as a faint shimmer, today's picture, or a brighter storm.
///
/// Serialized as `"subtle"` / `"balanced"` / `"intense"`. A missing or unknown
/// value, including every file written before this setting existed, loads as
/// [`GraphEffectIntensity::Balanced`] — a multiplier of 1.0, so an upgrade
/// never changes the picture by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GraphEffectIntensity {
    /// Quiet: thin arcs, little glow, one strand.
    Subtle,
    /// The original look, and the default for old files.
    #[default]
    Balanced,
    /// Bright: wide arcs, more glow and forks (strands stay within the
    /// compositor's 1..=3 limit).
    Intense,
}

impl GraphEffectIntensity {
    /// Every choice in the order the settings segmented control shows them.
    pub const ALL: [GraphEffectIntensity; 3] = [
        GraphEffectIntensity::Subtle,
        GraphEffectIntensity::Balanced,
        GraphEffectIntensity::Intense,
    ];

    #[must_use]
    pub fn as_key(self) -> &'static str {
        match self {
            GraphEffectIntensity::Subtle => "subtle",
            GraphEffectIntensity::Balanced => "balanced",
            GraphEffectIntensity::Intense => "intense",
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            GraphEffectIntensity::Subtle => t(TextKey::SettingsIntensitySubtle),
            GraphEffectIntensity::Balanced => t(TextKey::SettingsIntensityBalanced),
            GraphEffectIntensity::Intense => t(TextKey::SettingsIntensityIntense),
        }
    }

    /// Position in [`GraphEffectIntensity::ALL`], for the segmented control.
    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|level| *level == self)
            .unwrap_or(1)
    }

    /// Parse a persisted `graph_effect_intensity` value. Unknown values fall
    /// back to [`GraphEffectIntensity::Balanced`], as a missing key does.
    #[must_use]
    pub fn from_key(value: Option<&str>) -> GraphEffectIntensity {
        match value {
            Some("subtle") => GraphEffectIntensity::Subtle,
            Some("intense") => GraphEffectIntensity::Intense,
            _ => GraphEffectIntensity::Balanced,
        }
    }

    /// The multiplier the FX compositor applies to the effect's shape and
    /// glow. [`GraphEffectIntensity::Balanced`] is exactly 1.0.
    #[must_use]
    pub fn scale(self) -> f32 {
        match self {
            GraphEffectIntensity::Subtle => 0.55,
            GraphEffectIntensity::Balanced => 1.0,
            GraphEffectIntensity::Intense => 1.65,
        }
    }
}

/// How Read mode presents a note's leading YAML frontmatter.
///
/// #561: the notes on disk are never rewritten in any mode. `Visible` shows a
/// collapsible, read-only Properties section above the Markdown body; `Hidden`
/// omits the section entirely; `RawSource` shows the original frontmatter lines
/// verbatim in the same section. Serialized as `"visible"` / `"hidden"` /
/// `"raw"`, defaulting to `"visible"` for files saved before the setting
/// existed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PropertiesVisibility {
    /// Show the parsed properties section above the body.
    #[default]
    Visible,
    /// Omit the properties section.
    Hidden,
    /// Show the original frontmatter text above the body.
    RawSource,
}

impl PropertiesVisibility {
    /// Every choice in the order the Settings segmented control shows them.
    pub const ALL: [PropertiesVisibility; 3] = [
        PropertiesVisibility::Visible,
        PropertiesVisibility::Hidden,
        PropertiesVisibility::RawSource,
    ];

    /// The persisted key for this choice.
    #[must_use]
    pub fn as_key(self) -> &'static str {
        match self {
            PropertiesVisibility::Visible => "visible",
            PropertiesVisibility::Hidden => "hidden",
            PropertiesVisibility::RawSource => "raw",
        }
    }

    /// The localized label in Settings.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            PropertiesVisibility::Visible => t(TextKey::SettingsPropertiesVisible),
            PropertiesVisibility::Hidden => t(TextKey::SettingsPropertiesHidden),
            PropertiesVisibility::RawSource => t(TextKey::SettingsPropertiesRaw),
        }
    }

    /// Position in [`PropertiesVisibility::ALL`], for the segmented control.
    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|mode| *mode == self).unwrap_or(0)
    }

    /// Parse a persisted `properties_visibility` value. Unknown values fall
    /// back to [`PropertiesVisibility::Visible`], as a missing key does.
    #[must_use]
    pub fn from_key(value: Option<&str>) -> PropertiesVisibility {
        match value {
            Some("hidden") => PropertiesVisibility::Hidden,
            Some("raw") => PropertiesVisibility::RawSource,
            _ => PropertiesVisibility::Visible,
        }
    }
}

/// Preferences shared by every vault.
///
/// `theme` picks the palette source (see [`ThemeMode`]). `collapsed` and the
/// mode/scope/last-note fields are written whenever the user changes them, so
/// a restart restores the session without a separate "save workspace" step.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Which palette the window follows; restored by [`State`](crate::State).
    pub theme: ThemeMode,
    /// Settings › Appearance › Accent. Defaults to [`AccentChoice::Blue`], so
    /// old files and fresh installs keep today's accent tokens.
    pub accent: AccentChoice,
    /// Collapsed sidebar folders (vault-relative, `""` for the root).
    pub collapsed: Vec<String>,
    /// Most recently opened vault, if any.
    pub last_vault: Option<PathBuf>,
    /// Vault-relative path of the note that was open when the session ended.
    pub selected_rel: Option<String>,
    pub mode: Mode,
    pub scope: Scope,
    /// Idle seconds before autosave. Defaults to [`DEFAULT_AUTOSAVE_DELAY`].
    pub autosave_delay: f64,
    /// Recent vaults, most recently opened first, capped at
    /// [`RECENT_VAULTS_MAX`].
    pub recent_vaults: Vec<PathBuf>,
    /// Android SAF tree vaults the person has chosen, newest first, capped at
    /// [`SAF_VAULTS_MAX`]. Android only: a descriptor is a persisted URI grant,
    /// not a path. The synthetic root of the open tree is written to
    /// `last_vault` so a relaunch can restore it, but it is never a local
    /// folder path and it never enters `recent_vaults`.
    pub saf_vaults: Vec<SafVault>,
    /// SAF descriptors a loaded file held past [`SAF_VAULTS_MAX`], oldest
    /// first. Never serialised: the host releases each one's Android grant and
    /// the next save rewrites the file without them. Empty on every path that
    /// did not load an over-long list.
    pub saf_vaults_overflow: Vec<SafVault>,
    /// Markdown inserted at the top of each new note, exactly as typed (a
    /// missing trailing newline is added when the note is created). Empty —
    /// the default — keeps the original heading-only note body. Clamped to
    /// 4096 characters.
    pub note_template: String,
    /// Vault-relative folder for daily notes (`YYYY-MM-DD.md`). Defaults to
    /// [`DEFAULT_DAILY_NOTES_FOLDER`]; a blank or invalid stored value falls
    /// back to that default.
    pub daily_notes_folder: String,
    /// Vault-relative folder searched for file-based note templates. Defaults
    /// to [`DEFAULT_TEMPLATES_FOLDER`]; invalid stored values fall back to it.
    pub templates_folder: String,
    /// Pinned note paths per vault, keyed by the stable vault id. Paths are
    /// vault-relative and never rewrite note bytes.
    pub pinned_notes: BTreeMap<String, Vec<String>>,
    /// Recent note paths per vault, newest first, capped at
    /// [`RECENT_NOTES_MAX`].
    pub recent_notes: BTreeMap<String, Vec<String>>,
    /// Per-vault sync bindings. Tokens are not stored here.
    pub sync: SyncPrefs,
    /// Settings › Graph › Reduce motion. Defaults to [`ReduceMotion::System`].
    pub reduce_motion: ReduceMotion,
    /// Settings › Appearance › Show tray icon. Off by default; files saved
    /// before the setting existed load as off.
    pub tray_icon: bool,
    /// Settings › Appearance › Close to tray. Off by default. Closing the
    /// window hides it only while this is on and a tray icon was created.
    pub close_to_tray: bool,
    /// Settings › Appearance › Start Muninn at login. Off by default.
    pub auto_start: bool,
    /// Settings › Appearance › the global show-Muninn shortcut. Off by default.
    pub show_shortcut: bool,
    /// Board slice 3: the board open when the session ended and its view
    /// (`{"rel": …, "eye": [x, y], "zoom": z}`). Files saved before boards
    /// load as `None`.
    pub board: Option<BoardSession>,
    /// Board slice 7: an open board with unsaved drawing is saved once it
    /// rests. On by default; `"board_autosave": false` in `settings.json`
    /// leaves saving to `⌘S` (and the quit save).
    pub board_autosave: bool,
    /// Kanban slice 2: the vault-relative path of the kanban note last shown
    /// in Kanban mode. Files saved before kanbans load as `None`.
    pub kanban: Option<String>,
    /// Kanban slice 7: unsaved kanban edits are saved once they rest, as a
    /// board's are. On by default; `"kanban_autosave": false` in
    /// `settings.json` leaves saving to `⌘S` (and the quit save).
    pub kanban_autosave: bool,
    /// Kanban slice 9: app-wide board defaults, used when a board's settings
    /// footer does not set a key. The object is absent until the user sets
    /// one, which means every built-in default.
    pub kanban_defaults: KanbanDefaults,
    /// Settings › Editor: the date/time formats and month/weekday names the
    /// Insert date and Insert time commands use. Empty names follow the app
    /// language; empty formats keep the built-in ones.
    pub insert_dates: InsertDateSettings,
    /// Settings › Graph › Graph effects. Defaults to [`GraphEffects::Classic`]
    /// so existing files and fresh installs keep today's look.
    pub graph_effects: GraphEffects,
    /// Settings › Graph › Graph effect intensity. Defaults to
    /// [`GraphEffectIntensity::Balanced`], the look every file had before the
    /// setting existed.
    pub graph_effect_intensity: GraphEffectIntensity,
    /// Settings › Appearance › Language. Defaults to
    /// [`LanguageChoice::System`], so a fresh install follows the OS locale;
    /// only an explicit pick is persisted as a tag.
    pub ui_language: LanguageChoice,
    /// Settings › Appearance › Density. Defaults to [`Density::Comfortable`],
    /// the spacing every file had before the setting existed.
    pub density: Density,
    /// Settings › Editor › Note properties in Read mode. Defaults to
    /// [`PropertiesVisibility::Visible`] so frontmatter gets a read-only
    /// Properties section out of the box (#561).
    pub properties_visibility: PropertiesVisibility,
    /// Settings › Updates › Check for updates. On by default (the notify-only
    /// release check); `false` makes no network request at all. The settings
    /// toggle that flips it arrives with the banner.
    pub check_for_updates: bool,
    /// Settings › Editor › Recognize text in images. Off by default; native
    /// builds only. The browser never reads or writes this flag.
    pub recognize_text_in_images: bool,
    /// Unix seconds of the last completed update check, or `None` before the
    /// first one. Written by the check's caller, never by this module.
    pub last_update_check: Option<u64>,
    /// The version named by the last banner the user saw, so the same release
    /// does not notify twice. The UI writes it.
    pub last_seen_version: Option<String>,
    /// A version the user chose to skip; the UI suppresses that banner until a
    /// newer release appears.
    pub skip_version: Option<String>,
    /// The releases API's ETag from the last check, sent back as
    /// `If-None-Match` so an unchanged release costs a 304.
    pub update_etag: Option<String>,
    /// Consecutive failed update checks. Reset on success; drives the bounded
    /// backoff (one hour doubling to one day).
    pub update_failures: u32,
    /// Unix seconds when the next check is due. Set by
    /// [`next_due`](crate::update::next_due) after success or
    /// [`backoff_until`](crate::update::backoff_until) after a failure.
    pub update_next_check: Option<u64>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Omarchy,
            accent: AccentChoice::Blue,
            collapsed: Vec::new(),
            last_vault: None,
            selected_rel: None,
            mode: Mode::Editor,
            scope: Scope::Global,
            autosave_delay: DEFAULT_AUTOSAVE_DELAY,
            recent_vaults: Vec::new(),
            saf_vaults: Vec::new(),
            saf_vaults_overflow: Vec::new(),
            note_template: String::new(),
            daily_notes_folder: DEFAULT_DAILY_NOTES_FOLDER.to_owned(),
            templates_folder: DEFAULT_TEMPLATES_FOLDER.to_owned(),
            pinned_notes: BTreeMap::new(),
            recent_notes: BTreeMap::new(),
            sync: SyncPrefs::default(),
            reduce_motion: ReduceMotion::System,
            tray_icon: false,
            close_to_tray: false,
            auto_start: false,
            show_shortcut: false,
            board: None,
            board_autosave: true,
            kanban: None,
            kanban_autosave: true,
            kanban_defaults: KanbanDefaults::default(),
            insert_dates: InsertDateSettings::default(),
            graph_effects: GraphEffects::Classic,
            graph_effect_intensity: GraphEffectIntensity::Balanced,
            ui_language: LanguageChoice::System,
            density: Density::Comfortable,
            properties_visibility: PropertiesVisibility::Visible,
            check_for_updates: true,
            recognize_text_in_images: false,
            last_update_check: None,
            last_seen_version: None,
            skip_version: None,
            update_etag: None,
            update_failures: 0,
            update_next_check: None,
        }
    }
}

impl Settings {
    /// Load the settings for the user's real config directory.
    #[must_use]
    pub fn load() -> Settings {
        Self::load_from(&config_home())
    }

    /// Load from an explicit config root (the directory that contains
    /// `muninn/settings.json`). Tests use this to stay out of the user's files.
    ///
    /// A missing, unreadable or corrupt file is not an error: defaults are the
    /// safe startup state.
    ///
    /// native: the desktop reads `$XDG_CONFIG_HOME/muninn/settings.json`. The
    /// browser twin reads the same JSON from the registered state home (#240
    /// slice 6d).
    #[cfg(feature = "native")]
    #[must_use]
    pub fn load_from(config_home: &Path) -> Settings {
        let Ok(text) = fs::read_to_string(settings_path(config_home)) else {
            return Self::default();
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            return Self::default();
        };
        Self::from_value(&value)
    }

    /// The browser reads its settings from the registered state home (#240
    /// slice 6d). A first run — no key yet, or no state home at all — is the
    /// documented default model, exactly as a missing file is on the desktop.
    #[cfg(not(feature = "native"))]
    #[must_use]
    pub fn load_from(_config_home: &Path) -> Settings {
        web_load(crate::state_home::registered().as_deref())
    }

    /// Persist below an explicit config root.
    ///
    /// native: the XDG config directory, byte for byte as before. The browser
    /// twin writes the same JSON to the registered state home (#240 slice 6d).
    #[cfg(feature = "native")]
    pub fn save_to(&self, config_home: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(&self.to_value())?;
        atomic_write(&settings_path(config_home), &bytes)
    }

    /// The browser writes `settings.json` into the registered state home
    /// (#240 slice 6d) and leaves the mirror to the poll loop's drain. The
    /// in-memory [`Settings`] stays the model between drains; a browser with no
    /// state home (OPFS could not be mounted) keeps it in memory and reports
    /// success, because a settings write must never interrupt editing.
    #[cfg(not(feature = "native"))]
    pub fn save_to(&self, _config_home: &Path) -> io::Result<()> {
        web_save(crate::state_home::registered().as_deref(), self)
    }

    /// The settings file's JSON, shared by both hosts so the browser cannot
    /// drift from the desktop's format.
    fn to_value(&self) -> Value {
        let delay = if self.autosave_delay.is_finite() {
            self.autosave_delay
                .clamp(AUTOSAVE_MIN_DELAY, AUTOSAVE_MAX_DELAY)
        } else {
            DEFAULT_AUTOSAVE_DELAY
        };
        let mut value = json!({
            "theme": self.theme.as_key(),
            "accent": self.accent.as_key(),
            "collapsed": self.collapsed,
            "last_vault": self
                .last_vault
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned()),
            "selected_rel": self.selected_rel,
            "mode": self.mode.as_key(),
            "scope": self.scope.as_key(),
            "autosave_delay": delay,
            "recent_vaults": self
                .recent_vaults
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            "saf_vaults": saf_vaults_json(&self.saf_vaults),
            "note_template": clamp_note_template(&self.note_template),
            "daily_notes_folder": self.daily_notes_folder,
            "templates_folder": self.templates_folder,
            "pinned_notes": vault_lists_json(&self.pinned_notes),
            "recent_notes": vault_lists_json(&self.recent_notes),
            "sync": self.sync.to_json(),
            "reduce_motion": self.reduce_motion.as_key(),
            "tray_icon": self.tray_icon,
            "close_to_tray": self.close_to_tray,
            "auto_start": self.auto_start,
            "show_shortcut": self.show_shortcut,
            "board_autosave": self.board_autosave,
            "kanban": self.kanban,
            "kanban_autosave": self.kanban_autosave,
            "insert_dates": self.insert_dates.to_json(),
            "graph_effects": self.graph_effects.as_key(),
            "graph_effect_intensity": self.graph_effect_intensity.as_key(),
            "ui_language": self.ui_language.as_key(),
            "density": self.density.as_key(),
            "properties_visibility": self.properties_visibility.as_key(),
            "check_for_updates": self.check_for_updates,
            "recognize_text_in_images": self.recognize_text_in_images,
            "last_update_check": self.last_update_check,
            "last_seen_version": self.last_seen_version,
            "skip_version": self.skip_version,
            "update_etag": self.update_etag,
            "update_failures": self.update_failures,
            "update_next_check": self.update_next_check,
            "board": self.board.as_ref().map(|b| {
                let mut value = json!({ "rel": b.rel });
                if let Some(view) = b.view {
                    value["eye"] = json!(view.eye);
                    value["zoom"] = json!(view.zoom);
                }
                value
            }),
        });
        // An absent `kanban_defaults` is the same as an empty one; keeping it
        // out of old files means a settings write changes only what it must.
        if !self.kanban_defaults.is_empty() {
            value["kanban_defaults"] = self.kanban_defaults.to_json();
        }
        value
    }

    /// Promote `path` to the front of the recent-vault list, de-duplicating and
    /// capping the list. Comparison is lexical: the app always records the path
    /// it just opened, so a vault cannot appear twice under two spellings that
    /// differ only by `..` unless the user actually typed both.
    pub fn push_recent(&mut self, path: &Path) {
        let path = path.to_path_buf();
        self.recent_vaults.retain(|known| known != &path);
        self.recent_vaults.insert(0, path);
        self.recent_vaults.truncate(RECENT_VAULTS_MAX);
    }

    /// The pinned note paths for `vault`, in pin order.
    #[must_use]
    pub fn pinned_for(&self, vault: &str) -> &[String] {
        self.pinned_notes.get(vault).map_or(&[], Vec::as_slice)
    }

    /// The recent note paths for `vault`, newest first.
    #[must_use]
    pub fn recents_for(&self, vault: &str) -> &[String] {
        self.recent_notes.get(vault).map_or(&[], Vec::as_slice)
    }

    /// Pin `rel` for `vault`. Returns whether it was newly pinned.
    pub fn pin_note(&mut self, vault: &str, rel: &str) -> bool {
        let Some(rel) = normalise_note_rel(rel) else {
            return false;
        };
        let list = self.pinned_notes.entry(vault.to_owned()).or_default();
        if list.contains(&rel) {
            return false;
        }
        list.push(rel);
        true
    }

    /// Unpin `rel` for `vault`. Returns whether it was pinned.
    pub fn unpin_note(&mut self, vault: &str, rel: &str) -> bool {
        let Some(rel) = normalise_note_rel(rel) else {
            return false;
        };
        let Some(list) = self.pinned_notes.get_mut(vault) else {
            return false;
        };
        let before = list.len();
        list.retain(|path| path != &rel);
        let changed = list.len() != before;
        let empty = list.is_empty();
        if empty {
            self.pinned_notes.remove(vault);
        }
        changed
    }

    /// Promote `rel` to the front of the recent list for `vault`, de-duplicating
    /// and capping at [`RECENT_NOTES_MAX`].
    pub fn push_recent_note(&mut self, vault: &str, rel: &str) {
        let Some(rel) = normalise_note_rel(rel) else {
            return;
        };
        let list = self.recent_notes.entry(vault.to_owned()).or_default();
        list.retain(|path| path != &rel);
        list.insert(0, rel);
        list.truncate(RECENT_NOTES_MAX);
    }

    /// Promote a SAF tree to the front of its list, de-duplicating by URI and
    /// capping the list. Only a `content://` tree is accepted: a local path in
    /// this list would be a second, conflicting vault contract.
    ///
    /// Returns the descriptors the [`SAF_VAULTS_MAX`] cap dropped, oldest
    /// first. Each one is a persisted Android grant: the caller must release
    /// them (with `muninn_android_saf::release_tree`) or the grant outlives the
    /// descriptor.
    #[must_use = "release the evicted tree grants with release_tree"]
    pub fn remember_saf_vault(&mut self, vault: SafVault) -> Vec<SafVault> {
        if !vault.uri.starts_with("content://") {
            return Vec::new();
        }
        self.saf_vaults.retain(|known| known.uri != vault.uri);
        self.saf_vaults.insert(0, vault);
        if self.saf_vaults.len() > SAF_VAULTS_MAX {
            self.saf_vaults.split_off(SAF_VAULTS_MAX)
        } else {
            Vec::new()
        }
    }

    fn from_value(value: &Value) -> Settings {
        let mut settings = Settings {
            theme: parse_theme_mode(value.get("theme").and_then(Value::as_str)),
            accent: AccentChoice::from_key(value.get("accent").and_then(Value::as_str)),
            ..Settings::default()
        };
        if let Some(items) = value.get("collapsed").and_then(Value::as_array) {
            settings.collapsed = items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect();
        }
        settings.last_vault = value
            .get("last_vault")
            .and_then(Value::as_str)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        settings.selected_rel = value
            .get("selected_rel")
            .and_then(Value::as_str)
            .filter(|rel| !rel.is_empty())
            .map(str::to_owned);
        settings.mode = match value.get("mode").and_then(Value::as_str) {
            Some("preview") => Mode::Preview,
            Some("graph") => Mode::Graph,
            Some("board") => Mode::Board,
            Some("kanban") => Mode::Kanban,
            _ => Mode::Editor,
        };
        settings.scope = match value.get("scope").and_then(Value::as_str) {
            Some("local") => Scope::Local,
            _ => Scope::Global,
        };
        if let Some(delay) = value.get("autosave_delay").and_then(Value::as_f64)
            && delay.is_finite()
        {
            settings.autosave_delay = delay.clamp(AUTOSAVE_MIN_DELAY, AUTOSAVE_MAX_DELAY);
        }
        if let Some(items) = value.get("recent_vaults").and_then(Value::as_array) {
            for item in items {
                if let Some(path) = item.as_str().filter(|path| !path.is_empty()) {
                    let path = PathBuf::from(path);
                    if !settings.recent_vaults.contains(&path) {
                        settings.recent_vaults.push(path);
                    }
                }
            }
            settings.recent_vaults.truncate(RECENT_VAULTS_MAX);
        }
        let (saf_vaults, saf_vaults_overflow) = load_saf_vaults(value.get("saf_vaults"));
        settings.saf_vaults = saf_vaults;
        settings.saf_vaults_overflow = saf_vaults_overflow;
        settings.note_template = value
            .get("note_template")
            .and_then(Value::as_str)
            .map_or_else(String::new, clamp_note_template);
        settings.daily_notes_folder = normalise_note_folder(
            value.get("daily_notes_folder").and_then(Value::as_str),
            DEFAULT_DAILY_NOTES_FOLDER,
        );
        settings.templates_folder = normalise_note_folder(
            value.get("templates_folder").and_then(Value::as_str),
            DEFAULT_TEMPLATES_FOLDER,
        );
        settings.pinned_notes = load_vault_lists(value.get("pinned_notes"), None);
        settings.recent_notes = load_vault_lists(value.get("recent_notes"), Some(RECENT_NOTES_MAX));
        settings.sync = SyncPrefs::from_value(value.get("sync"));
        settings.reduce_motion =
            ReduceMotion::from_key(value.get("reduce_motion").and_then(Value::as_str));
        let flag = |key: &str| value.get(key).and_then(Value::as_bool).unwrap_or(false);
        settings.tray_icon = flag("tray_icon");
        settings.close_to_tray = flag("close_to_tray");
        settings.auto_start = flag("auto_start");
        settings.show_shortcut = flag("show_shortcut");
        settings.board_autosave = value
            .get("board_autosave")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        settings.kanban_autosave = value
            .get("kanban_autosave")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        settings.board = value.get("board").and_then(parse_board_session);
        settings.kanban = value
            .get("kanban")
            .and_then(Value::as_str)
            .filter(|rel| !rel.is_empty())
            .map(str::to_owned);
        settings.kanban_defaults = KanbanDefaults::from_json(value.get("kanban_defaults"));
        settings.insert_dates = InsertDateSettings::from_json(value.get("insert_dates"));
        settings.graph_effects =
            GraphEffects::from_key(value.get("graph_effects").and_then(Value::as_str));
        settings.graph_effect_intensity = GraphEffectIntensity::from_key(
            value.get("graph_effect_intensity").and_then(Value::as_str),
        );
        settings.ui_language =
            LanguageChoice::from_key(value.get("ui_language").and_then(Value::as_str));
        settings.density = Density::from_key(value.get("density").and_then(Value::as_str));
        settings.properties_visibility = PropertiesVisibility::from_key(
            value.get("properties_visibility").and_then(Value::as_str),
        );
        settings.recognize_text_in_images = value
            .get("recognize_text_in_images")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        settings.check_for_updates = value
            .get("check_for_updates")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        settings.last_update_check = value.get("last_update_check").and_then(Value::as_u64);
        let optional_text = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        settings.last_seen_version = optional_text("last_seen_version");
        settings.skip_version = optional_text("skip_version");
        settings.update_etag = optional_text("update_etag");
        settings.update_failures = value
            .get("update_failures")
            .and_then(Value::as_u64)
            .map_or(0, |count| u32::try_from(count).unwrap_or(u32::MAX));
        settings.update_next_check = value.get("update_next_check").and_then(Value::as_u64);
        settings
    }
}

/// The saved board: a non-empty `rel`, and a view only when `eye` and `zoom`
/// are both present and usable.
fn parse_board_session(value: &Value) -> Option<BoardSession> {
    let rel = value.get("rel")?.as_str().filter(|rel| !rel.is_empty())?;
    let eye = value.get("eye").and_then(Value::as_array).and_then(|eye| {
        let x = eye.first()?.as_f64()?;
        let y = eye.get(1)?.as_f64()?;
        (eye.len() == 2).then_some([x as f32, y as f32])
    });
    let zoom = value.get("zoom").and_then(Value::as_f64);
    let view = match (eye, zoom) {
        (Some(eye), Some(zoom)) => BoardView::new(eye, zoom as f32),
        _ => None,
    };
    Some(BoardSession {
        rel: rel.to_owned(),
        view,
    })
}

/// The state-home key the browser settings file lives under (#240 slice 6d):
/// the same `muninn/settings.json` the desktop joins onto its config home.
const SETTINGS_KEY: &str = "muninn/settings.json";

/// Read `settings.json` from the browser's registered state home. No store, no
/// key, or corrupt bytes all mean the default model — the same forgiving
/// startup state a missing native file gives.
#[cfg_attr(feature = "native", allow(dead_code))]
fn web_load(home: Option<&dyn StateHome>) -> Settings {
    let Some(home) = home else {
        return Settings::default();
    };
    let Some(bytes) = home.get(SETTINGS_KEY) else {
        return Settings::default();
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return Settings::default();
    };
    Settings::from_value(&value)
}

/// Write `settings.json` into the browser's registered state home. A store
/// that is not there keeps the model in memory: settings are a convenience,
/// and a failed write must never interrupt editing (the same posture as the
/// desktop's best-effort save).
#[cfg_attr(feature = "native", allow(dead_code))]
fn web_save(home: Option<&dyn StateHome>, settings: &Settings) -> io::Result<()> {
    let Some(home) = home else {
        return Ok(());
    };
    let bytes = serde_json::to_vec_pretty(&settings.to_value())?;
    home.put(SETTINGS_KEY, &bytes)
}

/// The XDG config root: `$XDG_CONFIG_HOME`, else `$HOME/.config`
/// (`%USERPROFILE%` on Windows), else a temp fallback.
///
/// native: the browser has no XDG root; an empty base keeps shared callers
/// compiling until a web store names one.
#[cfg(feature = "native")]
#[must_use]
pub fn config_home() -> PathBuf {
    xdg_dir("XDG_CONFIG_HOME", &[".config"], "muninn-config")
}

/// native: see [`config_home`]'s native note.
#[cfg(not(feature = "native"))]
#[must_use]
pub fn config_home() -> PathBuf {
    PathBuf::new()
}

/// Shared XDG-root resolution for config and state directories.
#[cfg(feature = "native")]
pub(crate) fn xdg_dir(variable: &str, home_suffix: &[&str], fallback: &str) -> PathBuf {
    if let Some(value) = env::var_os(variable)
        && !value.is_empty()
    {
        return PathBuf::from(value);
    }
    if let Some(home) = env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .filter(|home| !home.is_empty())
    {
        let mut path = PathBuf::from(home);
        for part in home_suffix {
            path.push(part);
        }
        return path;
    }
    env::temp_dir().join(fallback)
}

#[cfg(feature = "native")]
fn settings_path(config_home: &Path) -> PathBuf {
    config_home.join("muninn").join("settings.json")
}

/// Write `data` beside `path` and rename it into place. The settings file is
/// tiny, but a power loss during a plain write could still leave half a JSON
/// object; the rename keeps every observed version complete.
#[cfg(feature = "native")]
fn atomic_write(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("settings");
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = path.with_file_name(format!(".{name}.tmp-{}-{counter}", std::process::id()));
    let result = (|| {
        let mut file = File::create(&temp)?;
        file.write_all(data)?;
        file.sync_all()?;
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    fn temp_config(tag: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "muninn-settings-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp config");
        dir
    }

    /// The browser's settings are the desktop's JSON shape (#240 slice 8b): the
    /// Sync tab's public config round-trips through the state home, and there is
    /// no place in it for a token.
    #[test]
    fn the_browser_settings_round_trip_the_public_sync_config() {
        let home = muninn_core::MemoryStateHome::new();
        let settings = Settings {
            sync: SyncPrefs {
                vaults: vec![VaultSyncBinding {
                    identity: "/Muninn sample".to_owned(),
                    provider: "github".to_owned(),
                    binding_id: "0123456789abcdef0123456789abcdef".to_owned(),
                    github_owner: "octocat".to_owned(),
                    github_repo: "notes".to_owned(),
                    github_branch: "main".to_owned(),
                    github_prefix: "vault".to_owned(),
                    last_success_unix_ms: Some(1_700_000_000_000),
                    last_head: "abc1234".to_owned(),
                    ..VaultSyncBinding::default()
                }],
                ..SyncPrefs::default()
            },
            ..Settings::default()
        };
        web_save(Some(&home), &settings).expect("the state home accepts settings");
        assert_eq!(web_load(Some(&home)), settings);
        let bytes = home
            .get(SETTINGS_KEY)
            .expect("settings.json is in the state home");
        let text = String::from_utf8(bytes).unwrap();
        assert!(
            text.contains("\"github_owner\": \"octocat\""),
            "the public config is in the same JSON shape as the desktop: {text}"
        );
        assert!(
            !text.contains("token") && !text.contains("secret"),
            "no credential field belongs in settings.json: {text}"
        );
    }

    #[test]
    fn settings_round_trip_through_disk() {
        let home = temp_config("round-trip");
        let settings = Settings {
            theme: ThemeMode::Dark,
            accent: AccentChoice::Emerald,
            collapsed: vec!["folder".to_owned(), String::new()],
            last_vault: Some(PathBuf::from("/tmp/notes")),
            selected_rel: Some("folder/Alpha.md".to_owned()),
            mode: Mode::Preview,
            scope: Scope::Local,
            autosave_delay: 0.8,
            recent_vaults: vec![PathBuf::from("/tmp/notes"), PathBuf::from("/tmp/other")],
            saf_vaults: vec![SafVault {
                uri: "content://com.android.externalstorage.documents/tree/primary%3AMuninn"
                    .to_owned(),
                label: "Muninn".to_owned(),
                provider: "com.android.externalstorage.documents".to_owned(),
                grant: SAF_GRANT_READ | SAF_GRANT_WRITE,
                last_opened: Some(1_700_000_000),
            }],
            saf_vaults_overflow: Vec::new(),
            note_template: "---\ntags: []\n---".to_owned(),
            daily_notes_folder: "Journal/Day".to_owned(),
            templates_folder: "Templates/Notes".to_owned(),
            pinned_notes: BTreeMap::from([(
                "vault-a".to_owned(),
                vec!["Alpha.md".to_owned(), "folder/Beta.md".to_owned()],
            )]),
            recent_notes: BTreeMap::from([("vault-a".to_owned(), vec!["Beta.md".to_owned()])]),
            sync: SyncPrefs::default(),
            reduce_motion: ReduceMotion::On,
            tray_icon: true,
            close_to_tray: true,
            auto_start: true,
            show_shortcut: true,
            board: Some(BoardSession {
                rel: "sketches/Plan.excalidraw".to_owned(),
                view: BoardView::new([-120.37, 44.5], 1.3),
            }),
            board_autosave: false,
            kanban: Some("plans/Sprint.md".to_owned()),
            kanban_autosave: false,
            kanban_defaults: muninn_core::KanbanDefaults {
                date_trigger: Some("@d".to_owned()),
                hide_date_in_title: Some(false),
                ..muninn_core::KanbanDefaults::default()
            },
            insert_dates: InsertDateSettings {
                date_format: "D MMMM YYYY".to_owned(),
                time_format: "hh:mm A".to_owned(),
                weekday_names: "dimanche, lundi".to_owned(),
                month_names: "janvier, février".to_owned(),
            },
            graph_effects: GraphEffects::Electric,
            graph_effect_intensity: GraphEffectIntensity::Intense,
            ui_language: LanguageChoice::Language(Lang::EnUs),
            density: Density::Spacious,
            properties_visibility: PropertiesVisibility::RawSource,
            check_for_updates: false,
            recognize_text_in_images: false,
            last_update_check: Some(1_700_000_000),
            last_seen_version: Some("0.9.2".to_owned()),
            skip_version: Some("0.9.3".to_owned()),
            update_etag: Some("W/\"abc\"".to_owned()),
            update_failures: 3,
            update_next_check: Some(1_700_086_400),
        };
        settings.save_to(&home).expect("save");
        assert_eq!(Settings::load_from(&home), settings);
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn insert_dates_default_and_round_trip_for_old_files() {
        let defaults = Settings::default();
        assert_eq!(defaults.insert_dates, InsertDateSettings::default());
        assert_eq!(
            Settings::from_value(&serde_json::json!({ "theme": "dark" })).insert_dates,
            InsertDateSettings::default(),
            "a file written before the setting existed reads the built-ins"
        );
        // A saved object round-trips byte for byte through the shared format.
        let settings = Settings {
            insert_dates: InsertDateSettings {
                date_format: "DD.MM.YYYY".to_owned(),
                time_format: "hh:mm A".to_owned(),
                weekday_names: "Sonntag, Montag".to_owned(),
                month_names: "Januar, Februar".to_owned(),
            },
            ..Settings::default()
        };
        assert_eq!(Settings::from_value(&settings.to_value()), settings);
    }

    #[test]
    fn update_checks_are_on_by_default_and_old_files_get_that_default() {
        let defaults = Settings::default();
        assert!(defaults.check_for_updates);
        assert_eq!(defaults.update_failures, 0);
        assert_eq!(defaults.last_update_check, None);
        assert_eq!(defaults.last_seen_version, None);
        assert_eq!(defaults.skip_version, None);
        assert_eq!(defaults.update_etag, None);
        assert_eq!(defaults.update_next_check, None);

        // A file written before the feature existed has no keys at all.
        let old = Settings::from_value(&serde_json::json!({ "theme": "dark" }));
        assert!(old.check_for_updates);
        assert_eq!(old.update_failures, 0);
        assert_eq!(old.update_next_check, None);
    }

    #[test]
    fn update_check_fields_round_trip_and_an_opt_out_survives_a_reload() {
        let home = temp_config("updates");
        let settings = Settings {
            check_for_updates: false,
            last_update_check: Some(1_700_000_000),
            last_seen_version: Some("0.9.2".to_owned()),
            skip_version: Some("0.9.3".to_owned()),
            update_etag: Some("W/\"release-1\"".to_owned()),
            update_failures: 2,
            update_next_check: Some(1_700_003_600),
            ..Settings::default()
        };
        settings.save_to(&home).expect("save");
        let text = fs::read_to_string(settings_path(&home)).expect("read");
        assert!(text.contains("\"check_for_updates\": false"), "{text}");
        assert!(
            text.contains("\"update_etag\": \"W/\\\"release-1\\\"\""),
            "{text}"
        );
        let loaded = Settings::load_from(&home);
        assert_eq!(loaded, settings);
        assert!(!loaded.check_for_updates, "the opt-out survived a reload");
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn malformed_update_fields_fall_back_safely() {
        let bad = Settings::from_value(&serde_json::json!({
            "check_for_updates": "off",
            "last_update_check": "yesterday",
            "last_seen_version": 3,
            "skip_version": { "version": "0.9.3" },
            "update_etag": [],
            "update_failures": "many",
            "update_next_check": -1,
        }));
        assert!(bad.check_for_updates, "a wrong type leaves checks on");
        assert_eq!(bad.last_update_check, None);
        assert_eq!(bad.last_seen_version, None);
        assert_eq!(bad.skip_version, None);
        assert_eq!(bad.update_etag, None);
        assert_eq!(bad.update_failures, 0);
        assert_eq!(bad.update_next_check, None);

        // An empty string is the same as an absent value, and an overflowing
        // count saturates instead of wrapping.
        let empty = Settings::from_value(&serde_json::json!({
            "last_seen_version": "",
            "skip_version": "",
            "update_etag": "",
            "update_failures": 10_000_000_000_u64,
        }));
        assert_eq!(empty.last_seen_version, None);
        assert_eq!(empty.skip_version, None);
        assert_eq!(empty.update_etag, None);
        assert_eq!(empty.update_failures, u32::MAX);
    }

    #[test]
    fn accent_defaults_to_blue_and_old_files_keep_it() {
        assert_eq!(Settings::default().accent, AccentChoice::Blue);
        let old = Settings::from_value(&serde_json::json!({ "theme": "dark" }));
        assert_eq!(old.accent, AccentChoice::Blue);
        // A wrong type, an empty string and a value from a newer build all
        // decode as Blue rather than refusing to start.
        for value in [
            serde_json::json!({ "accent": "teal" }),
            serde_json::json!({ "accent": "" }),
            serde_json::json!({ "accent": 3 }),
            serde_json::json!({ "accent": null }),
        ] {
            assert_eq!(
                Settings::from_value(&value).accent,
                AccentChoice::Blue,
                "{value}"
            );
        }
    }

    #[test]
    fn accent_round_trips_through_disk() {
        let home = temp_config("accent");
        for choice in AccentChoice::ALL {
            let settings = Settings {
                accent: choice,
                ..Settings::default()
            };
            settings.save_to(&home).expect("save");
            let text = fs::read_to_string(settings_path(&home)).expect("read");
            assert!(
                text.contains(&format!("\"accent\": \"{}\"", choice.as_key())),
                "{text}"
            );
            assert_eq!(Settings::load_from(&home).accent, choice);
        }
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn tray_slice_two_switches_are_off_by_default_and_in_old_files() {
        let defaults = Settings::default();
        assert!(!defaults.close_to_tray && !defaults.auto_start && !defaults.show_shortcut);
        let old = Settings::from_value(&serde_json::json!({ "theme": "dark", "tray_icon": true }));
        assert!(old.tray_icon);
        assert!(!old.close_to_tray && !old.auto_start && !old.show_shortcut);
        let each = Settings::from_value(&serde_json::json!({ "auto_start": true }));
        assert!(each.auto_start && !each.close_to_tray && !each.show_shortcut);
    }

    #[test]
    fn board_autosave_is_on_by_default_and_in_old_files() {
        assert!(Settings::default().board_autosave);
        assert!(Settings::from_value(&serde_json::json!({ "mode": "board" })).board_autosave);
        let off = Settings::from_value(&serde_json::json!({ "board_autosave": false }));
        assert!(!off.board_autosave);
    }

    #[test]
    fn kanban_autosave_is_on_by_default_and_in_old_files() {
        assert!(Settings::default().kanban_autosave);
        assert!(Settings::from_value(&serde_json::json!({ "mode": "kanban" })).kanban_autosave);
        let off = Settings::from_value(&serde_json::json!({ "kanban_autosave": false }));
        assert!(!off.kanban_autosave && off.board_autosave);
    }

    #[test]
    fn the_saved_board_loads_with_or_without_a_view() {
        assert_eq!(Settings::default().board, None);
        let old = Settings::from_value(&serde_json::json!({ "mode": "board" }));
        assert_eq!(old.board, None);
        let rel_only =
            Settings::from_value(&serde_json::json!({ "board": { "rel": "A.excalidraw" } }));
        assert_eq!(
            rel_only.board,
            Some(BoardSession {
                rel: "A.excalidraw".to_owned(),
                view: None
            })
        );
        let full = Settings::from_value(
            &serde_json::json!({ "board": { "rel": "A.excalidraw", "eye": [3.5, -2.0], "zoom": 2.0 } }),
        );
        assert_eq!(full.board.unwrap().view, BoardView::new([3.5, -2.0], 2.0));
        for bad in [
            serde_json::json!({ "board": { "rel": "" } }),
            serde_json::json!({ "board": "A.excalidraw" }),
            serde_json::json!({ "board": { "eye": [0, 0], "zoom": 1 } }),
        ] {
            assert_eq!(Settings::from_value(&bad).board, None, "{bad}");
        }
        let broken_view = Settings::from_value(
            &serde_json::json!({ "board": { "rel": "A.excalidraw", "eye": [0], "zoom": -1 } }),
        );
        assert_eq!(broken_view.board.unwrap().view, None);
    }

    #[test]
    fn mode_keys_are_appended_and_each_loads_back() {
        let modes = [
            Mode::Editor,
            Mode::Preview,
            Mode::Graph,
            Mode::Board,
            Mode::Kanban,
        ];
        for (i, mode) in modes.into_iter().enumerate() {
            assert_eq!(mode as usize, i, "a new mode goes at the end");
            let value = serde_json::json!({ "mode": mode.as_key() });
            assert_eq!(Settings::from_value(&value).mode, mode);
        }
        assert_eq!(Mode::Kanban.as_key(), "kanban");
    }

    #[test]
    fn the_saved_kanban_is_a_non_empty_path() {
        assert_eq!(Settings::default().kanban, None);
        let old = Settings::from_value(&serde_json::json!({ "mode": "board" }));
        assert_eq!(old.kanban, None);
        let saved = Settings::from_value(&serde_json::json!({ "kanban": "plans/Sprint.md" }));
        assert_eq!(saved.kanban.as_deref(), Some("plans/Sprint.md"));
        for bad in [
            serde_json::json!({ "kanban": "" }),
            serde_json::json!({ "kanban": 3 }),
            serde_json::json!({ "kanban": { "rel": "A.md" } }),
        ] {
            assert_eq!(Settings::from_value(&bad).kanban, None, "{bad}");
        }
    }

    #[test]
    fn kanban_defaults_are_absent_by_default_and_load_untyped_keys_out() {
        assert!(Settings::default().kanban_defaults.is_empty());
        let old = Settings::from_value(&json!({ "theme": "dark" }));
        assert!(old.kanban_defaults.is_empty());
        let set = Settings::from_value(&json!({
            "kanban_defaults": {
                "date-trigger": "@d",
                "hide-date-in-title": false,
                "date-format": 3,
                "unknown": "kept out",
            }
        }));
        assert_eq!(set.kanban_defaults.date_trigger.as_deref(), Some("@d"));
        assert_eq!(set.kanban_defaults.hide_date_in_title, Some(false));
        assert_eq!(set.kanban_defaults.date_format, None);
        assert!(!set.kanban_defaults.is_empty());

        // An empty object writes no key, so an old settings file keeps its bytes.
        let home = temp_config("kanban-defaults");
        Settings::default().save_to(&home).expect("save");
        let text = fs::read_to_string(settings_path(&home)).expect("read");
        assert!(!text.contains("kanban_defaults"), "{text}");
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn kanban_defaults_keep_unknown_and_mistyped_keys_through_a_save() {
        let home = temp_config("kanban-defaults-raw");
        let settings = Settings {
            kanban_defaults: muninn_core::KanbanDefaults::from_json(Some(&json!({
                "date-trigger": "@d",
                "date-format": 3,
                "hide-date-in-title": "no",
                "unknown": {"x": 1},
            }))),
            ..Settings::default()
        };
        settings.save_to(&home).expect("save");
        let text = fs::read_to_string(settings_path(&home)).expect("read");
        assert!(text.contains("\"date-format\": 3"), "{text}");
        assert!(text.contains("\"hide-date-in-title\": \"no\""), "{text}");
        assert!(text.contains("\"unknown\""), "{text}");
        let loaded = Settings::load_from(&home);
        let out = loaded.kanban_defaults.to_json();
        assert_eq!(out["date-trigger"], "@d");
        assert_eq!(out["date-format"], 3);
        assert_eq!(out["hide-date-in-title"], "no");
        assert_eq!(out["unknown"]["x"], 1);
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn kanban_defaults_keep_raw_linked_page_metadata_through_a_save() {
        let home = temp_config("kanban-defaults-metadata-raw");
        let raw = json!([
            {"key": "status", "label": "Status", "containsMarkdown": "yes"}
        ]);
        let settings = Settings {
            kanban_defaults: muninn_core::KanbanDefaults::from_json(Some(&json!({
                "linked-page-metadata": raw,
            }))),
            ..Settings::default()
        };
        settings.save_to(&home).expect("save");
        let text = fs::read_to_string(settings_path(&home)).expect("read");
        assert!(text.contains("\"label\": \"Status\""), "{text}");
        assert!(text.contains("\"containsMarkdown\": \"yes\""), "{text}");
        let loaded = Settings::load_from(&home);
        assert_eq!(
            loaded.kanban_defaults.to_json()["linked-page-metadata"],
            raw,
            "extra fields, order and the wrong type survive the round trip"
        );
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn corrupt_settings_fall_back_to_defaults() {
        let home = temp_config("corrupt");
        let path = settings_path(&home);
        fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        fs::write(&path, "{this is not json").expect("garbage");
        assert_eq!(Settings::load_from(&home), Settings::default());
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn daily_and_template_folders_default_normalise_and_round_trip() {
        let defaults = Settings::default();
        assert_eq!(defaults.daily_notes_folder, "Daily");
        assert_eq!(defaults.templates_folder, "Templates");

        // Missing, mistyped, blank and escaping values all keep the default.
        for bad in [
            json!({ "daily_notes_folder": 7 }),
            json!({ "daily_notes_folder": "" }),
            json!({ "daily_notes_folder": "  /  " }),
            json!({ "daily_notes_folder": "../outside" }),
            json!({ "daily_notes_folder": "a/../../b" }),
            json!({ "templates_folder": null }),
            json!({ "templates_folder": ["Templates"] }),
        ] {
            let loaded = Settings::from_value(&bad);
            assert_eq!(loaded.daily_notes_folder, "Daily", "{bad}");
            assert_eq!(loaded.templates_folder, "Templates", "{bad}");
        }

        // Valid folders collapse separators and drop `.`; they round-trip.
        let home = temp_config("daily-folders");
        let settings = Settings {
            daily_notes_folder: "Journal/Day".to_owned(),
            templates_folder: "Templates/Notes".to_owned(),
            ..Settings::default()
        };
        settings.save_to(&home).expect("save");
        let loaded = Settings::load_from(&home);
        assert_eq!(loaded.daily_notes_folder, "Journal/Day");
        assert_eq!(loaded.templates_folder, "Templates/Notes");
        assert_eq!(
            Settings::from_value(&json!({ "daily_notes_folder": " /Journal//./Day/ " }))
                .daily_notes_folder,
            "Journal/Day"
        );
        assert_eq!(
            Settings::from_value(&json!({ "templates_folder": "Templates\\Notes" }))
                .templates_folder,
            "Templates/Notes"
        );
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn pinned_and_recent_notes_are_per_vault_capped_and_corruption_tolerant() {
        let home = temp_config("note-lists");
        let mut settings = Settings::default();
        for index in 0..(RECENT_NOTES_MAX + 4) {
            settings.push_recent_note("vault-a", &format!("Notes/{index}.md"));
        }
        assert_eq!(settings.recents_for("vault-a").len(), RECENT_NOTES_MAX);
        assert_eq!(
            settings.recents_for("vault-a")[0],
            format!("Notes/{}.md", RECENT_NOTES_MAX + 3)
        );
        settings.push_recent_note("vault-a", "Notes/3.md");
        assert_eq!(settings.recents_for("vault-a")[0], "Notes/3.md");
        assert_eq!(
            settings
                .recents_for("vault-a")
                .iter()
                .filter(|rel| *rel == "Notes/3.md")
                .count(),
            1
        );
        settings.push_recent_note("vault-b", "Other.md");
        assert_eq!(settings.recents_for("vault-b"), ["Other.md"]);

        assert!(settings.pin_note("vault-a", "Alpha.md"));
        assert!(!settings.pin_note("vault-a", "Alpha.md"));
        assert!(settings.pin_note("vault-a", "folder/Beta.md"));
        assert!(!settings.pin_note("vault-a", "../escape.md"));
        assert_eq!(
            settings.pinned_for("vault-a"),
            ["Alpha.md", "folder/Beta.md"]
        );
        assert!(settings.unpin_note("vault-a", "Alpha.md"));
        assert_eq!(settings.pinned_for("vault-a"), ["folder/Beta.md"]);

        settings.save_to(&home).expect("save");
        let loaded = Settings::load_from(&home);
        assert_eq!(loaded.pinned_notes, settings.pinned_notes);
        assert_eq!(loaded.recent_notes, settings.recent_notes);

        // Corrupt shapes are ignored; bad paths and duplicates are dropped and
        // an over-long recent list is capped on load.
        let long: Vec<String> = (0..40).map(|index| format!("{index}.md")).collect();
        let dirty = Settings::from_value(&json!({
            "pinned_notes": {
                "vault-a": ["../bad.md", "Alpha.md", "Alpha.md", 4, "", "folder\\Beta.md"],
                "": ["ignored.md"],
                "vault-b": "not-a-list",
            },
            "recent_notes": {
                "vault-a": long,
                "vault-b": ["/leading.md", "ok.md", "..\\escape.md"],
            }
        }));
        assert_eq!(dirty.pinned_for("vault-a"), ["Alpha.md", "folder/Beta.md"]);
        assert!(dirty.pinned_for("vault-b").is_empty());
        assert_eq!(dirty.recents_for("vault-a").len(), RECENT_NOTES_MAX);
        assert_eq!(dirty.recents_for("vault-b"), ["leading.md", "ok.md"]);
        assert!(
            Settings::from_value(&json!({ "pinned_notes": [], "recent_notes": 3 }))
                .pinned_notes
                .is_empty()
        );
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn note_template_is_empty_by_default_and_clamped() {
        assert!(Settings::default().note_template.is_empty());

        let long = "x".repeat(NOTE_TEMPLATE_MAX_CHARS + 10);
        let settings = Settings::from_value(&serde_json::json!({ "note_template": long }));
        assert_eq!(
            settings.note_template.chars().count(),
            NOTE_TEMPLATE_MAX_CHARS
        );
    }

    #[test]
    fn recent_vaults_are_mru_and_capped() {
        let mut settings = Settings::default();
        for index in 0..7 {
            settings.push_recent(Path::new(&format!("/vaults/{index}")));
        }
        assert_eq!(settings.recent_vaults.len(), RECENT_VAULTS_MAX);
        assert_eq!(settings.recent_vaults[0], PathBuf::from("/vaults/6"));
        assert_eq!(settings.recent_vaults[4], PathBuf::from("/vaults/2"));

        // Opening an older vault again promotes it without duplicating it.
        settings.push_recent(Path::new("/vaults/4"));
        assert_eq!(settings.recent_vaults[0], PathBuf::from("/vaults/4"));
        assert_eq!(
            settings
                .recent_vaults
                .iter()
                .filter(|path| path.as_path() == Path::new("/vaults/4"))
                .count(),
            1
        );
    }

    #[test]
    fn saf_vaults_are_uri_keyed_mru_and_survive_a_round_trip() {
        let home = temp_config("saf-vaults");
        let mut settings = Settings::default();
        for index in 0..(SAF_VAULTS_MAX + 2) {
            let _ = settings.remember_saf_vault(SafVault {
                uri: format!(
                    "content://com.android.externalstorage.documents/tree/primary%3AFolder{index}"
                ),
                label: format!("Folder {index}"),
                provider: "com.android.externalstorage.documents".to_owned(),
                grant: SAF_GRANT_READ | SAF_GRANT_WRITE,
                last_opened: Some(1_700_000_000 + index as u64),
            });
        }
        assert_eq!(settings.saf_vaults.len(), SAF_VAULTS_MAX);
        assert_eq!(settings.saf_vaults[0].label, "Folder 9");
        assert!(settings.saf_vaults[0].can_read());
        assert!(settings.saf_vaults[0].can_write());

        // Re-opening an older tree promotes it without duplicating it.
        let older = settings.saf_vaults[3].clone();
        let _ = settings.remember_saf_vault(older.clone());
        assert_eq!(settings.saf_vaults[0].uri, older.uri);
        assert_eq!(
            settings
                .saf_vaults
                .iter()
                .filter(|vault| vault.uri == older.uri)
                .count(),
            1
        );

        // A local path is not a SAF descriptor and is refused.
        let _ = settings.remember_saf_vault(SafVault {
            uri: "/tmp/notes".to_owned(),
            label: "not a tree".to_owned(),
            provider: String::new(),
            grant: 0,
            last_opened: None,
        });
        assert!(
            settings
                .saf_vaults
                .iter()
                .all(|vault| vault.uri != "/tmp/notes")
        );

        settings.save_to(&home).expect("save settings");
        let loaded = Settings::load_from(&home);
        assert_eq!(loaded.saf_vaults, settings.saf_vaults);

        // A hand-edited list drops entries that are not content:// trees.
        let mut value = settings.to_value();
        value["saf_vaults"]
            .as_array_mut()
            .expect("saf_vaults array")
            .push(serde_json::json!({"uri": "/etc/passwd", "label": "no"}));
        let parsed = Settings::from_value(&value);
        assert!(
            parsed
                .saf_vaults
                .iter()
                .all(|vault| vault.uri.starts_with("content://"))
        );
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn saf_vault_eviction_returns_the_dropped_descriptors() {
        let mut settings = Settings::default();
        let mut evicted = Vec::new();
        for index in 0..(SAF_VAULTS_MAX + 2) {
            evicted.extend(settings.remember_saf_vault(SafVault {
                uri: format!(
                    "content://com.android.externalstorage.documents/tree/primary%3AFolder{index}"
                ),
                label: format!("Folder {index}"),
                provider: "com.android.externalstorage.documents".to_owned(),
                grant: SAF_GRANT_READ | SAF_GRANT_WRITE,
                last_opened: Some(1_700_000_000 + index as u64),
            }));
        }
        assert_eq!(settings.saf_vaults.len(), SAF_VAULTS_MAX);
        assert_eq!(evicted.len(), 2);
        assert_eq!(
            evicted
                .iter()
                .map(|vault| vault.label.as_str())
                .collect::<Vec<_>>(),
            ["Folder 0", "Folder 1"],
            "evictions are oldest first so the caller can release their grants"
        );
        // A promotion under the cap evicts nothing.
        let older = settings.saf_vaults[3].clone();
        assert!(settings.remember_saf_vault(older).is_empty());
    }

    #[test]
    fn a_file_past_the_cap_keeps_the_tail_for_grant_release() {
        // A hand-edited file (or one written by a build with a larger cap) must
        // not lose the drop-on-load grants silently: the tail is kept for the
        // host to release once its Android bridge is installed.
        let mut items = Vec::new();
        for index in 0..(SAF_VAULTS_MAX + 2) {
            items.push(serde_json::json!({
                "uri": format!("content://provider/tree/{index}"),
                "label": format!("Folder {index}"),
                "grant": SAF_GRANT_READ,
            }));
        }
        let parsed = Settings::from_value(&serde_json::json!({ "saf_vaults": items }));
        assert_eq!(parsed.saf_vaults.len(), SAF_VAULTS_MAX);
        assert_eq!(parsed.saf_vaults_overflow.len(), 2);
        assert_eq!(
            parsed
                .saf_vaults_overflow
                .iter()
                .map(|vault| vault.label.as_str())
                .collect::<Vec<_>>(),
            ["Folder 8", "Folder 9"],
            "the overflow is oldest first, like an eviction"
        );
        // The overflow is never written back: the next save is at the cap.
        assert_eq!(
            parsed.to_value()["saf_vaults"]
                .as_array()
                .expect("saf_vaults array")
                .len(),
            SAF_VAULTS_MAX
        );
        assert!(
            parsed.saf_vaults_overflow[0]
                .uri
                .starts_with("content://provider/tree/")
        );
    }

    #[test]
    fn saf_grant_bits_are_masked_not_clamped() {
        // Clamping used to turn 4 into read+write (3), granting permission the
        // descriptor never had.
        let masked = Settings::from_value(&serde_json::json!({
            "saf_vaults": [
                {"uri": "content://provider/tree/zero", "grant": 0},
                {"uri": "content://provider/tree/four", "grant": 4},
                {"uri": "content://provider/tree/eight", "grant": 8},
                {"uri": "content://provider/tree/five", "grant": 5},
                {"uri": "content://provider/tree/three", "grant": 3},
            ]
        }));
        let grant_of = |uri: &str| {
            masked
                .saf_vaults
                .iter()
                .find(|vault| vault.uri == uri)
                .map(|vault| vault.grant)
                .expect("descriptor")
        };
        assert_eq!(grant_of("content://provider/tree/zero"), 0);
        assert_eq!(grant_of("content://provider/tree/four"), 0);
        assert_eq!(grant_of("content://provider/tree/eight"), 0);
        assert_eq!(grant_of("content://provider/tree/five"), SAF_GRANT_READ);
        assert_eq!(
            grant_of("content://provider/tree/three"),
            SAF_GRANT_READ | SAF_GRANT_WRITE
        );
        let four = masked
            .saf_vaults
            .iter()
            .find(|vault| vault.uri == "content://provider/tree/four")
            .expect("descriptor");
        assert!(!four.can_read(), "grant 4 must not imply read");
        assert!(!four.can_write(), "grant 4 must not imply write");
    }

    #[test]
    fn malformed_sync_disables_sync_and_settings_never_store_tokens() {
        let home = temp_config("sync-bad");
        fs::create_dir_all(home.join("muninn")).unwrap();
        let raw = r#"{"sync":{"version":1,"vaults":[{"provider":"icloud"}]}}"#;
        fs::write(home.join("muninn/settings.json"), raw).unwrap();
        let loaded = Settings::load_from(&home);
        assert!(loaded.sync.disabled_reason.is_some());
        assert!(loaded.sync.vaults.is_empty());
        loaded.save_to(&home).unwrap();
        let text = fs::read_to_string(home.join("muninn/settings.json")).unwrap();
        assert!(!text.contains("access_token"));
        assert!(!text.contains("refresh_token"));
        assert!(!text.contains("icloud"));
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn graph_effects_defaults_to_classic() {
        assert_eq!(Settings::default().graph_effects, GraphEffects::Classic);
        // A pre-feature file has no key at all.
        assert_eq!(
            Settings::from_value(&serde_json::json!({ "theme": "dark" })).graph_effects,
            GraphEffects::Classic
        );
        // A value this build does not know is the same as no value.
        assert_eq!(
            Settings::from_value(&serde_json::json!({ "graph_effects": "neon-soup" }))
                .graph_effects,
            GraphEffects::Classic
        );
    }

    #[test]
    fn graph_effects_keys_round_trip_and_minimal_is_an_alias_for_off() {
        for (key, expect) in [
            ("classic", GraphEffects::Classic),
            ("electric", GraphEffects::Electric),
            ("off", GraphEffects::Off),
            ("minimal", GraphEffects::Off),
        ] {
            let home = temp_config(&format!("fx-{key}"));
            let settings = Settings::from_value(&serde_json::json!({ "graph_effects": key }));
            assert_eq!(settings.graph_effects, expect, "key {key}");
            settings.save_to(&home).expect("save");
            assert_eq!(Settings::load_from(&home).graph_effects, expect);
            let text = fs::read_to_string(settings_path(&home)).expect("read");
            // `minimal` persists as the canonical `off` spelling.
            assert!(
                text.contains(&format!("\"graph_effects\": \"{}\"", expect.as_key())),
                "{text}"
            );
            let _ = fs::remove_dir_all(&home);
        }
    }

    #[test]
    fn graph_effect_intensity_defaults_to_balanced_for_old_and_unknown_files() {
        assert_eq!(
            Settings::default().graph_effect_intensity,
            GraphEffectIntensity::Balanced
        );
        assert_eq!(GraphEffectIntensity::Balanced.scale(), 1.0);
        // A file written before this setting existed has no key at all.
        assert_eq!(
            Settings::from_value(&serde_json::json!({ "graph_effects": "electric" }))
                .graph_effect_intensity,
            GraphEffectIntensity::Balanced
        );
        // A value this build does not know is the same as no value.
        assert_eq!(
            Settings::from_value(&serde_json::json!({ "graph_effect_intensity": "ludicrous" }))
                .graph_effect_intensity,
            GraphEffectIntensity::Balanced
        );
    }

    #[test]
    fn language_defaults_to_system_and_old_files_have_no_key() {
        assert_eq!(Settings::default().ui_language, LanguageChoice::System);
        // A file written before this setting existed has no key at all.
        assert_eq!(
            Settings::from_value(&serde_json::json!({ "theme": "dark" })).ui_language,
            LanguageChoice::System
        );
        assert_eq!(LanguageChoice::from_key(None), LanguageChoice::System);
        assert_eq!(
            LanguageChoice::from_key(Some("system")),
            LanguageChoice::System
        );
    }

    #[test]
    fn language_round_trips_and_corrupt_values_are_system() {
        let home = temp_config("language");
        let settings = Settings {
            ui_language: LanguageChoice::Language(Lang::EnUs),
            ..Settings::default()
        };
        settings.save_to(&home).expect("save");
        let text = fs::read_to_string(settings_path(&home)).expect("read");
        assert!(text.contains("\"ui_language\": \"en-US\""), "{text}");
        assert_eq!(Settings::load_from(&home).ui_language, settings.ui_language);

        for bad in [
            serde_json::json!({ "ui_language": "it-IT" }),
            serde_json::json!({ "ui_language": "klingon" }),
            serde_json::json!({ "ui_language": 3 }),
            serde_json::json!({ "ui_language": null }),
        ] {
            assert_eq!(
                Settings::from_value(&bad).ui_language,
                LanguageChoice::System,
                "{bad}"
            );
        }
        // An OS spelling of a shipped language is recognised and later written
        // back in canonical form.
        assert_eq!(
            Settings::from_value(&serde_json::json!({ "ui_language": "en_US.UTF-8" })).ui_language,
            LanguageChoice::Language(Lang::EnUs)
        );
        // The first non-English pack round-trips, and an OS spelling or a
        // regional variant is canonicalised to the shipped tag.
        let spanish = Settings {
            ui_language: LanguageChoice::Language(Lang::Es),
            ..Settings::default()
        };
        spanish.save_to(&home).expect("save");
        let text = fs::read_to_string(settings_path(&home)).expect("read");
        assert!(text.contains("\"ui_language\": \"es-ES\""), "{text}");
        assert_eq!(
            Settings::load_from(&home).ui_language,
            LanguageChoice::Language(Lang::Es)
        );
        for spelling in ["es_ES.UTF-8", "es-MX", "es"] {
            assert_eq!(
                Settings::from_value(&serde_json::json!({ "ui_language": spelling })).ui_language,
                LanguageChoice::Language(Lang::Es),
                "{spelling}"
            );
        }

        // French round-trips the same way; a Canadian OS spelling is
        // canonicalised to the shipped fr-FR tag.
        let french = Settings {
            ui_language: LanguageChoice::Language(Lang::Fr),
            ..Settings::default()
        };
        french.save_to(&home).expect("save");
        let text = fs::read_to_string(settings_path(&home)).expect("read");
        assert!(text.contains("\"ui_language\": \"fr-FR\""), "{text}");
        assert_eq!(
            Settings::load_from(&home).ui_language,
            LanguageChoice::Language(Lang::Fr)
        );
        for spelling in ["fr_FR.UTF-8", "fr-CA", "fr"] {
            assert_eq!(
                Settings::from_value(&serde_json::json!({ "ui_language": spelling })).ui_language,
                LanguageChoice::Language(Lang::Fr),
                "{spelling}"
            );
        }

        // German round-trips the same way; an Austrian OS spelling is
        // canonicalised to the shipped de-DE tag.
        let german = Settings {
            ui_language: LanguageChoice::Language(Lang::De),
            ..Settings::default()
        };
        german.save_to(&home).expect("save");
        let text = fs::read_to_string(settings_path(&home)).expect("read");
        assert!(text.contains("\"ui_language\": \"de-DE\""), "{text}");
        assert_eq!(
            Settings::load_from(&home).ui_language,
            LanguageChoice::Language(Lang::De)
        );
        for spelling in ["de_DE.UTF-8", "de-AT", "de"] {
            assert_eq!(
                Settings::from_value(&serde_json::json!({ "ui_language": spelling })).ui_language,
                LanguageChoice::Language(Lang::De),
                "{spelling}"
            );
        }

        // Brazilian Portuguese round-trips too; a bare `pt` or a pt_BR
        // spelling is canonicalised to the shipped pt-BR tag.
        let portuguese = Settings {
            ui_language: LanguageChoice::Language(Lang::PtBr),
            ..Settings::default()
        };
        portuguese.save_to(&home).expect("save");
        let text = fs::read_to_string(settings_path(&home)).expect("read");
        assert!(text.contains("\"ui_language\": \"pt-BR\""), "{text}");
        assert_eq!(
            Settings::load_from(&home).ui_language,
            LanguageChoice::Language(Lang::PtBr)
        );
        for spelling in ["pt_BR.UTF-8", "pt-BR", "pt"] {
            assert_eq!(
                Settings::from_value(&serde_json::json!({ "ui_language": spelling })).ui_language,
                LanguageChoice::Language(Lang::PtBr),
                "{spelling}"
            );
        }

        let system = Settings {
            ui_language: LanguageChoice::System,
            ..Settings::default()
        };
        system.save_to(&home).expect("save");
        let text = fs::read_to_string(settings_path(&home)).expect("read");
        assert!(text.contains("\"ui_language\": \"system\""), "{text}");
        assert_eq!(
            Settings::load_from(&home).ui_language,
            LanguageChoice::System
        );
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn system_resolves_only_shipped_languages() {
        use muninn_i18n::LocaleTag;

        assert_eq!(LanguageChoice::System.resolve(None), Lang::EnUs);
        assert_eq!(
            LanguageChoice::System.resolve(Some(LocaleTag::EnUs)),
            Lang::EnUs
        );
        // A shipped pack is resolved.
        assert_eq!(
            LanguageChoice::System.resolve(Some(LocaleTag::Es)),
            Lang::Es
        );
        assert_eq!(
            LanguageChoice::System.resolve(Some(LocaleTag::Fr)),
            Lang::Fr
        );
        assert_eq!(
            LanguageChoice::System.resolve(Some(LocaleTag::De)),
            Lang::De
        );
        assert_eq!(
            LanguageChoice::System.resolve(Some(LocaleTag::PtBr)),
            Lang::PtBr
        );
        // An explicit choice ignores detection.
        assert_eq!(
            LanguageChoice::Language(Lang::EnUs).resolve(Some(LocaleTag::Fr)),
            Lang::EnUs
        );
        assert_eq!(
            LanguageChoice::Language(Lang::Fr).resolve(Some(LocaleTag::EnUs)),
            Lang::Fr
        );
        assert_eq!(
            LanguageChoice::Language(Lang::De).resolve(Some(LocaleTag::EnUs)),
            Lang::De
        );
        assert_eq!(
            LanguageChoice::Language(Lang::PtBr).resolve(Some(LocaleTag::EnUs)),
            Lang::PtBr
        );
        assert_eq!(
            LanguageChoice::Language(Lang::Es).resolve(Some(LocaleTag::EnUs)),
            Lang::Es
        );
        // The picker is System followed by the shipped endonyms.
        assert_eq!(LanguageChoice::from_index(0), LanguageChoice::System);
        assert_eq!(
            LanguageChoice::from_index(1),
            LanguageChoice::Language(Lang::EnUs)
        );
        assert_eq!(
            LanguageChoice::from_index(2),
            LanguageChoice::Language(Lang::Es)
        );
        assert_eq!(
            LanguageChoice::from_index(3),
            LanguageChoice::Language(Lang::Fr)
        );
        assert_eq!(
            LanguageChoice::from_index(4),
            LanguageChoice::Language(Lang::De)
        );
        assert_eq!(
            LanguageChoice::from_index(5),
            LanguageChoice::Language(Lang::PtBr)
        );
        assert_eq!(LanguageChoice::from_index(6), LanguageChoice::System);
        assert_eq!(
            LanguageChoice::from_index(usize::MAX),
            LanguageChoice::System
        );
    }

    #[test]
    fn graph_effect_intensity_keys_round_trip_and_scale_in_order() {
        assert_eq!(
            GraphEffectIntensity::ALL.map(GraphEffectIntensity::index),
            [0, 1, 2]
        );
        let mut last = 0.0;
        for level in GraphEffectIntensity::ALL {
            let home = temp_config(&format!("fx-intensity-{}", level.as_key()));
            let settings = Settings::from_value(&serde_json::json!({
                "graph_effect_intensity": level.as_key(),
            }));
            assert_eq!(settings.graph_effect_intensity, level);
            settings.save_to(&home).expect("save");
            assert_eq!(Settings::load_from(&home).graph_effect_intensity, level);
            let text = fs::read_to_string(settings_path(&home)).expect("read");
            assert!(
                text.contains(&format!(
                    "\"graph_effect_intensity\": \"{}\"",
                    level.as_key()
                )),
                "{text}"
            );
            // Subtle < Balanced < Intense, and Balanced is exactly no change.
            assert!(level.scale() > last, "{} scales up", level.as_key());
            last = level.scale();
            let _ = fs::remove_dir_all(&home);
        }
        assert_eq!(GraphEffectIntensity::from_key(None).scale(), 1.0);
    }

    // ---- #240 slice 6d: the browser twin over the state-home seam -----------

    #[test]
    fn the_browser_twin_round_trips_the_shared_model_through_the_state_home() {
        let home = muninn_core::MemoryStateHome::new();
        assert_eq!(
            web_load(None),
            Settings::default(),
            "no store is a first run"
        );
        assert_eq!(
            web_load(Some(&home)),
            Settings::default(),
            "no key yet is a first run"
        );

        let settings = Settings {
            theme: ThemeMode::Light,
            autosave_delay: 1.4,
            ui_language: LanguageChoice::Language(Lang::De),
            note_template: "---\ntags: []\n---".to_owned(),
            ..Settings::default()
        };
        web_save(Some(&home), &settings).expect("save");
        assert_eq!(web_load(Some(&home)), settings);

        // The stored bytes are the desktop's JSON, not a second format.
        let text = String::from_utf8(
            home.get(SETTINGS_KEY)
                .expect("the settings key is in the state home"),
        )
        .expect("utf-8");
        assert!(text.contains("\"theme\": \"light\""), "{text}");
        assert!(text.contains("\"autosave_delay\": 1.4"), "{text}");
        assert!(text.contains("\"ui_language\": \"de-DE\""), "{text}");

        // A corrupt value is the safe defaults, exactly like a corrupt file.
        home.put(SETTINGS_KEY, b"{ not json").expect("corrupt");
        assert_eq!(web_load(Some(&home)), Settings::default());

        // Without a store the model stays in memory and the save succeeds: a
        // settings write must never interrupt editing.
        assert!(web_save(None, &settings).is_ok());
    }

    #[test]
    fn theme_cycle_skips_omarchy_when_there_is_no_palette() {
        assert_eq!(ThemeMode::Omarchy.next_visible(false), ThemeMode::Dark);
        assert_eq!(ThemeMode::WITHOUT_OMARCHY.len(), 3);
        assert_eq!(ThemeMode::Follow.next_visible(false), ThemeMode::Dark);
        assert_eq!(ThemeMode::Dark.next_visible(false), ThemeMode::Light);
        assert_eq!(ThemeMode::Light.next_visible(false), ThemeMode::Follow);
        // With a palette, the button disappears while following; the cycle
        // still names its stops for completeness.
        assert_eq!(ThemeMode::Omarchy.next_visible(true), ThemeMode::Follow);
    }

    #[test]
    fn a_theme_and_autosave_saved_in_the_browser_reload_from_the_state_home() {
        let home = muninn_core::MemoryStateHome::new();
        let settings = Settings {
            theme: ThemeMode::Dark,
            autosave_delay: 2.75,
            ..Settings::default()
        };
        // The Settings page's write, then a reload: the boot's `load_from`.
        web_save(Some(&home), &settings).unwrap();
        let reloaded = web_load(Some(&home));
        assert_eq!(reloaded.theme, ThemeMode::Dark);
        assert_eq!(reloaded.autosave_delay, 2.75);
    }
}

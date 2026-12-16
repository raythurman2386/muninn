//! #439: the read-only Vault index page.
//!
//! One row per visible file in the vault, whatever its kind: a note opens in
//! Write/Read, a board enters Board, and any other file goes to the platform
//! opener. The page is a surface like Settings and Help, not a sixth mode, so
//! the phone bottom bar keeps its five destinations.
//!
//! The row list is a cache. [`State::refresh_vault_index`] rebuilds it from
//! [`muninn_core::Vault::files`] only while the page is open, and the state
//! methods that install a new vault or reload one call it after the swap, so a
//! frame never walks the vault for the page.

use std::path::{Path, PathBuf};

use rune::{Color, Cursor, El, GrowthSpec, ScrollSpec, TextStyle, col, row, spacer, text};
use rune_kit::Kit;

use muninn_core::VaultFile;
use muninn_i18n::{Key as TextKey, t};

use crate::State;
use crate::view::{
    caption, close_button, close_button_compact, divider_h, pressable, spaced_frame,
};

/// What clicking a row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VaultIndexTarget {
    /// A `.md` file the vault indexed; the id is its index in `vault.notes`.
    Note(usize),
    /// A `.excalidraw` board, opened on the Board page.
    Board(PathBuf),
    /// Any other file, opened through the platform's external opener.
    File(String),
}

/// One cached row on the Vault index page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultIndexRow {
    /// The stable element key (`vault-index-note-{id}` and so on).
    pub key: String,
    /// The file name, including its extension.
    pub name: String,
    /// The vault-relative folder, empty at the vault root.
    pub folder: String,
    /// The full vault-relative path, shown as the row's secondary text.
    pub rel: String,
    pub target: VaultIndexTarget,
}

impl State {
    /// Open the Vault index page and build its rows once, up front.
    pub fn open_vault_index(&mut self) {
        // #372: the page is behind the phone drawer; opening it dismisses the
        // drawer and sheet, as Settings and Help do.
        self.close_phone_surfaces_for_navigation();
        self.dismiss_palette();
        self.close_settings();
        self.close_help();
        self.menu = None;
        self.vault_index_open = true;
        self.refresh_vault_index();
        // The page owns the keyboard; typing must not edit the hidden note.
        self.blur_text();
    }

    pub fn close_vault_index(&mut self) {
        self.vault_index_open = false;
        self.vault_index_rows.clear();
    }

    /// Rebuild the cached rows. A no-op while the page is closed, so the
    /// rebuild hooks on vault reloads cost nothing in ordinary use.
    pub fn refresh_vault_index(&mut self) {
        if !self.vault_index_open {
            return;
        }
        let notes: std::collections::HashMap<String, usize> = self
            .vault
            .notes
            .iter()
            .map(|note| (note.rel.clone(), note.id))
            .collect();
        let root = self.vault.root.clone();
        self.vault_index_rows = self
            .vault
            .files()
            .into_iter()
            .map(|file| row_for(&root, &notes, file))
            .collect();
    }

    /// Refresh button: re-read the vault, then rebuild the rows. Small vaults
    /// use the safe reload path so the selection is re-resolved by path before
    /// note ids change; larger ones run the existing chunked scan instead of a
    /// full synchronous read on the UI thread.
    pub fn rescan_vault_index(&mut self) {
        if !self.vault_index_open {
            return;
        }
        self.rescan_vault_index_from_disk();
        self.refresh_vault_index();
    }

    /// Run the row at `index`: a note opens in the note surface, a board enters
    /// Board, and any other file goes to the external opener.
    pub fn open_vault_index_row(&mut self, index: usize) {
        let Some(row) = self.vault_index_rows.get(index).cloned() else {
            return;
        };
        match row.target {
            VaultIndexTarget::Note(id) => self.open_from_list(id),
            VaultIndexTarget::Board(path) => self.open_board_at(path),
            VaultIndexTarget::File(rel) => {
                let path = self.vault.root.join(rel);
                self.open_externally(&path);
            }
        }
    }
}

fn row_for(
    root: &Path,
    notes: &std::collections::HashMap<String, usize>,
    file: VaultFile,
) -> VaultIndexRow {
    let extension = Path::new(&file.rel)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase);
    let target = match extension.as_deref() {
        Some("md") => match notes.get(&file.rel) {
            // A note the scan could not index (unreadable, invalid UTF-8) is
            // still a file; list it and let the opener report honestly.
            Some(&id) => VaultIndexTarget::Note(id),
            None => VaultIndexTarget::File(file.rel.clone()),
        },
        Some("excalidraw") => VaultIndexTarget::Board(root.join(&file.rel)),
        _ => VaultIndexTarget::File(file.rel.clone()),
    };
    let key = match &target {
        VaultIndexTarget::Note(id) => format!("vault-index-note-{id}"),
        VaultIndexTarget::Board(_) => {
            format!("vault-index-board-{}", row_slug(&file.rel))
        }
        VaultIndexTarget::File(_) => format!("vault-index-file-{}", row_slug(&file.rel)),
    };
    VaultIndexRow {
        key,
        name: file.name,
        folder: file.folder,
        rel: file.rel,
        target,
    }
}

/// A stable key segment for a path: ASCII alphanumerics kept (lower-cased),
/// every run of other characters collapsed to one dash.
fn row_slug(rel: &str) -> String {
    let mut slug = String::with_capacity(rel.len());
    let mut dash = false;
    for ch in rel.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            dash = false;
        } else if !dash {
            slug.push('-');
            dash = true;
        }
    }
    slug.trim_matches('-').to_owned()
}

/// The most rows the page builds. A vault with more files still says how many
/// there are, but only the first page-length is a row, so a huge vault cannot
/// spend a commit on an unbounded list.
const VAULT_INDEX_LIMIT: usize = 1000;

/// The page: a header with the file count and Refresh/Close, then one row per
/// cached file. Rows are 40 pt on desktop and 48 pt on compact, and every row
/// is a focusable button with the full path as its secondary line.
pub(crate) fn vault_index_panel(s: &State, k: &Kit) -> El {
    let compact = s.compact();
    let pad = s.spaced(if compact { 16.0 } else { 28.0 });
    col()
        .key("vault-index-panel")
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .child(vault_index_header(s, k))
        .child(divider_h(k))
        .child(
            col()
                .key("vault-index-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .min_w(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(vault_index_body(s, k, pad)),
        )
}

fn vault_index_body(s: &State, k: &Kit, pad: f32) -> El {
    let compact = s.compact();
    let total = s.vault_index_rows.len();
    let mut body = col()
        .key("vault-index-body")
        .w_full()
        .min_w(0.0)
        .px(pad)
        .pt(s.spaced(if compact { 12.0 } else { 16.0 }))
        .gap(s.spaced(if compact { 10.0 } else { 12.0 }))
        .child(
            text(t(TextKey::VaultIndexSubtitle))
                .key("vault-index-subtitle")
                .font(caption(k))
                .color(k.c.text_faint),
        );
    if total > VAULT_INDEX_LIMIT {
        body = body.child(vault_index_limited(k, total));
    }
    body.child(vault_index_list(s, k))
}

/// The notice above the list when the vault has more files than the page
/// builds.
fn vault_index_limited(k: &Kit, total: usize) -> El {
    text(format!(
        "{} {}",
        t(TextKey::VaultIndexLimited),
        muninn_i18n::files(total)
    ))
    .key("vault-index-limited")
    .font(caption(k))
    .color(k.c.text_faint)
}

/// The row list: empty, or a windowed list capped at [`VAULT_INDEX_LIMIT`].
fn vault_index_list(s: &State, k: &Kit) -> El {
    let touch = s.touch_chrome();
    let shown = s.vault_index_rows.len().min(VAULT_INDEX_LIMIT);
    let list = col()
        .key("vault-index-list")
        .w_full()
        .min_w(0.0)
        .gap(s.spaced(2.0))
        .pb(s.spaced(24.0))
        .role("list");
    if shown == 0 {
        return list.child(
            text(t(TextKey::VaultIndexEmpty))
                .key("vault-index-empty")
                .font(k.ty.ui_compact)
                .color(k.c.text_muted)
                .padding(s.spaced(8.0)),
        );
    }
    // Layout builds only the rows in the mounted window, so a long vault costs
    // a key per row and the visible rows, not one element per file per commit.
    let row_kit = k.clone();
    list.growth(GrowthSpec::default()).virtual_rows(
        shown,
        if touch { 50.0 } else { 42.0 },
        |s: &State, index| s.vault_index_rows[index].key.as_str().into(),
        move |s: &State, index| vault_index_row(s, &row_kit, index, &s.vault_index_rows[index]),
    )
}

fn vault_index_header(s: &State, k: &Kit) -> El {
    let compact = s.compact();
    let touch = s.touch_chrome();
    let pad = s.spaced(if compact { 16.0 } else { 28.0 });
    let close = if touch {
        close_button_compact(k, "vault-index-close", |s: &mut State| {
            s.close_vault_index()
        })
    } else {
        close_button(k, "vault-index-close", |s: &mut State| {
            s.close_vault_index()
        })
    };
    let refresh = page_button(
        k,
        touch,
        "vault-index-refresh",
        t(TextKey::VaultIndexRefresh),
        |s: &mut State| s.rescan_vault_index(),
    );
    row()
        .key("vault-index-header")
        .h(if compact { 64.0 } else { 58.0 })
        .px(pad)
        .gap(s.spaced(10.0))
        .center_y()
        .child(
            text(t(TextKey::VaultIndexTitle))
                .font(TextStyle::new(16.0, 600.0).lh(22.0))
                .color(k.c.text_base),
        )
        .child(
            text(muninn_i18n::files(s.vault_index_rows.len()))
                .key("vault-index-count")
                .font(caption(k))
                .color(k.c.text_faint),
        )
        .child(spacer())
        .child(refresh)
        .child(close)
}

/// A bordered page action, the same 28/48 pt shape as the shared close button.
fn page_button(
    k: &Kit,
    compact: bool,
    key: &'static str,
    label: &'static str,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    pressable(k, key.to_owned())
        .h(if compact { 48.0 } else { 28.0 })
        .px(spaced_frame(if compact { 16.0 } else { 10.0 }))
        .center_y()
        .border(1.0, k.c.border_muted)
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.border_focus)
        .role("button")
        .label(label)
        .help(label)
        .on_press(on_press)
        .child(text(label).font(k.ty.ui_compact).color(k.c.text_base))
}

fn vault_index_row(s: &State, k: &Kit, index: usize, entry: &VaultIndexRow) -> El {
    let touch = s.touch_chrome();
    let name = entry.name.clone();
    let folder = entry.folder.clone();
    let accessible = if folder.is_empty() {
        name.clone()
    } else {
        format!("{name}, {folder}")
    };
    let help = if folder.is_empty() {
        name.clone()
    } else {
        format!("{name} · {folder}")
    };
    // A host without the desktop opener (the browser and Android) cannot hand
    // a file to another application. The row stays visible so the vault's
    // files are complete, but it says so instead of offering a press that can
    // only report the browser-build error.
    let cannot_open =
        cfg!(not(feature = "native")) && matches!(entry.target, VaultIndexTarget::File(_));
    let help = if cannot_open {
        format!("{} · {help}", t(TextKey::VaultIndexCannotOpen))
    } else {
        match &entry.target {
            VaultIndexTarget::File(_) => {
                format!("{} · {help}", t(TextKey::VaultIndexOpenFile))
            }
            VaultIndexTarget::Note(_) | VaultIndexTarget::Board(_) => help,
        }
    };
    let mut row = row()
        .key(entry.key.clone())
        .w_full()
        .min_w(0.0)
        .h(if touch { 48.0 } else { 40.0 })
        .px(s.spaced(10.0))
        .gap(s.spaced(10.0))
        .radius(7.0)
        .center_y()
        .fill(Color::TRANSPARENT)
        .label(accessible)
        .help(help);
    row = if cannot_open {
        row.role("listitem")
    } else {
        row.hover(k.c.hover)
            .press(k.c.pressed)
            .cursor(Cursor::Pointer)
            .focusable(true)
            .focus_ring(2.0, 1.0, k.c.text_accent)
            .role("button")
            .on_press(move |s: &mut State| s.open_vault_index_row(index))
    };
    row.child(
        col()
            .w_full()
            .min_w(0.0)
            .child(
                text(name)
                    .key(format!("{}-name", entry.key))
                    .font(k.ty.ui_compact)
                    .color(k.c.text_base)
                    .truncate(),
            )
            .child(
                text(entry.rel.clone())
                    .key(format!("{}-path", entry.key))
                    .font(caption(k))
                    .color(k.c.text_faint)
                    .truncate(),
            ),
    )
}

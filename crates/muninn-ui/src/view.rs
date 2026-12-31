//! The window's chrome: vault sidebar, note title bar, editor, Markdown preview and links rail.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use rune::{
    Align, Color, Cursor, Cx, Drag, El, Icon, Image, Key, KeyEvent, LineCap, LinkPaint, LiveRegion,
    ScrollSpec, Shadow, Shape, Span, TextEdit, TextStyle, Transition, Tx, canvas, col, el, icon,
    row, spacer, text, text_input,
};
use rune_kit::{
    Button, ButtonVariant, Kit, Markdown, MarkdownStyle, MissingImage, SegmentedControl,
    SegmentedMetrics, Select, Switch, TextArea, TextInput,
};
use rune_theme_opencode::icons as ic;

use muninn_core::{Frontmatter, FrontmatterValue, KanbanView, Vault, block_anchors, headings};
use muninn_i18n::{
    Key as TextKey, Lang, active_vault_label, autosave_help, broken_links, deleted, files_skipped,
    filter_by_tag, focus_exit_help, focus_help, link_impact, more_edits, new_folder_in,
    new_note_in, note_links, note_links_in_folder, note_tag_filter_summary, palette_kanban_folder,
    recovered_copies, recovered_for, referrers, results, scan_ms, scan_progress, shortcut_failed,
    shortcut_on, show_with_chord, sidebar_summary, status_counts, t, targets, theme_label,
    trash_empty, trash_summary, version, welcome_vault_created,
};
// native: copy used only by the tray/login/update surfaces gated below.
#[cfg(feature = "native")]
use muninn_i18n::{login_item_error, tray_error, update_available};

use crate::accent::AccentChoice;
use crate::saf_vaults::SafVaultState;
use crate::settings::{PropertiesVisibility, SafVault};
use crate::{
    BurnSpace, DeleteConfirm, Density, GraphEffectIntensity, GraphEffects, LanguageChoice,
    LockPromptKind, MenuTarget, Mode, PaletteItem, ReduceMotion, SettingsTab, State, ThemeMode,
};

pub(crate) const SIDEBAR: f32 = 258.0;
const RAIL: f32 = 286.0;
/// macOS full-size-content windows draw the traffic lights over the top-left of
/// the content. Rune reports their trailing edge from `Cx::titlebar_inset()`
/// (zero elsewhere and in full screen); when it is non-zero, AppKit's 28 pt
/// titlebar band is kept clear above the app columns so the sidebar brand and
/// the hidden-sidebar topbar start below the lights (#536).
const TITLEBAR_CLEARANCE: f32 = 28.0;

// `complete_list` is called from the Kanban card editor with only the kit,
// so the frame's density travels on the view thread for that one helper.
thread_local! {
    static FRAME_DENSITY: Cell<Density> = const { Cell::new(Density::Comfortable) };
    static TOUCH_CHROME: Cell<bool> = const { Cell::new(false) };
    // The Help page's Empty trash confirmation, scoped to the page and the
    // State that opened it. It is a view-only modal until State grows a
    // dedicated layer for it; clearing it whenever Help is not up keeps a
    // closed page from reopening onto a stale prompt.
    static TRASH_CONFIRM: Cell<Option<usize>> = const { Cell::new(None::<usize>) };
}

/// Whether the Empty trash confirmation is open for this State.
pub(crate) fn trash_confirm_open(s: &State) -> bool {
    TRASH_CONFIRM.with(|confirm| confirm.get() == Some(s as *const State as usize))
}

/// Open the Empty trash confirmation for `s`.
fn open_trash_confirm(s: &State) {
    TRASH_CONFIRM.with(|confirm| confirm.set(Some(s as *const State as usize)));
}

/// Close the Empty trash confirmation without changing the trash.
pub(crate) fn close_trash_confirm() {
    TRASH_CONFIRM.with(|confirm| confirm.set(None));
}

pub(crate) fn spaced_frame(base: f32) -> f32 {
    FRAME_DENSITY.with(|density| density.get().spacing(base))
}

/// Width of the main column after the root's safe-area padding and the
/// permanent sidebar (when shown). Pinned page chrome uses this to wrap
/// instead of painting past the viewport.
pub(crate) fn main_width(s: &State) -> f32 {
    let safe = s.safe_area.get();
    let inner = (s.window_width.get() - safe[1] - safe[3]).max(0.0);
    if s.sidebar_visible() && !s.compact() {
        let sidebar = if s.window_width.get() < 900.0 {
            SIDEBAR - 30.0
        } else {
            SIDEBAR
        };
        (inner - sidebar - 1.0).max(0.0)
    } else {
        inner
    }
}

/// Shared page and card spacing scale (#538).
///
/// Every page uses one desktop and one compact horizontal gutter, matching
/// top/bottom body padding, and one card surface recipe so Settings, Help,
/// Vault index, Kanban, Board and Graph chrome line up at every width.
pub(crate) const PAGE_PAD_X_DESKTOP: f32 = 28.0;
pub(crate) const PAGE_PAD_X_COMPACT: f32 = 12.0;
const PAGE_PAD_TOP_DESKTOP: f32 = 16.0;
const PAGE_PAD_TOP_COMPACT: f32 = 12.0;
const PAGE_PAD_BOTTOM: f32 = 24.0;
const PAGE_GAP_DESKTOP: f32 = 16.0;
const PAGE_GAP_COMPACT: f32 = 12.0;
const CARD_PAD_X: f32 = 16.0;
const CARD_PAD_TOP: f32 = 14.0;
const CARD_PAD_BOTTOM: f32 = 16.0;
const CARD_GAP: f32 = 12.0;

/// Horizontal page gutter, respecting density and the compact layout.
pub(crate) fn page_gutter(s: &State) -> f32 {
    s.spaced(if s.compact() {
        PAGE_PAD_X_COMPACT
    } else {
        PAGE_PAD_X_DESKTOP
    })
}

/// Top padding of a page's scrolling body.
pub(crate) fn page_top_pad(s: &State) -> f32 {
    s.spaced(if s.compact() {
        PAGE_PAD_TOP_COMPACT
    } else {
        PAGE_PAD_TOP_DESKTOP
    })
}

/// Bottom padding shared by every page body.
pub(crate) fn page_bottom_pad(s: &State) -> f32 {
    s.spaced(PAGE_PAD_BOTTOM)
}

/// Vertical gap between sections on a page.
pub(crate) fn page_section_gap(s: &State) -> f32 {
    s.spaced(if s.compact() {
        PAGE_GAP_COMPACT
    } else {
        PAGE_GAP_DESKTOP
    })
}

/// The shared card surface: Settings and Help groups use the same radius,
/// fill, border, padding and internal rhythm.
pub(crate) fn page_card(s: &State, k: &Kit) -> El {
    col()
        .w_full()
        .min_w(0.0)
        .gap(s.spaced(CARD_GAP))
        .radius(k.radius.lg)
        .fill(k.c.layer_02)
        .border(1.0, k.c.border_base)
        .px(s.spaced(CARD_PAD_X))
        .pt(s.spaced(CARD_PAD_TOP))
        .pb(s.spaced(CARD_PAD_BOTTOM))
}

/// The kit for touch chrome: control boxes keep a 48 pt floor while the
/// desktop and phone shells otherwise keep their own metrics. Desktop
/// non-touch layouts get the kit unchanged.
pub(crate) fn touch_kit(s: &State, k: &Kit) -> Kit {
    if !s.touch_chrome() {
        return k.clone();
    }
    let mut kit = k.clone();
    let buttons = k
        .metrics
        .button
        .unwrap_or_else(|| rune_kit::ButtonMetrics::kit(k));
    let tall = |m: rune_kit::ButtonMetrics| rune_kit::ButtonMetrics { height: 48.0, ..m };
    kit.metrics.button = Some(rune_kit::BySize {
        mini: tall(buttons.mini),
        small: tall(buttons.small),
        regular: tall(buttons.regular),
        large: tall(buttons.large),
        extra_large: tall(buttons.extra_large),
    });
    let segmented = k
        .metrics
        .segmented
        .unwrap_or_else(|| rune_kit::SegmentedMetrics::kit(k));
    kit.metrics.segmented = Some(rune_kit::SegmentedMetrics {
        height: 48.0,
        padding_x: segmented.padding_x.max(16.0),
        ..segmented
    });
    let field = k
        .metrics
        .field
        .unwrap_or_else(|| rune_kit::FieldMetrics::kit(k));
    kit.metrics.field = Some(rune_kit::FieldMetrics {
        height: 48.0,
        large_height: field.large_height.max(48.0),
        ..field
    });
    kit
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    FRAME_DENSITY.with(|density| density.set(s.density()));
    TOUCH_CHROME.with(|touch| touch.set(s.touch_chrome()));
    if !(s.help || s.trash_open) || (trash_confirm_open(s) && s.trash_size().0 == 0) {
        close_trash_confirm();
    }
    // One resolved reduced-motion value (`State::reduced_motion`) drives
    // Rune's transitions here and the graph layout/camera in `poll`.
    s.set_system_reduced_motion(cx.system_reduced_motion());
    // Web and Android report the OS language here; the environment is only
    // the fallback. Probe once, before the first string is drawn.
    s.probe_system_locale(cx);
    // 200% system text is honoured through the type scale, clamped so the
    // chrome cannot overflow its own fixed targets. Rune's pinned Android host
    // does not sample Configuration.fontScale, so the Android JNI bridge
    // installs a host override; desktop, iOS, web and headless runs leave it
    // unset and keep Rune's own value.
    let text_scale = crate::system_text_scale::effective(cx.system_text_scale()).clamp(1.0, 2.0);
    s.system_text_scale.set(text_scale);
    let (window_width, window_height) = cx.window_size();
    // Pass-1 viewport from Rune, not the old post-draw report: the compact
    // breakpoint and width-gated rails must be right on the first frame.
    s.window_width.set(window_width);
    s.window_height.set(window_height);
    // Touch chrome follows Rune's coarse touch posture only; a device with
    // no hover (a TV remote, a stylus or a keyboard-driven box) is not touch.
    s.set_insets(cx.safe_area(), cx.keyboard_inset(), cx.touch_controls());
    cx.reduced_motion(s.reduced_motion());
    let mut k = crate::omarchy::resolve_kit(s, cx.system_dark());
    if text_scale > 1.001 {
        scale_type(&mut k.ty, text_scale);
    }
    // The FX compositor runs outside the view's borrow of `State`, so publish
    // the theme colours it paints with here, once per frame.
    s.fx_accent
        .set([k.c.text_accent.r, k.c.text_accent.g, k.c.text_accent.b]);
    s.fx_muted
        .set([k.c.text_muted.r, k.c.text_muted.g, k.c.text_muted.b]);
    // A Select's listbox is built where its trigger lives but mounted at the
    // root, the way Rune's `kit::root` mounts overlays. This vec collects those
    // layers while the page is built and they are appended last, above the
    // window's other modal layers.
    let mut layer = Vec::new();
    let safe = s.safe_area.get();
    let bottom_inset = safe[2].max(s.keyboard_inset.get());
    // The traffic lights only cover live content in a macOS full-size-content
    // window; full screen reports zero and restores the edge-to-edge layout.
    let titlebar_clearance = if cx.titlebar_inset() > 0.0 {
        TITLEBAR_CLEARANCE
    } else {
        0.0
    };
    let base = row()
        .key("root")
        .w_full()
        .h_full()
        .fill(k.c.bg_base)
        // Edge-to-edge backgrounds, but no interactive control under system
        // bars, cutouts or the software keyboard. Zero on desktop/headless.
        .pl(safe[3])
        .pr(safe[1])
        .pt(safe[0])
        // On a phone the main column owns the bottom inset; padding both here
        // and there would shrink the editor twice.
        .pb(if s.compact() { 0.0 } else { bottom_inset })
        // DES-02: dropping files anywhere in the window imports them into the
        // current folder. Markdown becomes a note; images/PDFs are copied but
        // stay out of the index (the reader's attachment strip can open them).
        .on_drop_files(|s: &mut State, files: &[std::path::PathBuf], tx: &mut Tx| {
            if s.import_files(files).changed() {
                tx.instant();
            }
        })
        .accepts_extensions(crate::state::IMPORT_EXTENSIONS)
        .on_drop_rejected(|s: &mut State, files: &[std::path::PathBuf], tx: &mut Tx| {
            s.reject_drop(files);
            tx.instant();
        })
        // Slice 8: the sidebar can be hidden. Its two slots stay in the tree
        // (empty when hidden) so the main column keeps its place and the
        // toggle moves things at once instead of sliding them. #112: Focus
        // mode hides it the same way, without touching the choice underneath.
        .child(if s.sidebar_visible() && !s.compact() {
            sidebar(s, &k).pt(titlebar_clearance)
        } else {
            el().key("sidebar-hidden")
        })
        .child(if s.sidebar_visible() && !s.compact() {
            divider(&k)
        } else {
            el()
        })
        .child(
            col()
                .key("main-shell")
                .w_full()
                .grow(1.0)
                .h_full()
                .min_w(0.0)
                .min_h(0.0)
                .items_stretch()
                .pt(titlebar_clearance)
                .child(main_column(s, &k, &mut layer)),
        );
    mount_overlays(s, &k, base, layer)
}

/// Stack the phone sheets, burn effect and modal layers above the shell in
/// the same order `State::topmost_layer` dismisses them.
fn mount_overlays(s: &State, k: &Kit, mut base: El, layer: Vec<El>) -> El {
    // Phone: the notes list is a full-width drawer over the page, not a
    // permanent column. It sits below the modal layers added further down.
    if s.compact() && s.sidebar_visible() {
        base = base.child(phone_drawer(s, k));
    }
    // Phone: the Links rail has no width below 980 pt, so the same list is a
    // bottom sheet opened from the top bar.
    if s.compact() && s.links_sheet && s.selected.is_some() {
        base = base.child(links_sheet(s, k));
    }
    // #135: a delete outside the graph burns the note's sidebar row instead.
    // The row rect is in window points (the sidebar is not inside the main
    // column), so the ghost rides above both columns at the root, whose origin
    // is the window's. Neither element takes input, so presses still land on
    // the rows beneath; the modal layers below are added after it and cover it.
    if let Some(burn) = s
        .burn
        .as_ref()
        .filter(|burn| burn.alive(s.now) && burn.space == BurnSpace::Row)
    {
        base = base
            .child(crate::graph_view::burn_ghost(s, k, burn))
            .child(crate::graph_view::burn_effect(s, burn));
    }
    // Slice 16 fix: Kanban menus and a menu-opened date picker are real
    // modals, drawn last so Tab and the pointer cannot reach the page behind
    // them.
    if s.mode == Mode::Kanban {
        base = base
            .child(kanban_menu_layer(s, k))
            .child(crate::kanban_dates::picker_layer(s, k));
    }
    if s.history_browser.is_some() {
        base = base.child(history_layer(s, k));
    }
    if s.trash_open {
        base = base.child(trash_layer(s, k));
    }
    if s.palette.is_some() {
        base = base.child(palette_layer(s, k));
    }
    // #134: the password card sits above the palette: it can be opened from a
    // palette action or a sidebar menu, and owns Escape while it is up.
    if s.lock_prompt.is_some() {
        base = base.child(lock_prompt_layer(s, k));
    }
    if s.properties_edit.is_some() {
        base = base.child(properties_edit_layer(s, k));
    }
    // Empty trash asks before permanently deleting the vault's trash. The
    // confirmation is a real modal with Cancel focused, so Escape and a press
    // outside both return to Help/Trash without touching the trash.
    if (s.help || s.trash_open) && trash_confirm_open(s) {
        base = base.child(trash_confirm_layer(s, k));
    }
    // Settings' language listbox (scrim + anchored list) sits above the page
    // and owns Escape/outside presses through Rune's modal focus stack.
    base.children(layer)
}

/// Apply the OS text-size preference to every named type-role. Everything
/// built from `k.ty` follows it; literal in-canvas text keeps its own size.
fn scale_type(ty: &mut rune_kit::Type, factor: f32) {
    fn scale(style: &mut TextStyle, factor: f32) {
        style.size *= factor;
        if style.line_height > 0.0 {
            style.line_height *= factor;
        }
        style.tracking *= factor;
    }
    for style in [
        &mut ty.ui,
        &mut ty.ui_medium,
        &mut ty.ui_compact,
        &mut ty.small,
        &mut ty.small_medium,
        &mut ty.body,
        &mut ty.body_medium,
        &mut ty.text_small,
        &mut ty.text_small_medium,
        &mut ty.text_xsmall,
        &mut ty.text_xsmall_medium,
        &mut ty.mono,
    ] {
        scale(style, factor);
    }
}

/// The OS text scale, recovered from the `ui` role that [`scale_type`] has
/// already scaled. The theme's base `ui` is 13 pt, the same in every Muninn
/// kit, so this is the factor the scale was applied with.
fn text_scale(k: &Kit) -> f32 {
    k.ty.ui.size / 13.0
}

/// A line height written as its 100% value, made to follow the OS text scale.
/// Roles carry a scaled line height of their own; this is for the few call
/// sites that need a line taller than the role's (the editor) or that Rune
/// fixes with a literal (the caption's 16).
fn scaled_line(k: &Kit, base: f32) -> f32 {
    base * text_scale(k)
}

/// A Read heading at its 100% point size and line height. Both follow the OS
/// text scale, and the size stays proportional to the kit's 14 pt body role,
/// so #516's H1 > H2 > H3 > H4 > body hierarchy holds at every scale.
fn preview_heading(k: &Kit, size: f32, weight: f32, line: f32) -> TextStyle {
    TextStyle {
        size: k.ty.body.size * (size / 14.0),
        weight,
        line_height: scaled_line(k, line),
        ..k.ty.body
    }
}

/// The Read preview's Markdown look. #516: Rune's defaults put H3/H4 at
/// 13 pt, below the 14 pt body, and mute H4+. Bring the whole scale above
/// body and give every level its own size, weight and spacing. Heading fonts
/// and margins cascade level 3 to level 4+, so 4 is set explicitly after 3.
fn preview_style(k: &Kit, accent: Color) -> MarkdownStyle {
    MarkdownStyle::from_kit(k)
        .body_font(k.ty.body.lh(scaled_line(k, 25.0)))
        .heading_font(1, preview_heading(k, 26.0, 700.0, 34.0))
        .heading_font(2, preview_heading(k, 22.0, 650.0, 29.0))
        .heading_font(3, preview_heading(k, 18.0, 600.0, 24.0))
        .heading_font(4, preview_heading(k, 16.0, 600.0, 22.0))
        .heading_color(k.c.text_base)
        .heading_margin(1, 28.0, 12.0)
        .heading_margin(2, 24.0, 10.0)
        .heading_margin(3, 20.0, 8.0)
        .heading_margin(4, 16.0, 6.0)
        .link(accent)
        .link_underline(k.alpha(accent, 0.35))
        .image_margin(16.0, 16.0)
}

/// Muninn's caption: the kit's `small` role on its 16 pt line, with the line
/// height following the OS text scale.
///
/// `Type::caption()` re-applies a literal `.lh(16.0)`, so at 200% text it would
/// keep a 22 pt caption on a 16 pt line. Call sites use this instead; at 100%
/// it is exactly `k.ty.caption()`.
pub(crate) fn caption(k: &Kit) -> TextStyle {
    let mut style = k.ty.caption();
    style.line_height = scaled_line(k, 16.0);
    style
}

fn sidebar(s: &State, k: &Kit) -> El {
    let c = s.compact();
    let touch = s.touch_chrome();
    // #293: the folder headers drawn this frame are the drop targets for a
    // held note drag. Rebuilt with the list below, before any header binds its
    // rect, so a rect left by a folder the filter hid is never hit-tested.
    s.clear_drawn_folder_headers();
    // No debounce: the filter is an in-memory linear scan (~1–3 ms at 2,000
    // notes), so a per-keystroke rebuild stays cheap; revisit if a much larger
    // vault ever makes typing lag.
    let results = s.sidebar_notes();
    // v2 search snippets, keyed by note id. Empty for an empty query or a
    // title/metadata-only hit; rows fall back to their usual link-count line.
    let snippets: HashMap<usize, String> = s
        .search_hits_for(&s.search.text)
        .into_iter()
        .filter(|hit| !hit.snippet.is_empty())
        .map(|hit| (hit.id, hit.snippet))
        .collect();
    // NAV-01: highlight the row the search field's Up/Down selection points at.
    let picked = s
        .search_selected
        .and_then(|index| results.get(index).copied());
    let pinned_ids = s.pinned_note_ids();
    let pinned_lookup: HashSet<usize> = pinned_ids.iter().copied().collect();
    let image_hits = s.search_image_hits();
    let empty = results.is_empty() && image_hits.is_empty();
    // #294: a tag filter groups like a query — only folders holding matches,
    // never collapsed — while an empty tag list shows the "no match" hint.
    let filtering = !s.search.text.trim().is_empty() || s.note_tag_filter.is_some();
    // Without a query, show every folder (including empty ones so they can
    // be targeted); with a query, only folders holding a match. Pinned notes
    // are drawn in their own always-visible section at the top instead.
    let groups: Vec<(String, Vec<usize>)> = s
        .sidebar_groups(&results, filtering)
        .into_iter()
        .map(|(folder, ids)| {
            (
                folder,
                ids.into_iter()
                    .filter(|id| !pinned_lookup.contains(id))
                    .collect::<Vec<_>>(),
            )
        })
        .filter(|(_, ids)| !filtering || !ids.is_empty())
        .collect();
    // M2 A11Y-01: one Tab stop for the whole note list; Up/Down rove and
    // Enter/Space open the focused row, as in a macOS source list.
    let mut list = col()
        .key("note-list")
        .w_full()
        .px(s.spaced(8.0))
        .pb(s.spaced(8.0))
        .gap(s.spaced(2.0))
        .focus_group()
        .role("list");
    if !pinned_ids.is_empty() {
        list = list.child(sidebar_pinned(s, k, &pinned_ids, picked, &snippets));
    }
    for (folder, ids) in groups {
        let collapsed = s.is_collapsed(&folder) && !filtering;
        list = list.child(folder_header(s, k, &folder, ids.len(), collapsed));
        if s.menu
            .as_ref()
            .is_some_and(|m| m.target == MenuTarget::Folder(folder.clone()))
        {
            list = list.child(context_menu(s, k));
        }
        if s.delete_confirm.as_ref() == Some(&DeleteConfirm::Folder(folder.clone())) {
            list = list.child(delete_confirm_row(
                s,
                k,
                &DeleteConfirm::Folder(folder.clone()),
            ));
        }
        if s.rename_folder_prompt
            .as_ref()
            .is_some_and(|p| p.folder == folder)
        {
            list = list.child(rename_folder_row(s, k));
        }
        if s.folder_rename_confirm
            .as_ref()
            .is_some_and(|c| c.folder == folder)
        {
            list = list.child(folder_rename_confirm_row(s, k));
        }
        if s.new_folder_prompt
            .as_ref()
            .is_some_and(|p| p.parent == folder)
        {
            list = list.child(new_folder_row(s, k));
        }
        if !collapsed {
            if s.new_note_prompt
                .as_ref()
                .is_some_and(|p| p.folder == folder)
            {
                list = list.child(new_note_row(s, k));
            }
            for id in ids {
                for row in sidebar_note_rows(
                    s,
                    k,
                    id,
                    picked == Some(id),
                    snippets.get(&id).map(String::as_str),
                    "note-row",
                ) {
                    list = list.child(row);
                }
            }
        }
    }
    if !image_hits.is_empty() {
        list = list.child(
            text(t(TextKey::SearchFoundInImages).to_owned())
                .key("search-found-in-images")
                .font(caption(k))
                .color(k.c.text_faint),
        );
        for (index, hit) in image_hits.iter().enumerate() {
            let picked_image = s.search_selected == Some(results.len() + index);
            let hit_open = hit.clone();
            let label = format!("{}: {}", t(TextKey::SearchOpenImageResult), hit.name);
            list = list.child(
                col()
                    .key(format!("search-image-{index}"))
                    .w_full()
                    .px(s.spaced(8.0))
                    .py(s.spaced(6.0))
                    .gap(s.spaced(2.0))
                    .radius(7.0)
                    .fill(if picked_image {
                        k.alpha(k.c.text_accent, 0.10)
                    } else {
                        Color::TRANSPARENT
                    })
                    .hover(k.c.hover)
                    .cursor(Cursor::Pointer)
                    .role("button")
                    .label(label)
                    .focusable(true)
                    .focus_ring(2.0, 1.0, k.c.text_accent)
                    .press_on_return()
                    .on_press(move |s: &mut State| s.open_image_hit(&hit_open))
                    .child(
                        text(hit.name.clone())
                            .font(k.ty.ui_medium)
                            .color(k.c.text_base)
                            .truncate(),
                    )
                    .child(
                        text(hit.snippet.clone())
                            .font(caption(k))
                            .color(k.c.text_muted)
                            .truncate(),
                    ),
            );
        }
    }
    if empty && !(s.vault.notes.is_empty() && s.startup_error.is_some()) {
        let (title, hint) = if s.vault.notes.is_empty() {
            (
                t(TextKey::SidebarNoNotesTitle),
                t(TextKey::SidebarNoNotesHint),
            )
        } else {
            (
                t(TextKey::SidebarNoMatchTitle),
                t(TextKey::SidebarNoMatchHint),
            )
        };
        list = list.child(
            col()
                .key("no-notes-hint")
                .py(s.spaced(24.0))
                .px(s.spaced(12.0))
                .gap(s.spaced(5.0))
                .items_center()
                .child(text(title).font(k.ty.ui_compact).color(k.c.text_muted))
                .child(text(hint).font(caption(k)).color(k.c.text_faint)),
        );
    }

    let tablet_touch = touch && !c;
    let brand = if tablet_touch {
        let mut actions = row()
            .w_full()
            .min_w(0.0)
            .gap(s.spaced(2.0))
            .center_y()
            .justify_end();
        #[cfg(feature = "native")]
        {
            actions = actions.child(import_button(k, true));
        }
        actions = actions
            .child(help_button(k, true))
            .child(settings_button(k, true));
        if !crate::omarchy::is_following(s) {
            let shown = if s.theme == ThemeMode::Omarchy && !crate::omarchy::available(s) {
                ThemeMode::Follow
            } else {
                s.theme
            };
            actions = actions.child(theme_button(k, shown, true));
        }
        col()
            .px(s.spaced(8.0))
            .py(s.spaced(4.0))
            .gap(s.spaced(3.0))
            .child(
                row()
                    .h(36.0)
                    .gap(s.spaced(9.0))
                    .center_y()
                    .child(logo_mark(24.0))
                    .child(
                        text(t(TextKey::CommonAppName))
                            .font(k.ty.ui_medium)
                            .color(k.c.text_base)
                            .grow(1.0),
                    ),
            )
            .child(actions)
    } else {
        let mut brand = row()
            .h(58.0)
            .px(s.spaced(16.0))
            .gap(s.spaced(9.0))
            .center_y()
            .child(logo_mark(24.0))
            .child(
                text(t(TextKey::CommonAppName))
                    .font(k.ty.ui_medium)
                    .color(k.c.text_base)
                    .grow(1.0),
            );
        // native: import a document through Rune's desktop file dialog.
        #[cfg(feature = "native")]
        {
            brand = brand.child(import_button(k, c));
        }
        brand = brand.child(help_button(k, c)).child(settings_button(k, c));
        // Following the shared Omarchy palette hides the switcher: Omarchy is
        // the system theme, not a cycle stop. A diverged (pinned/system) or
        // non-Omarchy session keeps the button.
        if !crate::omarchy::is_following(s) {
            // Without a palette file Omarchy is just System: don't label the
            // button with a mode that isn't offered in Settings.
            let shown = if s.theme == ThemeMode::Omarchy && !crate::omarchy::available(s) {
                ThemeMode::Follow
            } else {
                s.theme
            };
            brand = brand.child(theme_button(k, shown, c));
        }
        brand
    };

    let search = row()
        .key("search-box")
        .label(t(TextKey::SidebarSearch))
        .h(if touch { 48.0 } else { 34.0 })
        .mx(s.spaced(12.0))
        .px(s.spaced(9.0))
        .gap(s.spaced(7.0))
        .radius(7.0)
        .center_y()
        .fill(k.c.layer_01)
        .border(
            1.0,
            if s.search.focused {
                k.c.border_focus
            } else {
                k.c.border_muted
            },
        )
        .cursor(Cursor::Text)
        .on_press(|s: &mut State| s.focus_search())
        .child(
            icon(&ic::MAGNIFYING_GLASS, 14.0).color(if s.search.focused {
                k.c.text_accent
            } else {
                k.c.icon_muted
            }),
        )
        .child(
            text_input(&s.search, k.ty.ui_compact)
                .key("search")
                .label(t(TextKey::SidebarSearch))
                .single_line()
                .grow(1.0)
                .color(k.c.text_base)
                .caret(k.c.text_accent, k.selection())
                .placeholder(t(TextKey::SidebarSearch), k.c.text_faint)
                .on_edit(|s: &mut State| &mut s.search)
                .on_input_key(|s: &mut State, e: &KeyEvent, tx: &mut Tx| {
                    // M2 NAV-01: Up/Down walk the ranked results and wrap.
                    // Enter opens the highlighted row (or the first result).
                    match e.key {
                        Key::Escape => {
                            s.search.focused = false;
                            s.editor.focused = false;
                            tx.blur();
                            return true;
                        }
                        Key::Down => {
                            s.search_step(1);
                            return true;
                        }
                        Key::Up => {
                            s.search_step(-1);
                            return true;
                        }
                        _ => {}
                    }
                    crate::shortcut(s, e, tx)
                })
                .on_submit(|s: &mut State, _| s.open_search_selected()),
        );

    let new_note = row()
        .key("new-note")
        .h(if touch { 48.0 } else { 34.0 })
        .mx(s.spaced(12.0))
        .mt(s.spaced(8.0))
        .px(s.spaced(10.0))
        .gap(s.spaced(7.0))
        .radius(7.0)
        .center_y()
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_muted)
        .hover(k.c.hover)
        .press(k.c.pressed)
        .cursor(Cursor::Pointer)
        .child(icon(&ic::PLUS, 14.0).color(k.c.text_accent))
        .child(
            text(t(TextKey::CommonNewNote))
                .font(k.ty.ui_compact)
                .color(k.c.text_base),
        )
        .on_press(|s: &mut State| s.new_note());

    let count = s.vault.notes.len();
    let links = s.link_total();
    let width = if s.window_width.get() < 900.0 {
        SIDEBAR - 30.0
    } else {
        SIDEBAR
    };
    col()
        .key("sidebar")
        .w(width)
        .h_full()
        .fill(k.c.bg_deep)
        .child(brand)
        .child(search)
        .child(new_note)
        .child(divider_h(k).mt(s.spaced(8.0)))
        .child(note_tag_summary(s, k))
        .child({
            let mut scroller = col()
                .key("note-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .gap(s.spaced(4.0))
                // #135: the delete burn is placed from the row's own rect, and
                // only while that rect is inside this viewport, so a row
                // scrolled out of the list never pins a ghost elsewhere.
                .drawn_rect_into(&s.note_list_rect)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                });
            if let Some(id) = s.reveal {
                scroller =
                    scroller.on_drawn_layout_tx(move |s: &mut State, _: [f32; 4], tx: &mut Tx| {
                        if s.reveal == Some(id) {
                            s.reveal = None;
                            tx.scroll_into_view_in("note-scroll", sidebar_note_row_key(s, id));
                        }
                    });
            }
            scroller
                .child(list)
                .child(sidebar_kanbans(s, k, filtering))
                .child(sidebar_boards(s, k, filtering))
        })
        .child(divider_h(k))
        .child({
            let mut footer = row()
                .h(44.0)
                .px(s.spaced(15.0))
                .gap(s.spaced(8.0))
                .center_y()
                .child(
                    text(sidebar_summary(count, links))
                        .font(caption(k))
                        .color(k.c.text_faint),
                )
                .child(spacer())
                .child(broken_chip(s, k));
            // The phone drawer is too narrow for the platform-specific chord at
            // 200% text; the palette chip in the top bar is the touch affordance.
            if !s.compact() {
                footer = footer.child(
                    text(crate::keys::chord_label("⌘K", "Ctrl+K"))
                        .font(caption(k))
                        .color(k.c.text_faint),
                );
            }
            footer
        })
}

/// #294: the sidebar's active tag filter, drawn like the board's filter
/// summary: muted caption naming the tag, then an accent Clear control with a
/// focus ring and a keyboard Enter path.
fn note_tag_summary(s: &State, k: &Kit) -> El {
    let Some(tag) = &s.note_tag_filter else {
        return el();
    };
    row()
        .key("note-tag-filter-summary")
        .h(28.0)
        .px(s.spaced(16.0))
        .gap(s.spaced(6.0))
        .center_y()
        .child(
            text(note_tag_filter_summary(tag))
                .key("note-tag-filter-summary-text")
                .font(caption(k))
                .color(k.c.text_muted)
                .shrink()
                .truncate(),
        )
        .child(
            text(t(TextKey::Clear))
                .key("note-tag-filter-clear")
                .font(caption(k))
                .color(k.c.text_accent)
                .cursor(Cursor::Pointer)
                .role("button")
                .label(t(TextKey::KanbanPageClearFilters))
                .help(t(TextKey::KanbanPageClearFilters))
                .focusable(true)
                .focus_ring(2.0, 1.0, k.c.text_accent)
                .on_key(|s: &mut State, e: &KeyEvent, _: &mut Tx| {
                    if e.key == Key::Enter {
                        s.clear_note_tag_filter();
                        true
                    } else {
                        false
                    }
                })
                .on_press(|s: &mut State| s.clear_note_tag_filter()),
        )
}

/// NAV-02: sidebar footer chip that opens the broken-links dashboard. It is
/// always present, so the "All links resolve" empty state is reachable too.
fn broken_chip(s: &State, k: &Kit) -> El {
    let broken = s.broken_count();
    let (label, color) = if broken == 0 {
        (t(TextKey::SidebarLinksOk).to_owned(), k.c.text_faint)
    } else {
        (broken_links(broken), k.c.warning.fg)
    };
    pressable(k, "broken-chip".to_owned())
        .px(s.spaced(6.0))
        .py(s.spaced(3.0))
        .center_y()
        // M2 A11Y-01: a focused button presses on Space for free; Enter needs
        // an explicit handler on a control outside a list group.
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .on_key(|s: &mut State, e: &KeyEvent, _: &mut Tx| {
            if e.key == Key::Enter {
                s.open_broken_links();
                true
            } else {
                false
            }
        })
        .child(text(label).font(caption(k)).color(color))
        .on_press(|s: &mut State| s.open_broken_links())
}

/// Sidebar folder header: chevron + name + count toggles the group, `+`
/// creates a note in that folder, the folder icon starts a new subfolder.
/// Right-click offers the folder menu. Root shows as “Vault root”.
fn folder_header(s: &State, k: &Kit, folder: &str, count: usize, collapsed: bool) -> El {
    // #293: this header is a drop target for a note drag while it is drawn.
    s.mark_folder_header(folder);
    let touch = s.touch_chrome();
    let drop_target = s.sidebar_drop_target(folder);
    let slug = folder_slug(folder);
    let name = if folder.is_empty() {
        t(TextKey::CommonVaultRoot).to_owned()
    } else {
        folder.to_owned()
    };
    let chevron = if collapsed { "▸" } else { "▾" };
    let toggle = folder.to_owned();
    let press_folder = folder.to_owned();
    let overflow_folder = folder.to_owned();
    row()
        .key(format!("folder-header-{slug}"))
        .w_full()
        .h(if touch { 48.0 } else { 30.0 })
        .px(s.spaced(6.0))
        .gap(s.spaced(6.0))
        .radius(6.0)
        .center_y()
        // #293: the hover colour is the whole highlight: no new animation and
        // no new element, so the header's name and click behaviour stay put.
        .fill(if drop_target {
            k.c.hover
        } else {
            Color::TRANSPARENT
        })
        .hover(k.c.hover)
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut State| s.toggle_folder(&toggle))
        .on_secondary_press(move |s: &mut State, press, _| {
            s.open_folder_menu(&press_folder, press.x, press.y);
        })
        .child(
            text(chevron)
                .font(TextStyle::new(10.0, 600.0))
                .color(k.c.text_faint),
        )
        .child(
            text(name)
                .font(k.ty.small_medium)
                .color(k.c.text_muted)
                .grow(1.0)
                .truncate(),
        )
        .child(
            text(count.to_string())
                .font(caption(k))
                .color(k.c.text_faint),
        )
        .child(folder_new_button(k, &slug, folder, touch))
        .child(folder_new_folder_button(k, &slug, folder, touch))
        .child(if touch {
            sidebar_overflow_button(
                k,
                format!("folder-menu-{slug}"),
                t(TextKey::MenuFolderActions),
                move |s, x, y| s.open_folder_menu(&overflow_folder, x, y),
            )
        } else {
            el()
        })
        // #293: publish the header's window rect for drag hit-testing.
        .drawn_rect_into(&s.folder_header_rect(folder))
}

fn folder_new_button(k: &Kit, slug: &str, folder: &str, touch: bool) -> El {
    let target = folder.to_owned();
    let place = if folder.is_empty() {
        t(TextKey::SidebarTheVaultRoot).to_owned()
    } else {
        folder.to_owned()
    };
    pressable(k, format!("folder-new-{slug}"))
        .size(
            if touch { 48.0 } else { 22.0 },
            if touch { 48.0 } else { 22.0 },
        )
        .center()
        .child(icon(&ic::PLUS, 12.0).color(k.c.text_accent))
        .label(new_note_in(&place))
        .help(new_note_in(&place))
        .on_press(move |s: &mut State| s.new_note_in(&target))
}

fn folder_new_folder_button(k: &Kit, slug: &str, folder: &str, touch: bool) -> El {
    let target = folder.to_owned();
    let place = if folder.is_empty() {
        t(TextKey::SidebarTheVaultRoot).to_owned()
    } else {
        folder.to_owned()
    };
    pressable(k, format!("folder-create-{slug}"))
        .size(
            if touch { 48.0 } else { 22.0 },
            if touch { 48.0 } else { 22.0 },
        )
        .center()
        .child(icon(&ic::FOLDER_ADD_LEFT, 12.0).color(k.c.icon_muted))
        .label(new_folder_in(&place))
        .help(new_folder_in(&place))
        .on_press(move |s: &mut State| s.begin_new_folder(&target))
}

/// Shared cursor/hover/press base for small pointer targets.
pub(crate) fn pressable(k: &Kit, key: String) -> El {
    let mut target = el().key(key);
    target = target.radius(6.0);
    target = target.hover(k.c.hover);
    target = target.press(k.c.pressed);
    target.cursor(Cursor::Pointer)
}

/// The canonical page/panel **Close** control (#185).
///
/// Every surface that replaces the main column — Help, Settings, Board
/// settings, Archive and Broken links — leaves through this one bordered text
/// button, so a page close always reads the same: 28 pt high, 10 pt of
/// horizontal padding, a muted border and the compact UI face. It is a real
/// `button` with the visible "Close" as its accessible name, focusable with a
/// focus ring, and right-aligned in its header (put a `spacer()` before it).
/// Never draw an icon-only ✕ or a differently-styled close for a page; callers
/// keep their own element key.
pub(crate) fn close_button(
    k: &Kit,
    key: impl Into<String>,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let label = t(TextKey::Close);
    pressable(k, key.into())
        .h(28.0)
        .px(spaced_frame(10.0))
        .center_y()
        .border(1.0, k.c.border_muted)
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.border_focus)
        .role("button")
        .label(label)
        .help(label)
        .on_press(on_press)
        .child(
            text(t(TextKey::Close))
                .font(k.ty.ui_compact)
                .color(k.c.text_base),
        )
}

/// The phone-size [`close_button`]: the same bordered label, 48 pt tall with a
/// wider inset so a finger can hit it. Desktop pages keep the 28 pt form.
pub(crate) fn close_button_compact(
    k: &Kit,
    key: impl Into<String>,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    close_button(k, key, on_press)
        .h(48.0)
        .px(spaced_frame(16.0))
}

/// Stable test key for a folder (`""` → `root`).
fn folder_slug(folder: &str) -> String {
    if folder.is_empty() {
        return "root".to_owned();
    }
    folder
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_owned()
}

/// #519: the phone Notes drawer is the main note list on Android, so density
/// has to change the rows themselves, not only their insets. Compact becomes a
/// single-line row with a smaller title (duplicates keep their folder
/// subtitle), Comfortable keeps the two-line 48 pt row, and Spacious grows
/// both the type and the row height. Every choice stays at or above the 48 pt
/// touch floor; the desktop sidebar keeps today's row layout at every density.
///
/// OS text scaling (#512) grows the row with its title and subtitle instead of
/// letting both lines spill into their neighbours at 200 percent.
fn note_row_density(s: &State, k: &Kit, duplicate: bool) -> (f32, TextStyle, bool) {
    let scaled_height = |base: f32| (base * text_scale(k).clamp(1.0, 2.0)).max(48.0);
    if !s.compact() {
        return (scaled_height(48.0), k.ty.ui_medium, true);
    }
    match s.density() {
        Density::Compact => (scaled_height(48.0), k.ty.text_xsmall_medium, duplicate),
        Density::Comfortable => (scaled_height(48.0), k.ty.ui_medium, true),
        Density::Spacious => (
            scaled_height(s.density().spacing(48.0)),
            k.ty.body_medium,
            true,
        ),
    }
}

/// The pinned section at the top of the sidebar: pinned notes stay reachable
/// even while a search or tag filter narrows the folder list.
fn sidebar_note_row_key(s: &State, id: usize) -> String {
    if s.is_pinned(id) {
        format!("pinned-note-row-{id}")
    } else {
        format!("note-row-{id}")
    }
}

fn sidebar_pinned(
    s: &State,
    k: &Kit,
    pinned: &[usize],
    picked: Option<usize>,
    snippets: &HashMap<usize, String>,
) -> El {
    let mut section = col()
        .key("sidebar-pinned")
        .w_full()
        .gap(spaced_frame(2.0))
        .role("list")
        .child(sidebar_section_head(
            s,
            k,
            t(TextKey::SidebarPinned),
            pinned.len(),
        ));
    for &id in pinned {
        let picked = picked == Some(id);
        for row in sidebar_note_rows(
            s,
            k,
            id,
            picked,
            snippets.get(&id).map(String::as_str),
            "pinned-note-row",
        ) {
            section = section.child(row);
        }
    }
    section
}

/// Every inline row a sidebar note entry may own (its note row plus rename,
/// delete, move and context-menu rows). Shared by the pinned section and the
/// folder groups so both behave the same.
fn sidebar_note_rows(
    s: &State,
    k: &Kit,
    id: usize,
    picked: bool,
    snippet: Option<&str>,
    prefix: &str,
) -> Vec<El> {
    let mut rows = Vec::new();
    if s.rename_prompt.as_ref().is_some_and(|p| p.id == id) {
        rows.push(rename_note_row(s, k));
    } else if s.delete_confirm.as_ref() == Some(&DeleteConfirm::Note(id)) {
        rows.push(delete_confirm_row(s, k, &DeleteConfirm::Note(id)));
    } else {
        rows.push(note_row(
            s,
            k,
            NoteRowSpec {
                id,
                picked,
                snippet,
                prefix,
            },
        ));
    }
    if s.menu
        .as_ref()
        .is_some_and(|m| m.target == MenuTarget::Note(id))
    {
        rows.push(context_menu(s, k));
    }
    if s.rename_confirm.as_ref().is_some_and(|c| c.id == id) {
        rows.push(rename_confirm_row(s, k));
    }
    if s.move_confirm.as_ref().is_some_and(|c| c.id == id) {
        rows.push(move_confirm_row(s, k));
    }
    if s.move_picker == Some(id) {
        rows.push(move_picker(s, k, id));
    }
    rows
}

struct NoteRowSpec<'a> {
    id: usize,
    picked: bool,
    snippet: Option<&'a str>,
    prefix: &'a str,
}

fn note_row(s: &State, k: &Kit, spec: NoteRowSpec<'_>) -> El {
    let NoteRowSpec {
        id,
        picked,
        snippet,
        prefix,
    } = spec;
    let note = &s.vault.notes[id];
    let touch = s.touch_chrome();
    let on = s.selected == Some(id);
    // NAV-01: the keyboard search highlight uses the same accent fill as the
    // open note, so Up/Down reads as a selection moving through the list.
    let lit = on || picked;
    let accent = k.c.text_accent;
    let dot = note_row_dot(note.links.is_empty(), on, accent, k);
    let links = note_links(note.links.len(), note.backlinks.len());
    // Duplicate titles are only distinguishable by folder, so the subtitle
    // carries the vault-relative folder for those rows.
    let duplicate = s.vault.is_duplicate(id);
    let subtitle = if duplicate {
        note_links_in_folder(note.folder(), note.links.len(), note.backlinks.len())
    } else {
        links
    };
    let (row_height, title_font, mut show_subtitle) = note_row_density(s, k, duplicate);
    let snippet = snippet.filter(|text| !text.trim().is_empty());
    if snippet.is_some() {
        show_subtitle = true;
    }
    let row = note_row_base(s, k, id, prefix, row_height, lit, accent);
    let subtitle_el = note_row_subtitle(k, id, prefix, snippet, subtitle, show_subtitle);
    row.child(el().size(6.0, 6.0).radius(3.0).fill(dot))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(if show_subtitle { s.spaced(2.0) } else { 0.0 })
                .child(
                    text(note.title.clone())
                        .font(title_font)
                        .color(if lit { accent } else { k.c.text_base })
                        .truncate(),
                )
                .child(subtitle_el),
        )
        // Kanban slice 3: a kanban note is still a note; the glyph says so.
        .child(note_row_kanban_badge(
            k,
            prefix,
            id,
            note.is_kanban() && !note.is_locked(),
        ))
        // #134: a locked note keeps its glyph while it is unlocked, so the row
        // says what the row will do again when the session ends.
        .child(note_row_lock_badge(k, prefix, id, note.is_locked()))
        .child(note_row_overflow(k, touch, id))
        .px(s.spaced(10.0))
        .pl(s.spaced(20.0))
        // #135: publish the row's window rect so a delete can burn it in place.
        .drawn_rect_into(&s.note_row_rect(id))
}

fn note_row_dot(no_links: bool, on: bool, accent: Color, k: &Kit) -> Color {
    if no_links {
        k.c.text_faint
    } else if on {
        accent
    } else {
        k.alpha(accent, 0.55)
    }
}

fn note_row_base(
    s: &State,
    k: &Kit,
    id: usize,
    prefix: &str,
    row_height: f32,
    lit: bool,
    accent: Color,
) -> El {
    let pinned = prefix.starts_with("pinned");
    let mut row = row()
        .key(format!("{prefix}-{id}"))
        .w_full()
        .h(row_height)
        .gap(s.spaced(9.0))
        .radius(7.0)
        .center_y()
        .fill(if lit {
            k.alpha(accent, 0.10)
        } else {
            Color::TRANSPARENT
        })
        .hover(k.c.hover)
        .cursor(Cursor::Pointer)
        .focusable(true)
        .focus_ring(2.0, 1.0, accent)
        // A row shown for a search query is a search result.
        .on_press(move |s: &mut State| {
            if s.search.text.trim().is_empty() {
                s.open_from_list(id);
            } else {
                s.open_from_search(id);
            }
        })
        .on_secondary_press(move |s: &mut State, press, _| {
            s.open_note_menu(id, press.x, press.y);
        });
    // #293: on desktop a press that travels is a drag onto a folder header.
    // On a phone the drag recognizer would swallow every finger scroll, so the
    // gesture is not mounted at all and the note list scrolls normally.
    if !s.compact() {
        row = row.on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            s.drag_sidebar_note(id, d, tx);
        });
    }
    if pinned {
        row = row.child(
            text("★")
                .key(format!("{prefix}-{id}-pin"))
                .font(caption(k))
                .color(accent),
        );
    }
    row
}

fn note_row_subtitle(
    k: &Kit,
    id: usize,
    prefix: &str,
    snippet: Option<&str>,
    subtitle: String,
    show_subtitle: bool,
) -> El {
    if let Some(snippet) = snippet {
        text(snippet.to_owned())
            .key(format!("{prefix}-{id}-snippet"))
            .font(caption(k))
            .color(k.c.text_muted)
            .truncate()
            .help(snippet.to_owned())
    } else if show_subtitle {
        text(subtitle)
            .font(caption(k))
            .color(k.c.text_faint)
            .truncate()
    } else {
        el()
    }
}

fn note_row_kanban_badge(k: &Kit, prefix: &str, id: usize, shown: bool) -> El {
    if shown {
        icon(&ic::CHECKLIST, 13.0)
            .key(format!("{prefix}-{id}-kanban"))
            .color(k.c.icon_muted)
            .label(t(TextKey::ModeKanban))
    } else {
        el()
    }
}

fn note_row_lock_badge(k: &Kit, prefix: &str, id: usize, locked: bool) -> El {
    if locked {
        icon(&ic::LOCK, 13.0)
            .key(format!("{prefix}-{id}-lock"))
            .color(k.c.icon_muted)
            .label(t(TextKey::LockedNoteBadge))
    } else {
        el()
    }
}

fn note_row_overflow(k: &Kit, touch: bool, id: usize) -> El {
    if touch {
        sidebar_overflow_button(
            k,
            format!("note-menu-{id}"),
            t(TextKey::MenuNoteActions),
            move |s, x, y| s.open_note_menu(id, x, y),
        )
    } else {
        el()
    }
}

fn theme_button(k: &Kit, mode: ThemeMode, compact: bool) -> El {
    let label = theme_label(mode.label());
    el().key("theme")
        .size(
            if compact { 48.0 } else { 28.0 },
            if compact { 48.0 } else { 28.0 },
        )
        .radius(7.0)
        .center()
        .hover(k.c.hover)
        .press(k.c.pressed)
        .cursor(Cursor::Pointer)
        .child(
            text("◐")
                .font(TextStyle::new(14.0, 500.0))
                .color(k.c.icon_muted),
        )
        .label(label.clone())
        .help(label)
        .on_press(|s: &mut State| s.cycle_theme())
}

/// #189: import a document as a new note. A 26 pt icon beside Help and
/// Settings in the sidebar's brand row; opening the desktop file dialog is the
/// same path the palette action and ⌘I take.
/// native: document import.
#[cfg(feature = "native")]
fn import_button(k: &Kit, compact: bool) -> El {
    pressable(k, "import-document".to_owned())
        .size(
            if compact { 48.0 } else { 26.0 },
            if compact { 48.0 } else { 26.0 },
        )
        .center()
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .role("button")
        .on_key(|s: &mut State, e: &KeyEvent, tx: &mut Tx| {
            if e.key == Key::Enter {
                s.open_import_document(tx);
                true
            } else {
                false
            }
        })
        .child(icon(&ic::FILE_DOCUMENT, 15.0).color(k.c.icon_muted))
        .label(t(TextKey::ImportDocument))
        .help(t(TextKey::ImportDocumentHelp))
        .on_press_tx(|s: &mut State, tx: &mut Tx| s.open_import_document(tx))
}

/// DES-01: the sidebar Help button, next to the theme toggle.
fn help_button(k: &Kit, compact: bool) -> El {
    pressable(k, "help-open".to_owned())
        .size(
            if compact { 48.0 } else { 28.0 },
            if compact { 48.0 } else { 28.0 },
        )
        .center()
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .on_key(|s: &mut State, e: &KeyEvent, _: &mut Tx| {
            if e.key == Key::Enter {
                s.open_help();
                true
            } else {
                false
            }
        })
        .child(
            text("?")
                .font(TextStyle::new(14.0, 600.0))
                .color(k.c.icon_muted),
        )
        .label(t(TextKey::KeyboardShortcuts))
        .help(t(TextKey::KeyboardShortcuts))
        .on_press(|s: &mut State| s.open_help())
}

/// v0.5: the sidebar Settings button, next to Help. At 28 pt it matches the
/// `?` and theme buttons and stays reachable from the keyboard.
fn settings_button(k: &Kit, compact: bool) -> El {
    pressable(k, "settings-open".to_owned())
        .size(
            if compact { 48.0 } else { 28.0 },
            if compact { 48.0 } else { 28.0 },
        )
        .center()
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .on_key(|s: &mut State, e: &KeyEvent, _: &mut Tx| {
            if e.key == Key::Enter {
                s.open_settings();
                true
            } else {
                false
            }
        })
        .child(icon(&ic::SETTINGS_GEAR, 15.0).color(k.c.icon_muted))
        .label(t(TextKey::SettingsTitle))
        .help(t(TextKey::TopbarSettingsHelp))
        .on_press(|s: &mut State| s.open_settings())
}

/// Manual sync. One provider per vault. Nothing here starts a background sync.
/// native: sync transports and credentials.
#[cfg(feature = "native")]
fn sync_section(s: &State, k: &Kit) -> El {
    let provider = t(match s.sync_ui.provider_index {
        0 => TextKey::SyncProviderGithubName,
        1 => TextKey::SyncProviderDriveName,
        _ => TextKey::SyncProviderTailscaleName,
    });
    let fields = if s.sync_ui.provider_index == 2 {
        tailnet_fields(s, k)
    } else if s.sync_ui.provider_index == 0 {
        col()
            .w_full()
            .gap(spaced_frame(4.0))
            .child(sync_field(
                k,
                TextKey::SyncFieldGithubOwner,
                &s.sync_ui.github_owner,
                |state| &mut state.sync_ui.github_owner,
            ))
            .child(sync_field(
                k,
                TextKey::SyncFieldRepository,
                &s.sync_ui.github_repo,
                |state| &mut state.sync_ui.github_repo,
            ))
            .child(sync_field(
                k,
                TextKey::SyncFieldBranch,
                &s.sync_ui.github_branch,
                |state| &mut state.sync_ui.github_branch,
            ))
            .child(sync_field(
                k,
                TextKey::SyncFieldPrefix,
                &s.sync_ui.github_prefix,
                |state| &mut state.sync_ui.github_prefix,
            ))
            .child(sync_field(
                k,
                TextKey::SyncFieldGithubClientId,
                &s.sync_ui.github_client_id,
                |state| &mut state.sync_ui.github_client_id,
            ))
    } else {
        col()
            .w_full()
            .gap(spaced_frame(4.0))
            .child(sync_field(
                k,
                TextKey::SyncFieldStoreName,
                &s.sync_ui.drive_store,
                |state| &mut state.sync_ui.drive_store,
            ))
            .child(
                text(t(TextKey::SyncProviderDriveCaption))
                    .font(caption(k))
                    .color(k.c.text_faint)
                    .wrap(),
            )
            .child(sync_field(
                k,
                TextKey::SyncFieldGoogleClientId,
                &s.sync_ui.google_client_id,
                |state| &mut state.sync_ui.google_client_id,
            ))
    };
    settings_card(s, k)
        .key("settings-sync")
        .child(settings_heading(
            k,
            t(TextKey::SyncHeadingProvider),
            Some(t(TextKey::SyncHeadingProviderCaption)),
        ))
        .child(
            SegmentedControl::new(
                &[
                    t(TextKey::SyncProviderGithubName),
                    t(TextKey::SyncProviderDriveShortName),
                    t(TextKey::SyncProviderTailscaleName),
                ],
                Some(s.sync_ui.provider_index),
            )
            .label(t(TextKey::SyncHeadingProvider))
            .on_pick(|state: &mut State, index, _: &mut Tx| state.set_sync_provider(index))
            .build(k),
        )
        .child(fields)
        .child(divider_h(k))
        .child(
            col()
                .w_full()
                .gap(spaced_frame(10.0))
                .child(
                    text(format!("{provider}. {}", s.sync_status()))
                        .key("settings-sync-status")
                        .font(caption(k))
                        .color(k.c.text_base)
                        .wrap(),
                )
                .child(sync_actions_row(
                    k,
                    State::connect_sync,
                    State::sync_now,
                    State::cancel_sync,
                    State::disconnect_sync,
                )),
        )
}

/// The four Sync actions, in one order and with one set of element keys on both
/// hosts: Connect, Sync now, Cancel, Disconnect. The handlers differ (the
/// desktop signs in and runs the engine on a worker; the browser spawns its
/// sync worker), so the caller passes them.
fn sync_actions_row(
    k: &Kit,
    connect: fn(&mut State),
    sync_now: fn(&mut State),
    cancel: fn(&mut State),
    disconnect: fn(&mut State),
) -> El {
    row()
        .w_full()
        .gap(spaced_frame(6.0))
        .flex_wrap()
        .child(
            Button::new(t(TextKey::SyncActionConnect))
                .variant(ButtonVariant::Ghost)
                .on_press(connect)
                .build(k)
                .key("settings-sync-connect"),
        )
        .child(
            Button::new(t(TextKey::SyncActionSyncNow))
                .variant(ButtonVariant::Ghost)
                .on_press(sync_now)
                .build(k)
                .key("settings-sync-now"),
        )
        .child(
            Button::new(t(TextKey::Cancel))
                .variant(ButtonVariant::Ghost)
                .on_press(cancel)
                .build(k)
                .key("settings-sync-cancel"),
        )
        .child(
            Button::new(t(TextKey::SyncActionDisconnect))
                .variant(ButtonVariant::Ghost)
                .on_press(disconnect)
                .build(k)
                .key("settings-sync-disconnect"),
        )
}

/// native: sync transports and credentials.
#[cfg(feature = "native")]
fn tailnet_fields(s: &State, k: &Kit) -> El {
    let role = SegmentedControl::new(
        &[
            t(TextKey::SyncTailnetRoleHost),
            t(TextKey::SyncTailnetRoleJoin),
        ],
        Some(s.sync_ui.tailnet_role_index),
    )
    .label(t(TextKey::SyncTailnetRoleLabel))
    .on_pick(|state: &mut State, index, _: &mut Tx| state.set_tailnet_role(index))
    .build(k);
    let fields = col().w_full().gap(spaced_frame(4.0)).child(role);
    if s.sync_ui.tailnet_role_index == 0 {
        let fields = fields
            .child(sync_field(
                k,
                TextKey::SyncFieldLoopbackPort,
                &s.sync_ui.tailnet_port,
                |state| &mut state.sync_ui.tailnet_port,
            ))
            .child(sync_field(
                k,
                TextKey::SyncFieldAllowedLogins,
                &s.sync_ui.tailnet_allowed,
                |state| &mut state.sync_ui.tailnet_allowed,
            ));
        if s.hosting_tailnet() {
            fields.child(tailnet_key_row(s, k))
        } else {
            fields
        }
    } else {
        fields
            .child(sync_field(
                k,
                TextKey::SyncFieldMagicDnsName,
                &s.sync_ui.tailnet_host,
                |state| &mut state.sync_ui.tailnet_host,
            ))
            .child(sync_field(
                k,
                TextKey::SyncFieldSharedKey,
                &s.sync_ui.tailnet_key,
                |state| &mut state.sync_ui.tailnet_key,
            ))
    }
}

/// Host: the shared key stays masked unless Show key is on. Copy puts it on
/// the clipboard as a secret (kept out of clipboard history, cleared after a
/// minute); Rotate replaces it.
/// native: sync transports and credentials.
#[cfg(feature = "native")]
fn tailnet_key_row(s: &State, k: &Kit) -> El {
    let shown = s.sync_ui.revealed_key.as_ref();
    let value = match shown {
        Some(key) => text(key.expose().to_owned()).key("settings-sync-key-value"),
        None => text("••••••••••••").key("settings-sync-key-value"),
    };
    col()
        .w_full()
        .gap(spaced_frame(2.0))
        .child(
            text(t(TextKey::SyncTailnetKeyLabel))
                .font(caption(k))
                .color(k.c.text_muted),
        )
        .child(value.font(k.ty.ui_compact).color(k.c.text_base))
        .child(
            row()
                .w_full()
                .gap(spaced_frame(6.0))
                .flex_wrap()
                .child(
                    Button::new(t(TextKey::SyncTailnetKeyCopy))
                        .variant(ButtonVariant::Ghost)
                        .on_press_tx(|state: &mut State, tx: &mut Tx| {
                            if let Some(key) = state.tailnet_key_for_copy() {
                                tx.copy_secret(
                                    key.expose().to_owned(),
                                    crate::sync_ui::TAILNET_KEY_CLIPBOARD,
                                );
                            }
                        })
                        .build(k)
                        .key("settings-sync-key-copy"),
                )
                .child(
                    Button::new(if shown.is_some() {
                        t(TextKey::SyncTailnetKeyHide)
                    } else {
                        t(TextKey::SyncTailnetKeyShow)
                    })
                    .variant(ButtonVariant::Ghost)
                    .on_press(|state: &mut State| state.toggle_tailnet_key())
                    .build(k)
                    .key("settings-sync-key-show"),
                )
                .child(
                    Button::new(t(TextKey::SyncTailnetKeyRotate))
                        .variant(ButtonVariant::Ghost)
                        .on_press(|state: &mut State| state.rotate_tailnet_key())
                        .build(k)
                        .key("settings-sync-key-rotate"),
                ),
        )
}

/// One labelled Sync text field. The visible label and the accessible name are
/// the same catalog text; the element key comes from the key's id, so a copy
/// edit moves the text without moving the key. Shared by the desktop's Sync tab
/// and the browser's GitHub tab (#240 slice 8b).
fn sync_field(
    k: &Kit,
    label: TextKey,
    field: &rune::TextEdit,
    edit: impl Fn(&mut State) -> &mut rune::TextEdit + 'static,
) -> El {
    col()
        .w_full()
        .gap(spaced_frame(2.0))
        .child(settings_caption(k, None, t(label)))
        .child(
            TextInput::new(field)
                .label(t(label))
                .width(None)
                .on_edit(edit)
                .build(k)
                .key(sync_field_key(label))
                .label(t(label)),
        )
}

/// The element key of a Sync field: `sync.field.github_owner` becomes
/// `sync-field-github-owner`, so the key follows the catalog id rather than the
/// English label.
fn sync_field_key(label: TextKey) -> String {
    let slug = label.id().rsplit('.').next().unwrap_or_default();
    format!("sync-field-{}", slug.replace('_', "-"))
}

/// The Settings page. It replaces the main column like Help and the Kanban
/// Board settings panel (the sidebar stays), uses the whole width and height
/// left after it, and scrolls its body. Preferences still write through their
/// existing `State` setters, so a click or key press is persisted before the
/// next frame; there is no separate Save button.
///
/// The six tabs ([`SettingsTab`]) keep their old bodies. The tab bar keyed
/// `settings-tabs` wraps its segments instead of overflowing a narrow column,
/// and each tab's body is still keyed `settings-tab-<name>`, so a later
/// section (sync, graph effects) lands by editing one function rather than
/// the page shell.
fn settings_panel(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let pad = page_gutter(s);
    let bottom = if s.compact() {
        s.keyboard_inset.get().max(s.safe_area.get()[2])
    } else {
        0.0
    };
    let content = match s.settings_tab {
        SettingsTab::Vaults => settings_vaults_tab(s, k),
        SettingsTab::Editor => settings_editor_tab(s, k),
        SettingsTab::Appearance => settings_appearance_tab(s, k, layer),
        SettingsTab::Graph => settings_graph_tab(s, k),
        SettingsTab::Sync => settings_sync_tab(s, k),
        SettingsTab::Kanban => crate::kanban_settings::app_tab(s, k),
    };
    col()
        .key("settings-panel")
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .child(settings_header(s, k))
        .child(divider_h(k))
        // The tab strip is page navigation, not a dialog footer: it sits on
        // the page surface with one hairline under the header, and the cards
        // below scroll on their own.
        .child(
            col()
                .key("settings-tab-strip")
                .w_full()
                .min_w(0.0)
                .px(pad)
                .pt(s.spaced(if s.compact() { 10.0 } else { 14.0 }))
                .pb(s.spaced(if s.compact() { 10.0 } else { 6.0 }))
                .child(settings_tab_bar(s, k)),
        )
        // One inner scroll for every tab, the way `help-scroll` fills its
        // page. The Kanban tab has many rows but no dialog-height cap now.
        .child(
            col()
                .key("settings-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .min_w(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(
                    col()
                        .key("settings-body")
                        .w_full()
                        .min_w(0.0)
                        .px(pad)
                        .pt(page_top_pad(s))
                        .pb(page_bottom_pad(s) + bottom)
                        .gap(page_section_gap(s))
                        .child(
                            col()
                                .key("settings-tab-content")
                                .w_full()
                                .min_w(0.0)
                                .child(content),
                        ),
                ),
        )
}

/// The page heading, at the same height and rhythm as the Board and Help
/// pages: title and a faint "saved automatically" line on the left, an
/// affordance on the right. The close control is the shared
/// [`close_button`] — the same text "Close" every page uses — with its Esc
/// chord as help, so it reads as leaving a page rather than dismissing a
/// dialog.
fn settings_header(s: &State, k: &Kit) -> El {
    let compact = s.compact();
    // #461/#538: the header shares the tab strip's and body's density-aware
    // gutter, so the title and Close line up with the cards at every density.
    let pad = page_gutter(s);
    let mut header = row()
        .h(if compact { 64.0 } else { 58.0 })
        .px(pad)
        .gap(spaced_frame(10.0))
        .center_y()
        .child(
            text(t(TextKey::SettingsTitle))
                .key("settings-title")
                .font(TextStyle::new(16.0, 600.0).lh(22.0))
                .color(k.c.text_base),
        );
    if !compact {
        header = header.child(
            text(t(TextKey::SettingsChangesSave))
                .font(caption(k))
                .color(k.c.text_faint)
                .truncate(),
        );
    }
    let close = close_button(k, "settings-close", |s: &mut State| {
        s.close_settings();
    })
    .help(t(TextKey::SettingsClose));
    header.child(spacer()).child(if s.touch_chrome() {
        close.h(48.0).px(s.spaced(16.0))
    } else {
        close
    })
}

/// The chrome a `settings_lane` picker carries: the container's key, the key
/// prefix of its segments and the group's accessible label.
struct SettingsLane {
    key: &'static str,
    segment: &'static str,
    label: TextKey,
}

/// One choice in a settings lane: the Settings tab bar's segments.
trait SettingsChoice: Copy {
    fn lane_label(self) -> &'static str;
    fn lane_selected(self, s: &State) -> bool;
    fn lane_pick(self, s: &mut State);
}

impl SettingsChoice for SettingsTab {
    fn lane_label(self) -> &'static str {
        self.label()
    }
    fn lane_selected(self, s: &State) -> bool {
        s.settings_tab == self
    }
    fn lane_pick(self, s: &mut State) {
        s.set_settings_tab(self);
    }
}

/// One raised, wrapping radiogroup lane for the six-section Settings tab bar.
/// Touch targets keep their 48 pt floor on a phone; only content spacing
/// changes. Appearance › Density has its own control ([`settings_density_picker`])
/// because three long translated labels wrap here.
fn settings_lane<T: SettingsChoice>(
    s: &State,
    k: &Kit,
    lane: SettingsLane,
    items: &'static [T],
) -> El {
    let touch = s.touch_chrome();
    let mut bar = row()
        .key(lane.key)
        .w_full()
        .min_w(0.0)
        .padding(s.spaced(3.0))
        .radius(k.radius.lg)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_muted)
        .gap(s.spaced(if s.compact() { 8.0 } else { 2.0 }))
        .flex_wrap()
        .role("radiogroup")
        .focus_group()
        .label(t(lane.label));
    for (index, item) in items.iter().enumerate() {
        let item = *item;
        let selected = item.lane_selected(s);
        bar = bar.child(
            pressable(k, format!("{}{index}", lane.segment))
                .h(if touch { 48.0 } else { 30.0 })
                .px(s.spaced(if touch { 12.0 } else { 14.0 }))
                .center_y()
                .radius(k.radius.md)
                .fill(if selected {
                    k.c.bg_base
                } else {
                    Color::TRANSPARENT
                })
                .border(if selected { 1.0 } else { 0.0 }, k.c.border_base)
                .role("radio")
                .focusable(true)
                .focus_selected(selected)
                .focus_ring(2.0, 1.0, k.c.border_focus)
                .label(item.lane_label())
                .position_in_set(index + 1, items.len())
                .on_press(move |s: &mut State| item.lane_pick(s))
                .child(
                    text(item.lane_label())
                        .font(k.ty.ui_compact)
                        .color(if selected {
                            k.c.text_base
                        } else {
                            k.c.text_muted
                        }),
                ),
        );
    }
    bar
}

/// The six-section tab bar: one raised lane holds the segments, the way the
/// kit's `SegmentedControl` does, but the lane wraps onto another line in a
/// narrow main column instead of squeezing or painting past the page.
fn settings_tab_bar(s: &State, k: &Kit) -> El {
    settings_lane(
        s,
        k,
        SettingsLane {
            key: "settings-tabs",
            segment: "segment",
            label: TextKey::SettingsSection,
        },
        &SettingsTab::ALL,
    )
}

/// The card surface one Settings group sits on, matching the Help page's
/// section cards: `layer_02`, a hairline border and the kit's large radius.
pub(crate) fn settings_card(s: &State, k: &Kit) -> El {
    page_card(s, k)
}

/// A card's heading: the group title, then its explanation in muted caption
/// text, so every card opens with the same vertical rhythm.
pub(crate) fn settings_heading(k: &Kit, title: &str, explanation: Option<&str>) -> El {
    let mut heading = col()
        .w_full()
        .min_w(0.0)
        .gap(spaced_frame(3.0))
        .child(text(title).font(k.ty.ui_medium).color(k.c.text_base));
    if let Some(explanation) = explanation {
        heading = heading.child(
            text(explanation)
                .font(caption(k))
                .color(k.c.text_muted)
                .wrap(),
        );
    }
    heading
}

/// One titled group inside a Settings tab: a card with a heading, an optional
/// caption, then the control.
pub(crate) fn settings_section(
    s: &State,
    k: &Kit,
    title: &str,
    caption: Option<&str>,
    control: El,
) -> El {
    settings_card(s, k)
        .child(settings_heading(k, title, caption))
        .child(control)
}

/// The Vaults tab's first card: the desktop path control natively, or the
/// host-owned storage explanation on Android and web.
fn vault_storage_section(s: &State, k: &Kit) -> El {
    match vault_storage_copy(vault_storage_mode(s)) {
        Some((title, body)) => settings_card(s, k)
            .key("settings-vault-storage")
            .child(settings_heading(k, t(title), Some(t(body)))),
        None => settings_section(
            s,
            k,
            t(TextKey::SettingsVaultsOpenTitle),
            Some(t(TextKey::SettingsVaultsOpenCaption)),
            vault_prompt_row(s, k),
        ),
    }
}

/// The storage mode this *state* draws.
///
/// A phone host installs its app-private layout on the state (#469); that is
/// the runtime signal the Vaults tab uses. Desktop and web never install one,
/// so the compile-time mode still decides their card. Keeping the override on
/// the state, rather than only on the build features, lets a headless test
/// render the phone tab on any host.
pub(crate) fn vault_storage_mode(s: &State) -> VaultStorage {
    if s.app_private_vaults().is_some() {
        VaultStorage::AndroidPrivate
    } else {
        vault_storage()
    }
}

/// Where this build keeps the open vault, and therefore which storage card
/// the Vaults tab draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VaultStorage {
    /// Desktop: the user chooses any folder on the filesystem.
    Folder,
    /// Android: the app-private folder under the app's home.
    AndroidPrivate,
    /// Web: origin-private storage (OPFS) for this site.
    WebPrivate,
}

/// The build's storage mode. `cfg!` is a compile-time constant, so the branch
/// is fixed per target while the helper stays unit-testable for every mode.
pub(crate) const fn vault_storage() -> VaultStorage {
    vault_storage_for(cfg!(feature = "native"), cfg!(feature = "android-sync"))
}

const fn vault_storage_for(native: bool, android: bool) -> VaultStorage {
    match (native, android) {
        (true, _) => VaultStorage::Folder,
        (false, true) => VaultStorage::AndroidPrivate,
        (false, false) => VaultStorage::WebPrivate,
    }
}

/// The storage card's title and body, or `None` when this build offers the
/// desktop folder-path control instead.
const fn vault_storage_copy(storage: VaultStorage) -> Option<(TextKey, TextKey)> {
    match storage {
        VaultStorage::Folder => None,
        VaultStorage::AndroidPrivate => Some((
            TextKey::SettingsVaultsAndroidTitle,
            TextKey::SettingsVaultsAndroidBody,
        )),
        VaultStorage::WebPrivate => Some((
            TextKey::SettingsVaultsWebTitle,
            TextKey::SettingsVaultsWebBody,
        )),
    }
}

/// Vault archive actions for hosts that registered export/import hooks: the
/// browser and Android builds. The desktop keeps its own folder access and
/// registers none, so it never draws a dead action.
fn vault_transfer_section(s: &State, k: &Kit) -> El {
    let export_label = t(TextKey::PaletteActionExportVault);
    let import_label = t(TextKey::PaletteActionImportVault);
    settings_card(s, k)
        .key("settings-vault-transfer")
        .child(settings_heading(
            k,
            t(TextKey::SettingsVaultsBackupTitle),
            Some(t(TextKey::SettingsVaultsBackupCaption)),
        ))
        .child(
            row()
                .key("settings-vault-transfer-actions")
                .w_full()
                .min_w(0.0)
                .gap(s.spaced(8.0))
                .flex_wrap()
                .child(vault_transfer_button(
                    s,
                    k,
                    "settings-vault-export",
                    export_label,
                    |s: &mut State, tx: &mut Tx| {
                        s.export_vault(tx);
                    },
                ))
                .child(vault_transfer_button(
                    s,
                    k,
                    "settings-vault-import",
                    import_label,
                    |s: &mut State, tx: &mut Tx| {
                        s.import_vault(tx);
                    },
                )),
        )
}

fn vault_transfer_button(
    s: &State,
    k: &Kit,
    key: &str,
    label: &str,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let touch = s.touch_chrome();
    let label = label.to_owned();
    pressable(k, key.to_owned())
        .min_h(if touch { 48.0 } else { 0.0 })
        .px(s.spaced(if touch { 12.0 } else { 10.0 }))
        .py(s.spaced(if touch { 8.0 } else { 5.0 }))
        .border(1.0, k.c.border_base)
        .role("button")
        .label(label.clone())
        .help(label.clone())
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .press_on_return()
        .child(text(label).font(k.ty.ui_compact).color(k.c.text_accent))
        .on_press_tx(on_press)
}

/// Vaults tab: the storage card, then the switch surface for this host.
///
/// Desktop gets the recent-folder list (the typed path card above it), a phone
/// host gets the app-private vault list and a name field, and web gets the
/// storage explanation plus the backup actions its host registered.
fn settings_vaults_tab(s: &State, k: &Kit) -> El {
    // #539: the Vaults tab's fields join the 48 pt touch floor on tablets,
    // like Editor, Graph and Sync already do.
    let kit = touch_kit(s, k);
    let k = &kit;
    let mut tab = col()
        .key("settings-tab-vaults")
        .w_full()
        .gap(page_section_gap(s))
        .child(vault_storage_section(s, k));
    if crate::vault_transfer::available() {
        tab = tab.child(vault_transfer_section(s, k));
    }
    match vault_storage_mode(s) {
        VaultStorage::Folder => tab = tab.child(recent_vaults_section(s, k)),
        VaultStorage::AndroidPrivate => {
            if s.app_private_vaults().is_some() {
                tab = tab
                    .child(app_private_vaults_section(s, k))
                    .child(app_private_new_vault_section(s, k));
                if s.saf_vaults_available() {
                    tab = tab.child(saf_vaults_section(s, k));
                }
            }
        }
        VaultStorage::WebPrivate => {}
    }
    tab
}

/// A non-interactive marker on the vault Settings draws as current: a check
/// glyph and the current-vault word. Shared by every vault list so the active
/// vault reads the same on desktop and on a phone.
fn current_vault_marker(k: &Kit, key: String) -> El {
    row()
        .key(key)
        .gap(spaced_frame(4.0))
        .center_y()
        .child(
            icon(k.glyph.check_small, 12.0)
                .color(k.c.text_accent)
                .a11y_hidden(),
        )
        .child(
            text(t(TextKey::SettingsVaultsPrivateCurrent))
                .font(caption(k))
                .color(k.c.text_base),
        )
}

/// One selectable vault row with the shared selected fill, border and
/// accessibility state.
fn vault_option_row(
    k: &Kit,
    key: String,
    label: &str,
    current: bool,
    index: usize,
    total: usize,
    height: f32,
) -> El {
    row()
        .key(key)
        .w_full()
        .h(height)
        .px(spaced_frame(8.0))
        .radius(k.radius.md)
        .center_y()
        .cursor(Cursor::Pointer)
        .hover(k.c.hover)
        .press(k.c.pressed)
        .role("option")
        .label(label.to_owned())
        .position_in_set(index + 1, total)
        .focusable(true)
        .focus_selected(current)
        .focus_ring(2.0, 1.0, k.c.border_focus)
        .press_on_return()
        .fill(if current {
            k.c.layer_03
        } else {
            Color::TRANSPARENT
        })
        .border(if current { 1.0 } else { 0.0 }, k.c.border_strong)
        .child(
            text(label.to_owned())
                .font(k.ty.ui_compact)
                .color(k.c.text_base)
                .grow(1.0)
                .truncate(),
        )
}

/// Desktop: the most recent folders, with the plain path the person chose.
fn recent_vaults_section(s: &State, k: &Kit) -> El {
    let mut recents = col()
        .key("settings-recents")
        .w_full()
        .gap(s.spaced(2.0))
        .role("listbox")
        .label(t(TextKey::SettingsVaultsRecentTitle));
    if s.recent_vaults().is_empty() {
        recents = recents.child(
            text(t(TextKey::SettingsVaultsRecentEmpty))
                .font(caption(k))
                .color(k.c.text_faint)
                .padding(s.spaced(4.0)),
        );
    } else {
        let total = s.recent_vaults().len();
        let height = if s.touch_chrome() { 48.0 } else { 30.0 };
        for (index, path) in s.recent_vaults().iter().enumerate() {
            let current = s.is_current_vault(path);
            let label = display_path(path);
            let label = label.trim().to_owned();
            let mut row = vault_option_row(
                k,
                format!("settings-recent-{index}"),
                &label,
                current,
                index,
                total,
                height,
            );
            if current {
                row = row.child(current_vault_marker(
                    k,
                    format!("settings-recent-{index}-current"),
                ));
            }
            recents = recents.child(row.on_press(move |s: &mut State| {
                if s.open_recent_vault(index) {
                    s.close_settings();
                }
            }));
        }
    }
    settings_section(
        s,
        k,
        t(TextKey::SettingsVaultsRecentTitle),
        Some(t(TextKey::SettingsVaultsRecentCaption)),
        recents,
    )
}

/// A phone host: every app-private vault, the default first.
///
/// Rows show a vault *name*, never a filesystem path: the phone has no folder
/// to reveal and a `~` path would be a desktop instruction that does nothing
/// here. The current vault is filled, ringed and carries the Current marker
/// instead of a path suffix.
fn app_private_vaults_section(s: &State, k: &Kit) -> El {
    let mut list = col()
        .key("settings-app-vaults")
        .w_full()
        .gap(s.spaced(2.0))
        .role("listbox")
        .label(t(TextKey::SettingsVaultsPrivateTitle));
    let vaults = s.app_private_vault_list();
    let total = vaults.len();
    for (index, vault) in vaults.iter().enumerate() {
        let label = if vault.is_default() {
            t(TextKey::SettingsVaultsPrivateDefault).to_owned()
        } else {
            vault
                .name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .unwrap_or_default()
                .to_owned()
        };
        let current = s.is_current_vault(&vault.path);
        let path = vault.path.clone();
        let height = if s.touch_chrome() { 48.0 } else { 34.0 };
        let mut row = vault_option_row(
            k,
            format!("settings-app-vault-{index}"),
            &label,
            current,
            index,
            total,
            height,
        );
        if current {
            row = row.child(current_vault_marker(
                k,
                format!("settings-app-vault-{index}-current"),
            ));
        }
        list = list.child(row.on_press(move |s: &mut State| {
            if s.switch_app_private_vault(&path) {
                s.close_settings();
            }
        }));
    }
    settings_section(
        s,
        k,
        t(TextKey::SettingsVaultsPrivateTitle),
        Some(t(TextKey::SettingsVaultsPrivateCaption)),
        list,
    )
}

/// A phone host: the name field that creates another app-private vault.
///
/// This is deliberately a name, not a path: the folder is made below the
/// host's parent, and the hint says so. Validation errors appear in the same
/// place the desktop path card reports its own.
fn app_private_new_vault_section(s: &State, k: &Kit) -> El {
    let name_input = TextInput::new(&s.vault_field)
        .label(t(TextKey::SettingsVaultsPrivateNewLabel))
        .width(None)
        .on_edit(|s: &mut State| &mut s.vault_field)
        .on_key(|s: &mut State, e: &KeyEvent, tx: &mut Tx| {
            if e.key == Key::Escape {
                s.close_settings();
                tx.blur();
                return true;
            }
            crate::shortcut(s, e, tx)
        })
        .on_submit(|s: &mut State, _| s.submit_new_vault())
        .build(k)
        .key("app-vault-name")
        .label(t(TextKey::SettingsVaultsPrivateNewLabel));
    let mut panel = col()
        .key("settings-app-vault-new")
        .w_full()
        .gap(s.spaced(6.0))
        .child(settings_caption(
            k,
            Some("app-vault-name-label"),
            t(TextKey::SettingsVaultsPrivateNewLabel),
        ))
        .child(name_input)
        .child(
            text(t(TextKey::SettingsVaultsPrivateNewHint))
                .key("app-vault-name-hint")
                .font(caption(k))
                .color(k.c.text_faint)
                .wrap()
                .w_full(),
        );
    if let Some(error) = &s.error {
        panel = panel.child(
            text(error.clone())
                .key("app-vault-error")
                .font(caption(k))
                .color(k.c.danger.fg)
                .wrap_anywhere()
                .w_full(),
        );
    }
    panel = panel.child(
        pressable(k, "app-vault-create".to_owned())
            .min_h(if s.touch_chrome() { 48.0 } else { 0.0 })
            .px(s.spaced(8.0))
            .py(s.spaced(3.0))
            .fill(k.c.layer_03)
            .child(
                text(t(TextKey::SettingsVaultsPrivateNewAction))
                    .font(caption(k))
                    .color(k.c.text_base),
            )
            .on_press(|s: &mut State| s.submit_new_vault()),
    );
    settings_section(s, k, t(TextKey::SettingsVaultsNewAction), None, panel)
}

/// A phone host: the folders the person picked with Android's folder dialog.
///
/// Rows show the provider's own display name, the provider it came from and the
/// live grant state. A lost grant offers **Reconnect** (the picker again), not a
/// silent re-open: only Android can restore the permission. Refresh re-checks
/// every grant and re-lists the open tree; Remove gives the grant back and
/// never deletes a document. There is no path and no "Reveal" here, because a
/// SAF tree has no local path.
fn saf_vaults_section(s: &State, k: &Kit) -> El {
    let mut list = col().key("settings-saf-vaults").w_full().gap(s.spaced(6.0));
    let mut actions = row()
        .key("settings-saf-actions")
        .w_full()
        .gap(s.spaced(8.0))
        .center_y();
    actions = actions.child(saf_button(
        s,
        k,
        "settings-saf-open",
        TextKey::SettingsVaultsSafOpenAction,
        |s: &mut State| {
            s.pick_saf_vault();
        },
    ));
    actions = actions.child(saf_button(
        s,
        k,
        "settings-saf-refresh",
        TextKey::SettingsVaultsSafRefresh,
        |s: &mut State| {
            s.refresh_saf_vaults();
        },
    ));
    if s.saf_picking() {
        actions = actions.child(
            text(t(TextKey::SettingsVaultsSafPicking))
                .key("settings-saf-picking")
                .font(caption(k))
                .color(k.c.text_faint),
        );
    }
    list = list.child(actions);
    if s.saf_vaults().is_empty() {
        list = list.child(
            text(t(TextKey::SettingsVaultsSafEmpty))
                .key("settings-saf-empty")
                .font(caption(k))
                .color(k.c.text_faint)
                .padding(s.spaced(4.0)),
        );
    } else {
        for (index, vault) in s.saf_vaults().iter().enumerate() {
            list = list.child(saf_vault_row(s, k, index, vault));
        }
    }
    list = list.child(
        text(t(TextKey::SettingsVaultsSafRemoveHint))
            .key("settings-saf-remove-hint")
            .font(caption(k))
            .color(k.c.text_faint)
            .wrap()
            .w_full(),
    );
    settings_section(
        s,
        k,
        t(TextKey::SettingsVaultsSafTitle),
        Some(t(TextKey::SettingsVaultsSafCaption)),
        list,
    )
}

/// A small text action inside a folder-vault row.
fn saf_grant_copy(state: SafVaultState, can_write: bool, k: &Kit) -> (&'static str, Color) {
    match state {
        SafVaultState::Open | SafVaultState::Ready if can_write => {
            (t(TextKey::SettingsVaultsSafReadWrite), k.c.text_muted)
        }
        SafVaultState::Open | SafVaultState::Ready => {
            (t(TextKey::SettingsVaultsSafReadOnly), k.c.text_muted)
        }
        SafVaultState::GrantLost => (t(TextKey::SettingsVaultsSafGrantLost), k.c.danger.fg),
    }
}

fn saf_meta(s: &State, k: &Kit, provider: &str, state: SafVaultState, can_write: bool) -> El {
    let (grant_text, grant_colour) = saf_grant_copy(state, can_write, k);
    let mut meta = col().gap(s.spaced(1.0)).w_full().min_w(0.0);
    if !provider.is_empty() {
        meta = meta.child(
            text(provider.to_owned())
                .font(caption(k))
                .color(k.c.text_faint)
                .truncate(),
        );
    }
    meta.child(
        text(grant_text)
            .font(caption(k))
            .color(grant_colour)
            .wrap()
            .w_full(),
    )
}

fn saf_row_action(s: &State, k: &Kit, index: usize, state: SafVaultState, uri: &str) -> Option<El> {
    match state {
        SafVaultState::Open => None,
        SafVaultState::Ready => Some(saf_button(
            s,
            k,
            &format!("settings-saf-vault-{index}-open"),
            TextKey::SettingsVaultsSafOpenAction,
            {
                let uri = uri.to_owned();
                move |s: &mut State| {
                    s.open_saf_vault(&uri);
                }
            },
        )),
        SafVaultState::GrantLost => Some(saf_button(
            s,
            k,
            &format!("settings-saf-vault-{index}-reconnect"),
            TextKey::SettingsVaultsSafReconnect,
            move |s: &mut State| {
                s.pick_saf_vault();
            },
        )),
    }
}

fn saf_vault_row(s: &State, k: &Kit, index: usize, vault: &SafVault) -> El {
    let state = s.saf_vault_state(vault);
    let current = s.is_current_saf_vault(&vault.uri);
    let trimmed = vault.label.trim();
    let label = if trimmed.is_empty() {
        t(TextKey::SettingsVaultsSafUntitled).to_owned()
    } else {
        trimmed.to_owned()
    };
    let provider = saf_provider_label(&vault.provider);
    let mut row = row()
        .key(format!("settings-saf-vault-{index}"))
        .w_full()
        .min_h(if s.touch_chrome() { 48.0 } else { 0.0 })
        .px(s.spaced(8.0))
        .py(s.spaced(4.0))
        .radius(k.radius.md)
        .center_y()
        .gap(s.spaced(8.0))
        .role("listitem")
        .label(label.clone())
        .focus_selected(current)
        .fill(if current {
            k.c.layer_03
        } else {
            Color::TRANSPARENT
        })
        .border(if current { 1.0 } else { 0.0 }, k.c.border_strong)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(s.spaced(1.0))
                .child(
                    text(label)
                        .key(format!("settings-saf-vault-{index}-label"))
                        .font(k.ty.ui_compact)
                        .color(k.c.text_base)
                        .truncate(),
                )
                .child(saf_meta(s, k, &provider, state, vault.can_write())),
        );
    if current {
        row = row.child(current_vault_marker(
            k,
            format!("settings-saf-vault-{index}-current"),
        ));
    }
    if let Some(button) = saf_row_action(s, k, index, state, &vault.uri) {
        row = row.child(button);
    }
    let remove = vault.uri.clone();
    row.child(saf_button(
        s,
        k,
        &format!("settings-saf-vault-{index}-remove"),
        TextKey::SettingsVaultsSafRemove,
        move |s: &mut State| {
            s.remove_saf_vault(&remove);
        },
    ))
}

fn saf_button(
    s: &State,
    k: &Kit,
    key: &str,
    label: TextKey,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    pressable(k, key.to_owned())
        .min_h(if s.touch_chrome() { 48.0 } else { 0.0 })
        .px(s.spaced(8.0))
        .py(s.spaced(3.0))
        .center_y()
        .fill(k.c.layer_03)
        .border(1.0, k.c.border_muted)
        .child(text(t(label)).font(caption(k)).color(k.c.text_base))
        .on_press(on_press)
}

/// The friendly name of a document provider, or its authority when it is not
/// one of the two Android ships. The authority is provider data, not copy, so
/// showing it unchanged is honest rather than a catalogue gap.
fn saf_provider_label(provider: &str) -> String {
    if provider.contains("externalstorage") {
        t(TextKey::SettingsVaultsSafProviderDevice).to_owned()
    } else if provider.contains("downloads") {
        t(TextKey::SettingsVaultsSafProviderDownloads).to_owned()
    } else {
        provider.to_owned()
    }
}

/// Editor tab: autosave delay and the default note template.
fn settings_editor_tab(s: &State, k: &Kit) -> El {
    // #492: the Editor tab's buttons and text fields join the 48 pt touch
    // floor on tablets, like the Graph and Sync tabs already do.
    let kit = touch_kit(s, k);
    let k = &kit;
    let delay = s.autosave_delay();
    let stepper = row()
        .key("settings-autosave")
        .gap(spaced_frame(8.0))
        .center_y()
        .child(
            Button::new("−")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.nudge_autosave_delay(-0.05))
                .build(k)
                .key("settings-autosave-minus"),
        )
        .child(
            text(format!("{delay:.2} s"))
                .key("settings-autosave-value")
                .font(k.ty.ui_medium)
                .color(k.c.text_base),
        )
        .child(
            Button::new("+")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.nudge_autosave_delay(0.05))
                .build(k)
                .key("settings-autosave-plus"),
        );

    let template = TextArea::new(&s.note_template_field)
        .label(t(TextKey::SettingsEditorTemplateLabel))
        .placeholder(t(TextKey::SettingsEditorTemplatePlaceholder))
        .width(None)
        .rows(3)
        .on_edit(|s: &mut State| &mut s.note_template_field)
        .on_change(|s: &mut State, _: &mut Tx| {
            let template = s.note_template_field.text.clone();
            s.set_note_template(&template);
        })
        .build(k);

    col()
        .key("settings-tab-editor")
        .w_full()
        .gap(page_section_gap(s))
        .child(settings_section(
            s,
            k,
            t(TextKey::SettingsPropertiesVisibilityTitle),
            Some(t(TextKey::SettingsPropertiesVisibilityCaption)),
            settings_properties_visibility(s, k),
        ))
        .child(settings_section(
            s,
            k,
            t(TextKey::SettingsEditorAutosaveTitle),
            Some(t(TextKey::SettingsEditorAutosaveCaption)),
            stepper,
        ))
        .child(settings_section(
            s,
            k,
            t(TextKey::SettingsEditorTemplateTitle),
            Some(t(TextKey::SettingsEditorTemplateCaption)),
            template,
        ))
        .child(settings_section(
            s,
            k,
            t(TextKey::SettingsEditorInsertTitle),
            Some(t(TextKey::SettingsEditorInsertCaption)),
            insert_dates_section(s, k),
        ))
        .child(settings_ocr_section(s, k))
}

/// Settings › Editor: how Read mode presents frontmatter (#561).
fn settings_properties_visibility(s: &State, k: &Kit) -> El {
    let labels: Vec<&str> = PropertiesVisibility::ALL
        .iter()
        .map(|mode| mode.label())
        .collect();
    SegmentedControl::new(&labels, Some(s.properties_visibility().index()))
        .label(t(TextKey::SettingsPropertiesVisibilityTitle))
        .fit()
        .on_pick(|s: &mut State, index, _: &mut Tx| {
            if let Some(visibility) = PropertiesVisibility::ALL.get(index) {
                s.set_properties_visibility(*visibility);
            }
        })
        .build(k)
        .key("settings-properties-visibility")
}

/// Native OCR controls. The browser build never draws this section.
fn settings_ocr_section(s: &State, k: &Kit) -> El {
    #[cfg(not(feature = "ocr"))]
    {
        let _ = (s, k);
        col().key("settings-ocr-hidden")
    }
    #[cfg(feature = "ocr")]
    {
        let enabled = s.recognize_text_in_images();
        let switch = Switch::new(enabled)
            .label(t(TextKey::SettingsOcrToggle))
            .on_toggle(|s: &mut State| {
                let on = !s.recognize_text_in_images();
                s.set_recognize_text_in_images(on);
            })
            .build(k)
            .key("settings-ocr-toggle");
        let health = s.ocr_model_health();
        let status = if !enabled {
            t(TextKey::SettingsOcrCaption).to_owned()
        } else if let Some(message) = s.ocr_status.message.clone() {
            message
        } else if health != muninn_ocr::ModelHealth::Ok {
            t(TextKey::SettingsOcrNotSetUp).to_owned()
        } else if s.ocr_waiting_for_power() {
            t(TextKey::SettingsOcrBatteryPaused).to_owned()
        } else if s.ocr_status.paused {
            t(TextKey::SettingsOcrPaused).to_owned()
        } else if s.ocr_status.running {
            format!(
                "{} {}/{}",
                t(TextKey::SettingsOcrProgress),
                s.ocr_status.done,
                s.ocr_status.total
            )
        } else {
            s.ocr_status
                .message
                .clone()
                .unwrap_or_else(|| t(TextKey::SettingsOcrCaption).to_owned())
        };
        let mut body = col()
            .w_full()
            .gap(spaced_frame(8.0))
            .child(switch)
            .child(settings_caption(k, Some("settings-ocr-status"), &status))
            .child(settings_caption(
                k,
                Some("settings-ocr-license"),
                t(TextKey::SettingsOcrLicense),
            ));
        if enabled && s.ocr_waiting_for_power() {
            body = body.child(
                Button::new(t(TextKey::SettingsOcrRecognizeNow))
                    .on_press(|s: &mut State| s.recognize_ocr_now())
                    .build(k)
                    .key("settings-ocr-now"),
            );
        }
        if enabled && health != muninn_ocr::ModelHealth::Ok {
            body = body.child(
                Button::new(t(TextKey::SettingsOcrDownload))
                    .on_press(|s: &mut State| s.download_ocr_models())
                    .build(k)
                    .key("settings-ocr-download"),
            );
        }
        body = body.child(
            Button::new(t(TextKey::SettingsOcrClear))
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State| s.clear_ocr_cache())
                .build(k)
                .key("settings-ocr-clear"),
        );
        settings_section(
            s,
            k,
            t(TextKey::SettingsOcrTitle),
            Some(t(TextKey::SettingsOcrCaption)),
            body,
        )
    }
}

/// #433: the Insert date/time formats and name lists. Each field persists as
/// it is typed; an empty name list follows the app language and a blank
/// format keeps the built-in one.
fn insert_date_field(
    k: &Kit,
    key: &'static str,
    label: TextKey,
    placeholder: &str,
    field: &rune::TextEdit,
    edit: impl for<'a> Fn(&'a mut State) -> &'a mut rune::TextEdit + Clone + 'static,
    set: fn(&mut State, &str),
) -> El {
    let change = edit.clone();
    let input = TextInput::new(field)
        .label(t(label))
        .placeholder(placeholder)
        .width(None)
        .on_edit(edit)
        .on_change(move |s: &mut State, _: &mut Tx| {
            let text = change(s).text.clone();
            set(s, &text);
        })
        .build(k)
        .key(key)
        .label(t(label));
    col()
        .w_full()
        .gap(spaced_frame(2.0))
        .child(settings_caption(k, Some(&format!("{key}-label")), t(label)))
        .child(input)
}

fn insert_dates_section(s: &State, k: &Kit) -> El {
    let help = |key: TextKey| text(t(key)).font(caption(k)).color(k.c.text_faint).wrap();
    col()
        .key("settings-insert-dates")
        .w_full()
        .gap(s.spaced(10.0))
        .child(insert_date_field(
            k,
            "settings-insert-date-format",
            TextKey::SettingsEditorInsertDateFormatLabel,
            "YYYY-MM-DD",
            &s.insert_date_format_field,
            |s| &mut s.insert_date_format_field,
            State::set_insert_date_format,
        ))
        .child(help(TextKey::SettingsEditorInsertDateFormatHelp))
        .child(insert_date_field(
            k,
            "settings-insert-time-format",
            TextKey::SettingsEditorInsertTimeFormatLabel,
            "HH:mm",
            &s.insert_time_format_field,
            |s| &mut s.insert_time_format_field,
            State::set_insert_time_format,
        ))
        .child(help(TextKey::SettingsEditorInsertTimeFormatHelp))
        .child(insert_date_field(
            k,
            "settings-insert-weekday-names",
            TextKey::SettingsEditorWeekdayNamesLabel,
            t(TextKey::SettingsEditorWeekdayNamesPlaceholder),
            &s.insert_weekday_names_field,
            |s| &mut s.insert_weekday_names_field,
            State::set_insert_weekday_names,
        ))
        .child(help(TextKey::SettingsEditorWeekdayNamesHelp))
        .child(insert_date_field(
            k,
            "settings-insert-month-names",
            TextKey::SettingsEditorMonthNamesLabel,
            t(TextKey::SettingsEditorMonthNamesPlaceholder),
            &s.insert_month_names_field,
            |s| &mut s.insert_month_names_field,
            State::set_insert_month_names,
        ))
        .child(help(TextKey::SettingsEditorMonthNamesHelp))
}

/// Appearance tab: language, theme and accent side by side, the optional tray
/// icon, start at login and the global shortcut.
fn settings_appearance_tab(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    // One palette lookup per frame drives both the "Following Omarchy" note
    // and the theme switcher's stop list. `is_following` is exactly this test.
    let omarchy = crate::omarchy::available(s);
    let theme = settings_theme_control(s, k, omarchy);
    let pair = settings_appearance_pair(s, k, omarchy, theme);
    #[cfg_attr(not(feature = "native"), allow(unused_mut))]
    let mut tab = col()
        .key("settings-tab-appearance")
        .w_full()
        .gap(page_section_gap(s))
        .child(settings_language_section(s, k, layer))
        .child(settings_density_section(s, k))
        .child(pair);
    // native: tray icon and close-to-tray. No phone analogue exists.
    #[cfg(feature = "native")]
    if !s.compact() {
        tab = tab.child(settings_tray_section(s, k));
    }
    if s.compact() {
        return tab;
    }
    tab.child(settings_startup_section(s, k))
        .child(settings_updates_section(s, k))
}

/// The theme control: a "following" note while a shared Omarchy palette owns
/// the appearance, otherwise the same stop list the title-bar button cycles.
fn settings_theme_control(s: &State, k: &Kit, omarchy: bool) -> El {
    if s.theme == ThemeMode::Omarchy && omarchy {
        return text(t(TextKey::SettingsAppearanceThemeFollowing))
            .key("settings-theme-note")
            .font(k.ty.ui_compact)
            .color(k.c.text_muted)
            .wrap();
    }
    // No palette file means no Omarchy choice: same three stops as the button.
    let modes: &'static [ThemeMode] = if omarchy {
        &ThemeMode::ALL
    } else {
        &ThemeMode::WITHOUT_OMARCHY
    };
    let labels: Vec<&str> = modes.iter().map(|mode| mode.label()).collect();
    let selected = modes.iter().position(|mode| *mode == s.theme).unwrap_or(0);
    // #461: the kit's 28 pt segmented box is below the 48 pt touch floor.
    // Raise only this control's metrics on touch layouts; every other
    // segmented control (and the desktop page) keeps the kit's own box.
    let kit = if s.touch_chrome() {
        let mut kit = k.clone();
        kit.metrics.segmented = Some(SegmentedMetrics {
            height: 48.0,
            ..SegmentedMetrics::kit(k)
        });
        kit
    } else {
        k.clone()
    };
    SegmentedControl::new(&labels, Some(selected))
        .label(t(TextKey::SettingsAppearanceThemeTitle))
        // Each segment as wide as its widest label, so "System" and the other
        // names no longer truncate at the default 232 pt width.
        .fit()
        .on_pick(move |s: &mut State, index, _: &mut Tx| {
            if let Some(mode) = modes.get(index) {
                s.set_theme(*mode);
            }
        })
        .build(&kit)
        .key("settings-theme")
}

/// The two colour cards: full width when only one applies, side by side when
/// the main column has room, stacked when it does not. A followed Omarchy
/// theme carries its own accent, so no second picker is offered.
fn settings_appearance_pair(s: &State, k: &Kit, omarchy: bool, theme: El) -> El {
    // The Accent card is taller (caption + swatches); centring the shorter
    // theme control in the paired row keeps both cards' content balanced.
    let theme_control = el()
        .key("settings-theme-control")
        .w_full()
        .min_w(0.0)
        .grow(1.0)
        .center_y()
        .child(theme.w_full());
    let theme_card = settings_section(
        s,
        k,
        t(TextKey::SettingsAppearanceThemeTitle),
        None,
        theme_control,
    )
    .key("settings-theme-card");
    if s.theme == ThemeMode::Omarchy && omarchy {
        return theme_card.w_full();
    }
    let accent_card = settings_section(
        s,
        k,
        t(TextKey::SettingsAppearanceAccentTitle),
        Some(t(TextKey::SettingsAppearanceAccentCaption)),
        settings_accent_control(s, k),
    )
    .key("settings-accent-card");
    // Same wide-layout boundary `main` uses before it drops the links rail:
    // below it the column is a sidebar plus padding narrower than the window.
    if s.window_width.get() >= 980.0 {
        row()
            .key("settings-appearance-pair")
            .w_full()
            .min_w(0.0)
            .gap(spaced_frame(12.0))
            .child(theme_card.grow(1.0))
            .child(accent_card.grow(1.0))
    } else {
        col()
            .key("settings-appearance-pair")
            .w_full()
            .min_w(0.0)
            .gap(spaced_frame(12.0))
            .child(theme_card)
            .child(accent_card)
    }
}

/// Appearance › Accent: one swatch per preset, each named by its localized
/// label. The dot is the preset's own surface; the kit's `bg_accent` and focus
/// tokens mark the picked one, so the selection is obvious without the view
/// re-deriving any colour from the resolved kit.
fn settings_accent_control(s: &State, k: &Kit) -> El {
    let mut swatches = row()
        .key("settings-accent")
        .w_full()
        .min_w(0.0)
        .gap(spaced_frame(6.0))
        .flex_wrap()
        .role("radiogroup")
        .focus_group()
        .label(t(TextKey::SettingsAppearanceAccentTitle));
    for (index, choice) in AccentChoice::ALL.iter().enumerate() {
        let label = choice.label();
        let selected = s.accent == *choice;
        swatches = swatches.child(
            pressable(k, format!("settings-accent/option{index}"))
                .w(64.0)
                .h(56.0)
                .px(spaced_frame(4.0))
                .py(spaced_frame(5.0))
                .gap(spaced_frame(4.0))
                .center()
                .role("radio")
                .focusable(true)
                .focus_selected(selected)
                .focus_ring(2.0, 1.0, k.c.border_focus)
                .label(label)
                .help(label)
                .position_in_set(index + 1, AccentChoice::ALL.len())
                .on_press(move |s: &mut State| s.set_accent(*choice))
                .child(
                    el().size(20.0, 20.0)
                        .radius(10.0)
                        .fill(choice.surface())
                        .border(
                            if selected { 2.0 } else { 1.0 },
                            if selected {
                                k.c.bg_accent
                            } else {
                                k.c.border_muted
                            },
                        )
                        .center()
                        .child(
                            icon(k.glyph.check_small, 12.0)
                                .color(k.c.submit_fg)
                                .opacity(if selected { 1.0 } else { 0.0 }),
                        ),
                )
                .child(
                    text(label)
                        .font(caption(k))
                        .color(if selected {
                            k.c.text_base
                        } else {
                            k.c.text_muted
                        })
                        .wrap(),
                ),
        );
    }
    swatches
}

/// Appearance › Language: a real dropdown, System plus every shipped
/// language named by its endonym (which is never translated). The trigger
/// keeps the `settings-language` key; Rune's Select builds the listbox into
/// `layer`, which `view` mounts at the root so it owns Escape/outside presses.
fn settings_language_section(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let title = t(TextKey::SettingsAppearanceLanguageTitle);
    let mut labels: Vec<&str> = Vec::with_capacity(1 + Lang::SHIPPED.len());
    labels.push(LanguageChoice::System.label());
    labels.extend(
        Lang::SHIPPED
            .iter()
            .map(|lang| LanguageChoice::Language(*lang).label()),
    );
    // A test-only locale (Pseudo) has no picker stop. Showing its endonym on
    // the trigger would draw a non-catalog string, so leave the field unset
    // for any choice outside the shipped list; real choices are always in it.
    let wanted = s.ui_language().label();
    let current = labels.iter().find(|label| **label == wanted).copied();
    let choose = labels.clone();
    let mut trigger = Select::new("settings-language", &labels)
        .current(current)
        .label(title)
        // A flag left over from a dismissed page must not reopen the listbox.
        .open(
            s.language_select_open && s.settings_open && s.settings_tab == SettingsTab::Appearance,
        )
        .on_toggle_tx(|s: &mut State, tx: &mut Tx| {
            s.toggle_language_select();
            tx.instant();
        })
        .on_close_tx(|s: &mut State, tx: &mut Tx| {
            s.close_language_select();
            tx.instant();
        })
        .on_choose(move |s: &mut State, picked: &str, tx: &mut Tx| {
            let index = choose
                .iter()
                .position(|label| *label == picked)
                .unwrap_or(0);
            s.set_ui_language(LanguageChoice::from_index(index));
            s.close_language_select();
            tx.instant();
        })
        // A left-aligned listbox under a hugging trigger, not the kit's
        // right-aligned default: this trigger sits at the left of a card-wide
        // column, so `BottomEnd` hung the listbox hundreds of points to its
        // right (over the Density card on a phone). Near the window edge Rune
        // flips the alignment back to `End`, so the listbox stays inside.
        .placement(rune_kit::Placement::BottomStart)
        .build(k, layer)
        // Test/a11y continuity: the trigger itself keeps the old element key.
        .key("settings-language");
    // #461: the kit's inline trigger is 24 pt tall. On touch layouts the
    // trigger element itself carries the 48 pt hit area, not a wrapper, so a
    // press anywhere in the row opens the listbox and
    // `settings-language-trigger` still anchors it to this control's own rect.
    if s.touch_chrome() {
        trigger = trigger.h(48.0);
    }
    // `Select` anchors its listbox on `{key}-trigger` and returns focus there;
    // this transparent wrapper carries that key around the keyed trigger. It
    // must hug the trigger's width: an anchor stretched by the card's column
    // would put `BottomEnd`'s listbox at the card's right edge.
    let control = el()
        .key("settings-language-trigger")
        .w_fit()
        .min_w(0.0)
        .child(trigger);
    settings_section(
        s,
        k,
        title,
        Some(t(TextKey::SettingsAppearanceLanguageCaption)),
        control,
    )
}

/// Appearance › Density: Compact, Comfortable, Spacious.
///
/// A phone gets its own control rather than the tab-bar lane: three
/// full-width 48 pt rows, one per choice, so the long translated labels never
/// wrap and "Spacious" cannot be orphaned on a second line. A wider page
/// spreads the same choices over one row of equal columns. The selected row
/// keeps a raised `layer_03` fill inside a `border_strong` ring (the kit's
/// `SegmentedControl` indicator), and on a phone it also carries a check mark,
/// so the state is never told by colour alone.
fn settings_density_section(s: &State, k: &Kit) -> El {
    let group = settings_density_picker(s, k);
    settings_section(
        s,
        k,
        t(TextKey::SettingsAppearanceDensityTitle),
        Some(t(TextKey::SettingsAppearanceDensityCaption)),
        group,
    )
}

fn settings_density_picker(s: &State, k: &Kit) -> El {
    let compact = s.compact();
    let touch = s.touch_chrome();
    // Stacked rows fit every translation at phone width, at 200% text, and
    // on a narrow touch tablet; the wide default keeps one equal row.
    let stacked = compact || text_scale(k) > 1.5 || main_width(s) < 500.0;
    let mut picker = if stacked {
        col()
            .key("settings-density")
            .w_full()
            .min_w(0.0)
            .gap(spaced_frame(8.0))
    } else {
        row()
            .key("settings-density")
            .w_full()
            .min_w(0.0)
            .padding(spaced_frame(3.0))
            .radius(k.radius.lg)
            .fill(k.c.layer_01)
            .border(1.0, k.c.border_muted)
            .gap(spaced_frame(2.0))
    };
    picker = picker
        .role("radiogroup")
        .focus_group()
        .label(t(TextKey::SettingsAppearanceDensityTitle));
    for (index, density) in Density::ALL.iter().enumerate() {
        let density = *density;
        let selected = s.density() == density;
        let mut option = pressable(k, format!("settings-density/option{index}"))
            .min_w(0.0)
            .role("radio")
            .focusable(true)
            .focus_selected(selected)
            .focus_ring(2.0, 1.0, k.c.border_focus)
            .label(density.label())
            .position_in_set(index + 1, Density::ALL.len())
            .on_press(move |s: &mut State| s.set_density(density));
        option = if stacked {
            option
                .w_full()
                .h(48.0)
                .px(spaced_frame(12.0))
                .center_y()
                .gap(spaced_frame(8.0))
                .fill(if selected { k.c.layer_03 } else { k.c.layer_01 })
        } else {
            option
                .grow(1.0)
                .shrink()
                .h(if touch { 48.0 } else { 30.0 })
                .px(spaced_frame(12.0))
                .center()
                .fill(if selected {
                    k.c.layer_03
                } else {
                    Color::TRANSPARENT
                })
        };
        option = if stacked {
            option.border(
                1.0,
                if selected {
                    k.c.border_strong
                } else {
                    k.c.border_muted
                },
            )
        } else {
            option.border(if selected { 1.0 } else { 0.0 }, k.c.border_strong)
        }
        .radius(k.radius.md);
        if selected {
            // The selected choice reads as raised, as the kit's segmented
            // indicator does, not as a slightly lighter flat fill.
            option = option.box_shadow(Shadow {
                spread: 0.5,
                color: k.c.border_strong,
                ..Default::default()
            });
        }
        let label = text(density.label())
            .font(k.ty.ui_compact)
            .color(if selected {
                k.c.text_base
            } else {
                k.c.text_muted
            })
            .min_w(0.0);
        let mut body = option;
        if stacked {
            body = body.child(label.grow(1.0));
        } else {
            body = body.child(label);
        }
        if stacked {
            body = body.child(
                icon(k.glyph.check_small, 16.0)
                    .key(format!("settings-density/check{index}"))
                    .color(k.c.icon_accent)
                    .opacity(if selected { 1.0 } else { 0.0 })
                    .a11y_hidden(),
            );
        }
        picker = picker.child(body);
    }
    picker
}

/// Appearance › Tray icon: Show tray icon and Close to tray, each with a
/// status line. Disabled where Rune has no tray (macOS at the pinned
/// revision); Close to tray also needs the tray icon on.
/// native: tray.
#[cfg(feature = "native")]
fn settings_tray_section(s: &State, k: &Kit) -> El {
    let supported = crate::tray_supported();
    let switch = Switch::new(s.tray_icon() && supported)
        .label(t(TextKey::SettingsAppearanceTrayShow))
        .disabled(!supported)
        .on_toggle(|s: &mut State| {
            let on = !s.tray_icon();
            s.set_tray_icon(on);
        })
        .build(k)
        .key("settings-tray-icon");
    let status = if !supported {
        t(TextKey::SettingsAppearanceUnavailable).to_owned()
    } else if let Some(error) = s.tray_error() {
        tray_error(error)
    } else if s.tray_icon() {
        t(TextKey::SettingsAppearanceTrayStatusOn).to_owned()
    } else {
        t(TextKey::SettingsAppearanceStateOff).to_owned()
    };
    let close_enabled = supported && s.tray_icon();
    let close = Switch::new(s.close_to_tray() && close_enabled)
        .label(t(TextKey::SettingsAppearanceCloseToTrayTitle))
        .disabled(!close_enabled)
        .on_toggle(|s: &mut State| {
            let on = !s.close_to_tray();
            s.set_close_to_tray(on);
        })
        .build(k)
        .key("settings-close-to-tray");
    let close_status = if !supported {
        t(TextKey::SettingsAppearanceUnavailable)
    } else if !s.tray_icon() {
        t(TextKey::SettingsAppearanceCloseToTrayNeedsTray)
    } else if !s.close_to_tray() {
        t(TextKey::SettingsAppearanceCloseToTrayOff)
    } else if s.closes_to_tray() {
        t(TextKey::SettingsAppearanceCloseToTrayOn)
    } else {
        t(TextKey::SettingsAppearanceCloseToTrayNoIcon)
    };
    settings_section(
        s,
        k,
        t(TextKey::SettingsAppearanceTrayTitle),
        Some(t(TextKey::SettingsAppearanceTrayCaption)),
        col()
            .w_full()
            .gap(spaced_frame(8.0))
            .child(switch)
            .child(settings_caption(k, Some("settings-tray-status"), &status))
            .child(close)
            .child(settings_caption(
                k,
                Some("settings-close-to-tray-status"),
                close_status,
            )),
    )
}

/// Appearance › Startup: Start Muninn at login and the global shortcut.
fn settings_startup_section(s: &State, k: &Kit) -> El {
    // native: Start Muninn at login (XDG autostart entry / Windows Run key).
    #[cfg(feature = "native")]
    let (login, login_status) = {
        let autostart = s.autostart_available;
        let login = Switch::new(s.auto_start() && autostart)
            .label(t(TextKey::SettingsAppearanceLoginTitle))
            .disabled(!autostart)
            .on_toggle(|s: &mut State| {
                let on = !s.auto_start();
                s.set_auto_start(on);
            })
            .build(k)
            .key("settings-auto-start");
        let login_status = if !autostart {
            t(TextKey::SettingsAppearanceUnavailable).to_owned()
        } else if let Some(error) = s.auto_start_error() {
            login_item_error(error)
        } else if s.auto_start() {
            t(TextKey::SettingsAppearanceLoginOn).to_owned()
        } else {
            t(TextKey::SettingsAppearanceStateOff).to_owned()
        };
        (login, login_status)
    };
    let chord = crate::show_shortcut_label();
    let shortcut = Switch::new(s.show_shortcut())
        .label(show_with_chord(chord))
        .on_toggle(|s: &mut State| {
            let on = !s.show_shortcut();
            s.set_show_shortcut(on);
        })
        .build(k)
        .key("settings-show-shortcut");
    let shortcut_status = match (s.show_shortcut(), s.shortcut_phase()) {
        (_, crate::ShortcutPhase::Failed(error)) => shortcut_failed(chord, error),
        (true, crate::ShortcutPhase::Bound) => shortcut_on(chord),
        (true, crate::ShortcutPhase::Pending) => {
            t(TextKey::SettingsAppearanceShortcutRegistering).to_owned()
        }
        (true, _) => t(TextKey::SettingsAppearanceStateOn).to_owned(),
        (false, _) => t(TextKey::SettingsAppearanceStateOff).to_owned(),
    };
    #[cfg_attr(not(feature = "native"), allow(unused_mut))]
    let mut panel = col().w_full().gap(spaced_frame(8.0));
    #[cfg(feature = "native")]
    {
        panel = panel.child(login).child(settings_caption(
            k,
            Some("settings-auto-start-status"),
            &login_status,
        ));
    }
    settings_section(
        s,
        k,
        t(TextKey::SettingsAppearanceStartupTitle),
        None,
        panel.child(shortcut).child(settings_caption(
            k,
            Some("settings-show-shortcut-status"),
            &shortcut_status,
        )),
    )
}

/// Appearance › Updates: the notify-only release check, on by default, with
/// the status line saying exactly what leaves the machine.
fn settings_updates_section(s: &State, k: &Kit) -> El {
    let enabled = s.check_for_updates();
    let switch = Switch::new(enabled)
        .label(t(TextKey::SettingsAppearanceUpdateTitle))
        .on_toggle(|s: &mut State| {
            let on = !s.check_for_updates();
            s.set_check_for_updates(on);
        })
        .build(k)
        .key("settings-check-updates");
    let status = if enabled {
        t(TextKey::SettingsAppearanceUpdateOn)
    } else {
        t(TextKey::SettingsAppearanceUpdateOff)
    };
    settings_section(
        s,
        k,
        t(TextKey::SettingsAppearanceUpdateTitle),
        Some(t(TextKey::SettingsAppearanceUpdateCaption)),
        col()
            .w_full()
            .gap(spaced_frame(8.0))
            .child(switch)
            .child(settings_caption(
                k,
                Some("settings-check-updates-status"),
                status,
            )),
    )
}

/// A muted caption, optionally keyed, under a control or above a field.
fn settings_caption(k: &Kit, key: Option<&str>, line: &str) -> El {
    let caption = text(line.to_owned())
        .font(caption(k))
        .color(k.c.text_muted)
        .wrap();
    match key {
        Some(key) => caption.key(key),
        None => caption,
    }
}

/// Graph tab: how the knowledge graph looks and moves.
///
/// **Graph effects** picks the node-border and edge-line family together, so a
/// preset always reads as one treatment rather than two unrelated effects.
/// **Effect intensity** (Subtle / Balanced / Intense) scales the Electric
/// preset's shape and glow, and the delete burn; Balanced is the original look.
/// **Reduce motion** is a persisted System / On / Off choice. The status line
/// under it shows the resolved value ([`State::reduced_motion`]), which is what
/// the layout, camera and transitions obey. Effects read it too: a preset never
/// animates when motion is reduced.
fn settings_graph_tab(s: &State, k: &Kit) -> El {
    let kit = touch_kit(s, k);
    let k = &kit;
    let labels: Vec<&str> = ReduceMotion::ALL.iter().map(|m| m.label()).collect();
    let picker = SegmentedControl::new(&labels, Some(s.reduce_motion().index()))
        .label(t(TextKey::SettingsGraphReduceMotionTitle))
        .fit()
        .on_pick(|s: &mut State, index, _: &mut Tx| {
            if let Some(mode) = ReduceMotion::ALL.get(index) {
                s.set_reduce_motion(*mode);
            }
        })
        .build(k)
        .key("settings-reduce-motion");
    let status = if s.reduced_motion_env {
        t(TextKey::SettingsGraphReduceMotionEnv)
    } else {
        match (s.reduce_motion(), s.reduced_motion()) {
            (ReduceMotion::System, true) => t(TextKey::SettingsGraphReduceMotionSystemOn),
            (ReduceMotion::System, false) => t(TextKey::SettingsGraphReduceMotionSystemOff),
            (_, true) => t(TextKey::SettingsGraphReduceMotionOn),
            (_, false) => t(TextKey::SettingsGraphReduceMotionOff),
        }
    };
    let effect_labels: Vec<&str> = GraphEffects::ALL.iter().map(|e| e.label()).collect();
    let effects = SegmentedControl::new(&effect_labels, Some(s.graph_effects().index()))
        .label(t(TextKey::SettingsGraphEffectsTitle))
        .fit()
        .on_pick(|s: &mut State, index, _: &mut Tx| {
            if let Some(effects) = GraphEffects::ALL.get(index) {
                s.set_graph_effects(*effects);
            }
        })
        .build(k)
        .key("settings-graph-effects");
    let intensity_labels: Vec<&str> = GraphEffectIntensity::ALL
        .iter()
        .map(|i| i.label())
        .collect();
    let intensity = SegmentedControl::new(&intensity_labels, Some(s.effect_intensity().index()))
        .label(t(TextKey::SettingsGraphIntensityTitle))
        .fit()
        .on_pick(|s: &mut State, index, _: &mut Tx| {
            if let Some(intensity) = GraphEffectIntensity::ALL.get(index) {
                s.set_effect_intensity(*intensity);
            }
        })
        .build(k)
        .key("settings-graph-effect-intensity");
    col()
        .key("settings-tab-graph")
        .w_full()
        .gap(page_section_gap(s))
        .child(settings_section(
            s,
            k,
            t(TextKey::SettingsGraphReduceMotionTitle),
            Some(t(TextKey::SettingsGraphReduceMotionCaption)),
            col().w_full().gap(spaced_frame(8.0)).child(picker).child(
                text(status)
                    .key("settings-reduced-motion-status")
                    .font(caption(k))
                    .color(k.c.text_muted)
                    .wrap(),
            ),
        ))
        .child(settings_section(
            s,
            k,
            t(TextKey::SettingsGraphEffectsTitle),
            Some(t(TextKey::SettingsGraphEffectsCaption)),
            col().w_full().gap(spaced_frame(8.0)).child(effects),
        ))
        .child(settings_section(
            s,
            k,
            t(TextKey::SettingsGraphIntensityTitle),
            Some(t(TextKey::SettingsGraphIntensityCaption)),
            col().w_full().gap(spaced_frame(8.0)).child(intensity),
        ))
}

/// Sync tab: the vault's sync provider, its fields, the status line, and
/// Connect / Sync now / Cancel / Disconnect ([`sync_section`]).
fn settings_sync_tab(s: &State, k: &Kit) -> El {
    let kit = touch_kit(s, k);
    let k = &kit;
    // native: sync transports, credentials and the Tailnet host.
    #[cfg(feature = "native")]
    {
        col()
            .key("settings-tab-sync")
            .w_full()
            .child(sync_section(s, k))
    }
    // The browser's GitHub surface (#240 slice 8b). The tab itself is shared,
    // so it keeps its key and the body is this host's own.
    #[cfg(not(feature = "native"))]
    {
        // The Android host installs hooks at boot; a browser session never
        // does. The choice is runtime-only, so a unified workspace build that
        // compiles `android-sync` into the browser still draws `web_sync`.
        #[cfg(feature = "android-sync")]
        {
            if crate::android_sync::installed() {
                return col()
                    .key("settings-tab-sync")
                    .w_full()
                    .child(android_sync_section(s, k));
            }
        }
        col()
            .key("settings-tab-sync")
            .w_full()
            .child(web_sync_section(s, k))
    }
}

/// The Android host's Drive-only Sync tab (stages 6-7). One Google Drive
/// binding, Connect / Sync now / Cancel / Disconnect, and the same status
/// element key the desktop and browser use. Drawn only when the host installed
/// `android_sync` hooks.
#[cfg(all(feature = "android-sync", any(test, not(feature = "native"))))]
fn android_sync_section(s: &State, k: &Kit) -> El {
    // #471: the sync engine needs POSIX rename and a local path, so a folder
    // vault cannot be synced. Say so instead of drawing a Connect button that
    // would fail after sign-in.
    if s.is_saf_vault() {
        return settings_card(s, k)
            .key("settings-sync-saf")
            .child(settings_heading(
                k,
                t(TextKey::AndroidSyncSafTitle),
                Some(t(TextKey::AndroidSyncSafBody)),
            ));
    }
    settings_card(s, k)
        .key("settings-sync-android")
        .child(settings_heading(k, t(TextKey::SyncProviderDriveName), None))
        .child(
            col()
                .w_full()
                .gap(spaced_frame(4.0))
                .child(sync_field(
                    k,
                    TextKey::SyncFieldStoreName,
                    &s.android_sync.drive_store,
                    |state| &mut state.android_sync.drive_store,
                ))
                .child(
                    text(t(TextKey::SyncProviderDriveCaption))
                        .key("settings-sync-android-caption")
                        .font(caption(k))
                        .color(k.c.text_faint)
                        .wrap(),
                )
                .child(
                    text(t(TextKey::AndroidSyncDriveNote))
                        .key("settings-sync-android-note")
                        .font(caption(k))
                        .color(k.c.text_faint)
                        .wrap(),
                ),
        )
        .child(divider_h(k))
        .child({
            let authorization = s.android_authorization_state();
            let authorization_text = authorization.status_text();
            let mut details = col().w_full().gap(spaced_frame(10.0)).child(
                text(authorization_text.clone())
                    .key("settings-sync-android-authorization")
                    .font(caption(k))
                    .color(k.c.text_base)
                    .wrap(),
            );
            if let (
                crate::android_sync::AndroidAuthorizationState::Failed { detail: failed },
                Some(raw),
            ) = (&authorization, s.android_sync.sign_in_detail.as_deref())
                && s.android_sync.sign_in_error.as_deref() == Some(failed.as_str())
                && !failed.contains(raw)
            {
                details = details.child(
                    text(crate::android_sync::sign_in_detail_line(raw))
                        .key("settings-sync-android-detail")
                        .font(caption(k))
                        .color(k.c.text_faint)
                        .wrap(),
                );
            }
            let status = s.android_sync_status();
            if !status.is_empty() && status != authorization_text {
                details = details.child(
                    text(format!("{}. {}", t(TextKey::SyncProviderDriveName), status))
                        .key("settings-sync-status")
                        .font(caption(k))
                        .color(k.c.text_faint)
                        .wrap(),
                );
            }
            details.child(sync_actions_row(
                k,
                State::connect_android_sync,
                State::android_sync_now,
                State::cancel_android_sync,
                State::disconnect_android_sync,
            ))
        })
}

/// The browser's sync tab (#240 slices 8b, 9): a two-option provider control
/// (GitHub, Google Drive), that provider's fields, the status line, and
/// Connect / Sync now / Cancel / Disconnect. The shape mirrors `sync_section`
/// so the two doors read as one app.
///
/// GitHub shows a masked PAT field; Drive shows a store name and no token field
/// at all, because its sign-in is Google Identity Services' popup and the
/// surface never re-displays a token. Tailscale is not an option here: it stays
/// a desktop-only door (#240 slice 10).
///
/// Compiled for the browser and, under test, on the host: the native Settings
/// page draws the desktop surface, but the web surface's layout is still
/// asserted headlessly.
#[cfg(any(test, not(feature = "native")))]
fn web_sync_section(s: &State, k: &Kit) -> El {
    let provider = match s.web_sync.provider() {
        crate::web_sync::WebSyncProvider::Github => t(TextKey::SyncProviderGithubName),
        crate::web_sync::WebSyncProvider::Drive => t(TextKey::SyncProviderDriveName),
    };
    let status = format!("{provider}. {}", s.web_sync_status());
    let fields = match s.web_sync.provider() {
        crate::web_sync::WebSyncProvider::Github => col()
            .w_full()
            .gap(spaced_frame(4.0))
            .child(sync_field(
                k,
                TextKey::SyncFieldGithubOwner,
                &s.web_sync.owner,
                |state| &mut state.web_sync.owner,
            ))
            .child(sync_field(
                k,
                TextKey::SyncFieldRepository,
                &s.web_sync.repo,
                |state| &mut state.web_sync.repo,
            ))
            .child(sync_field(
                k,
                TextKey::SyncFieldBranch,
                &s.web_sync.branch,
                |state| &mut state.web_sync.branch,
            ))
            .child(sync_field(
                k,
                TextKey::SyncFieldPrefix,
                &s.web_sync.prefix,
                |state| &mut state.web_sync.prefix,
            ))
            .child(sync_field(
                k,
                TextKey::SyncWebFieldPat,
                &s.web_sync.token,
                |state| &mut state.web_sync.token,
            ))
            .child(
                text(t(TextKey::SyncWebPatCaption))
                    .key("settings-sync-pat-caption")
                    .font(caption(k))
                    .color(k.c.text_faint)
                    .wrap(),
            ),
        crate::web_sync::WebSyncProvider::Drive => col()
            .w_full()
            .gap(spaced_frame(4.0))
            .child(sync_field(
                k,
                TextKey::SyncFieldStoreName,
                &s.web_sync.drive_store,
                |state| &mut state.web_sync.drive_store,
            ))
            .child(
                text(t(TextKey::SyncProviderDriveCaption))
                    .key("settings-sync-drive-caption")
                    .font(caption(k))
                    .color(k.c.text_faint)
                    .wrap(),
            )
            .child(
                text(t(TextKey::SyncWebDriveNote))
                    .key("settings-sync-drive-note")
                    .font(caption(k))
                    .color(k.c.text_faint)
                    .wrap(),
            ),
    };
    settings_card(s, k)
        .key("settings-sync")
        .child(settings_heading(
            k,
            t(TextKey::SyncWebHeading),
            Some(t(TextKey::SyncWebHeadingCaption)),
        ))
        .child(
            col()
                .w_full()
                .gap(spaced_frame(6.0))
                .child(
                    SegmentedControl::new(
                        &[
                            t(TextKey::SyncProviderGithubName),
                            t(TextKey::SyncProviderDriveShortName),
                        ],
                        Some(s.web_sync.provider().index()),
                    )
                    .label(t(TextKey::SyncHeadingProvider))
                    .on_pick(|state: &mut State, index, _: &mut Tx| {
                        state.set_web_sync_provider(index)
                    })
                    .build(k)
                    .key("settings-sync-provider"),
                )
                .child(
                    text(t(TextKey::SyncWebProviderNote))
                        .key("settings-sync-provider-note")
                        .font(caption(k))
                        .color(k.c.text_faint)
                        .wrap(),
                ),
        )
        .child(fields)
        .child(divider_h(k))
        .child(
            col()
                .w_full()
                .gap(spaced_frame(10.0))
                .child(
                    text(status)
                        .key("settings-sync-status")
                        .font(caption(k))
                        .color(k.c.text_base)
                        .wrap(),
                )
                .child(sync_actions_row(
                    k,
                    State::connect_web_sync,
                    State::web_sync_now,
                    State::cancel_web_sync,
                    State::disconnect_web_sync,
                )),
        )
}

fn vault_prompt_row(s: &State, k: &Kit) -> El {
    let path_input = TextInput::new(&s.vault_field)
        .label(t(TextKey::SettingsVaultsPathLabel))
        .placeholder("~/notes")
        .width(None)
        .on_edit(|s: &mut State| &mut s.vault_field)
        .on_key(|s: &mut State, e: &KeyEvent, tx: &mut Tx| {
            if e.key == Key::Escape {
                // Esc closes the Settings page even while the field
                // owns typing.
                s.close_settings();
                tx.blur();
                return true;
            }
            crate::shortcut(s, e, tx)
        })
        .on_submit(|s: &mut State, _| s.submit_vault_path())
        .build(k)
        .key("vault-path")
        .label(t(TextKey::SettingsVaultsPathLabel));
    col()
        .key("vault-prompt")
        .w_full()
        .gap(spaced_frame(4.0))
        .child(settings_caption(
            k,
            Some("vault-path-label"),
            t(TextKey::SettingsVaultsPathLabel),
        ))
        .child(path_input)
        .child(
            text(t(TextKey::SettingsVaultsPathHint))
                .key("vault-hint")
                .font(caption(k))
                .color(k.c.text_faint)
                .wrap()
                .w_full(),
        )
        .child(if let Some(error) = &s.error {
            text(error.clone())
                .key("vault-prompt-error")
                .font(caption(k))
                .color(k.c.danger.fg)
                .wrap_anywhere()
                .w_full()
        } else {
            el()
        })
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .gap(spaced_frame(6.0))
                .center_y()
                .flex_wrap()
                .child(
                    pressable(k, "vault-open".to_owned())
                        .min_h(if s.touch_chrome() { 48.0 } else { 0.0 })
                        .min_w(if s.touch_chrome() { 48.0 } else { 0.0 })
                        .px(spaced_frame(8.0))
                        .py(spaced_frame(3.0))
                        .fill(k.c.layer_03)
                        .child(
                            text(t(TextKey::SettingsVaultsOpenAction))
                                .font(caption(k))
                                .color(k.c.text_base),
                        )
                        .on_press(|s: &mut State| s.submit_vault_path()),
                )
                .child(
                    pressable(k, "vault-create".to_owned())
                        .min_h(if s.touch_chrome() { 48.0 } else { 0.0 })
                        .min_w(if s.touch_chrome() { 48.0 } else { 0.0 })
                        .px(spaced_frame(8.0))
                        .py(spaced_frame(3.0))
                        .child(
                            text(t(TextKey::SettingsVaultsNewAction))
                                .font(caption(k))
                                .color(k.c.text_muted),
                        )
                        .on_press(|s: &mut State| s.submit_new_vault()),
                )
                .child(
                    pressable(k, "vault-cancel".to_owned())
                        .min_h(if s.touch_chrome() { 48.0 } else { 0.0 })
                        .min_w(if s.touch_chrome() { 48.0 } else { 0.0 })
                        .px(spaced_frame(8.0))
                        .py(spaced_frame(3.0))
                        .child(
                            text(t(TextKey::Cancel))
                                .font(caption(k))
                                .color(k.c.text_muted),
                        )
                        .on_press(|s: &mut State| s.cancel_vault_prompt()),
                ),
        )
}

/// `~/sub/path` when below the home directory, otherwise the full path.
pub fn display_path(path: &std::path::Path) -> String {
    #[cfg(feature = "native")]
    {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
        if let Some(home) = home.map(std::path::PathBuf::from)
            && let Ok(rest) = path.strip_prefix(&home)
        {
            if rest.as_os_str().is_empty() {
                return "~".to_owned();
            }
            return format!("~/{}", rest.to_string_lossy());
        }
    }
    path.to_string_lossy().into_owned()
}

/// Inline name field for a note being created in its folder group.
/// Enter submits, Escape cancels; an empty name creates nothing.
fn new_note_row(s: &State, k: &Kit) -> El {
    row()
        .key("new-note-prompt")
        .w_full()
        .px(s.spaced(10.0))
        .pl(s.spaced(20.0))
        .gap(s.spaced(9.0))
        .center_y()
        .child(
            text_input(&s.new_note_field, k.ty.ui_compact)
                .key("new-note-name")
                .label(t(TextKey::NewNoteName))
                .single_line()
                .grow(1.0)
                .color(k.c.text_base)
                .caret(k.c.text_accent, k.selection())
                .placeholder(t(TextKey::NoteNamePlaceholder), k.c.text_faint)
                .on_edit(|s: &mut State| &mut s.new_note_field)
                .on_input_key(|s: &mut State, e: &KeyEvent, tx: &mut Tx| {
                    if e.key == Key::Escape {
                        s.cancel_new_note();
                        tx.blur();
                        return true;
                    }
                    crate::shortcut(s, e, tx)
                })
                .on_submit(|s: &mut State, _| s.submit_new_note()),
        )
        .child(
            row()
                .key("new-note-cancel")
                .px(s.spaced(8.0))
                .py(s.spaced(4.0))
                .radius(6.0)
                .center_y()
                .cursor(Cursor::Pointer)
                .hover(k.c.hover)
                .child(
                    text(t(TextKey::Cancel))
                        .font(caption(k))
                        .color(k.c.text_muted),
                )
                .on_press(|s: &mut State| s.cancel_new_note()),
        )
}

/// Inline rename field replacing a note row. Enter saves, Escape undoes.
fn rename_note_row(s: &State, k: &Kit) -> El {
    row()
        .key("rename-note-prompt")
        .w_full()
        .h(48.0)
        .px(s.spaced(10.0))
        .pl(s.spaced(20.0))
        .gap(s.spaced(9.0))
        .radius(7.0)
        .center_y()
        .fill(k.alpha(k.c.text_accent, 0.10))
        .child(
            text_input(&s.rename_field, k.ty.ui_compact)
                .key("rename-note-name")
                .label(t(TextKey::RenameNoteName))
                .single_line()
                .grow(1.0)
                .color(k.c.text_base)
                .caret(k.c.text_accent, k.selection())
                .on_edit(|s: &mut State| &mut s.rename_field)
                .on_input_key(|s: &mut State, e: &KeyEvent, tx: &mut Tx| {
                    if e.key == Key::Escape {
                        s.cancel_rename_note();
                        tx.blur();
                        return true;
                    }
                    crate::shortcut(s, e, tx)
                })
                .on_submit(|s: &mut State, _| s.submit_rename_note()),
        )
        .child(
            row()
                .key("rename-note-cancel")
                .px(s.spaced(8.0))
                .py(s.spaced(4.0))
                .radius(6.0)
                .center_y()
                .cursor(Cursor::Pointer)
                .hover(k.c.hover)
                .child(
                    text(t(TextKey::Cancel))
                        .font(caption(k))
                        .color(k.c.text_muted),
                )
                .on_press(|s: &mut State| s.cancel_rename_note()),
        )
}

/// Inline name field for a folder being created under its parent group.
fn new_folder_row(s: &State, k: &Kit) -> El {
    folder_field_row(
        s,
        k,
        "new-folder-name",
        t(TextKey::FolderNamePlaceholder),
        true,
    )
}

/// Inline rename field for a folder, shown under its header.
fn rename_folder_row(s: &State, k: &Kit) -> El {
    folder_field_row(s, k, "rename-folder-name", "", false)
}

fn folder_field_row(s: &State, k: &Kit, key: &str, placeholder: &str, is_new: bool) -> El {
    let key = key.to_owned();
    row()
        .key(format!("{key}-row"))
        .w_full()
        .px(s.spaced(10.0))
        .pl(s.spaced(20.0))
        .gap(s.spaced(9.0))
        .center_y()
        .child(
            text_input(
                if is_new {
                    &s.new_folder_field
                } else {
                    &s.rename_folder_field
                },
                k.ty.ui_compact,
            )
            .key(key)
            .label(if is_new {
                t(TextKey::NewFolderName)
            } else {
                t(TextKey::RenameFolderName)
            })
            .single_line()
            .grow(1.0)
            .color(k.c.text_base)
            .caret(k.c.text_accent, k.selection())
            .placeholder(placeholder, k.c.text_faint)
            .on_edit(move |s: &mut State| -> &mut rune::TextEdit {
                if is_new {
                    &mut s.new_folder_field
                } else {
                    &mut s.rename_folder_field
                }
            })
            .on_input_key(move |s: &mut State, e: &KeyEvent, tx: &mut Tx| {
                if e.key == Key::Escape {
                    if is_new {
                        s.cancel_new_folder();
                    } else {
                        s.cancel_rename_folder();
                    }
                    tx.blur();
                    return true;
                }
                crate::shortcut(s, e, tx)
            })
            .on_submit(move |s: &mut State, _| {
                if is_new {
                    s.submit_new_folder();
                } else {
                    s.submit_rename_folder();
                }
            }),
        )
}

/// A visible overflow button for a sidebar row on touch devices, where there
/// is no right button. It opens the same [`ContextMenu`] a secondary press
/// does, anchored at the press point.
fn sidebar_overflow_button(
    k: &Kit,
    key: String,
    label: &'static str,
    action: impl Fn(&mut State, f32, f32) + Send + Sync + 'static,
) -> El {
    row()
        .key(key)
        .size(48.0, 48.0)
        .center()
        .radius(8.0)
        .role("button")
        .label(label)
        .help(label)
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .press_on_return()
        .hover(k.c.hover)
        .press(k.c.pressed)
        .cursor(Cursor::Pointer)
        .on_press_tx(move |s: &mut State, tx: &mut Tx| {
            let (x, y) = tx
                .press_point()
                .map(|p| (p.window_x, p.window_y))
                .unwrap_or((0.0, 0.0));
            action(s, x, y);
        })
        .child(icon(&ic::OUTLINE_DOTS, 16.0).color(k.c.icon_muted))
}

/// The open right-click menu, rendered inline under the row that asked.
/// Right-click opens it; Escape, an action, or Cancel closes it. Primary
/// behaviour (open note / toggle folder) is untouched.
pub(crate) fn context_menu(s: &State, k: &Kit) -> El {
    let Some(menu) = &s.menu else {
        return el();
    };
    let items: Vec<(&str, &str)> = match &menu.target {
        // #134: a locked note's envelope cannot be handed to an external app.
        // Rename and Move are offered only once it is unlocked in this window:
        // they change the note id and therefore re-encrypt the file, which
        // needs the session's key and plaintext.
        MenuTarget::Note(id) => {
            let note = s.vault.notes.get(*id);
            let locked = note.is_some_and(|note| note.is_locked());
            let unlock = note.is_some_and(|note| note.readable_source().is_none());
            let editable = !locked || note.is_some_and(|note| note.is_unlocked());
            let mut items = Vec::with_capacity(6);
            if !locked {
                items.push((t(TextKey::MenuOpenExternally), "open_external"));
            }
            // #471: only a host with a file manager can reveal a note, and a
            // SAF tree has no local path at all. The phone and the browser do
            // not offer a row that can only fail.
            if cfg!(feature = "native") {
                items.push((t(TextKey::MenuReveal), "reveal"));
            }
            items.push(if unlock {
                (t(TextKey::MenuUnlockNote), "unlock")
            } else {
                (t(TextKey::MenuLockNote), "lock")
            });
            items.push(if note.is_some_and(|_| s.is_pinned(*id)) {
                (t(TextKey::MenuUnpinNote), "unpin")
            } else {
                (t(TextKey::MenuPinNote), "pin")
            });
            items.push((t(TextKey::MenuVersionHistory), "history"));
            if editable {
                items.push((t(TextKey::CommonRename), "rename"));
                items.push((t(TextKey::MenuMoveTo), "move"));
            }
            items.push((t(TextKey::CommonDelete), "delete"));
            items
        }
        MenuTarget::Folder(_) => vec![
            (t(TextKey::MenuNewNoteHere), "new_note"),
            (t(TextKey::MenuNewFolder), "new_folder"),
            (t(TextKey::CommonRename), "rename"),
            (t(TextKey::CommonDelete), "delete"),
        ],
        MenuTarget::Board(..) => vec![(t(TextKey::CommonRename), "rename")],
        MenuTarget::Card(lane, index) => {
            let done = s
                .kanban
                .as_ref()
                .and_then(|shown| shown.board.as_ref())
                .and_then(|board| board.lanes().get(*lane)?.cards().get(*index))
                .is_some_and(muninn_core::Card::is_done);
            let mut items = vec![
                (t(TextKey::CommonEdit), "edit"),
                (t(TextKey::MenuInsertBefore), "insert_before"),
                (t(TextKey::MenuInsertAfter), "insert_after"),
                (t(TextKey::MenuDuplicate), "duplicate"),
            ];
            // Slice 14: the card's checkbox can be hidden by `show-checkboxes`;
            // the menu still toggles the done mark.
            items.push((
                if done {
                    t(TextKey::MenuMarkOpen)
                } else {
                    t(TextKey::MenuMarkDone)
                },
                "toggle_done",
            ));
            items.push((
                if crate::kanban_dates::has_token(s, *lane, *index, crate::PickerKind::Date) {
                    t(TextKey::MenuChangeDate)
                } else {
                    t(TextKey::MenuAddDate)
                },
                "add_date",
            ));
            items.push((
                if crate::kanban_dates::has_token(s, *lane, *index, crate::PickerKind::Time) {
                    t(TextKey::MenuChangeTime)
                } else {
                    t(TextKey::MenuAddTime)
                },
                "add_time",
            ));
            let multi_line = s
                .kanban
                .as_ref()
                .and_then(|shown| shown.board.as_ref())
                .and_then(|board| board.lanes().get(*lane)?.cards().get(*index))
                .is_some_and(|card| card.text().contains('\n'));
            if multi_line {
                items.push((t(TextKey::MenuSplitCard), "split"));
            }
            items.extend(crate::kanban_lanes::card_move_items(s, *lane, *index));
            items.push((t(TextKey::MenuCopyLink), "copy_link"));
            items.push((t(TextKey::MenuNewNoteFromCard), "new_note"));
            items.push((t(TextKey::Archive), "archive"));
            items.push((t(TextKey::CommonDelete), "delete"));
            items
        }
        MenuTarget::Lane(lane) => {
            let mut items = vec![
                (t(TextKey::AddCard), "add_card"),
                (t(TextKey::MenuMarkAllDone), "mark_done"),
            ];
            items.extend(crate::kanban_lanes::lane_items(s, *lane));
            items
        }
        MenuTarget::DeleteLane(lane) => {
            return crate::kanban_lanes::delete_lane_confirm(s, k, *lane);
        }
        MenuTarget::MoveCard(lane, index) => {
            return crate::kanban_lanes::lane_picker(s, k, *lane, *index);
        }
        MenuTarget::ArchiveRestore(_) => return el(),
    };
    let mut col_menu = col()
        .key("context-menu")
        .w_full()
        .px(s.spaced(10.0))
        .pl(s.spaced(20.0))
        .gap(s.spaced(2.0))
        .py(s.spaced(4.0))
        .radius(8.0)
        .fill(k.c.layer_02)
        .border(1.0, k.c.border_base)
        // Slice 16: a menu of menu items, one Tab stop whose Up/Down rove the
        // rows; closing it gives the card or lane back the keyboard.
        .role("menu")
        .label(menu_label(&menu.target))
        .focus_group()
        // Slice 16 fix: a menu takes the keyboard when it opens (Escape and a
        // press outside close it through the modal), and closing it gives the
        // opener back the keyboard.
        .modal(true, |s: &mut State| s.close_menu());
    if let Some(trigger) = menu_return(s, &menu.target) {
        col_menu = col_menu.focus_return(trigger);
    }
    let menu_h = if s.touch_chrome() { 48.0 } else { 30.0 };
    for (label, action) in items {
        let unpin_focus = match (&menu.target, action) {
            (MenuTarget::Note(id), "unpin") => Some(*id),
            _ => None,
        };
        col_menu = col_menu.child(
            row()
                .key(format!("menu-{action}"))
                .w_full()
                .h(menu_h)
                .px(s.spaced(10.0))
                .radius(6.0)
                .center_y()
                .cursor(Cursor::Pointer)
                .press(k.c.pressed)
                .role("menuitem")
                .label(label.to_owned())
                .focusable(true)
                .focus_highlight(k.c.hover)
                .child(
                    text(label)
                        .font(k.ty.ui_compact)
                        .color(if action == "delete" {
                            k.c.danger.fg
                        } else {
                            k.c.text_base
                        }),
                )
                .on_press_tx(move |s: &mut State, tx: &mut Tx| {
                    if action == "copy_link" {
                        if let Some(link) = s.copy_open_card_link() {
                            tx.copy(link);
                            s.notice = Some(t(TextKey::StatusLinkCopied).to_owned());
                        }
                    } else {
                        let ring = tx.by_keys();
                        s.pick_menu(action);
                        if let Some(id) = unpin_focus {
                            let filtering =
                                !s.search.text.trim().is_empty() || s.note_tag_filter.is_some();
                            let sidebar_has_note = s.sidebar_notes().contains(&id);
                            let folder = s.vault.notes.get(id).map(|note| note.folder().to_owned());
                            let target = if sidebar_has_note {
                                if let Some(folder) = folder
                                    && !filtering
                                    && s.is_collapsed(&folder)
                                {
                                    s.toggle_folder(&folder);
                                }
                                format!("note-row-{id}")
                            } else {
                                "search-box".to_owned()
                            };
                            tx.focus(target, ring);
                        }
                    }
                }),
        );
    }
    col_menu.child(
        row()
            .key("menu-cancel")
            .w_full()
            .h(menu_h)
            .px(s.spaced(10.0))
            .radius(6.0)
            .center_y()
            .cursor(Cursor::Pointer)
            .press(k.c.pressed)
            .role("menuitem")
            .label(t(TextKey::Cancel))
            .focusable(true)
            .focus_highlight(k.c.hover)
            .child(
                text(t(TextKey::Cancel))
                    .font(k.ty.ui_compact)
                    .color(k.c.text_muted),
            )
            .on_press(|s: &mut State| s.close_menu()),
    )
}

/// The name a menu announces, from what it acts on.
fn menu_label(target: &MenuTarget) -> &'static str {
    match target {
        MenuTarget::Note(_) => t(TextKey::MenuNoteActions),
        MenuTarget::Folder(_) => t(TextKey::MenuFolderActions),
        MenuTarget::Board(..) => t(TextKey::MenuBoardActions),
        MenuTarget::Card(..) | MenuTarget::MoveCard(..) => t(TextKey::MenuCardActions),
        MenuTarget::Lane(_) | MenuTarget::DeleteLane(_) => t(TextKey::MenuLaneActions),
        MenuTarget::ArchiveRestore(_) => t(TextKey::MenuArchiveActions),
    }
}

/// A Kanban menu as the page's root overlay. Inline, the menu's flat document
/// position left the rest of the board "inside" its modal; drawn last, the
/// menu is a real modal that takes the keyboard, traps Tab and the pointer,
/// closes on Escape or a press outside it, and gives the opener its focus
/// back. It sits under the lane header, as the board used to draw it.
pub(crate) fn kanban_menu_layer(s: &State, k: &Kit) -> El {
    let Some(menu) = &s.menu else {
        return el();
    };
    if !matches!(
        menu.target,
        MenuTarget::Card(..)
            | MenuTarget::Lane(_)
            | MenuTarget::DeleteLane(_)
            | MenuTarget::MoveCard(..)
    ) {
        return el();
    }
    let rect = menu
        .target
        .lane()
        .and_then(|lane| s.kanban_rects.lane_rect(lane));
    let (left, top) = rect.map_or((28.0, 72.0), |r| (r[0], r[1] + 52.0));
    let width = 260.0;
    // A menu taller than the window's remaining height starts higher, so its
    // last row stays reachable. Touch rows are 48 pt, so a touch menu also
    // caps its height and scrolls when the window is shorter than its rows.
    let x = left.min(s.window_width.get() - width - 8.0).max(8.0);
    let y = if s.touch_chrome() {
        top.min((s.window_height.get() - 480.0).max(8.0))
    } else {
        top.min((s.window_height.get() - 360.0).max(8.0))
    };
    let mut menu_el = context_menu(s, k).absolute(x, y).w(width).min_w(0.0);
    if s.touch_chrome() {
        let max_h = (s.window_height.get() - y - 8.0).max(120.0);
        menu_el = menu_el.max_h(max_h).scroll(ScrollSpec {
            stick_bottom: false,
        });
    }
    menu_el
}

/// The control a menu gives the keyboard back to when it closes, for the
/// menus drawn under a row (the notes list and Kanban cards and lanes). The
/// Kanban key follows the view that drew the menu, since List and Table use
/// their own rows and lane-menu buttons.
pub(crate) fn menu_return(s: &State, target: &MenuTarget) -> Option<String> {
    match target {
        MenuTarget::Card(lane, index) | MenuTarget::MoveCard(lane, index) => {
            Some(match s.kanban_view() {
                KanbanView::Table => format!("kanban-table-{lane}-{index}"),
                KanbanView::Board | KanbanView::List => format!("kanban-card-{lane}-{index}"),
            })
        }
        MenuTarget::Lane(lane) | MenuTarget::DeleteLane(lane) => match s.kanban_view() {
            KanbanView::Board => Some(format!("kanban-lane-{lane}-menu")),
            KanbanView::List => Some(format!("kanban-list-lane-{lane}-menu")),
            // The table draws no lane menu; nothing to return to.
            KanbanView::Table => None,
        },
        MenuTarget::Note(id) => Some(sidebar_note_row_key(s, *id)),
        MenuTarget::Folder(folder) => Some(format!("folder-header-{}", folder_slug(folder))),
        MenuTarget::Board(..) | MenuTarget::ArchiveRestore(_) => None,
    }
}

/// Inline folder targets under a note being moved.
fn move_picker(s: &State, k: &Kit, id: usize) -> El {
    let current = s
        .vault
        .notes
        .get(id)
        .map(|n| n.folder().to_owned())
        .unwrap_or_default();
    let mut list = col()
        .key("move-picker")
        .w_full()
        .px(s.spaced(10.0))
        .pl(s.spaced(20.0))
        .gap(s.spaced(2.0))
        .py(s.spaced(4.0));
    for folder in s.vault.folders() {
        let label = if folder.is_empty() {
            t(TextKey::CommonVaultRoot).to_owned()
        } else {
            folder.clone()
        };
        list = list.child(
            row()
                .key(format!("move-to-{}", folder_slug(&folder)))
                .w_full()
                .h(if s.touch_chrome() { 48.0 } else { 30.0 })
                .px(s.spaced(10.0))
                .radius(6.0)
                .center_y()
                .cursor(Cursor::Pointer)
                .hover(k.c.hover)
                .press(k.c.pressed)
                .child(
                    text(if folder == current {
                        format!("{label} ✓")
                    } else {
                        label
                    })
                    .font(k.ty.ui_compact)
                    .color(k.c.text_base),
                )
                .on_press(move |s: &mut State| s.move_note_to(id, &folder)),
        );
    }
    list
}

/// SAF-06: link-impact confirmation under a note being renamed. Default is to
/// rewrite inbound wikilinks; the toggle switches to leaving them dangling.
fn rename_confirm_row(s: &State, k: &Kit) -> El {
    let Some(confirm) = &s.rename_confirm else {
        return el();
    };
    link_impact_row(
        k,
        "rename-confirm",
        &link_impact(confirm.referrers, t(TextKey::LinkImpactHere)),
        confirm.rewrite,
        sidebar_note_row_key(s, confirm.id),
        State::toggle_rename_rewrite,
        State::confirm_rename_note,
        State::cancel_rename_confirm,
        (
            t(TextKey::CommonRename),
            "rename-confirm-yes",
            "rename-confirm-cancel",
        ),
    )
}

/// SAF-06: the same choice before moving a note to another folder.
fn move_confirm_row(s: &State, k: &Kit) -> El {
    let Some(confirm) = &s.move_confirm else {
        return el();
    };
    link_impact_row(
        k,
        "move-confirm",
        &link_impact(confirm.referrers, t(TextKey::LinkImpactHere)),
        confirm.rewrite,
        sidebar_note_row_key(s, confirm.id),
        State::toggle_move_rewrite,
        State::confirm_move_note,
        State::cancel_move_confirm,
        (
            t(TextKey::CommonMove),
            "move-confirm-yes",
            "move-confirm-cancel",
        ),
    )
}

/// SAF-06: link-impact confirmation under a folder being renamed. Rewriting
/// points every link to the notes' new path-qualified stems.
fn folder_rename_confirm_row(s: &State, k: &Kit) -> El {
    let Some(confirm) = &s.folder_rename_confirm else {
        return el();
    };
    link_impact_row(
        k,
        "folder-rename-confirm",
        &link_impact(confirm.referrers, t(TextKey::LinkImpactIntoFolder)),
        confirm.rewrite,
        format!("folder-header-{}", folder_slug(&confirm.folder)),
        State::toggle_folder_rename_rewrite,
        State::confirm_folder_rename,
        State::cancel_folder_rename_confirm,
        (
            t(TextKey::CommonRename),
            "folder-rename-confirm-yes",
            "folder-rename-confirm-cancel",
        ),
    )
}

#[allow(clippy::too_many_arguments)]
fn link_impact_row(
    k: &Kit,
    key: &str,
    summary: &str,
    rewrite: bool,
    return_to: String,
    toggle: fn(&mut State),
    confirm: fn(&mut State),
    cancel: fn(&mut State),
    (confirm_label, confirm_key, cancel_key): (&str, &str, &str),
) -> El {
    let confirm_label = confirm_label.to_owned();
    let confirm_key = confirm_key.to_owned();
    let cancel_key = cancel_key.to_owned();
    let toggle_key = format!("{key}-toggle");
    let toggle_label = (if rewrite {
        t(TextKey::RenameRewriteLinks)
    } else {
        t(TextKey::RenameLeaveDangling)
    })
    .to_owned();
    let cancel_label = t(TextKey::Cancel).to_owned();
    col()
        .key(key.to_owned())
        .w_full()
        .px(spaced_frame(10.0))
        .pl(spaced_frame(20.0))
        .py(spaced_frame(6.0))
        .gap(spaced_frame(4.0))
        .radius(7.0)
        .fill(k.c.layer_02)
        .border(1.0, k.c.border_base)
        .role("alertdialog")
        .label(summary.to_owned())
        // The confirmation takes the keyboard while it is up, returns focus to
        // the row that opened it, and Escape or an outside press cancels.
        .modal(true, move |s: &mut State| cancel(s))
        .focus_return(return_to)
        .child(
            text(summary.to_owned())
                .font(caption(k))
                .color(k.c.warning.fg),
        )
        .child(
            row()
                .key(toggle_key)
                .w_full()
                .h(26.0)
                .gap(spaced_frame(6.0))
                .center_y()
                .cursor(Cursor::Pointer)
                .hover(k.c.hover)
                .role("checkbox")
                .checked(rewrite)
                .label(toggle_label.clone())
                .help(toggle_label.clone())
                .focusable(true)
                .focus_ring(2.0, 1.0, k.c.border_focus)
                .press_on_return()
                .on_press(move |s: &mut State| toggle(s))
                .child(
                    text(if rewrite { "▣" } else { "▢" })
                        .font(TextStyle::new(12.0, 600.0))
                        .color(if rewrite {
                            k.c.text_accent
                        } else {
                            k.c.text_faint
                        }),
                )
                .child(text(toggle_label).font(caption(k)).color(k.c.text_muted)),
        )
        .child(
            row()
                .w_full()
                .gap(spaced_frame(6.0))
                .center_y()
                .child(
                    pressable(k, confirm_key)
                        .px(spaced_frame(8.0))
                        .py(spaced_frame(3.0))
                        .fill(k.c.layer_03)
                        .role("button")
                        .label(confirm_label.clone())
                        .help(confirm_label.clone())
                        .focusable(true)
                        .focus_ring(2.0, 1.0, k.c.text_accent)
                        .press_on_return()
                        .child(text(confirm_label).font(caption(k)).color(k.c.text_base))
                        .on_press(move |s: &mut State| confirm(s)),
                )
                .child(
                    pressable(k, cancel_key)
                        .px(spaced_frame(8.0))
                        .py(spaced_frame(3.0))
                        .role("button")
                        .label(cancel_label.clone())
                        .help(cancel_label.clone())
                        .focusable(true)
                        .focus_ring(2.0, 1.0, k.c.border_focus)
                        .press_on_return()
                        .autofocus()
                        .child(text(cancel_label).font(caption(k)).color(k.c.text_muted))
                        .on_press(move |s: &mut State| cancel(s)),
                ),
        )
}

/// Inline delete confirmation under the row being deleted. A real modal
/// alertdialog so keyboard and assistive-tech users land on Cancel, can move
/// between the two buttons, and return focus to the row on cancel.
fn delete_confirm_row(s: &State, k: &Kit, target: &DeleteConfirm) -> El {
    let label = match target {
        DeleteConfirm::Note(_) => t(TextKey::DeleteNoteQuestion),
        DeleteConfirm::Folder(_) => t(TextKey::DeleteFolderQuestion),
    };
    let return_to = match target {
        DeleteConfirm::Note(id) => sidebar_note_row_key(s, *id),
        DeleteConfirm::Folder(folder) => format!("folder-header-{}", folder_slug(folder)),
    };
    let delete_label = t(TextKey::CommonDelete);
    let cancel_label = t(TextKey::Cancel);
    row()
        .key("delete-confirm")
        .w_full()
        .px(s.spaced(10.0))
        .pl(s.spaced(20.0))
        .gap(s.spaced(8.0))
        .center_y()
        .role("alertdialog")
        .label(label)
        .modal(true, |s: &mut State| s.cancel_delete())
        .focus_return(return_to)
        .child(text(label).font(caption(k)).color(k.c.danger.fg).grow(1.0))
        .child(
            pressable(k, "delete-yes".to_owned())
                .px(s.spaced(10.0))
                .py(s.spaced(5.0))
                .radius(6.0)
                .center_y()
                .fill(k.c.danger.fg)
                .role("button")
                .label(delete_label)
                .help(delete_label)
                .focusable(true)
                .focus_ring(2.0, 1.0, k.c.danger.fg)
                .press_on_return()
                .child(text(delete_label).font(caption(k)).color(Color::WHITE))
                .on_press(|s: &mut State| s.confirm_delete()),
        )
        .child(
            pressable(k, "delete-cancel".to_owned())
                .px(s.spaced(10.0))
                .py(s.spaced(5.0))
                .radius(6.0)
                .center_y()
                .role("button")
                .label(cancel_label)
                .help(cancel_label)
                .focusable(true)
                .focus_ring(2.0, 1.0, k.c.border_focus)
                .press_on_return()
                .autofocus()
                .child(text(cancel_label).font(caption(k)).color(k.c.text_muted))
                .on_press(|s: &mut State| s.cancel_delete()),
        )
}

/// The Muninn mark at `size` points, matching `assets/logo.svg`: dark
/// rounded tile, white geometric M and a violet core node. Gradients are
/// solid colours on the canvas (the tile itself uses a radial gradient).
fn logo_mark(size: f32) -> El {
    let bg = rune::color::hex("#12141A").unwrap_or(Color::BLACK);
    let edge = rune::color::hex("#272A30").unwrap_or(Color::BLACK);
    let ink = Color::WHITE;
    let node = rune::color::hex("#7C4DFF").unwrap_or(Color::WHITE);
    let corner = size * 112.0 / 512.0;
    let scale = size / 512.0;
    let shape = Shape::new()
        .view_box(512.0, 512.0)
        .stroke(
            vec![
                [136.0, 360.0],
                [136.0, 152.0],
                [256.0, 272.0],
                [376.0, 152.0],
                [376.0, 360.0],
            ],
            12.0 * scale,
            ink,
        )
        .line(
            [256.0, 272.0],
            [256.0, 272.0],
            28.0 * scale,
            LineCap::Round,
            node,
        )
        .line(
            [256.0, 272.0],
            [256.0, 272.0],
            12.0 * scale,
            LineCap::Round,
            ink,
        );
    el().key("brand-logo")
        .size(size, size)
        .radius(corner)
        .fill(bg)
        .radial_gradient(
            [0.5, 0.5],
            size * 0.75,
            [
                (0.0, rune::color::hex("#18191E").unwrap_or(bg)),
                (1.0, rune::color::hex("#0B0C0E").unwrap_or(bg)),
            ],
        )
        .border(1.0, edge)
        .clip_rounded(corner)
        .child(canvas(shape).size(size, size))
}

fn main(s: &State, k: &Kit) -> El {
    let focus = s.focus_active();
    // The root pads system bars on desktop; on a phone this column owns the
    // bottom inset so it is applied once, not twice.
    let mut page = col()
        .key("main")
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .pb(if s.compact() {
            s.keyboard_inset.get().max(s.safe_area.get()[2])
        } else {
            0.0
        });
    // #112: Focus mode drops the note title bar (and with it the mode
    // switcher and the history buttons) so the note is the page.
    if !focus {
        page = page.child(topbar(s, k)).child(divider_h(k));
        if active_vault_strip_visible(s) {
            page = page.child(active_vault_strip(s, k));
        }
    }
    // Find searches the Write buffer; Read and the other pages have no bar.
    if s.find.is_some() && s.mode == Mode::Editor {
        page = page.child(find_bar(s, k));
    }
    if s.startup_error.is_some() && !s.vault.notes.is_empty() {
        // A partial failure still lets the notes that did load stay usable.
        page = page.child(startup_banner(s, k));
    }
    if !s.recovered.is_empty() {
        page = page.child(recovery_banner(s, k));
    }
    // native: the release/self-update banner.
    #[cfg(feature = "native")]
    if s.update_available().is_some() {
        page = page.child(update_banner(s, k));
    }
    let mut page = page.child(main_body(s, k));
    if s.compact() && !focus {
        page = page.child(phone_nav(s, k));
    }
    if focus {
        // The one piece of chrome Focus keeps: a faint way out with the
        // pointer (plus, on touch, the palette entry the hidden topbar would
        // otherwise provide), since the button that entered it went with the
        // title bar.
        page = page.child(focus_chrome(s, k));
    }
    page
}

/// The compact active-vault strip, hidden only on a short landscape Board so
/// the canvas gets the height back. It returns in portrait and on other pages.
fn active_vault_strip_visible(s: &State) -> bool {
    s.compact()
        && !(s.mode == Mode::Board
            && (s.short_landscape() || crate::board_view::compact_text_editor(s)))
}

/// Phone navigation: one thumb-reachable row for the five modes and the
/// notes drawer. It reuses the desktop mode keys so the key-driven shortcuts
/// and the smoke harness keep working on a phone-sized window.
pub(crate) fn phone_nav(s: &State, k: &Kit) -> El {
    let mut bar = row()
        .key("phone-nav")
        .h(56.0)
        .w_full()
        .gap(s.spaced(8.0))
        .center()
        .fill(k.c.bg_deep);
    for (label, glyph, key, mode) in [
        (
            t(TextKey::ModeWrite),
            &ic::EDIT,
            "mode-editor",
            Mode::Editor,
        ),
        (
            t(TextKey::ModeRead),
            &ic::OUTLINE_EYE,
            "mode-preview",
            Mode::Preview,
        ),
        (t(TextKey::ModeGraph), &ic::SHARE, "mode-graph", Mode::Graph),
        (
            t(TextKey::ModeBoard),
            &ic::DOT_GRID,
            "mode-board",
            Mode::Board,
        ),
        (
            t(TextKey::ModeKanban),
            &ic::CHECKLIST,
            "mode-kanban",
            Mode::Kanban,
        ),
    ] {
        bar = bar.child(phone_nav_button(
            k,
            label,
            glyph,
            key,
            s.mode == mode,
            move |s| s.set_mode(mode),
        ));
    }
    bar
}

fn compact_icon_button(
    k: &Kit,
    key: &'static str,
    label: &str,
    glyph: &'static rune::Icon,
    action: impl Fn(&mut State) + Send + Sync + 'static,
) -> El {
    row()
        .key(key)
        .label(label)
        .role("button")
        .size(48.0, 48.0)
        .center()
        .radius(8.0)
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .press_on_return()
        .press(k.c.pressed)
        .cursor(Cursor::Pointer)
        .on_press(action)
        .child(icon(glyph, 18.0).color(k.c.icon_muted))
}

fn phone_nav_button(
    k: &Kit,
    label: &str,
    glyph: &'static rune::Icon,
    key: &'static str,
    active: bool,
    action: impl Fn(&mut State) + Send + Sync + 'static,
) -> El {
    col()
        .key(key)
        .label(label)
        .role("button")
        .checked(active)
        .grow(1.0)
        .h(52.0)
        .gap(spaced_frame(2.0))
        .center()
        .radius(8.0)
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .fill(if active {
            k.c.layer_03
        } else {
            Color::TRANSPARENT
        })
        .hover(k.c.hover)
        .press(k.c.pressed)
        .cursor(Cursor::Pointer)
        .child(icon(glyph, 18.0).color(if active {
            k.c.text_accent
        } else {
            k.c.icon_muted
        }))
        .child(text(label).font(caption(k)).color(if active {
            k.c.text_base
        } else {
            k.c.text_muted
        }))
        .on_press(action)
}

/// The notes drawer: the desktop sidebar, widened to the phone, with a
/// labelled close control. Focus keeps fields behind it from owning the
/// keyboard while it is closed (`State::toggle_phone_drawer`).
fn phone_drawer(s: &State, k: &Kit) -> El {
    // The root's padding does not reach an absolutely positioned child: its
    // containing block is the window, so pin the drawer to the same safe rect
    // the root and main column use.
    let safe = s.safe_area.get();
    let bottom = s.keyboard_inset.get().max(safe[2]);
    col()
        .key("phone-drawer")
        // Take it out of the root row's flow: a flex sibling narrowed the
        // main column from 390 to 53 and slid the page as it opened.
        .pin(Some(safe[3]), Some(safe[0]), Some(safe[1]), Some(bottom))
        .raise()
        .fill(k.c.bg_base)
        .child(
            row()
                .h(48.0)
                .px(s.spaced(12.0))
                .gap(s.spaced(8.0))
                .center_y()
                .child(
                    text(t(TextKey::PaletteSectionNotes))
                        .key("phone-drawer-title")
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .grow(1.0),
                )
                .child(
                    row()
                        .key("phone-drawer-close")
                        .size(48.0, 48.0)
                        .center()
                        .radius(8.0)
                        .role("button")
                        .focusable(true)
                        .focus_ring(2.0, 1.0, k.c.text_accent)
                        .press(k.c.pressed)
                        .label(t(TextKey::Close))
                        .on_press(|s: &mut State| s.toggle_phone_drawer())
                        .child(
                            text(t(TextKey::Close))
                                .font(k.ty.small_medium)
                                .color(k.c.text_base),
                        ),
                ),
        )
        // The header already takes 48 pt of the pinned height; grow the body
        // into the rest instead of letting its own `h_full` overflow it.
        .child(sidebar(s, k).w_full().grow(1.0).min_h(0.0))
}

/// #134: the note page for a locked note that is not unlocked in this window.
///
/// It replaces the editor and reader rather than showing them empty: the note
/// has content, it just cannot be read without the password. The envelope is
/// never put in a buffer, so there is nothing here to select, search or spell
/// check. Recovery is off while the note is locked, and the page says so.
fn locked_note_page(s: &State, k: &Kit, id: usize) -> El {
    let note = &s.vault.notes[id];
    let folder = note.folder();
    let subtitle = if folder.is_empty() {
        t(TextKey::CommonVaultRoot).to_owned()
    } else {
        folder.to_owned()
    };
    col()
        .key("locked-note-page")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(page_gutter(s))
        .py(s.spaced(24.0))
        .center()
        .items_center()
        .child(
            col()
                .key("locked-note-card")
                .w_full()
                .max_w(460.0)
                .min_w(0.0)
                .gap(s.spaced(8.0))
                .padding(s.spaced(24.0))
                .radius(k.radius.lg)
                .fill(k.c.layer_01)
                .border(1.0, k.c.border_base)
                .items_center()
                .child(icon(&ic::LOCK, 26.0).color(k.c.icon_muted))
                .child(
                    text(note.title.clone())
                        .key("locked-note-title")
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .wrap()
                        .w_full()
                        .align(Align::Center),
                )
                .child(
                    text(subtitle)
                        .key("locked-note-folder")
                        .font(caption(k))
                        .color(k.c.text_faint)
                        .truncate()
                        .max_w(360.0),
                )
                .child(
                    text(t(TextKey::LockedNoteHeading))
                        .key("locked-note-heading")
                        .font(k.ty.ui_medium)
                        .color(k.c.text_accent)
                        .wrap()
                        .w_full()
                        .align(Align::Center)
                        .pt(s.spaced(6.0)),
                )
                .child(
                    text(t(TextKey::LockedNoteBody))
                        .key("locked-note-body")
                        .font(caption(k))
                        .color(k.c.text_muted)
                        .wrap()
                        .w_full()
                        .align(Align::Center),
                )
                .child(
                    text(t(TextKey::LockedNoteRecoveryOff))
                        .key("locked-note-recovery")
                        .font(caption(k))
                        .color(k.c.text_faint)
                        .wrap()
                        .w_full()
                        .align(Align::Center),
                )
                .child(
                    Button::new(t(TextKey::UnlockSubmit))
                        .variant(ButtonVariant::Submit)
                        .on_press(move |s: &mut State| s.begin_unlock_note(id))
                        .build(k)
                        .key("locked-note-unlock")
                        .h(if s.touch_chrome() { 48.0 } else { 28.0 }),
                ),
        )
}

/// Pick the body under the chrome: the loading progress page first (no partial
/// vault exists yet), then the error page, dashboards, graph or note surface.
fn main_body(s: &State, k: &Kit) -> El {
    if s.loading() {
        return loading_page(s, k);
    }
    if s.vault.notes.is_empty() && s.startup_error.is_some() {
        return vault_error_page(s, k);
    }
    if s.broken_panel {
        return broken_links_panel(s, k);
    }
    if s.mode == Mode::Graph {
        return crate::graph_view::graph(s, k);
    }
    if s.mode == Mode::Board {
        return crate::board_view::board(s, k);
    }
    // #134: a locked note has no text to edit or preview, and its envelope must
    // never reach Kanban's parser. Graph and Board stay usable (they index the
    // note as empty); Write and Read show the lock page instead.
    if let Some(id) = s.selected
        && s.vault
            .notes
            .get(id)
            .is_some_and(|note| note.is_locked() && note.readable_source().is_none())
    {
        return locked_note_page(s, k, id);
    }
    if s.mode == Mode::Kanban {
        return crate::kanban_view::kanban(s, k);
    }
    let mut content = row().key("note-body").w_full().grow(1.0).min_h(0.0).child(
        col()
            .key("page")
            .grow(1.0)
            .min_w(0.0)
            .min_h(0.0)
            .child(if s.mode == Mode::Preview {
                preview(s, k)
            } else {
                editor(s, k)
            })
            .child(status_bar(s, k)),
    );
    // A tiled or narrow window keeps the page; the rail returns when there is
    // room. #112: Focus mode hides it at any width.
    if s.window_width.get() >= 980.0 && s.selected.is_some() && !s.focus_active() {
        content = content.child(divider(k)).child(rail(s, k, RAIL));
    }
    content
}

/// M3 wrapper around [`main`]: Settings and Help take the whole main column
/// while the sidebar stays, and a first-run welcome banner sits above the
/// ordinary page.
fn main_column(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    if s.settings_open {
        return settings_panel(s, k, layer);
    }
    if s.help {
        return help_panel(s, k);
    }
    if s.vault_index_open {
        let panel = crate::vault_index::vault_index_panel(s, k);
        if s.compact() {
            // #439: the index is a page, not a sixth mode, so the phone's five
            // destinations stay reachable underneath it. Choosing one changes
            // the mode, which closes the page.
            return col()
                .key("vault-index-page")
                .grow(1.0)
                .h_full()
                .min_w(0.0)
                .min_h(0.0)
                .pb(s.keyboard_inset.get().max(s.safe_area.get()[2]))
                .child(panel)
                .child(phone_nav(s, k));
        }
        return panel;
    }
    if s.welcome && s.vault.notes.is_empty() && s.startup_error.is_none() {
        return col()
            .key("main-with-welcome")
            .grow(1.0)
            .h_full()
            .min_w(0.0)
            .child(welcome_banner(s, k))
            .child(main(s, k));
    }
    main(s, k)
}

/// LIF-01: first run created the vault folder. Point at the next action rather
/// than an empty editor that reads as "your notes are gone".
fn welcome_banner(s: &State, k: &Kit) -> El {
    row()
        .key("welcome-banner")
        .w_full()
        .px(s.spaced(20.0))
        .py(s.spaced(9.0))
        .gap(s.spaced(9.0))
        .center_y()
        .fill(k.alpha(k.c.text_accent, 0.10))
        .child(el().size(6.0, 6.0).radius(3.0).fill(k.c.text_accent))
        .child(
            text(welcome_vault_created(&display_path(&s.vault.root)))
                .font(caption(k))
                .color(k.c.text_base)
                .grow(1.0)
                .truncate(),
        )
        .child(welcome_graph_hint(k))
        .child(status_button(
            k,
            t(TextKey::CommonNewNote),
            "welcome-new-note",
            |s| {
                s.new_note();
                true
            },
        ))
        .child(status_button(
            k,
            t(TextKey::CommonDismiss),
            "welcome-dismiss",
            |s| {
                s.dismiss_welcome();
                true
            },
        ))
}

/// A one-pill preview of what a `[[link]]` unlocks: open the link graph.
/// It sits in the first-run banner so the empty vault still shows the
/// headline feature without adding a second page.
fn welcome_graph_hint(k: &Kit) -> El {
    pressable(k, "welcome-graph-hint".to_owned())
        .px(spaced_frame(9.0))
        .py(spaced_frame(4.0))
        .radius(999.0)
        .fill(k.alpha(k.c.text_accent, 0.12))
        .border(1.0, k.alpha(k.c.text_accent, 0.35))
        .center_y()
        .label(t(TextKey::WelcomeGraphLabel))
        .help(t(TextKey::WelcomeGraphHelp))
        .child(
            text(t(TextKey::WelcomeGraphPill))
                .font(caption(k))
                .color(k.c.text_accent),
        )
        .on_press(|s: &mut State| {
            s.set_mode(Mode::Graph);
        })
}

const ISSUES_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues");

/// How the shortcut map fills the main column.
///
/// The sidebar keeps its own width rule (`window_width < 900` shrinks it).
/// What remains, minus the shared page gutter, picks the grid: one column while a
/// second card would be narrower than a key column plus a wrapping
/// description, two columns on a normal desktop, and four once each card can
/// still hold a wrapped key row (about 300pt).
struct HelpLayout {
    columns: usize,
    /// Keys sit above the description. A four-column card is too narrow for a
    /// side-by-side key column.
    stacked: bool,
    /// Width of the key column when [`HelpLayout::stacked`] is false, so every
    /// row in a card lines up.
    key_width: f32,
}

fn help_layout(window_width: f32, pad_x: f32) -> HelpLayout {
    let sidebar = if window_width < 900.0 {
        SIDEBAR - 30.0
    } else {
        SIDEBAR
    };
    let content = (window_width - sidebar - 1.0).max(0.0);
    let inner = (content - pad_x * 2.0).max(0.0);
    let columns = if inner >= 1200.0 {
        4
    } else if inner >= 760.0 {
        2
    } else {
        1
    };
    HelpLayout {
        columns,
        stacked: columns >= 4,
        key_width: if columns == 1 { 220.0 } else { 196.0 },
    }
}

/// One shortcut label: chords separated by ` / `, each chord split on `+` or a
/// leading `⌘`, plus an optional `(context)` suffix.
struct ShortcutLabel {
    chords: Vec<Vec<String>>,
    note: Option<String>,
}

fn shortcut_label(raw: &str) -> ShortcutLabel {
    let (body, note) = match raw.rfind(" (") {
        Some(start) if raw.ends_with(')') && start + 2 < raw.len() - 1 => (
            &raw[..start],
            Some(raw[start + 2..raw.len() - 1].to_owned()),
        ),
        _ => (raw, None),
    };
    let chords: Vec<Vec<String>> = if crate::keys::mac_chords() {
        body.split(" / ")
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(split_chord)
            .collect()
    } else {
        // The table stores macOS and Ctrl variants side by side. Off macOS,
        // render the Ctrl form once: convert glyph chords and drop duplicates.
        let mut chords: Vec<Vec<String>> = Vec::new();
        for part in body
            .split(" / ")
            .map(str::trim)
            .filter(|part| !part.is_empty())
        {
            let chord = split_chord(part);
            if !chords.contains(&chord) {
                chords.push(chord);
            }
        }
        chords
    };
    ShortcutLabel { chords, note }
}

fn split_chord(raw: &str) -> Vec<String> {
    if !crate::keys::mac_chords() && raw.chars().any(is_mac_glyph) {
        return non_mac_chord(raw);
    }
    // "Ctrl+K" and "Shift+Tab" are chords. A lone "+" is the zoom-in key, and
    // splitting it would throw the plus away.
    let parts: Vec<&str> = raw
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if parts.len() >= 2 {
        return parts.into_iter().map(str::to_owned).collect();
    }
    if let Some(rest) = raw.strip_prefix('⌘')
        && !rest.is_empty()
    {
        return vec!["⌘".to_owned(), rest.to_owned()];
    }
    vec![raw.to_owned()]
}

fn is_mac_glyph(c: char) -> bool {
    matches!(c, '⌘' | '⇧' | '⌃' | '⌥')
}

/// A macOS glyph chord rendered with words on Linux and Windows. `Ctrl` and
/// `Shift` come first so it matches the explicit Ctrl variant in the same row.
fn non_mac_chord(raw: &str) -> Vec<String> {
    let (mut ctrl, mut alt, mut shift) = (false, false, false);
    let mut key = String::new();
    for ch in raw.chars() {
        match ch {
            '⌘' | '⌃' => ctrl = true,
            '⌥' => alt = true,
            '⇧' => shift = true,
            '+' => {}
            _ => key.push(ch),
        }
    }
    let key = key.trim().to_owned();
    let mut parts = Vec::new();
    if ctrl {
        parts.push("Ctrl".to_owned());
    }
    if alt {
        parts.push("Alt".to_owned());
    }
    if shift {
        parts.push("Shift".to_owned());
    }
    if !key.is_empty() {
        parts.push(key);
    }
    if parts.is_empty() {
        vec![raw.to_owned()]
    } else {
        parts
    }
}

/// A single letter draws in uppercase, the way a keycap is printed. Names
/// (`Ctrl`, `Enter`, `Space`) and symbols stay as written.
fn keycap_text(key: &str) -> String {
    let upper = key.to_uppercase();
    if key.chars().count() == 1 && upper.to_lowercase() == key {
        upper
    } else {
        key.to_owned()
    }
}

/// DES-01: the shortcut map. A section title and each row are catalog keys;
/// the chords are geometry, not copy, so they stay literals here.
fn shortcut_groups() -> [(TextKey, &'static [(&'static str, TextKey)]); 6] {
    [
        (
            TextKey::HelpGroupNavigation,
            &[
                ("⌘K / Ctrl+K", TextKey::HelpNavFocusSearch),
                ("↑ / ↓ (search)", TextKey::HelpNavMoveHighlightedResult),
                ("Enter (search)", TextKey::HelpNavOpenHighlightedResult),
                ("⌘[ / Ctrl+[", TextKey::HelpNavBackInNoteHistory),
                ("⌘] / Ctrl+]", TextKey::HelpNavForwardInNoteHistory),
                (
                    "⌘1 / ⌘2 / ⌘3 / ⌘4 / ⌘5",
                    TextKey::HelpNavWriteReadGraphBoardKanban,
                ),
                ("⌘+⇧+F / Ctrl+Shift+F", TextKey::HelpNavFocusMode),
                ("Esc", TextKey::HelpNavCloseOutermostLayer),
                ("⌘+⇧+P / Ctrl+Shift+P", TextKey::HelpNavOpenCommandPalette),
            ],
        ),
        (
            TextKey::HelpGroupEdit,
            &[
                ("⌘F / Ctrl+F", TextKey::HelpEditFindInOpenNote),
                ("⌘F / Ctrl+F (Kanban)", TextKey::HelpEditFindInBoard),
                (
                    "Filter (Kanban header)",
                    TextKey::HelpEditHideCardsByTextTagDateOrState,
                ),
                (
                    "Board settings (Kanban header)",
                    TextKey::HelpEditPerBoardOverrides,
                ),
                ("⌘P / Ctrl+P", TextKey::HelpEditInsertWikilink),
                ("⌘N / Ctrl+N", TextKey::HelpEditNewNote),
                ("⌘I / Ctrl+I", TextKey::HelpEditImportDocument),
                ("⌘S / Ctrl+S", TextKey::HelpEditSaveNow),
                ("⌘E / Ctrl+E", TextKey::HelpEditToggleWriteRead),
                ("⌘+⇧+D / Ctrl+Shift+D", TextKey::HelpEditInsertDate),
                ("⌘+⇧+T / Ctrl+Shift+T", TextKey::HelpEditInsertTime),
                ("[[", TextKey::HelpEditWikilinkCompletion),
                ("# (card editor)", TextKey::HelpEditVaultTagCompletion),
                ("Tab (editor)", TextKey::HelpEditIndentFourSpaces),
                ("Paste (editor)", TextKey::HelpEditPasteRichText),
                ("F2", TextKey::HelpEditRenameSelectedNote),
                ("Del", TextKey::HelpEditDeleteSelectedNote),
            ],
        ),
        (
            TextKey::HelpGroupKanban,
            &[
                ("Tab / Shift+Tab", TextKey::HelpKanbanMoveThroughControls),
                ("↑ / ↓ (lane)", TextKey::HelpKanbanMoveBetweenLaneCards),
                ("← / → (board)", TextKey::HelpKanbanMoveSelectionAcrossLanes),
                ("Space / Enter", TextKey::HelpKanbanToggleCardDone),
                ("Alt+Arrows", TextKey::HelpKanbanMoveSelectedCard),
                ("Alt+Shift+Arrows", TextKey::HelpKanbanMoveCardToEdgeOrLane),
                ("Shift+F10 / Menu", TextKey::HelpKanbanOpenCardMenu),
                ("Double-click", TextKey::HelpKanbanEditCard),
                ("Esc", TextKey::HelpKanbanCloseMenuOrConfirmation),
            ],
        ),
        (
            TextKey::HelpGroupGraph,
            &[
                ("⌘G / Ctrl+G", TextKey::HelpGraphToggleGraph),
                ("⌘L / Ctrl+L", TextKey::HelpGraphToggleGlobalLocal),
                ("Arrows", TextKey::HelpGraphMoveFocusRing),
                ("Enter", TextKey::HelpGraphOpenFocusedNote),
                ("+ / -", TextKey::HelpGraphZoomInOut),
                ("0 / F", TextKey::HelpGraphFitVisibleNodes),
                ("I", TextKey::HelpGraphToggleIsolate),
                ("Esc", TextKey::HelpGraphLeaveGraph),
            ],
        ),
        (
            TextKey::HelpGroupBoard,
            &[
                ("H / Shift+wheel", TextKey::HelpBoardPanWithDrag),
                ("Wheel / pinch", TextKey::HelpBoardZoomAtPointer),
                ("+ / -", TextKey::HelpBoardZoomAtCanvasCentre),
                ("Arrows (nothing selected)", TextKey::HelpBoardPanTheBoard),
                ("0 / F / double-click", TextKey::HelpBoardFitTheDrawing),
                ("R / D / O / A / L / P / X", TextKey::HelpBoardShapeTools),
                ("Drag with a tool", TextKey::HelpBoardDrawShape),
                ("T / 8", TextKey::HelpBoardPlaceText),
                ("Double-click a shape", TextKey::HelpBoardEditTextLabel),
                ("V / 1", TextKey::HelpBoardDropTheTool),
                (
                    "Click / Shift+click",
                    TextKey::HelpBoardSelectElementOrToggle,
                ),
                ("Arrows (selection)", TextKey::HelpBoardNudgeSelection),
                ("Delete / Backspace", TextKey::HelpBoardDeleteSelection),
                ("⌘A / Ctrl+A", TextKey::HelpBoardSelectEveryElement),
                ("⌘L / Ctrl+L", TextKey::HelpBoardLinkToNote),
                ("⌘Enter / Ctrl+Enter", TextKey::HelpBoardOpenLinkedNote),
                (
                    "⌘click / Ctrl+click",
                    TextKey::HelpBoardOpenClickedLinkedNote,
                ),
                ("⌘Z / ⌘⇧Z / Ctrl+Y", TextKey::HelpBoardUndoRedo),
                ("⌘S / Ctrl+S", TextKey::HelpBoardSaveDrawing),
                ("Esc", TextKey::HelpBoardEscapeClearsSelection),
            ],
        ),
        (
            TextKey::HelpGroupSidebar,
            &[
                ("⌘?", TextKey::HelpSidebarOpenThisHelp),
                ("?", TextKey::HelpSidebarOpenHelpWhenNotTyping),
                ("Tab / Shift+Tab", TextKey::HelpSidebarMoveBetweenPanes),
                ("↑ / ↓ (list)", TextKey::HelpSidebarMoveThroughAList),
                ("Enter / Space", TextKey::HelpSidebarOpenFocusedRow),
                ("Right-click", TextKey::HelpSidebarNoteAndFolderActions),
                ("⌘, / Ctrl+,", TextKey::HelpSidebarSettings),
            ],
        ),
    ]
}

/// #134: the lock/unlock password card.
///
/// Drawn at the window root above the palette, so the sidebar, title bar and
/// note page behind it are inert while it is open. `modal` gives Escape and a
/// press outside the card the same meaning as Cancel.
fn lock_prompt_layer(s: &State, k: &Kit) -> El {
    let Some(prompt) = &s.lock_prompt else {
        return el();
    };
    let lock = prompt.kind == LockPromptKind::Lock;
    let touch = s.touch_chrome();
    // Touch layouts' fields and buttons are thumb-sized; the desktop
    // non-touch card keeps its 30 pt boxes and 28 pt buttons.
    let field_h = if touch { 48.0 } else { 30.0 };
    let action_h = if touch { 48.0 } else { 28.0 };
    let title = if lock {
        t(TextKey::LockNoteTitle)
    } else {
        t(TextKey::UnlockNoteTitle)
    };
    let note_title = s
        .vault
        .notes
        .get(prompt.id)
        .map_or_else(String::new, |note| note.title.clone());
    let mut card = col()
        .key("lock-prompt")
        .w_full()
        .max_w(460.0)
        .min_w(0.0)
        .gap(s.spaced(10.0))
        .padding(s.spaced(22.0))
        .radius(k.radius.lg)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_base)
        .shadow(10.0, 32.0, k.alpha(k.c.black, 0.35))
        .role("dialog")
        .label(title)
        .modal(true, |s: &mut State| s.cancel_lock_prompt())
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .gap(s.spaced(8.0))
                .center_y()
                .child(icon(&ic::LOCK, 16.0).color(k.c.icon_muted).a11y_hidden())
                .child(
                    text(title)
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .grow(1.0)
                        .min_w(0.0),
                ),
        )
        .child(
            text(note_title)
                .key("lock-prompt-note")
                .font(caption(k))
                .color(k.c.text_faint)
                .truncate()
                .w_full(),
        );
    if lock {
        // The one sentence that matters most in the flow: it is the only
        // warning, and it wraps so no language truncates it.
        card = card.child(
            text(t(TextKey::LockLostPasswordWarning))
                .key("lock-warning")
                .font(caption(k))
                .color(k.c.warning.fg)
                .wrap()
                .w_full(),
        );
    }
    card = card
        .child(lock_field_label(
            k,
            "lock-password-label",
            TextKey::LockPassword,
        ))
        .child(
            row()
                .key("lock-password-box")
                .w_full()
                .h(field_h)
                .px(s.spaced(9.0))
                .center_y()
                .radius(k.radius.md)
                .fill(k.c.layer_02)
                .border(1.0, k.c.border_muted)
                .child(
                    text_input(&prompt.password, k.ty.ui_compact)
                        .key("lock-password")
                        .label(t(TextKey::LockPassword))
                        .single_line()
                        .w_full()
                        .color(k.c.text_base)
                        .caret(k.c.text_accent, k.selection())
                        .on_edit(|s: &mut State| {
                            &mut s
                                .lock_prompt
                                .as_mut()
                                .expect("the lock prompt is open")
                                .password
                        })
                        .on_input_key(lock_prompt_key)
                        .on_submit(|s: &mut State, _| s.submit_lock_prompt()),
                ),
        );
    if lock {
        card = card
            .child(lock_field_label(
                k,
                "lock-confirm-label",
                TextKey::LockConfirmPassword,
            ))
            .child(
                row()
                    .key("lock-confirm-box")
                    .w_full()
                    .h(field_h)
                    .px(s.spaced(9.0))
                    .center_y()
                    .radius(k.radius.md)
                    .fill(k.c.layer_02)
                    .border(1.0, k.c.border_muted)
                    .child(
                        text_input(&prompt.confirm, k.ty.ui_compact)
                            .key("lock-confirm")
                            .label(t(TextKey::LockConfirmPassword))
                            .single_line()
                            .w_full()
                            .color(k.c.text_base)
                            .caret(k.c.text_accent, k.selection())
                            .on_edit(|s: &mut State| {
                                &mut s
                                    .lock_prompt
                                    .as_mut()
                                    .expect("the lock prompt is open")
                                    .confirm
                            })
                            .on_input_key(lock_prompt_key)
                            .on_submit(|s: &mut State, _| s.submit_lock_prompt()),
                    ),
            );
    }
    card = card.child(if let Some(error) = prompt.error {
        text(t(error))
            .key("lock-prompt-error")
            .font(caption(k))
            .color(k.c.danger.fg)
            .wrap()
            .w_full()
    } else {
        el()
    });
    card = card.child(
        row()
            .key("lock-prompt-actions")
            .w_full()
            .min_w(0.0)
            .gap(s.spaced(8.0))
            .justify_end()
            .child(
                Button::new(t(TextKey::Cancel))
                    .variant(ButtonVariant::Ghost)
                    .on_press(|s: &mut State| s.cancel_lock_prompt())
                    .build(k)
                    .key("lock-prompt-cancel")
                    .h(action_h),
            )
            .child(
                Button::new(if lock {
                    t(TextKey::LockSubmit)
                } else {
                    t(TextKey::UnlockSubmit)
                })
                .variant(ButtonVariant::Submit)
                .on_press(|s: &mut State| s.submit_lock_prompt())
                .build(k)
                .key("lock-prompt-submit")
                .h(action_h),
            ),
    );
    // The root's padding does not reach an absolutely positioned child, so
    // this layer owns the same safe rect the root, main column and drawer use.
    // With the IME up the bottom inset is the keyboard's, and the card centres
    // in what is left: the fields and Cancel/Submit stay above it.
    let safe = s.safe_area.get();
    let bottom = s.keyboard_inset.get().max(safe[2]);
    el().key("lock-prompt-layer")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(k.c.scrim)
        .child(
            col()
                .key("lock-prompt-safe")
                .w_full()
                .h_full()
                .min_h(0.0)
                .pl(safe[3])
                .pr(safe[1])
                .pt(safe[0])
                .pb(bottom)
                .center()
                .child(card),
        )
}

/// The caption above one prompt field.
fn lock_field_label(k: &Kit, key: &str, label: TextKey) -> El {
    text(t(label))
        .key(key.to_owned())
        .font(caption(k))
        .color(k.c.text_muted)
        .w_full()
}

/// Keys inside a prompt field.
///
/// Escape closes the prompt (the secure field would otherwise blur and swallow
/// it), and a command chord is swallowed: Help and the palette are modal
/// layers behind this one, so a chord must not open them over the password
/// card. Every other key is the field's — typing, arrows, Backspace and Enter.
fn lock_prompt_key(s: &mut State, e: &KeyEvent, _: &mut Tx) -> bool {
    if e.key == Key::Escape {
        s.cancel_lock_prompt();
        return true;
    }
    e.mods.cmd
}

/// Keys inside a Properties editor field: Escape closes the modal, every
/// other key (including text-edit chords) belongs to the field.
fn properties_field_key(s: &mut State, e: &KeyEvent, _: &mut Tx) -> bool {
    if e.key == Key::Escape {
        s.cancel_properties_edit();
        true
    } else {
        false
    }
}

/// One read-only unsupported-shape row in the Properties editor.
fn property_edit_readonly_row(index: usize, row: &crate::state::PropertyEditRow, k: &Kit) -> El {
    col()
        .key(format!("properties-row-{index}"))
        .w_full()
        .min_w(0.0)
        .gap(spaced_frame(2.0))
        .px(spaced_frame(8.0))
        .py(spaced_frame(5.0))
        .radius(k.radius.md)
        .fill(k.c.layer_02)
        .border(1.0, k.c.border_muted)
        .child(
            text(row.raw.clone())
                .key(format!("properties-readonly-{index}"))
                .font(k.ty.mono)
                .color(k.c.text_muted)
                .w_full()
                .wrap_anywhere(),
        )
}

/// A row marked for removal, with its Restore button.
fn property_edit_removed_row(
    index: usize,
    entry: &crate::state::PropertyEditRow,
    k: &Kit,
    action_h: f32,
) -> El {
    let restore = Button::new(t(TextKey::PropertiesRestore))
        .variant(ButtonVariant::Ghost)
        .on_press(move |s: &mut State| {
            s.restore_property_row(index);
        })
        .build(k)
        .key(format!("properties-restore-{index}"))
        .h(action_h);
    row()
        .key(format!("properties-row-{index}"))
        .w_full()
        .min_w(0.0)
        .gap(spaced_frame(8.0))
        .px(spaced_frame(8.0))
        .py(spaced_frame(4.0))
        .radius(k.radius.md)
        .center_y()
        .fill(k.c.layer_02)
        .border(1.0, k.c.border_muted)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(spaced_frame(2.0))
                .child(
                    text(entry.key.text.clone())
                        .font(k.ty.ui_compact)
                        .color(k.c.text_muted)
                        .truncate(),
                )
                .child(
                    text(t(TextKey::PropertiesRemoved))
                        .font(caption(k))
                        .color(k.c.text_faint),
                ),
        )
        .child(restore)
}

/// A key or value text field for one editable row.
fn property_edit_input(k: &Kit, index: usize, edit: &TextEdit, is_key: bool) -> El {
    let (key, label, placeholder, field) = if is_key {
        (
            format!("properties-key-{index}"),
            format!("{} {}", t(TextKey::PropertiesKey), index + 1),
            t(TextKey::PropertiesKey),
            "key",
        )
    } else {
        (
            format!("properties-value-{index}"),
            format!("{} {}", t(TextKey::PropertiesValue), index + 1),
            t(TextKey::PropertiesValue),
            "value",
        )
    };
    let mut input = text_input(edit, k.ty.ui_compact)
        .key(key)
        .label(label)
        .single_line()
        .w_full()
        .color(k.c.text_base)
        .caret(k.c.text_accent, k.selection())
        .placeholder(placeholder, k.c.text_faint)
        .on_input_key(properties_field_key)
        .on_submit(|s: &mut State, _| {
            s.submit_properties_edit();
        });
    input = input.on_edit(move |s: &mut State| {
        let edit = s
            .properties_edit
            .as_mut()
            .expect("the properties editor is open");
        let row = &mut edit.rows[index];
        if field == "key" {
            &mut row.key
        } else {
            &mut row.value
        }
    });
    input
}

/// One editable key/value row plus its Remove button.
fn property_edit_editable_row(
    index: usize,
    entry: &crate::state::PropertyEditRow,
    k: &Kit,
    field_h: f32,
    action_h: f32,
) -> El {
    let remove = Button::new(t(TextKey::PropertiesRemove))
        .variant(ButtonVariant::Ghost)
        .on_press(move |s: &mut State| {
            s.remove_property_row(index);
        })
        .build(k)
        .key(format!("properties-remove-{index}"))
        .h(action_h);
    let key_input = property_edit_input(k, index, &entry.key, true);
    let value_input = property_edit_input(k, index, &entry.value, false);
    row()
        .key(format!("properties-row-{index}"))
        .w_full()
        .min_w(0.0)
        .gap(spaced_frame(8.0))
        .items_start()
        .child(
            row()
                .key(format!("properties-key-box-{index}"))
                .grow(0.85)
                .min_w(0.0)
                .h(field_h)
                .px(spaced_frame(8.0))
                .center_y()
                .radius(k.radius.md)
                .fill(k.c.layer_02)
                .border(1.0, k.c.border_muted)
                .child(key_input),
        )
        .child(
            row()
                .key(format!("properties-value-box-{index}"))
                .grow(1.3)
                .min_w(0.0)
                .h(field_h)
                .px(spaced_frame(8.0))
                .center_y()
                .radius(k.radius.md)
                .fill(k.c.layer_02)
                .border(1.0, k.c.border_muted)
                .child(value_input),
        )
        .child(remove)
}

/// The Properties editor modal: flat key/value rows, read-only unsupported
/// shapes, Add, Remove/Restore, Save and Cancel. A real dialog modal at the
/// window root so Escape and pointer presses outside close it.
fn properties_edit_layer(s: &State, k: &Kit) -> El {
    let Some(edit) = s.properties_edit.as_ref() else {
        return el();
    };
    let touch = s.touch_chrome();
    let stacked_actions = touch || s.compact() || text_scale(k) > 1.5 || main_width(s) < 520.0;
    let field_h = if touch { 48.0 } else { 30.0 };
    let action_h = if touch || stacked_actions { 48.0 } else { 28.0 };
    let note_title = s
        .vault
        .notes
        .get(edit.id)
        .map_or_else(String::new, |note| note.title.clone());
    let unsupported = edit.rows.iter().any(|row| row.read_only);
    let safe = s.safe_area.get();
    let bottom = s.keyboard_inset.get().max(safe[2]);
    let available_h = (s.window_height.get() - safe[0] - bottom - 16.0).max(0.0);
    let body_max_h = (available_h - 210.0).max(120.0);
    let mut list = col()
        .key("properties-rows")
        .w_full()
        .min_w(0.0)
        .min_h(0.0)
        .max_h(body_max_h)
        .shrink()
        .gap(s.spaced(8.0))
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    for (index, row_state) in edit.rows.iter().enumerate() {
        list = list.child(if row_state.read_only {
            property_edit_readonly_row(index, row_state, k)
        } else if row_state.remove {
            property_edit_removed_row(index, row_state, k, action_h)
        } else {
            property_edit_editable_row(index, row_state, k, field_h, action_h)
        });
    }
    if edit.rows.is_empty() {
        list = list.child(
            text(t(TextKey::PropertiesEmpty))
                .key("properties-empty")
                .font(caption(k))
                .color(k.c.text_faint)
                .w_full(),
        );
    }
    let add = Button::new(t(TextKey::PropertiesAdd))
        .variant(ButtonVariant::Ghost)
        .on_press(|s: &mut State| s.add_property_row())
        .build(k)
        .key("properties-add")
        .h(action_h);
    let cancel = Button::new(t(TextKey::Cancel))
        .variant(ButtonVariant::Ghost)
        .on_press(|s: &mut State| s.cancel_properties_edit())
        .build(k)
        .key("properties-cancel")
        .h(action_h);
    let save = Button::new(t(TextKey::Save))
        .variant(ButtonVariant::Submit)
        .on_press(|s: &mut State| {
            s.submit_properties_edit();
        })
        .build(k)
        .key("properties-save")
        .h(action_h);
    let mut card = col()
        .key("properties-editor")
        .w_full()
        .max_w(640.0)
        .max_h(available_h)
        .min_w(0.0)
        .min_h(0.0)
        .gap(s.spaced(10.0))
        .padding(s.spaced(20.0))
        .radius(k.radius.lg)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_base)
        .shadow(10.0, 32.0, k.alpha(k.c.black, 0.35))
        .role("dialog")
        .label(t(TextKey::PropertiesTitle))
        .modal(true, |s: &mut State| s.cancel_properties_edit());
    if let Some(key) = edit.return_key.as_deref() {
        card = card.focus_return(key.to_owned());
    }
    card = card
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .gap(s.spaced(8.0))
                .center_y()
                .child(
                    icon(&ic::FILE_DOCUMENT, 16.0)
                        .color(k.c.icon_muted)
                        .a11y_hidden(),
                )
                .child(
                    text(t(TextKey::PropertiesTitle))
                        .key("properties-editor-title")
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .grow(1.0)
                        .min_w(0.0),
                ),
        )
        .child(
            text(note_title)
                .key("properties-editor-note")
                .font(caption(k))
                .color(k.c.text_faint)
                .truncate()
                .w_full(),
        );
    if unsupported {
        card = card.child(
            text(t(TextKey::PropertiesUnsupportedReadOnly))
                .key("properties-unsupported-status")
                .font(caption(k))
                .color(k.c.text_muted)
                .wrap()
                .w_full(),
        );
    }
    if let Some(error) = edit.error {
        card = card.child(
            text(t(error))
                .key("properties-edit-error")
                .font(caption(k))
                .color(k.c.danger.fg)
                .wrap()
                .w_full(),
        );
    }
    let actions = if stacked_actions {
        col()
            .key("properties-actions")
            .w_full()
            .min_w(0.0)
            .gap(s.spaced(8.0))
            .child(add.w_full())
            .child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .gap(s.spaced(8.0))
                    .center_y()
                    .justify_end()
                    .child(cancel)
                    .child(save),
            )
    } else {
        row()
            .key("properties-actions")
            .w_full()
            .min_w(0.0)
            .gap(s.spaced(8.0))
            .center_y()
            .child(add)
            .child(spacer())
            .child(cancel)
            .child(save)
    };
    card = card.child(list).child(actions);
    el().key("properties-editor-layer")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(k.c.scrim)
        .child(
            col()
                .key("properties-editor-safe")
                .w_full()
                .h_full()
                .min_h(0.0)
                .pl(safe[3])
                .pr(safe[1])
                .pt(safe[0])
                .pb(bottom)
                .center()
                .child(card),
        )
}

/// v0.5: the command palette, mounted above the whole window. One input
/// searches notes (title-first) and the fixed action list; the card animates in
/// with the same offset + fade pair as the kit-gallery's stagger list.
fn palette_layer(s: &State, k: &Kit) -> El {
    if s.palette.is_none() {
        return el();
    }
    // The palette is a modal at the window root, so its layer owns the same
    // safe rect as the lock prompt and phone drawer: clear the status bar,
    // cutouts, gesture bar and the software keyboard. A small margin keeps the
    // card off those edges. The results viewport carries the height cap so the
    // fixed search row and footer stay visible in a short landscape window.
    let safe = s.safe_area.get();
    let bottom = s.keyboard_inset.get().max(safe[2]);
    let margin = 8.0;
    let v_margin = 4.0;
    let available_h = (s.window_height.get() - safe[0] - bottom - v_margin * 2.0).max(0.0);
    // Search row (52) + divider (1) + footer (34). In a short landscape window
    // with the IME open, keep at least one result row visible and drop the
    // footer so the card never clips the result list away; the footer also
    // drops when its count + hint cannot fit the card width at the current
    // scale (for example a phone at 200% system text).
    let (items, image_hits) = s.palette_items_with_hits();
    let query_snippets = palette_query_snippets(s);
    let (palette_label, empty_text) = palette_copy(s);
    let footer_h = 34.0;
    let show_footer = palette_footer_fits(s, k, safe, margin, footer_h, available_h, items.len());
    let palette_chrome_h = 52.0 + 1.0 + if show_footer { footer_h } else { 0.0 };
    let results_max_h = (available_h - palette_chrome_h).clamp(0.0, 360.0);
    let selected = s.palette_selected();
    let mut rows = col()
        .key("palette-items")
        .w_full()
        .min_w(0.0)
        .gap(s.spaced(1.0))
        .pb(s.spaced(6.0));
    let mut section = "";
    for (index, item) in items.iter().enumerate() {
        if item.section() != section {
            section = item.section();
            rows = rows.child(palette_section(k, section));
        }
        rows = rows.child(palette_row(
            s,
            k,
            index,
            item,
            index == selected,
            &image_hits,
            &query_snippets,
        ));
    }
    if items.is_empty() {
        rows = rows.child(
            row()
                .key("palette-empty")
                .w_full()
                .h(64.0)
                .center()
                .a11y_hidden()
                .child(text(empty_text).font(caption(k)).color(k.c.text_faint)),
        );
    }
    let mut card = col()
        .key("palette")
        .w_full()
        .max_w(560.0)
        .max_h(available_h)
        .min_h(0.0)
        .radius(k.radius.lg)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_base)
        .shadow(10.0, 32.0, k.alpha(k.c.black, 0.35))
        .transition(Transition::offset(0.0, 12.0).combined(Transition::opacity()))
        .role("dialog")
        .label(palette_label)
        // Slice 16: a real modal, so Escape and Tab never reach the page
        // behind it and the background is inert.
        .modal(true, |s: &mut State| s.close_palette())
        .child(
            row()
                .key("palette-search")
                .w_full()
                .h(52.0)
                .px(s.spaced(16.0))
                .gap(s.spaced(10.0))
                .center_y()
                .child(icon(&ic::MAGNIFYING_GLASS, 15.0).color(k.c.icon_muted))
                .child(
                    text_input(&s.palette_field, k.ty.ui_compact)
                        .key("palette-input")
                        .label(palette_label)
                        .active_descendant(format!("palette-item-{selected}"))
                        .single_line()
                        .grow(1.0)
                        .color(k.c.text_base)
                        .caret(k.c.text_accent, k.selection())
                        .placeholder(palette_label, k.c.text_faint)
                        .on_edit(|s: &mut State| &mut s.palette_field)
                        .on_input_key(|s: &mut State, e: &KeyEvent, tx: &mut Tx| {
                            match e.key {
                                Key::Escape => {
                                    s.close_palette();
                                    return true;
                                }
                                Key::Down => {
                                    s.palette_step(1);
                                    return true;
                                }
                                Key::Up => {
                                    s.palette_step(-1);
                                    return true;
                                }
                                _ => {}
                            }
                            crate::shortcut(s, e, tx)
                        })
                        .on_submit(|s: &mut State, tx: &mut Tx| {
                            s.palette_run(tx);
                            // Focus mode (the only chrome-changing action) comes
                            // and goes at once under reduced motion.
                            if s.reduced_motion() {
                                tx.instant();
                            }
                        }),
                ),
        )
        .child(divider_h(k))
        .child(
            col()
                .key("palette-scroll")
                .w_full()
                .min_w(0.0)
                .min_h(0.0)
                .max_h(results_max_h)
                .shrink()
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .role("listbox")
                .label(if items.is_empty() {
                    empty_text
                } else {
                    t(TextKey::CommonResults)
                })
                .child(rows),
        )
        .child(if show_footer {
            row()
                .key("palette-footer")
                .w_full()
                .h(footer_h)
                .px(s.spaced(14.0))
                .gap(s.spaced(10.0))
                .center_y()
                .fill(k.c.layer_02)
                .child(
                    text(results(items.len()))
                        .font(caption(k))
                        .color(k.c.text_faint),
                )
                .child(spacer())
                .child(
                    text(t(TextKey::PaletteFooter))
                        .font(caption(k))
                        .color(k.c.text_faint),
                )
        } else {
            el()
        });
    // Slice 16: the palette is a modal. When it closes onto the Kanban page
    // (an item that opens a kanban, or Escape while the page is up) the page
    // takes the keyboard, rather than the field the palette was opened from;
    // Rune restores that field when a modal goes, so the hint is always set
    // and only resolves when `kanban-page` is in the new tree.
    card = card.focus_return("kanban-page");
    // Keep the scrim full-window for outside presses while the card sits
    // inside the safe rect, matching `lock_prompt_layer`.
    el().key("palette-layer")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(k.c.scrim)
        .child(
            col()
                .key("palette-safe")
                .w_full()
                .h_full()
                .min_h(0.0)
                .pl(safe[3] + margin)
                .pr(safe[1] + margin)
                .pt(safe[0] + v_margin)
                .pb(bottom + v_margin)
                .center()
                .child(card),
        )
}

/// Whether the command-palette footer has room: enough height for the search
/// row, one result row and the footer, and enough card width for its results
/// count plus keyboard hint at the current text scale. The footer is
/// non-action chrome; omitting it keeps the result rows readable instead of
/// drawing clipped copy on a narrow 200% phone layout.
fn palette_footer_fits(
    s: &State,
    k: &Kit,
    safe: [f32; 4],
    margin: f32,
    footer_h: f32,
    available_h: f32,
    items: usize,
) -> bool {
    if available_h < 52.0 + 1.0 + footer_h + 48.0 {
        return false;
    }
    let footer_style = caption(k);
    let card_w = (s.window_width.get() - safe[3] - safe[1] - margin * 2.0).clamp(0.0, 560.0);
    let inner_w = (card_w - s.spaced(14.0) * 2.0 - s.spaced(10.0) * 2.0).max(0.0);
    let count_text = results(items);
    let hint_text = t(TextKey::PaletteFooter);
    let count_w = rune::text::measure(&count_text, &[], footer_style, None).0;
    let hint_w = rune::text::measure(hint_text, &[], footer_style, None).0;
    count_w + hint_w <= inner_w
}

fn palette_query_snippets(s: &State) -> HashMap<usize, String> {
    if s.template_picker {
        return HashMap::new();
    }
    s.search_hits_for(&s.palette_field.text)
        .into_iter()
        .filter(|hit| !hit.snippet.is_empty())
        .map(|hit| (hit.id, hit.snippet))
        .collect()
}

fn palette_copy(s: &State) -> (&'static str, &'static str) {
    if s.template_picker {
        (
            t(TextKey::TemplatePickerTitle),
            t(TextKey::TemplatePickerEmpty),
        )
    } else {
        (t(TextKey::PaletteTitle), t(TextKey::PaletteEmpty))
    }
}

fn palette_section(k: &Kit, title: &str) -> El {
    row()
        .key(format!("palette-section-{}", title.to_lowercase()))
        .w_full()
        .px(spaced_frame(14.0))
        .pt(spaced_frame(8.0))
        .pb(spaced_frame(3.0))
        // Slice 16 fix: the listbox holds options only; a section heading is
        // visual grouping, not an option.
        .a11y_hidden()
        .child(
            text(title.to_uppercase())
                .font(caption(k))
                .color(k.c.text_faint),
        )
}

fn palette_note_subtitle(folder: &str, snippet: Option<&String>) -> String {
    if let Some(snippet) = snippet {
        return if folder.is_empty() {
            snippet.clone()
        } else {
            format!("{folder} · {snippet}")
        };
    }
    if folder.is_empty() {
        t(TextKey::CommonVaultRoot).to_owned()
    } else {
        folder.to_owned()
    }
}

fn palette_template_text(s: &State, rel: &str) -> (String, String) {
    let note = s.vault.notes.iter().find(|note| note.rel.as_str() == rel);
    let title = note.map_or_else(|| rel.to_owned(), |note| note.title.clone());
    let folder = note.map_or("", |note| note.folder());
    let subtitle = if folder.is_empty() {
        t(TextKey::CommonVaultRoot).to_owned()
    } else {
        folder.to_owned()
    };
    (title, subtitle)
}

fn palette_row(
    s: &State,
    k: &Kit,
    index: usize,
    item: &PaletteItem,
    selected: bool,
    image_hits: &[muninn_core::AttachmentHit],
    snippets: &HashMap<usize, String>,
) -> El {
    let (title, subtitle, hint, dot) = match item {
        PaletteItem::Recent(id) | PaletteItem::Note(id) => {
            let note = s.vault.notes.get(*id);
            let title = note.map_or_else(
                || t(TextKey::PaletteMissingNote).to_owned(),
                |n| n.title.clone(),
            );
            let folder = note.map(|n| n.folder()).unwrap_or_default();
            let subtitle = palette_note_subtitle(folder, snippets.get(id));
            (title, subtitle, String::new(), k.c.text_accent)
        }
        PaletteItem::Template(rel) => {
            let (title, subtitle) = palette_template_text(s, rel);
            (title, subtitle, String::new(), k.c.text_accent)
        }
        PaletteItem::Kanban(id) => {
            let note = s.vault.notes.get(*id);
            let title = note.map_or_else(
                || t(TextKey::PaletteMissingNote).to_owned(),
                |n| n.title.clone(),
            );
            let folder = note.map(|n| n.folder()).unwrap_or_default();
            let subtitle = if folder.is_empty() {
                t(TextKey::PaletteKanbanRoot).to_owned()
            } else {
                palette_kanban_folder(folder)
            };
            (title, subtitle, String::new(), k.c.text_accent)
        }
        PaletteItem::Action(action) => (
            action.label().to_owned(),
            String::new(),
            action.hint().to_owned(),
            k.c.text_muted,
        ),
        PaletteItem::Image(index) => {
            let hit = image_hits.get(*index).cloned();
            let title = hit
                .as_ref()
                .map(|hit| hit.name.clone())
                .unwrap_or_else(|| t(TextKey::SearchFoundInImages).to_owned());
            let subtitle = hit.map(|hit| hit.snippet).unwrap_or_default();
            (title, subtitle, String::new(), k.c.text_accent)
        }
    };
    let mut text_column = col().grow(1.0).min_w(0.0).gap(s.spaced(1.0)).child(
        text(title.clone())
            .font(k.ty.ui_medium)
            .color(if selected {
                k.c.text_accent
            } else {
                k.c.text_base
            })
            .truncate(),
    );
    if !subtitle.is_empty() {
        text_column = text_column.child(
            text(subtitle)
                .font(caption(k))
                .color(k.c.text_faint)
                .truncate(),
        );
    }
    let mut row = row()
        .key(format!("palette-item-{index}"))
        .w_full()
        .min_h(if s.touch_chrome() { 48.0 } else { 42.0 })
        .px(s.spaced(14.0))
        .py(s.spaced(6.0))
        .gap(s.spaced(10.0))
        .radius(6.0)
        .center_y()
        .fill(if selected {
            k.alpha(k.c.text_accent, 0.12)
        } else {
            Color::TRANSPARENT
        })
        .hover(k.c.hover)
        .cursor(Cursor::Pointer)
        .role("option")
        .label(title.clone())
        .focus_selected(selected)
        .on_press_tx(move |s: &mut State, tx: &mut Tx| s.palette_run_index(index, tx))
        .child(
            el().size(6.0, 6.0)
                .radius(3.0)
                .fill(if selected { k.c.text_accent } else { dot }),
        )
        .child(text_column);
    if !hint.is_empty() {
        row = row.child(text(hint).font(caption(k)).color(k.c.text_faint));
    }
    row
}

/// DES-01: the in-window Help overlay. Native menu bars are unavailable on
/// Linux (the desktop verification wave blocked DES-01's menubar path), so the
/// full shortcut map lives here, reachable from the sidebar `?` button,
/// `Cmd/Ctrl+?`, or plain `?` when no text field owns the keyboard.
fn help_panel(s: &State, k: &Kit) -> El {
    let pad = page_gutter(s);
    let mut layout = help_layout(s.window_width.get(), pad);
    if s.compact() {
        // A phone has no permanent sidebar to discount, and one column is far
        // too narrow for a side-by-side key column: keep the ~220pt strip from
        // squeezing the description into a few words per line.
        layout.stacked = true;
        layout.key_width = 0.0;
    }
    let mut sections = el()
        .key("help-sections")
        .w_full()
        .min_w(0.0)
        .equal_columns(layout.columns)
        .gap(page_section_gap(s))
        .items_stretch();
    for (index, (title, shortcuts)) in shortcut_groups().into_iter().enumerate() {
        sections = sections.child(help_section(s, k, index, title, shortcuts, &layout));
    }
    help_scroll(s, k, pad, sections)
}

fn help_scroll(s: &State, k: &Kit, pad: f32, sections: El) -> El {
    col()
        .key("help-panel")
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .child(help_header(s, k))
        .child(divider_h(k))
        .child(
            col()
                .key("help-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .min_w(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(
                    col()
                        .w_full()
                        .min_w(0.0)
                        .px(pad)
                        .pt(page_top_pad(s))
                        .pb(page_bottom_pad(s))
                        .gap(page_section_gap(s))
                        .child(sections)
                        .child(help_locked_notes(s, k))
                        .child(help_about(s, k))
                        .child(help_diagnostics(s, k))
                        .child(help_trash(s, k)),
                ),
        )
}

fn help_header(s: &State, k: &Kit) -> El {
    let close = if s.touch_chrome() {
        close_button_compact(k, "help-close", |s: &mut State| s.close_help())
    } else {
        close_button(k, "help-close", |s: &mut State| s.close_help())
    };
    row()
        // #185/#538: the same 58 pt header and shared page gutter as
        // Settings, Board and the Kanban panels, so Close shares one line.
        .h(58.0)
        .px(page_gutter(s))
        .gap(s.spaced(12.0))
        .center_y()
        .child(
            text(t(TextKey::KeyboardShortcuts))
                .font(TextStyle::new(16.0, 600.0).lh(22.0))
                .color(k.c.text_base),
        )
        .child(spacer())
        .child(close)
}

/// A chord the browser owns is not advertised in Help on wasm32; the palette
/// still offers the Insert date/time actions.
fn chord_is_unavailable(action: TextKey) -> bool {
    cfg!(target_arch = "wasm32")
        && matches!(
            action,
            TextKey::HelpEditInsertDate | TextKey::HelpEditInsertTime
        )
}

fn help_section(
    s: &State,
    k: &Kit,
    index: usize,
    title: TextKey,
    shortcuts: &[(&str, TextKey)],
    layout: &HelpLayout,
) -> El {
    let title = t(title);
    let mut rows = col().w_full().min_w(0.0).gap(s.spaced(2.0));
    for (row_index, (keys, action)) in shortcuts
        .iter()
        .filter(|(_, action)| !chord_is_unavailable(*action))
        .enumerate()
    {
        rows = rows.child(help_row(s, k, index, row_index, keys, t(*action), layout));
    }
    let slug: String = title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    page_card(s, k)
        .key(format!("help-section-{slug}"))
        .self_stretch()
        .role("group")
        .label(title.to_owned())
        .child(help_section_head(s, k, title))
        .child(rows)
}

fn help_section_head(s: &State, k: &Kit, title: &str) -> El {
    col()
        .w_full()
        .gap(s.spaced(8.0))
        .child(
            row()
                .w_full()
                .gap(s.spaced(8.0))
                .center_y()
                .child(el().w(3.0).h(14.0).radius(2.0).fill(k.c.text_accent))
                .child(
                    text(title.to_owned())
                        .font(TextStyle::new(14.0, 620.0).lh(18.0))
                        .color(k.c.text_base),
                ),
        )
        .child(el().w_full().h(1.0).fill(k.c.border_muted))
}

/// #134: what locking does to a note, in its own card so the security rules
/// are not buried in a chord list. The four rules are rows; the rename/move
/// limitation is a muted caption because it is a consequence, not a rule.
fn help_locked_notes(s: &State, k: &Kit) -> El {
    let mut card = help_card(s, k, "help-locked-notes", t(TextKey::HelpGroupLock));
    for (key, copy) in [
        ("help-lock-lock", TextKey::HelpLockLock),
        ("help-lock-unlock", TextKey::HelpLockUnlock),
        ("help-lock-lost", TextKey::HelpLockLost),
        ("help-lock-recovery", TextKey::HelpLockRecovery),
    ] {
        card = card.child(
            text(t(copy))
                .key(key)
                .font(k.ty.ui_compact.lh(scaled_line(k, 18.0)))
                .color(k.c.text_base)
                .wrap()
                .w_full(),
        );
    }
    card.child(
        text(t(TextKey::HelpLockRename))
            .key("help-lock-rename")
            .font(k.ty.ui_compact.lh(scaled_line(k, 18.0)))
            .color(k.c.text_muted)
            .wrap()
            .w_full(),
    )
}

/// The autosave sentence and the version, in their own card so they are not
/// a caption glued to the log.
fn help_about(s: &State, k: &Kit) -> El {
    let delay = s.autosave_delay();
    let app_version = env!("CARGO_PKG_VERSION");
    help_card(s, k, "help-about", t(TextKey::SettingsAutosave))
        .child(
            text(autosave_help(delay))
                .font(k.ty.ui_compact.lh(scaled_line(k, 18.0)))
                .color(k.c.text_base)
                .wrap()
                .w_full(),
        )
        .child(
            text(version(app_version))
                .font(k.ty.ui_compact)
                .color(k.c.text_muted),
        )
}

/// X-01: a selectable diagnostics block plus "Copy diagnostics".
///
/// `Tx::copy` is available in this Rune revision, so the version, counts and
/// last five session-log lines are one click from a bug report. Lines wrap
/// inside the block (a session path is one long token) and the block scrolls
/// once wrapped lines outgrow it. If a future Rune drops `Tx::copy`, the
/// block is still visible and selectable.
fn help_diagnostics(s: &State, k: &Kit) -> El {
    let (summary, logs) = diagnostics_parts(&s.diagnostics());
    let mono = TextStyle {
        size: 11.0,
        line_height: 16.0,
        ..k.ty.mono
    };
    let mut log = col()
        .key("help-log")
        .w_full()
        .min_w(0.0)
        .max_h(148.0)
        .gap(s.spaced(3.0))
        .radius(6.0)
        .padding(s.spaced(10.0))
        .fill(k.c.bg_base)
        .border(1.0, k.c.border_base)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    for (index, line) in logs.iter().enumerate() {
        log = log.child(
            text(line.clone())
                .key(format!("help-log-line-{index}"))
                .font(mono)
                .color(k.c.text_muted)
                .wrap_anywhere()
                .w_full()
                .selectable(true),
        );
    }
    let mut body =
        help_card(s, k, "help-diagnostics", t(TextKey::SettingsDiagnostics)).selection_group(true);
    for (index, line) in summary.iter().enumerate() {
        body = body.child(
            text(line.clone())
                .key(format!("help-diag-line-{index}"))
                .font(k.ty.ui_compact.lh(scaled_line(k, 18.0)))
                .color(k.c.text_base)
                .wrap_anywhere()
                .w_full()
                .selectable(true),
        );
    }
    if logs.iter().all(|line| line == "(no log lines yet)") {
        body = body.child(log);
    } else {
        body = body
            .child(
                text(t(TextKey::HelpLastLogLines))
                    .font(caption(k))
                    .color(k.c.text_muted),
            )
            .child(log);
    }
    body.child(
        row()
            .w_full()
            .min_w(0.0)
            .gap(s.spaced(8.0))
            .flex_wrap()
            .child(help_link(
                s,
                k,
                "help-copy-diagnostics",
                t(TextKey::SettingsCopyDiagnostics),
                true,
            ))
            .child(help_link(
                s,
                k,
                "help-report-issue",
                t(TextKey::SettingsReportIssue),
                false,
            )),
    )
}

/// Summary lines, then the log tail. `(no log lines yet)` is the tail, not a
/// summary line: `State::diagnostics` prints it in place of the tail header.
fn diagnostics_parts(text: &str) -> (Vec<String>, Vec<String>) {
    let mut summary = Vec::new();
    let mut logs = Vec::new();
    let mut in_logs = false;
    for line in text.lines() {
        if line == "last log lines:" {
            in_logs = true;
            continue;
        }
        if line == "(no log lines yet)" {
            logs.push(line.to_owned());
            continue;
        }
        if line.is_empty() {
            continue;
        }
        if in_logs {
            logs.push(line.to_owned());
        } else {
            summary.push(line.to_owned());
        }
    }
    if logs.is_empty() {
        logs.push("(no log lines yet)".to_owned());
    }
    (summary, logs)
}

fn help_link(s: &State, k: &Kit, key: &str, label: &str, copies: bool) -> El {
    let key_owned = key.to_owned();
    let label_owned = label.to_owned();
    let touch = s.touch_chrome();
    let mut button = pressable(k, key_owned)
        .min_h(if touch { 48.0 } else { 0.0 })
        .px(s.spaced(if touch { 12.0 } else { 10.0 }))
        .py(s.spaced(if touch { 8.0 } else { 5.0 }))
        .border(1.0, k.c.border_base)
        .role("button")
        .label(label_owned.clone())
        .help(label_owned.clone())
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .press_on_return()
        .child(
            text(label_owned.clone())
                .font(k.ty.ui_compact)
                .color(k.c.text_accent),
        );
    if copies {
        button = button.on_press_tx(|s: &mut State, tx: &mut Tx| {
            tx.copy(s.diagnostics());
        });
    } else {
        button = button.on_press_tx(|s: &mut State, tx: &mut Tx| {
            // Best-effort: the platform may have no URL opener.
            s.open_external_url(ISSUES_URL, tx);
        });
    }
    button
}

/// Trash readout plus the permanent-empty action. The budget is a fixed
/// constant in `muninn-core` (500 files or 100 MB, oldest timestamp folder
/// first), deliberately not a setting.
fn help_trash(s: &State, k: &Kit) -> El {
    let (files, bytes) = s.trash_size();
    let summary = if files == 0 {
        trash_empty().to_owned()
    } else {
        trash_summary(files, &trash_bytes(bytes))
    };
    let empty = files == 0;
    let open_trash_button = trash_action_button(
        s,
        k,
        "help-open-trash",
        t(TextKey::PaletteActionOpenTrash),
        true,
        |s: &mut State| s.open_trash(),
    );
    let empty_trash_button = trash_action_button(
        s,
        k,
        "help-empty-trash",
        t(TextKey::TrashEmptyAction),
        !empty,
        |s: &mut State| {
            if s.trash_size().0 > 0 {
                open_trash_confirm(s);
            } else {
                let _ = s.empty_trash();
            }
        },
    );
    help_card(s, k, "help-trash", t(TextKey::TrashTitle))
        .child(
            text(summary)
                .font(k.ty.ui_compact.lh(scaled_line(k, 18.0)))
                .color(k.c.text_base)
                .wrap()
                .w_full()
                .min_w(0.0),
        )
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .gap(s.spaced(8.0))
                .flex_wrap()
                .child(open_trash_button)
                .child(empty_trash_button),
        )
        .child(
            text(t(TextKey::TrashExplainer))
                .font(k.ty.ui_compact.lh(scaled_line(k, 18.0)))
                .color(k.c.text_muted)
                .wrap()
                .w_full(),
        )
}

/// The Trash browser modal: cached entries from `vault.list_trash()` with a
/// per-item Restore button, Restore all, and the confirmed Empty trash action.
fn trash_layer(s: &State, k: &Kit) -> El {
    let safe = s.safe_area.get();
    let bottom = s.keyboard_inset.get().max(safe[2]);
    let margin = if s.compact() { 8.0 } else { 16.0 };
    let available_h = (s.window_height.get() - safe[0] - bottom - margin * 2.0).max(0.0);
    let touch = s.touch_chrome();
    let (files, bytes) = s.trash_size();
    let summary = if files == 0 {
        trash_empty().to_owned()
    } else {
        trash_summary(files, &trash_bytes(bytes))
    };
    let close = if touch {
        close_button_compact(k, "trash-close", |s: &mut State| s.close_trash())
    } else {
        close_button(k, "trash-close", |s: &mut State| s.close_trash())
    };
    let mut body = col()
        .key("trash-body")
        .w_full()
        .min_w(0.0)
        .gap(s.spaced(10.0))
        .px(s.spaced(if touch { 14.0 } else { 18.0 }))
        .pt(s.spaced(if touch { 12.0 } else { 14.0 }))
        .pb(s.spaced(14.0))
        .child(
            text(t(TextKey::TrashSubtitle))
                .key("trash-subtitle")
                .font(caption(k))
                .color(k.c.text_muted)
                .wrap()
                .w_full()
                .min_w(0.0),
        );
    if s.trash_entries.is_empty() {
        body = body.child(
            col()
                .key("trash-empty-state")
                .w_full()
                .min_w(0.0)
                .gap(s.spaced(4.0))
                .padding(s.spaced(16.0))
                .items_center()
                .child(
                    text(trash_empty())
                        .key("trash-empty")
                        .font(k.ty.ui_compact)
                        .color(k.c.text_base),
                )
                .child(
                    text(t(TextKey::TrashEmptyHint))
                        .key("trash-empty-hint")
                        .font(caption(k))
                        .color(k.c.text_muted)
                        .wrap()
                        .w_full()
                        .min_w(0.0)
                        .align(Align::Center),
                ),
        );
    } else {
        let mut list = col()
            .key("trash-list")
            .w_full()
            .min_w(0.0)
            .gap(s.spaced(4.0))
            .role("list");
        for (index, entry) in s.trash_entries.iter().enumerate() {
            list = list.child(trash_row(s, k, index, entry));
        }
        body = body.child(list);
    }
    let restore_all = trash_action_button(
        s,
        k,
        "trash-restore-all",
        t(TextKey::TrashRestoreAll),
        !s.trash_entries.is_empty(),
        |s: &mut State| {
            s.restore_all_trash();
        },
    );
    let empty_trash = trash_action_button(
        s,
        k,
        "trash-empty-action",
        t(TextKey::TrashEmptyAction),
        files > 0,
        |s: &mut State| {
            if s.trash_size().0 > 0 {
                open_trash_confirm(s);
            } else {
                let _ = s.empty_trash();
            }
        },
    );
    let focus_return = if s.help {
        "help-open-trash".to_owned()
    } else if s.mode == Mode::Editor && s.selected.is_some() {
        "editor".to_owned()
    } else {
        "topbar".to_owned()
    };
    let card = col()
        .key("trash-panel")
        .w_full()
        .max_w(640.0)
        .h(available_h)
        .max_h(available_h)
        .min_h(0.0)
        .min_w(0.0)
        .radius(k.radius.lg)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_base)
        .shadow(10.0, 32.0, k.alpha(k.c.black, 0.35))
        .role("dialog")
        .label(t(TextKey::TrashTitle))
        .modal(true, |s: &mut State| s.close_trash())
        .focus_return(focus_return)
        .child(
            row()
                .key("trash-header")
                .w_full()
                .min_h(if touch { 64.0 } else { 58.0 })
                .min_w(0.0)
                .px(s.spaced(if touch { 14.0 } else { 18.0 }))
                .gap(s.spaced(10.0))
                .center_y()
                .child(
                    text(t(TextKey::TrashTitle))
                        .key("trash-title")
                        .font(TextStyle::new(16.0, 600.0).lh(22.0))
                        .color(k.c.text_base)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(summary)
                        .key("trash-summary")
                        .font(caption(k))
                        .color(k.c.text_faint)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(close),
        )
        .child(divider_h(k))
        .child(
            col()
                .key("trash-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .min_w(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(body),
        )
        .child(divider_h(k))
        .child(
            row()
                .key("trash-actions")
                .w_full()
                .min_w(0.0)
                .gap(s.spaced(8.0))
                .px(s.spaced(if touch { 14.0 } else { 18.0 }))
                .py(s.spaced(if touch { 10.0 } else { 12.0 }))
                .flex_wrap()
                .justify_end()
                .child(restore_all)
                .child(empty_trash),
        );
    el().key("trash-layer")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(k.c.scrim)
        .child(
            col()
                .key("trash-safe")
                .w_full()
                .h_full()
                .min_h(0.0)
                .pl(safe[3] + margin)
                .pr(safe[1] + margin)
                .pt(safe[0] + margin)
                .pb(bottom + margin)
                .center()
                .child(card),
        )
}

fn trash_action_button(
    s: &State,
    k: &Kit,
    key: &'static str,
    label: &str,
    enabled: bool,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let touch = s.touch_chrome();
    pressable(k, key.to_owned())
        .min_h(if touch { 48.0 } else { 30.0 })
        .min_w(if touch { 48.0 } else { 0.0 })
        .px(s.spaced(if touch { 14.0 } else { 10.0 }))
        .center_y()
        .border(1.0, k.c.border_base)
        .role("button")
        .label(label.to_owned())
        .help(label.to_owned())
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .press_on_return()
        .child(
            text(label.to_owned())
                .font(k.ty.ui_compact)
                .color(if enabled {
                    k.c.text_accent
                } else {
                    k.c.text_faint
                })
                .wrap(),
        )
        .on_press(on_press)
}

/// The local version history modal: snapshots of the selected note, newest
/// first, each with a Restore button, plus Refresh and Close.
fn history_layer(s: &State, k: &Kit) -> El {
    let Some(modal) = &s.history_browser else {
        return el();
    };
    let safe = s.safe_area.get();
    let bottom = s.keyboard_inset.get().max(safe[2]);
    let margin = if s.compact() { 8.0 } else { 16.0 };
    let available_h = (s.window_height.get() - safe[0] - bottom - margin * 2.0).max(0.0);
    let touch = s.touch_chrome();
    let locked = s
        .vault
        .notes
        .iter()
        .find(|note| note.rel.as_str() == modal.rel.as_str())
        .is_some_and(|note| note.is_locked());
    let close = if touch {
        close_button_compact(k, "history-close", |s: &mut State| s.close_history())
    } else {
        close_button(k, "history-close", |s: &mut State| s.close_history())
    };
    let mut body = col()
        .key("history-body")
        .w_full()
        .min_w(0.0)
        .gap(s.spaced(10.0))
        .px(s.spaced(if touch { 14.0 } else { 18.0 }))
        .pt(s.spaced(if touch { 12.0 } else { 14.0 }))
        .pb(s.spaced(14.0))
        .child(
            text(t(TextKey::HistorySubtitle))
                .key("history-subtitle")
                .font(caption(k))
                .color(k.c.text_muted)
                .wrap()
                .w_full()
                .min_w(0.0),
        );
    if locked {
        body = body.child(
            text(t(TextKey::HistoryLockedHint))
                .key("history-locked-hint")
                .font(caption(k))
                .color(k.c.warning.fg)
                .wrap()
                .w_full()
                .min_w(0.0),
        );
    }
    if modal.versions.is_empty() {
        body = body.child(
            col()
                .key("history-empty-state")
                .w_full()
                .min_w(0.0)
                .gap(s.spaced(4.0))
                .padding(s.spaced(16.0))
                .items_center()
                .child(
                    text(t(TextKey::HistoryEmpty))
                        .key("history-empty")
                        .font(k.ty.ui_compact)
                        .color(k.c.text_base),
                )
                .child(
                    text(t(TextKey::HistoryEmptyHint))
                        .key("history-empty-hint")
                        .font(caption(k))
                        .color(k.c.text_muted)
                        .wrap()
                        .w_full()
                        .min_w(0.0)
                        .align(Align::Center),
                ),
        );
    } else {
        let mut list = col()
            .key("history-list")
            .w_full()
            .min_w(0.0)
            .gap(s.spaced(4.0))
            .role("list");
        for (index, version) in modal.versions.iter().enumerate() {
            list = list.child(history_row(s, k, index, version));
        }
        body = body.child(list);
    }
    let refresh = history_action_button(s, k, "history-refresh", t(TextKey::HistoryRefresh), |s| {
        s.refresh_history();
    });
    let focus_return = if s.mode == Mode::Editor && s.selected.is_some() {
        "editor".to_owned()
    } else {
        "topbar".to_owned()
    };
    let card = col()
        .key("history-panel")
        .w_full()
        .max_w(640.0)
        .h(available_h)
        .max_h(available_h)
        .min_h(0.0)
        .min_w(0.0)
        .radius(k.radius.lg)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_base)
        .shadow(10.0, 32.0, k.alpha(k.c.black, 0.35))
        .role("dialog")
        .label(t(TextKey::HistoryTitle))
        .modal(true, |s: &mut State| s.close_history())
        .focus_return(focus_return)
        .child(
            row()
                .key("history-header")
                .w_full()
                .min_h(if touch { 64.0 } else { 58.0 })
                .min_w(0.0)
                .px(s.spaced(if touch { 14.0 } else { 18.0 }))
                .gap(s.spaced(10.0))
                .center_y()
                .child(
                    text(t(TextKey::HistoryTitle))
                        .key("history-title")
                        .font(TextStyle::new(16.0, 600.0).lh(22.0))
                        .color(k.c.text_base)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(
                    text(modal.rel.clone())
                        .key("history-rel")
                        .font(caption(k))
                        .color(k.c.text_faint)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                )
                .child(close),
        )
        .child(divider_h(k))
        .child(
            col()
                .key("history-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .min_w(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(body),
        )
        .child(divider_h(k))
        .child(
            row()
                .key("history-actions")
                .w_full()
                .min_w(0.0)
                .gap(s.spaced(8.0))
                .px(s.spaced(if touch { 14.0 } else { 18.0 }))
                .py(s.spaced(if touch { 10.0 } else { 12.0 }))
                .flex_wrap()
                .justify_end()
                .child(refresh),
        );
    el().key("history-layer")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(k.c.scrim)
        .child(
            col()
                .key("history-safe")
                .w_full()
                .h_full()
                .min_h(0.0)
                .pl(safe[3] + margin)
                .pr(safe[1] + margin)
                .pt(safe[0] + margin)
                .pb(bottom + margin)
                .center()
                .child(card),
        )
}

fn history_row(s: &State, k: &Kit, index: usize, version: &muninn_core::HistoryVersion) -> El {
    let touch = s.touch_chrome();
    let size = trash_bytes(version.size);
    let meta = match trash_deleted_at(version.saved_at) {
        Some(stamp) => format!("{stamp} · {size}"),
        None => size,
    };
    let restore_label = format!("{}: {}", t(TextKey::HistoryRestore), meta);
    row()
        .key(format!("history-entry-{index}"))
        .w_full()
        .min_w(0.0)
        .gap(s.spaced(10.0))
        .items_start()
        .py(s.spaced(8.0))
        .role("listitem")
        .child(
            col().grow(1.0).min_w(0.0).gap(s.spaced(2.0)).child(
                text(meta)
                    .key(format!("history-entry-{index}-meta"))
                    .font(caption(k))
                    .color(k.c.text_faint)
                    .wrap()
                    .min_w(0.0),
            ),
        )
        .child(
            pressable(k, format!("history-restore-{index}"))
                .min_h(if touch { 48.0 } else { 30.0 })
                .min_w(if touch { 48.0 } else { 0.0 })
                .px(s.spaced(if touch { 12.0 } else { 10.0 }))
                .center_y()
                .border(1.0, k.c.border_muted)
                .role("button")
                .label(restore_label.clone())
                .help(restore_label)
                .focusable(true)
                .focus_ring(2.0, 1.0, k.c.text_accent)
                .press_on_return()
                .child(
                    text(t(TextKey::HistoryRestore))
                        .font(k.ty.ui_compact)
                        .color(k.c.text_accent),
                )
                .on_press(move |s: &mut State| {
                    s.restore_history_version(index);
                }),
        )
}

fn history_action_button(
    s: &State,
    k: &Kit,
    key: &'static str,
    label: &str,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    let touch = s.touch_chrome();
    pressable(k, key.to_owned())
        .min_h(if touch { 48.0 } else { 30.0 })
        .min_w(if touch { 48.0 } else { 0.0 })
        .px(s.spaced(if touch { 14.0 } else { 10.0 }))
        .center_y()
        .border(1.0, k.c.border_base)
        .role("button")
        .label(label.to_owned())
        .help(label.to_owned())
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .press_on_return()
        .child(
            text(label.to_owned())
                .font(k.ty.ui_compact)
                .color(k.c.text_accent)
                .wrap(),
        )
        .on_press(on_press)
}

fn trash_row(s: &State, k: &Kit, index: usize, entry: &muninn_core::TrashEntry) -> El {
    let touch = s.touch_chrome();
    let title = trash_entry_title(&entry.original);
    let path = entry.original.clone();
    let size = trash_bytes(entry.size_bytes);
    let meta = match trash_deleted_at(entry.deleted_at) {
        Some(deleted) => format!("{} {} · {}", t(TextKey::TrashDeletedLabel), deleted, size),
        None => size,
    };
    let restore_label = format!("{}: {}", t(TextKey::TrashRestore), path);
    let rel = entry.rel.clone();
    row()
        .key(format!("trash-entry-{index}"))
        .w_full()
        .min_w(0.0)
        .gap(s.spaced(10.0))
        .items_start()
        .py(s.spaced(8.0))
        .role("listitem")
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(s.spaced(2.0))
                .child(
                    text(title)
                        .key(format!("trash-entry-{index}-title"))
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .wrap()
                        .min_w(0.0),
                )
                .child(
                    text(path)
                        .key(format!("trash-entry-{index}-path"))
                        .font(caption(k))
                        .color(k.c.text_muted)
                        .wrap_anywhere()
                        .min_w(0.0),
                )
                .child(
                    text(meta)
                        .key(format!("trash-entry-{index}-meta"))
                        .font(caption(k))
                        .color(k.c.text_faint)
                        .wrap()
                        .min_w(0.0),
                ),
        )
        .child(
            pressable(k, format!("trash-restore-{index}"))
                .min_h(if touch { 48.0 } else { 30.0 })
                .min_w(if touch { 48.0 } else { 0.0 })
                .px(s.spaced(if touch { 12.0 } else { 10.0 }))
                .center_y()
                .border(1.0, k.c.border_muted)
                .role("button")
                .label(restore_label.clone())
                .help(restore_label)
                .focusable(true)
                .focus_ring(2.0, 1.0, k.c.text_accent)
                .press_on_return()
                .child(
                    text(t(TextKey::TrashRestore))
                        .font(k.ty.ui_compact)
                        .color(k.c.text_accent),
                )
                .on_press(move |s: &mut State| {
                    s.restore_trash_entry(&rel);
                }),
        )
}

fn trash_entry_title(original: &str) -> String {
    std::path::Path::new(original)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .unwrap_or(original)
        .to_owned()
}

/// A deleted timestamp formatted in UTC, or `None` when it is not usable.
fn trash_deleted_at(secs: u64) -> Option<String> {
    if secs == 0 {
        return None;
    }
    let date = muninn_core::CivilDate::from_days_since_epoch((secs / 86_400) as i64);
    let time = secs % 86_400;
    Some(format!(
        "{}-{:02}-{:02} {:02}:{:02} UTC",
        date.year(),
        date.month(),
        date.day(),
        time / 3_600,
        (time % 3_600) / 60
    ))
}

/// Confirmation before Empty trash permanently removes the vault-local
/// trash. Cancel is the default focus; the dialog names the count and size
/// being deleted and Escape or a press outside cancels.
fn trash_confirm_layer(s: &State, k: &Kit) -> El {
    let (files, bytes) = s.trash_size();
    let summary = trash_summary(files, &trash_bytes(bytes));
    let title = t(TextKey::TrashEmptyAction);
    let warning = t(TextKey::TrashEmptyConfirm);
    let cancel_label = t(TextKey::Cancel).to_owned();
    let confirm_label = t(TextKey::TrashEmptyAction).to_owned();
    let touch = s.touch_chrome();
    let action_h = if touch { 48.0 } else { 30.0 };
    let cancel = pressable(k, "trash-confirm-cancel".to_owned())
        .min_h(action_h)
        .px(s.spaced(if touch { 14.0 } else { 10.0 }))
        .py(s.spaced(if touch { 8.0 } else { 5.0 }))
        .center_y()
        .border(1.0, k.c.border_muted)
        .role("button")
        .label(cancel_label.clone())
        .help(cancel_label.clone())
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.border_focus)
        .press_on_return()
        .autofocus()
        .child(
            text(cancel_label)
                .font(k.ty.ui_compact)
                .color(k.c.text_base),
        )
        .on_press(|_s: &mut State| close_trash_confirm());
    let confirm = pressable(k, "trash-confirm-yes".to_owned())
        .min_h(action_h)
        .px(s.spaced(if touch { 14.0 } else { 10.0 }))
        .py(s.spaced(if touch { 8.0 } else { 5.0 }))
        .center_y()
        .fill(k.c.danger.fg)
        .border(1.0, k.c.danger.fg)
        .role("button")
        .label(confirm_label.clone())
        .help(confirm_label.clone())
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .press_on_return()
        .child(
            text(confirm_label)
                .font(k.ty.ui_compact)
                .color(Color::WHITE),
        )
        .on_press(|s: &mut State| {
            close_trash_confirm();
            let _ = s.empty_trash();
        });
    let card = col()
        .key("trash-confirm")
        .w_full()
        .max_w(440.0)
        .min_w(0.0)
        .gap(s.spaced(10.0))
        .padding(s.spaced(22.0))
        .radius(k.radius.lg)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_base)
        .shadow(10.0, 32.0, k.alpha(k.c.black, 0.35))
        .role("alertdialog")
        .label(title)
        .modal(true, |_s: &mut State| close_trash_confirm())
        .child(text(title).font(k.ty.ui_medium).color(k.c.text_base))
        .child(
            text(summary)
                .key("trash-confirm-summary")
                .font(caption(k))
                .color(k.c.text_base)
                .wrap()
                .w_full(),
        )
        .child(
            text(warning)
                .key("trash-confirm-warning")
                .font(caption(k))
                .color(k.c.danger.fg)
                .wrap()
                .w_full(),
        )
        .child(
            row()
                .key("trash-confirm-actions")
                .w_full()
                .min_w(0.0)
                .gap(s.spaced(8.0))
                .justify_end()
                .child(cancel)
                .child(confirm),
        );
    let safe = s.safe_area.get();
    let bottom = s.keyboard_inset.get().max(safe[2]);
    el().key("trash-confirm-layer")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(k.c.scrim)
        .child(
            col()
                .key("trash-confirm-safe")
                .w_full()
                .h_full()
                .min_h(0.0)
                .pl(safe[3])
                .pr(safe[1])
                .pt(safe[0])
                .pb(bottom)
                .center()
                .child(card),
        )
}

/// Shared chrome for the autosave, diagnostics and trash blocks.
fn help_card(s: &State, k: &Kit, key: &str, title: &str) -> El {
    page_card(s, k).key(key.to_owned()).child(
        text(title.to_owned())
            .font(TextStyle::new(12.0, 650.0).tracking(0.4).lh(16.0))
            .color(k.c.text_muted),
    )
}

/// Human byte size for the trash readout. The cap is 100 MB, so one decimal
/// is enough to make growth visible without a wall of digits.
fn trash_bytes(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * KIB;
    if bytes >= MIB {
        format!("{:.1} MB", bytes as f64 / MIB as f64)
    } else if bytes >= KIB {
        format!("{:.1} KB", bytes as f64 / KIB as f64)
    } else {
        format!("{bytes} B")
    }
}

fn help_row(
    s: &State,
    k: &Kit,
    section: usize,
    row_index: usize,
    keys: &str,
    action: &str,
    layout: &HelpLayout,
) -> El {
    let keys_el = shortcut_keys(
        k,
        section,
        row_index,
        keys,
        if layout.stacked {
            None
        } else {
            Some(layout.key_width)
        },
    );
    let action_el = text(action.to_owned())
        .key(format!("help-action-{section}-{row_index}"))
        .font(k.ty.ui_compact.lh(scaled_line(k, 18.0)))
        .color(k.c.text_base)
        .wrap()
        .min_w(0.0);
    if layout.stacked {
        col()
            .w_full()
            .min_w(0.0)
            .gap(s.spaced(4.0))
            .py(s.spaced(6.0))
            .child(keys_el)
            .child(action_el.w_full())
    } else {
        row()
            .w_full()
            .min_w(0.0)
            .min_h(32.0)
            .gap(s.spaced(12.0))
            .py(s.spaced(4.0))
            .center_y()
            .child(keys_el)
            .child(action_el.grow(1.0))
    }
}

fn shortcut_keys(k: &Kit, section: usize, row_index: usize, raw: &str, width: Option<f32>) -> El {
    let label = shortcut_label(raw);
    let mut keys = row()
        .gap(spaced_frame(6.0))
        .center_y()
        .flex_wrap()
        .min_w(0.0);
    keys = match width {
        Some(width) => keys.w(width),
        None => keys.w_full(),
    };
    let mut nth = 0;
    for (chord_index, chord) in label.chords.iter().enumerate() {
        if chord_index > 0 {
            keys = keys.child(text("/").font(caption(k)).color(k.c.text_faint));
        }
        let mut group = row().gap(spaced_frame(3.0)).center_y();
        for key in chord {
            group = group.child(keycap(
                k,
                &format!("help-key-{section}-{row_index}-{nth}"),
                key,
            ));
            nth += 1;
        }
        keys = keys.child(group);
    }
    if let Some(note) = label.note {
        keys = keys.child(
            text(format!("({note})"))
                .key(format!("help-note-{section}-{row_index}"))
                .font(caption(k))
                .color(k.c.text_muted),
        );
    }
    keys
}

fn keycap(k: &Kit, key: &str, label: &str) -> El {
    row()
        .key(key.to_owned())
        .h(22.0)
        .min_w(22.0)
        .px(spaced_frame(6.0))
        .center()
        .radius(5.0)
        .fill(k.c.layer_03)
        .border(1.0, k.c.border_strong)
        .shadow(
            1.0,
            0.0,
            k.alpha(k.c.black, if k.dark { 0.45 } else { 0.16 }),
        )
        .child(
            text(keycap_text(label))
                .key(format!("{key}-label"))
                .font(TextStyle::new(12.0, 560.0).mono().lh(14.0))
                .color(k.c.text_base),
        )
}

/// A large vault is still being read: show bounded progress and the one action
/// that matters (Cancel, also on Escape). The invisible 1×1 text field is the
/// Escape owner: a focused field sees keys before the window shortcut table,
/// and the loading screen has no editor to hand focus to.
fn loading_page(s: &State, k: &Kit) -> El {
    let (done, total) = s.load_progress().unwrap_or((0, 0));
    let fraction = if total == 0 {
        0.0
    } else {
        (done as f32 / total as f32).clamp(0.0, 1.0)
    };
    let mut bar = row()
        .key("scan-progress-bar")
        .w_full()
        .max_w(420.0)
        .h(6.0)
        .radius(3.0)
        .clip_rounded(3.0)
        .fill(k.alpha(k.c.text_faint, 0.18));
    if fraction > 0.0 {
        bar = bar.child(el().h(6.0).grow(fraction).radius(3.0).fill(k.c.text_accent));
    }
    if fraction < 1.0 {
        bar = bar.child(el().h(6.0).grow(1.0 - fraction));
    }
    col()
        .key("scan-loading")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .items_center()
        .gap(s.spaced(12.0))
        .child(
            text(t(TextKey::StartupScanning))
                .font(k.ty.ui_medium)
                .color(k.c.text_base),
        )
        .child(bar)
        .child(
            text(scan_progress(done, total))
                .key("scan-progress-label")
                .font(caption(k))
                .color(k.c.text_muted),
        )
        .child(status_button(
            k,
            t(TextKey::Cancel),
            "scan-cancel",
            State::cancel_scan,
        ))
        .child(
            text_input(&s.scan_field, k.ty.ui_compact)
                .key("scan-escape")
                .a11y_hidden()
                .single_line()
                .size(1.0, 1.0)
                .opacity(0.01)
                .on_edit(|s: &mut State| &mut s.scan_field)
                .on_input_key(|s: &mut State, e: &KeyEvent, _: &mut Tx| {
                    if e.key == Key::Escape && s.loading() {
                        s.cancel_scan();
                        true
                    } else {
                        false
                    }
                }),
        )
}

/// The whole vault could not be scanned: show the OS error and Retry instead
/// of an empty editor (which would read as "your notes are gone").
fn vault_error_page(s: &State, k: &Kit) -> El {
    let message = s.startup_error.clone().unwrap_or_default();
    let cancelled = message.starts_with("Scan cancelled");
    let title = if cancelled {
        t(TextKey::StartupScanCancelled)
    } else {
        t(TextKey::StartupCouldNotOpen)
    };
    let hint = if cancelled {
        t(TextKey::StartupRetryHint)
    } else {
        t(TextKey::StartupPickFolderHint)
    };
    col()
        .key("vault-error")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(s.spaced(40.0))
        .center()
        .items_center()
        .gap(s.spaced(9.0))
        .child(text(title).font(k.ty.ui_medium).color(k.c.danger.fg))
        .child(
            text(message)
                .font(caption(k))
                .max_w(560.0)
                .color(k.c.text_muted),
        )
        .child(
            text(hint)
                .font(caption(k))
                .max_w(560.0)
                .color(k.c.text_faint),
        )
        .child(status_button(
            k,
            t(TextKey::StatusRetry),
            "vault-retry",
            State::retry_startup,
        ))
}

/// NAV-02: vault-hygiene dashboard listing unresolved wikilink targets.
///
/// Clicking a target creates the note (folder-aware, like a reader click);
/// clicking a referrer opens that note. The list comes from the cache built by
/// `Vault::reindex`, so opening this surface never scans notes.
fn broken_links_panel(s: &State, k: &Kit) -> El {
    let broken = s.vault.broken_links();
    // M2 A11Y-01: Up/Down rove the dashboard as one list, and Enter opens the
    // focused target or referrer.
    let mut list = col()
        .key("broken-list")
        .w_full()
        .gap(s.spaced(4.0))
        .px(page_gutter(s))
        .pb(page_bottom_pad(s))
        .focus_group()
        .role("list");
    if broken.is_empty() {
        list = list.child(
            text(t(TextKey::BrokenAllResolve))
                .key("broken-empty")
                .font(k.ty.ui_compact)
                .color(k.c.success.fg)
                .padding(s.spaced(8.0)),
        );
    }
    for entry in broken {
        let slug = folder_slug(&entry.target);
        let target = entry.target.clone();
        let count = entry.referrers.len();
        list = list.child(
            row()
                .key(format!("broken-target-{slug}"))
                .w_full()
                .h(38.0)
                .px(s.spaced(10.0))
                .gap(s.spaced(8.0))
                .radius(7.0)
                .center_y()
                .hover(k.c.hover)
                .cursor(Cursor::Pointer)
                .focusable(true)
                .focus_ring(2.0, 1.0, k.c.warning.fg)
                .on_press(move |s: &mut State| s.open_broken_target(&target))
                .child(icon(&ic::LINK, 13.0).color(k.c.warning.fg))
                .child(
                    text(entry.target.clone())
                        .font(k.ty.ui_compact)
                        .color(k.c.text_base)
                        .grow(1.0)
                        .truncate(),
                )
                .child(
                    text(referrers(count))
                        .font(caption(k))
                        .color(k.c.text_faint),
                ),
        );
        for &id in &entry.referrers {
            let label = s.vault.display_label(id);
            let rel = s.vault.notes[id].rel.clone();
            list = list.child(
                row()
                    .key(format!("broken-ref-{slug}-{id}"))
                    .w_full()
                    .h(30.0)
                    .pl(s.spaced(40.0))
                    .pr(s.spaced(10.0))
                    .gap(s.spaced(7.0))
                    .radius(6.0)
                    .center_y()
                    .hover(k.c.hover)
                    .cursor(Cursor::Pointer)
                    .focusable(true)
                    .focus_ring(2.0, 1.0, k.c.warning.fg)
                    .on_press(move |s: &mut State| s.open_broken_referrer(id))
                    .child(text("↳").font(caption(k)).color(k.c.text_faint))
                    .child(
                        text(label)
                            .font(caption(k))
                            .color(k.c.text_muted)
                            .truncate(),
                    )
                    .child(text(rel).font(caption(k)).color(k.c.text_faint).truncate()),
            );
        }
    }
    col()
        .key("broken-panel")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(
            row()
                .h(58.0)
                .px(page_gutter(s))
                .gap(s.spaced(10.0))
                .center_y()
                .child(
                    text(t(TextKey::BrokenTitle))
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base),
                )
                .child(
                    text(targets(broken.len()))
                        .font(caption(k))
                        .color(k.c.text_faint),
                )
                .child(spacer())
                .child(if s.touch_chrome() {
                    close_button_compact(k, "broken-close", |s: &mut State| {
                        s.close_broken_links();
                    })
                } else {
                    close_button(k, "broken-close", |s: &mut State| {
                        s.close_broken_links();
                    })
                }),
        )
        .child(divider_h(k))
        .child(
            col()
                .key("broken-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list),
        )
}

/// A banner above a still-usable vault when the last scan partly failed.
fn startup_banner(s: &State, k: &Kit) -> El {
    let message = s.startup_error.clone().unwrap_or_default();
    row()
        .key("startup-banner")
        .w_full()
        .px(s.spaced(20.0))
        .py(s.spaced(7.0))
        .gap(s.spaced(8.0))
        .center_y()
        .fill(k.alpha(k.c.danger.fg, 0.08))
        .child(el().size(6.0, 6.0).radius(3.0).fill(k.c.danger.fg))
        .child(
            text(message)
                .font(caption(k))
                .color(k.c.danger.fg)
                .grow(1.0)
                .truncate(),
        )
        .child(status_button(
            k,
            t(TextKey::StatusRetry),
            "vault-retry",
            State::retry_startup,
        ))
}

/// SAF-05: dirty buffers found in the state directory at startup. Every row
/// restores one buffer; Restore all applies them in order (saving each before
/// the next), and Dismiss discards every listed copy after an explicit click.
fn recovery_banner(s: &State, k: &Kit) -> El {
    let count = s.recovered.len();
    let boards = s
        .recovered
        .iter()
        .filter(|e| crate::board_safety::is_board_rel(&e.rel))
        .count();
    let mut banner = row()
        .key("recovery-banner")
        .w_full()
        .px(s.spaced(20.0))
        .py(s.spaced(7.0))
        .gap(s.spaced(8.0))
        .center_y()
        .fill(k.alpha(k.c.warning.fg, 0.10))
        .child(el().size(6.0, 6.0).radius(3.0).fill(k.c.warning.fg))
        .child(
            text(recovered_for(&recovered_copies(count - boards, boards)))
                .font(caption(k))
                .color(k.c.warning.fg)
                .truncate(),
        );
    for (index, entry) in s.recovered.iter().take(3).enumerate() {
        let rel = entry.rel.clone();
        let slot = entry.slot;
        // One copy keeps the file name, so a single row lays out as before.
        // Two copies of one note say which buffer each row restores.
        let both = s.recovered.iter().filter(|other| other.rel == rel).count() > 1;
        let mut row_el = row()
            .gap(s.spaced(4.0))
            .center_y()
            // The path gives up its 190 pt budget first, so the slot suffix
            // below stays whole and two rows for one note stay distinct.
            .child(
                text(rel.clone())
                    .key(format!("recovery-label-{index}"))
                    .font(caption(k))
                    .color(k.c.text_muted)
                    .max_w(190.0)
                    .truncate()
                    .help_when_truncated(rel.clone()),
            );
        if both {
            let suffix = match slot {
                crate::recovery::RecoverySlot::Kanban => t(TextKey::RecoveryKanbanEdits),
                crate::recovery::RecoverySlot::Editor => t(TextKey::RecoveryWriteEdits),
            };
            row_el = row_el.child(
                text(suffix)
                    .key(format!("recovery-slot-{index}"))
                    .font(caption(k))
                    .color(k.c.text_muted),
            );
        }
        banner = banner.child(
            row_el.child(
                pressable(k, format!("recovery-restore-{index}"))
                    .px(s.spaced(6.0))
                    .py(s.spaced(3.0))
                    .child(
                        text(t(TextKey::RecoveryRestore))
                            .font(caption(k))
                            .color(k.c.text_base),
                    )
                    .on_press(move |s: &mut State| {
                        s.restore_recovery_slot(&rel, slot);
                    }),
            ),
        );
    }
    if count > 3 {
        banner = banner.child(
            text(more_edits(count - 3))
                .font(caption(k))
                .color(k.c.text_faint),
        );
    }
    banner
        .child(spacer())
        .child(status_button(
            k,
            t(TextKey::RecoveryRestoreAll),
            "recovery-restore-all",
            State::restore_all_recovery,
        ))
        .child(status_button(
            k,
            t(TextKey::RecoveryDismiss),
            "recovery-dismiss",
            State::dismiss_recovery,
        ))
}

/// #234/#254: one passive row announcing a newer stable release.
///
/// A tarball or AppImage install gets an explicit **Update** action before
/// Release notes; `.deb`, AUR and unknown installs keep their manual hint and
/// no action. While an update runs, the hint becomes the current phase and the
/// actions are hidden. The row takes no focus and never blocks the page;
/// Release notes opens the browser and Dismiss remembers the version.
/// native: release check and self-update.
#[cfg(feature = "native")]
fn update_banner(s: &State, k: &Kit) -> El {
    let Some(update) = s.update_available() else {
        return el();
    };
    let running = s.self_update_running();
    let hint = if running {
        t(update_phase_text(
            s.self_update_phase()
                .unwrap_or(crate::self_update::Phase::Downloading),
        ))
    } else {
        t(update_hint(update.method))
    };
    let mut banner = row()
        .key("update-banner")
        .w_full()
        .px(s.spaced(20.0))
        .py(s.spaced(7.0))
        .gap(s.spaced(8.0))
        .center_y()
        .fill(k.alpha(k.c.success.fg, 0.08))
        .label(t(TextKey::UpdateAvailableTitle))
        .child(el().size(6.0, 6.0).radius(3.0).fill(k.c.success.fg))
        .child(
            text(update_available(&update.version))
                .font(caption(k))
                .color(k.c.success.fg)
                .truncate(),
        )
        .child(
            text(hint)
                .font(caption(k))
                .color(k.c.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
        .child(spacer());
    if !running {
        if s.self_update_supported() {
            banner = banner.child(
                pressable(k, "update-now".to_owned())
                    .px(s.spaced(6.0))
                    .py(s.spaced(3.0))
                    .child(
                        text(t(TextKey::UpdateNow))
                            .font(caption(k))
                            .color(k.c.text_base),
                    )
                    .on_press(|s: &mut State| s.start_self_update()),
            );
        }
        banner = banner
            .child(
                pressable(k, "update-release-notes".to_owned())
                    .px(s.spaced(6.0))
                    .py(s.spaced(3.0))
                    .child(
                        text(t(TextKey::UpdateReleaseNotes))
                            .font(caption(k))
                            .color(k.c.text_base),
                    )
                    .on_press(|s: &mut State| s.open_update_page()),
            )
            .child(
                pressable(k, "update-dismiss".to_owned())
                    .px(s.spaced(6.0))
                    .py(s.spaced(3.0))
                    .child(
                        text(t(TextKey::UpdateDismiss))
                            .font(caption(k))
                            .color(k.c.text_base),
                    )
                    .on_press(|s: &mut State| s.dismiss_update()),
            );
    }
    banner
}

/// The catalog line for the phase a running self-update is in.
/// native: self-update.
#[cfg(feature = "native")]
fn update_phase_text(phase: crate::self_update::Phase) -> TextKey {
    match phase {
        crate::self_update::Phase::Downloading => TextKey::UpdateDownloading,
        crate::self_update::Phase::Verifying => TextKey::UpdateVerifying,
        crate::self_update::Phase::Extracting => TextKey::UpdateExtracting,
        crate::self_update::Phase::Installing => TextKey::UpdateInstalling,
    }
}

/// The install-method hint shown beside the release banner: how to upgrade
/// this copy by hand, never an automatic download.
/// native: release check.
#[cfg(feature = "native")]
fn update_hint(method: crate::InstallMethod) -> TextKey {
    match method {
        crate::InstallMethod::AppImage => TextKey::UpdateHintAppImage,
        crate::InstallMethod::Aur => TextKey::UpdateHintAur,
        crate::InstallMethod::Deb => TextKey::UpdateHintDeb,
        crate::InstallMethod::Tarball => TextKey::UpdateHintTarball,
        crate::InstallMethod::Unknown => TextKey::UpdateHintUnknown,
    }
}

/// The persistent active-vault control: `"Vault: <name>"`, a named button
/// that opens Settings › Vaults. Desktop places it in the topbar subtitle line
/// and the phone gives it its own full-width strip below the topbar.
fn active_vault(s: &State, k: &Kit) -> El {
    let name = s.active_vault_name();
    let label = active_vault_label(&name);
    let mut button = pressable(k, "active-vault".to_owned())
        .w_full()
        .min_w(0.0)
        .role("button")
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .press_on_return()
        .label(label.clone())
        .help(label.clone())
        .on_press(|s: &mut State| s.open_settings_vaults())
        .child(
            text(label)
                .key("active-vault-name")
                .font(caption(k))
                .color(k.c.text_muted)
                .min_w(0.0)
                .grow(1.0)
                .truncate(),
        );
    if s.touch_chrome() && !s.compact() {
        button = button.min_h(48.0).center_y();
    }
    button
}

/// Phone-only strip directly under the topbar: a full-width, touch-sized
/// entry to Settings › Vaults that grows with the OS text scale.
fn active_vault_strip(s: &State, k: &Kit) -> El {
    active_vault(s, k)
        .min_h(48.0)
        .px(s.spaced(12.0))
        .py(s.spaced(12.0))
        .center_y()
}

fn topbar(s: &State, k: &Kit) -> El {
    // Kanban slice 3 (s2 review N4): on the Kanban page the title is the
    // kanban shown, which may not be the selected note.
    let note = match (s.mode, &s.kanban) {
        (Mode::Kanban, Some(shown)) => s.note_id(&shown.rel),
        _ => s.selected,
    };
    let (title, path) = match note.and_then(|id| s.vault.notes.get(id)) {
        Some(note) => (note.title.clone(), note.rel.clone()),
        None => (t(TextKey::TopbarNoNoteSelected).to_owned(), String::new()),
    };
    // A kanban note opened as a note offers its board.
    let open_as_kanban = s.mode.is_note_mode()
        && s.selected
            .and_then(|id| s.vault.notes.get(id))
            .is_some_and(|note| note.is_kanban() && !note.is_locked());
    let dirty = s.dirty();
    let compact = s.compact();
    let touch = s.touch_chrome();
    let title_col = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(s.spaced(2.0))
        .child(
            row()
                .gap(s.spaced(8.0))
                .center_y()
                .child(
                    text(title)
                        .key("topbar-title")
                        .font(k.ty.ui_medium.lh(k.ty.ui_medium.line_height))
                        .color(k.c.text_base)
                        .truncate(),
                )
                .child(if dirty {
                    el().size(6.0, 6.0).radius(3.0).fill(k.c.warning.fg)
                } else {
                    el()
                }),
        )
        .child(if compact {
            text(path).font(caption(k)).color(k.c.text_faint).truncate()
        } else {
            active_vault(s, k)
        });
    if touch && !compact {
        // Tablets keep the desktop shell but not its 26 pt controls. Give
        // the 48 pt entries two rows so the title, palette, history and
        // five-button mode switch all stay inside the tablet viewport.
        let mut head = row()
            .w_full()
            .min_w(0.0)
            .gap(s.spaced(8.0))
            .center_y()
            .child(sidebar_toggle(s, k));
        if s.mode.is_note_mode() {
            head = head.child(focus_toggle(s, k));
        }
        head = head
            .child(history_button(
                k,
                "history-back",
                "‹",
                s.can_back(),
                State::back,
                true,
            ))
            .child(history_button(
                k,
                "history-forward",
                "›",
                s.can_forward(),
                State::forward,
                true,
            ))
            .child(title_col)
            .child(compact_icon_button(
                k,
                "phone-palette",
                t(TextKey::PaletteTitle),
                &ic::MAGNIFYING_GLASS,
                |s: &mut State| s.open_palette_from_chrome(),
            ));
        let mut modes = row()
            .w_full()
            .min_w(0.0)
            .gap(s.spaced(8.0))
            .center_y()
            .justify_end();
        if open_as_kanban {
            modes = modes.child(open_as_kanban_button(s, k));
        }
        modes = modes.child(mode_switch(s, k));
        return col()
            .key("topbar")
            .w_full()
            .min_h(58.0)
            .px(s.spaced(12.0))
            .py(s.spaced(6.0))
            .gap(s.spaced(6.0))
            .child(head)
            .child(modes);
    }
    let mut bar = row()
        .key("topbar")
        // 58 pt at 100%; the column grows instead of clipping the title and
        // path when the OS text scale makes them taller than the bar.
        .min_h(58.0)
        .px(s.spaced(if compact { 12.0 } else { 20.0 }))
        .gap(s.spaced(if compact { 8.0 } else { 12.0 }))
        .center_y();
    if !compact {
        bar = bar.child(sidebar_toggle(s, k));
    }
    // #186: Focus is the note page's own mode, so the button is offered only
    // where it can act. Leaving it out of the tree (rather than mounting an
    // empty slot) keeps the row's 12 pt gap from opening a hole on Graph,
    // Board and Kanban.
    if s.mode.is_note_mode() && !compact {
        bar = bar.child(focus_toggle(s, k));
    }
    if compact {
        // Title first (it grows), actions on the right: the desktop put these
        // behind chords and a sidebar, but a phone needs thumb-sized entries.
        bar = bar
            .child(title_col)
            // Notes moved off the six-destination bottom bar (a German or
            // French label overflowed it) and into the top bar.
            .child(compact_icon_button(
                k,
                "phone-notes",
                t(TextKey::PaletteSectionNotes),
                &rune_kit::shell::SIDEBAR,
                |s: &mut State| s.toggle_phone_drawer(),
            ));
        if s.mode.is_note_mode()
            && let Some(id) = note
        {
            let links = note_links(
                s.vault.notes[id].links.len(),
                s.vault.notes[id].backlinks.len(),
            );
            let label = format!("{} · {links}", t(TextKey::PreviewLinks));
            bar = bar.child(compact_icon_button(
                k,
                "phone-links",
                &label,
                &ic::LINK,
                |s: &mut State| s.toggle_links_sheet(),
            ));
        }
        bar = bar.child(compact_icon_button(
            k,
            "phone-palette",
            t(TextKey::PaletteTitle),
            &ic::MAGNIFYING_GLASS,
            |s: &mut State| s.open_palette_from_chrome(),
        ));
        if s.mode.is_note_mode() {
            bar = bar.child(compact_icon_button(
                k,
                "phone-focus",
                t(TextKey::FocusEnter),
                &FOCUS_EXPAND,
                |s: &mut State| s.toggle_focus_mode(),
            ));
        }
        return bar.child(compact_icon_button(
            k,
            "phone-settings",
            t(TextKey::SettingsTitle),
            &ic::SETTINGS_GEAR,
            |s: &mut State| s.open_settings(),
        ));
    }
    bar.child(history_button(
        k,
        "history-back",
        "‹",
        s.can_back(),
        State::back,
        false,
    ))
    .child(history_button(
        k,
        "history-forward",
        "›",
        s.can_forward(),
        State::forward,
        false,
    ))
    .child(title_col)
    .child(if open_as_kanban {
        open_as_kanban_button(s, k)
    } else {
        el()
    })
    .child(mode_switch(s, k))
}

/// A kanban note's "Open as kanban" action.
///
/// The labelled chip is 134 pt and, with the five labelled mode buttons, pushes
/// the title bar past the window below 1100 pt (its right edge measured 695.6
/// at 601 and 942.8 at 900; the pseudo locale reached 1014.7 at 1000). Below
/// that it keeps the header-button look and the accessible name but drops the
/// words, the same trade `mode_switch` makes.
fn open_as_kanban_button(s: &State, k: &Kit) -> El {
    let label = t(TextKey::TopbarOpenAsKanban);
    let touch = s.touch_chrome();
    if s.window_width.get() < 1100.0 {
        chrome_icon_button(k, "open-as-kanban", k.c.border_muted, touch)
            .size(
                if touch { 48.0 } else { 28.0 },
                if touch { 48.0 } else { 28.0 },
            )
            .label(label)
            .help(label)
            .focusable(true)
            .focus_ring(2.0, 1.0, k.c.text_accent)
            .on_key(|s: &mut State, e: &KeyEvent, _: &mut Tx| {
                if e.key == Key::Enter {
                    s.set_mode(Mode::Kanban);
                    true
                } else {
                    false
                }
            })
            .on_press(|s: &mut State| s.set_mode(Mode::Kanban))
            .child(icon(&ic::CHECKLIST, 12.0).color(k.c.text_accent))
    } else {
        crate::kanban_view::header_button(
            k,
            "open-as-kanban",
            &ic::CHECKLIST,
            label,
            |s: &mut State| s.set_mode(Mode::Kanban),
            touch,
        )
    }
}

/// #186: the Focus glyph, flattened for Rune's rasteriser.
///
/// `ic::OUTLINE_EXPAND` is the theme's only 24-unit icon and wraps its path in
/// `<g transform="scale(1.2)" stroke-width="1.25">`. Rune's icon painter reads
/// only `path`/`rect`/`circle`/`ellipse`/`line` and splits the body on `>`, so
/// the group is dropped: the raw 4.583…15.416 coordinates centre the ink at
/// 10/24 instead of 12/24 (1.17 pt up-left at 14 pt), and the stroke draws at
/// 1.25 units instead of the 1.5 the group's scale gives it. This is the same
/// mark with that scale baked into the coordinates, in a 16-unit box, and a
/// 1-unit stroke written on the path — the same weight as `SIDEBAR` beside it.
/// The ink then centres on the box, which [`chrome_icon_button`] draws the
/// target around.
static FOCUS_EXPAND: Icon = Icon {
    name: "focus-expand",
    view: 16.0,
    body: r#"<path d="M3.6667 8.3333V12.3333H7.6667M8.3333 3.6667H12.3333V7.6667" stroke="currentColor" stroke-width="1" stroke-linecap="square"/>"#,
};

/// The title bar's 26 pt bordered icon chip: target, border and centring are
/// defined once so every glyph in the row is framed and placed the same way.
fn chrome_icon_button(k: &Kit, key: &'static str, border: Color, touch: bool) -> El {
    let target = if touch { 48.0 } else { 26.0 };
    pressable(k, key.to_owned())
        .size(target, target)
        .center()
        .border(1.0, border)
        .role("button")
}

/// Slice 8: show or hide the notes sidebar (also Cmd/Ctrl+\\).
fn sidebar_toggle(s: &State, k: &Kit) -> El {
    chrome_icon_button(k, "sidebar-toggle", k.c.border_muted, s.touch_chrome())
        .label(if s.sidebar_shown() {
            t(TextKey::TopbarHideSidebar)
        } else {
            t(TextKey::TopbarShowSidebar)
        })
        .on_press_tx(|s: &mut State, tx: &mut Tx| {
            s.toggle_sidebar();
            tx.instant();
        })
        .child(
            icon(&rune_kit::shell::SIDEBAR, 14.0).color(if s.sidebar_shown() {
                k.c.text_muted
            } else {
                k.c.text_accent
            }),
        )
}

/// Styling and labelling for [`focus_icon_chip`].
struct FocusIconChip<'a> {
    key: &'static str,
    label: &'a str,
    help: &'a str,
    glyph: &'static rune::Icon,
    border: Color,
    color: Color,
    touch: bool,
}

/// The shared glyph frame for the Focus-mode chips (enter/leave, and the
/// touch palette entry): a named, role=button bordered icon target.
fn focus_icon_chip(k: &Kit, chip: FocusIconChip<'_>) -> El {
    chrome_icon_button(k, chip.key, chip.border, chip.touch)
        .label(chip.label)
        .help(chip.help)
        .child(icon(chip.glyph, 14.0).color(chip.color))
}

/// #112: enter or leave Focus mode (also ⇧⌘F, and the palette's action).
/// It sits beside the sidebar toggle, the other piece of chrome a writer
/// hides; in Focus the title bar is gone, so [`focus_chrome`] is the way back.
fn focus_toggle(s: &State, k: &Kit) -> El {
    let active = s.focus_active();
    let chips = if active {
        (t(TextKey::FocusExit), k.c.text_accent)
    } else {
        (t(TextKey::FocusEnter), k.c.text_muted)
    };
    focus_icon_chip(
        k,
        FocusIconChip {
            key: "focus-toggle",
            label: chips.0,
            help: &focus_help(crate::focus::FOCUS_CHORD),
            glyph: &FOCUS_EXPAND,
            border: k.c.border_muted,
            color: chips.1,
            touch: s.touch_chrome(),
        },
    )
    .on_press_tx(|s: &mut State, tx: &mut Tx| {
        s.toggle_focus_mode();
        if s.reduced_motion() {
            tx.instant();
        }
    })
}

/// #112/#518: the controls Focus keeps. A faint exit chip is pinned to the
/// page's top right; on touch a matching 48 pt palette chip sits beside it
/// because the hidden topbar was the only touch route to the palette. Both
/// enter on Rune's fade, which reduced motion makes instant along with every
/// other chrome change.
fn focus_chrome(s: &State, k: &Kit) -> El {
    let touch = s.touch_chrome();
    let exit = focus_exit_chip(k, touch);
    if !touch {
        return exit.pin(None, Some(10.0), Some(12.0), None);
    }
    row()
        .key("focus-chrome")
        .pin(None, Some(10.0), Some(12.0), None)
        .gap(s.spaced(8.0))
        .child(focus_palette_chip(k))
        .child(exit)
}

fn focus_palette_chip(k: &Kit) -> El {
    let label = t(TextKey::PaletteTitle);
    focus_icon_chip(
        k,
        FocusIconChip {
            key: "focus-palette",
            label,
            help: label,
            glyph: &ic::MAGNIFYING_GLASS,
            border: k.alpha(k.c.border_muted, 0.7),
            color: k.c.text_faint,
            touch: true,
        },
    )
    .radius(999.0)
    .fill(k.alpha(k.c.bg_base, 0.72))
    .focusable(true)
    .focus_ring(2.0, 1.0, k.c.text_accent)
    .press_on_return()
    .transition(Transition::opacity())
    .on_press(|s: &mut State| s.open_palette_from_chrome())
}

fn focus_exit_chip(k: &Kit, touch: bool) -> El {
    focus_icon_chip(
        k,
        FocusIconChip {
            key: "focus-exit",
            label: t(TextKey::FocusExit),
            help: &focus_exit_help(crate::focus::FOCUS_CHORD),
            glyph: &FOCUS_EXPAND,
            border: k.alpha(k.c.border_muted, 0.7),
            color: k.c.text_faint,
            touch,
        },
    )
    .radius(999.0)
    .fill(k.alpha(k.c.bg_base, 0.72))
    .transition(Transition::opacity())
    .on_press_tx(|s: &mut State, tx: &mut Tx| {
        s.leave_focus_mode();
        if s.reduced_motion() {
            tx.instant();
        }
    })
}

/// M2 NAV-03: a compact Back/Forward chip. Disabled chips dim but keep their
/// place, so the title bar does not reflow as history grows.
fn history_button(
    k: &Kit,
    key: &'static str,
    glyph: &'static str,
    enabled: bool,
    action: fn(&mut State) -> bool,
    touch: bool,
) -> El {
    let label = match key {
        "history-back" => t(TextKey::HelpNavBackInNoteHistory),
        "history-forward" => t(TextKey::HelpNavForwardInNoteHistory),
        _ => "",
    };
    let target = if touch { 48.0 } else { 26.0 };
    let mut button = pressable(k, key.to_owned())
        .size(target, target)
        .center()
        .border(1.0, k.c.border_muted)
        .role("button")
        .label(label)
        .help(label)
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .aria_disabled(!enabled)
        .child(
            text(glyph)
                .font(TextStyle::new(15.0, 600.0))
                .color(if enabled {
                    k.c.text_muted
                } else {
                    k.alpha(k.c.text_faint, 0.4)
                }),
        );
    if enabled {
        button = button.press_on_return().on_press(move |s: &mut State| {
            let _ = action(s);
        });
    }
    button
}

fn mode_switch(s: &State, k: &Kit) -> El {
    // Between the phone breakpoint and ~900 pt the sidebar still leaves too
    // little title-bar width for five labelled mode buttons (clipped at 600
    // and in French at 840). Keep the accessible names and drop the words.
    // At 200% OS text the labelled buttons double in width and squeeze the
    // topbar title column to almost nothing; keep the accessible words but
    // show only the icons, as the narrow layout already does.
    let icon_only = s.window_width.get() < 900.0 || k.ty.ui.size / 13.0 > 1.5;
    let touch = s.touch_chrome();
    let sizing = ModeButtonSizing { icon_only, touch };
    row()
        .key("mode-switch")
        .h(if touch { 52.0 } else { 32.0 })
        .padding(s.spaced(if touch { 2.0 } else { 3.0 }))
        .gap(s.spaced(2.0))
        .radius(8.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_muted)
        .child(mode_button(
            k,
            t(TextKey::ModeWrite),
            &ic::EDIT,
            "mode-editor",
            Mode::Editor,
            s.mode,
            sizing,
        ))
        .child(mode_button(
            k,
            t(TextKey::ModeRead),
            &ic::OUTLINE_EYE,
            "mode-preview",
            Mode::Preview,
            s.mode,
            sizing,
        ))
        .child(mode_button(
            k,
            t(TextKey::ModeGraph),
            &ic::SHARE,
            "mode-graph",
            Mode::Graph,
            s.mode,
            sizing,
        ))
        .child(mode_button(
            k,
            t(TextKey::ModeBoard),
            &ic::DOT_GRID,
            "mode-board",
            Mode::Board,
            s.mode,
            sizing,
        ))
        .child(mode_button(
            k,
            t(TextKey::ModeKanban),
            &ic::CHECKLIST,
            "mode-kanban",
            Mode::Kanban,
            s.mode,
            sizing,
        ))
}

#[derive(Clone, Copy)]
struct ModeButtonSizing {
    icon_only: bool,
    touch: bool,
}

fn mode_button(
    k: &Kit,
    label: &str,
    glyph: &'static rune::Icon,
    key: &str,
    mode: Mode,
    active: Mode,
    sizing: ModeButtonSizing,
) -> El {
    let ModeButtonSizing { icon_only, touch } = sizing;
    let on = mode == active;
    let mut button = row()
        .key(key)
        .label(label)
        .role("button")
        .h(if touch { 48.0 } else { 26.0 })
        .px(spaced_frame(if touch {
            if icon_only { 0.0 } else { 12.0 }
        } else if icon_only {
            6.0
        } else {
            9.0
        }))
        .gap(spaced_frame(6.0))
        .radius(if touch { 8.0 } else { 6.0 })
        .center_y()
        .fill(if on { k.c.layer_03 } else { Color::TRANSPARENT })
        .hover(k.c.hover)
        .press(k.c.pressed)
        .cursor(Cursor::Pointer)
        .child(icon(glyph, 13.0).color(if on { k.c.text_accent } else { k.c.icon_muted }))
        .on_press(move |s: &mut State| s.set_mode(mode));
    if touch {
        button = button.min_w(48.0);
    }
    if !icon_only {
        button = button.child(text(label).font(k.ty.small_medium).color(if on {
            k.c.text_base
        } else {
            k.c.text_muted
        }));
    }
    button
}

/// EDT-01: the in-note find bar under the title bar.
///
/// Matches are recomputed in `State::find_tick` (called from `poll`), not here:
/// `view` only borrows `State`. The count reads `index + 1 / total`; Enter and
/// Shift+Enter step and wrap, Escape closes and returns typing to the editor.
fn find_bar(s: &State, k: &Kit) -> El {
    let Some(find) = &s.find else {
        return el();
    };
    let total = find.matches.len();
    let count = if total == 0 {
        "0/0".to_owned()
    } else {
        format!("{}/{}", find.index + 1, total)
    };
    let button = if s.touch_chrome() { 48.0 } else { 24.0 };
    row()
        .key("find-bar")
        .w_full()
        .h(40.0)
        .px(s.spaced(20.0))
        .gap(s.spaced(8.0))
        .center_y()
        .fill(k.c.layer_01)
        .child(icon(&ic::MAGNIFYING_GLASS, 13.0).color(k.c.text_muted))
        .child(
            text_input(&find.field, k.ty.ui_compact)
                .key("find")
                .label(t(TextKey::PreviewFind))
                .single_line()
                .w(280.0)
                .color(k.c.text_base)
                .caret(k.c.text_accent, k.selection())
                .placeholder(t(TextKey::PreviewFind), k.c.text_faint)
                .on_edit(|s: &mut State| &mut s.find.as_mut().expect("find bar").field)
                .on_input_key(|s: &mut State, e: &KeyEvent, tx: &mut Tx| {
                    match e.key {
                        Key::Escape => {
                            s.close_find();
                            return true;
                        }
                        Key::Enter => {
                            if e.mods.shift {
                                s.find_prev();
                            } else {
                                s.find_next();
                            }
                            return true;
                        }
                        _ => {}
                    }
                    crate::shortcut(s, e, tx)
                }),
        )
        .child(
            text(count)
                .key("find-count")
                .font(caption(k))
                .color(k.c.text_muted),
        )
        .child(
            pressable(k, "find-prev".to_owned())
                .size(button, button)
                .center()
                .child(
                    text("‹")
                        .font(TextStyle::new(14.0, 600.0))
                        .color(k.c.text_muted),
                )
                .on_press(|s: &mut State| s.find_prev()),
        )
        .child(
            pressable(k, "find-next".to_owned())
                .size(button, button)
                .center()
                .child(
                    text("›")
                        .font(TextStyle::new(14.0, 600.0))
                        .color(k.c.text_muted),
                )
                .on_press(|s: &mut State| s.find_next()),
        )
        .child(spacer())
        .child(
            pressable(k, "find-close".to_owned())
                .size(button, button)
                .center()
                .child(text("✕").font(caption(k)).color(k.c.text_faint))
                .on_press(|s: &mut State| s.close_find()),
        )
}

/// Editor field key handling: completion first, then Tab indent / Shift+Tab
/// outdent, then shell shortcuts and the unclaimed Escape blur.
fn editor_input_key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    // EDT-03: the completion claims Up/Down/Enter/Tab/Escape (and, in the
    // Cmd+P picker, the typed filter) before the field.
    if s.complete_key(e) {
        return true;
    }
    // EDT-05: Tab indents instead of moving focus out of the note;
    // Shift+Tab outdents the caret's line by one level.
    if e.key == Key::Tab && !e.mods.cmd && !e.mods.ctrl && !e.mods.alt {
        if e.mods.shift {
            s.editor_shift_tab();
        } else {
            s.editor_tab();
        }
        return true;
    }
    // Let menus/prompts/graph shortcuts claim Escape first; an unclaimed
    // Escape blurs in the same event (EDT-06) so the typing gate cannot
    // leave F2/Delete disabled until the next frame.
    let handled = crate::shortcut(s, e, tx);
    if e.key == Key::Escape && !handled {
        s.blur_text();
        tx.blur();
        return true;
    }
    handled
}

fn editor(s: &State, k: &Kit) -> El {
    if s.selected.is_none() {
        return no_note(k);
    }
    let mut input = text_input(&s.editor, k.ty.body.lh(scaled_line(k, 25.0)))
        .key("editor")
        .label(t(TextKey::PreviewEditor))
        .w_full()
        .color(k.c.text_base)
        .caret(k.c.text_accent, k.selection())
        .placeholder(t(TextKey::PreviewEditorPlaceholder), k.c.text_faint)
        .on_edit(|s: &mut State| &mut s.editor)
        // #111: rich clipboard text becomes Markdown, and a URL pasted over
        // a selection becomes a link. Anything else declines, so Rune's
        // plain-text paste (already-Markdown included) is unchanged.
        .on_input_paste(|s: &mut State, content, _| s.editor_paste(content))
        // EDT-05: Enter closes `[[`, continues lists, or inserts a newline.
        .on_submit(|s: &mut State, _| s.editor_enter())
        .on_input_key(editor_input_key);
    // #112: Focus mode dims every paragraph but the caret's. Rune's
    // `text_input` has no inactive-line style, but `spans` paints byte ranges
    // over the field without touching the buffer, so each other block gets a
    // fainter ink and the active one keeps the field's own colour.
    let dim = s.focus_dim_spans(k.c.text_faint);
    if !dim.is_empty() {
        input = input.spans(dim);
    }
    // A transparent highlight over the caret's character is the keyed target
    // `Tx::scroll_center` centres (see `focus::focus_centre_tick`); it paints
    // nothing itself.
    if let Some(mark) = s.focus_caret_mark() {
        input = input.text_highlight(mark);
    }
    let pad = s.spaced(if s.compact() { 16.0 } else { 52.0 });
    let mut body = col()
        .key("editor-body")
        .w_full()
        .max_w(780.0)
        .px(pad)
        .py(s.spaced(36.0))
        .child(input);
    if let Some(complete) = &s.complete
        && !complete.items.is_empty()
    {
        let rows = complete
            .items
            .iter()
            .map(|&id| {
                (
                    format!("complete-item-{id}"),
                    s.vault.display_label(id),
                    CompletePick::Note(id),
                )
            })
            .collect();
        body = body.child(complete_list(s, k, "link-complete", rows, complete.index));
    }
    // #294: Write completes `#tag` from the vault's index with the same list
    // rows as the card editor, including the pointer-accept keys.
    if let Some(complete) = &s.tag_complete
        && !complete.items.is_empty()
    {
        let rows = complete
            .items
            .iter()
            .enumerate()
            .map(|(index, tag)| {
                (
                    format!("complete-tag-{index}"),
                    format!("#{tag}"),
                    CompletePick::Tag(tag.clone()),
                )
            })
            .collect();
        body = body.child(complete_list(s, k, "tag-complete", rows, complete.index));
    }
    col()
        .key("editor-pane")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(
            col()
                .key(crate::focus::EDITOR_SCROLL)
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .items_center()
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(body),
        )
}

/// EDT-03: one row of a completion list. Accepting a note inserts a
/// wikilink; accepting a tag (#294) inserts `#tag` into Write or the card.
#[derive(Clone, Debug)]
pub(crate) enum CompletePick {
    Note(usize),
    Tag(String),
}

/// EDT-03: the completion/picker list under the editor or the card editor.
/// The highlighted row is moved with Up/Down (and wraps); clicking a row
/// accepts it. Duplicate titles show their folder through `display_label`.
pub(crate) fn complete_list(
    s: &State,
    k: &Kit,
    key: &str,
    rows: Vec<(String, String, CompletePick)>,
    index: usize,
) -> El {
    let mut list = col()
        .key(key)
        .mt(spaced_frame(8.0))
        .w_full()
        .max_w(420.0)
        .gap(spaced_frame(1.0))
        .padding(spaced_frame(4.0))
        .radius(8.0)
        .fill(k.c.layer_02)
        .border(1.0, k.c.border_base)
        // Slice 16: the open completions are a listbox of options; the field
        // points at the highlighted one (its active descendant) and a change
        // is announced.
        .role("listbox")
        .label(t(TextKey::PreviewCompletions))
        .live_region(LiveRegion::Polite);
    for (row_index, (row_key, label, pick)) in rows.into_iter().enumerate() {
        let on = index == row_index;
        list = list.child(
            row()
                .key(row_key)
                .w_full()
                .h(if s.touch_chrome() { 48.0 } else { 28.0 })
                .px(spaced_frame(8.0))
                .radius(5.0)
                .center_y()
                .fill(if on {
                    k.alpha(k.c.text_accent, 0.12)
                } else {
                    Color::TRANSPARENT
                })
                .hover(k.c.hover)
                .cursor(Cursor::Pointer)
                .role("option")
                .label(label.clone())
                .focus_selected(on)
                .on_press(move |s: &mut State| match &pick {
                    CompletePick::Note(id) => {
                        s.complete_choose(*id);
                    }
                    CompletePick::Tag(tag) => {
                        s.tag_complete_choose(tag);
                    }
                })
                .child(
                    text(label)
                        .font(k.ty.ui_compact)
                        .color(if on { k.c.text_accent } else { k.c.text_base })
                        .truncate(),
                ),
        );
    }
    list
}

/// The Read body's rewritten Markdown source and ready pictures (#556, #561).
///
/// Frontmatter is parsed from the original note and dropped before tag and
/// image rewriting, so YAML never becomes Markdown body text and `Markdown::new`,
/// `heading_keys` and `State::goto_heading` all share one body offset space.
pub(crate) fn reader_preview_source(s: &State, id: usize) -> (String, HashMap<String, Image>) {
    let front = Frontmatter::parse(&s.editor.text);
    let body = s.editor.text.get(front.body_start()..).unwrap_or("");
    // A byte-order mark is a boundary, not part of the first word; mirror the
    // scanner in `Vault::preview_note`.
    let body = body.strip_prefix('\u{feff}').unwrap_or(body);
    let rewritten = s.vault.preview_note(body, id);
    s.prepare_preview_images(&rewritten, id)
}

fn preview(s: &State, k: &Kit) -> El {
    let Some(id) = s.selected else {
        return no_note(k);
    };
    if s.editor.text.trim().is_empty() {
        return empty_page(k, t(TextKey::PreviewEmptyNote));
    }
    let front = Frontmatter::parse(&s.editor.text);
    // #294: body tags become `tag:` links in Read; #556: frontmatter is split
    // off first, and `goto_heading` computes its keys from this same source.
    let (source, pictures) = reader_preview_source(s, id);
    // EDT-04: top-level heading blocks get stable keys so a deep link can
    // scroll one into view. Offsets are computed against the preview source
    // (link rewriting changes byte lengths), matching `Markdown::block_keys`.
    // Note ids are positional and are renumbered on a vault reload or switch.
    // Include the vault-relative path so `preview-0` from another vault or a
    // different test cannot reuse a cached tree with the wrong source.
    let rel = s.vault.notes.get(id).map_or("", |note| note.rel.as_str());
    let key = format!("preview-{id}-{rel}");
    // Palette identity in the memo version: a theme switch rebuilds the styled
    // preview. The math version moves only when a render this preview waited on
    // finished, so a completed equation replaces its source without rebuilding
    // rows that never asked the math cache.
    let body = rune::memo(
        key.clone(),
        (
            source.clone(),
            crate::omarchy::kit_id(s, k.dark),
            rune_kit::math::version(&key),
            s.image_epoch.get(),
        ),
        move || {
            rune_kit::math::collect(&key, || {
                let style = preview_style(k, k.c.text_accent);
                Markdown::new(&source)
                    .style(style)
                    .block_keys(heading_keys(&source))
                    // #517: notes are written as lines, not wrapped CommonMark:
                    // one newline draws as a line break; a blank line still
                    // separates paragraphs.
                    .hard_breaks(true)
                    .selectable(true)
                    .images({
                        let pictures = pictures.clone();
                        move |src| pictures.get(src).cloned()
                    })
                    .image_frame(|picture, _| picture.radius(8.0))
                    .missing_image(MissingImage::Hidden)
                    .on_link_tx(|s: &mut State, url: &str, tx: &mut Tx| s.open_link(url, tx))
                    .link_style(missing_link_style(k))
                    .build(k)
            })
        },
    );
    let scroller = col()
        .key("preview-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    col()
        .key("preview-pane")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(
            scroller.child(
                col()
                    .w_full()
                    .max_w(744.0)
                    .px(s.spaced(if s.compact() { 16.0 } else { 52.0 }))
                    .py(s.spaced(36.0))
                    .child(properties_block(s, &front, id, k))
                    .child(body)
                    .child(attachment_strip(s, id, k)),
            ),
        )
}

/// One read-only property row, from the original frontmatter in file order.
struct PropertyRow {
    key: String,
    /// Every original line belonging to this entry, in order. Kept so an
    /// unsupported shape can fall back to the complete original text.
    raw_lines: Vec<String>,
    value: PropertyValue,
}

/// A parsed flat value, or original YAML lines for shapes the flat parser
/// cannot represent (nested maps, flow maps, block scalars).
enum PropertyValue {
    /// An empty scalar (`owner: ""`, or `key:` with no value): a blank row.
    Empty,
    Text(String),
    List(Vec<String>),
    Raw(String),
}

/// Original frontmatter lines between the `---` delimiters, without the
/// delimiters. Mirrors `Frontmatter::parse`'s boundary rules so a thematic
/// break (`---` with no `key: value` line) stays ordinary body text.
pub(crate) fn raw_frontmatter_lines(source: &str) -> Option<Vec<&str>> {
    let start = if source.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let lines: Vec<&str> = source.get(start..)?.lines().collect();
    if lines.first()?.trim_end() != "---" {
        return None;
    }
    let close = lines[1..]
        .iter()
        .position(|line| matches!(line.trim_end(), "---" | "..."))?
        + 1;
    let inner = &lines[1..close];
    let has_key = inner.iter().any(|line| {
        let trimmed = line.trim();
        !line.starts_with(' ')
            && !line.starts_with('\t')
            && !trimmed.is_empty()
            && !trimmed.starts_with('#')
            && !trimmed.starts_with('-')
            && line.find(':').is_some_and(|colon| {
                line.as_bytes().get(colon + 1) != Some(&b':')
                    && !line[..colon].trim().is_empty()
                    && !line[..colon].trim().contains(char::is_whitespace)
            })
    });
    has_key.then(|| inner.to_vec())
}

/// Append an original continuation line to `row`, switching to raw text when
/// the flat parser cannot represent the shape. Every original line is kept, so
/// a later fallback includes list items and block-scalar content too.
fn raw_continuation(row: &mut PropertyRow, line: &str) {
    row.raw_lines.push(line.to_owned());
    let keep_list = matches!(&row.value, PropertyValue::List(_))
        && line.trim_start().starts_with('-')
        && !row.raw_lines[0].contains('[');
    if !keep_list {
        row.value = PropertyValue::Raw(row.raw_lines.join("\n"));
    }
}

/// Build the Properties rows from the original frontmatter, using
/// `Frontmatter::parse` for every flat value and falling back to the original
/// lines for anything the flat parser ignored (#561).
fn property_rows(source: &str, front: &Frontmatter) -> Vec<PropertyRow> {
    let Some(lines) = raw_frontmatter_lines(source) else {
        return Vec::new();
    };
    let mut rows: Vec<PropertyRow> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in lines {
        let trimmed = line.trim();
        let in_raw = rows
            .last()
            .is_some_and(|row| matches!(row.value, PropertyValue::Raw(_)));
        // Inside a raw block scalar, blank and `#` lines are value content;
        // standalone comments between entries stay ignored.
        if !in_raw && (trimmed.is_empty() || trimmed.starts_with('#')) {
            continue;
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        let key_colon = (!indented && !trimmed.starts_with('-'))
            .then(|| line.find(':'))
            .flatten()
            .filter(|&colon| {
                line.as_bytes().get(colon + 1) != Some(&b':')
                    && !line[..colon].trim().is_empty()
                    && !line[..colon].trim().contains(char::is_whitespace)
            });
        let Some(colon) = key_colon else {
            if let Some(last) = rows.last_mut() {
                raw_continuation(last, line);
            }
            continue;
        };
        let key = line[..colon].trim().to_owned();
        let raw_value = line[colon + 1..].trim();
        // Flow maps, block scalars, anchors and tags are not flat values:
        // show their original text instead of a misleading partial parse.
        let unsupported = raw_value.starts_with(['{', '|', '>', '&', '*', '!', '@']);
        let value = if unsupported || !seen.insert(key.clone()) {
            PropertyValue::Raw(line.to_owned())
        } else {
            match front.get(&key) {
                Some(FrontmatterValue::List(items)) => PropertyValue::List(items.clone()),
                Some(FrontmatterValue::Text(text)) if text.is_empty() => PropertyValue::Empty,
                Some(FrontmatterValue::Text(text)) => PropertyValue::Text(text.clone()),
                None => PropertyValue::Raw(line.to_owned()),
            }
        };
        rows.push(PropertyRow {
            raw_lines: vec![line.to_owned()],
            key,
            value,
        });
    }
    rows
}

/// Split a `tags`/`tag` scalar or list item into tag names (without `#`).
fn split_tag_values(value: &str) -> Vec<String> {
    value
        .trim()
        .trim_start_matches('#')
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|item| !item.is_empty())
        .map(|item| item.trim_start_matches('#').to_owned())
        .collect()
}

/// Resolve an inline `[[target|alias#heading]]` from a property value using
/// the same `note:` / `missing:` destinations as `Vault::preview`.
fn property_link_dest(s: &State, current: usize, inner: &str) -> (String, String) {
    let (left, alias) = match inner.split_once('|') {
        Some((left, alias)) => (left, Some(alias.trim()).filter(|a| !a.is_empty())),
        None => (inner, None),
    };
    let (target, heading) = match left.split_once('#') {
        Some((target, heading)) => (
            target.trim(),
            Some(heading.trim()).filter(|h| !h.is_empty()),
        ),
        None => (left.trim(), None),
    };
    let target = target
        .strip_suffix(".md")
        .or_else(|| target.strip_suffix(".MD"))
        .unwrap_or(target);
    let resolved = if target.is_empty() {
        Some(current)
    } else {
        s.vault.resolve(target)
    };
    let dest = match resolved {
        Some(id) => match heading {
            Some(heading) => format!("note:{}#{heading}", s.vault.notes[id].stem()),
            None => format!("note:{}", s.vault.notes[id].stem()),
        },
        None => format!("missing:{target}"),
    };
    let label = alias
        .map(str::to_owned)
        .or_else(|| heading.map(str::to_owned))
        .unwrap_or_else(|| target.to_owned());
    (dest, label)
}

/// A scalar property value as plain runs and clickable wikilink chips.
fn property_text_parts(s: &State, k: &Kit, id: usize, row: usize, value: &str) -> Vec<El> {
    let mut parts = Vec::new();
    let mut last = 0;
    let mut index = 0;
    while let Some(open) = value[last..].find("[[") {
        let start = last + open;
        let Some(close) = value[start + 2..].find("]]") else {
            break;
        };
        let end = start + 2 + close + 2;
        if start > last {
            parts.push(
                text(value[last..start].to_owned())
                    .key(format!("property-text-{row}-{index}"))
                    .font(k.ty.ui_compact)
                    .color(k.c.text_base)
                    .min_w(0.0)
                    .shrink()
                    .wrap_anywhere(),
            );
            index += 1;
        }
        let (dest, label) = property_link_dest(s, id, &value[start + 2..end - 2]);
        parts.push(
            rune::row()
                .key(format!("property-link-{row}-{index}"))
                .min_w(0.0)
                .shrink()
                .radius(4.0)
                .hover(k.c.hover)
                .cursor(Cursor::Pointer)
                .role("button")
                .label(label.clone())
                .focusable(true)
                .focus_ring(2.0, 1.0, k.c.text_accent)
                .press_on_return()
                .on_press_tx(move |s: &mut State, tx: &mut Tx| s.open_link(&dest, tx))
                .child(
                    text(label)
                        .font(k.ty.ui_compact)
                        .color(k.c.text_accent)
                        .min_w(0.0)
                        .shrink()
                        .wrap_anywhere(),
                ),
        );
        index += 1;
        last = end;
    }
    if last < value.len() {
        parts.push(
            text(value[last..].to_owned())
                .key(format!("property-text-{row}-{index}"))
                .font(k.ty.ui_compact)
                .color(k.c.text_base)
                .min_w(0.0)
                .shrink()
                .wrap_anywhere(),
        );
    }
    if parts.is_empty() {
        parts.push(
            text("")
                .key(format!("property-text-{row}-0"))
                .font(k.ty.ui_compact)
                .color(k.c.text_base),
        );
    }
    parts
}

/// A `tag:` chip for a properties tag entry: clicking opens the tag filter,
/// exactly like a `#tag` link in the Markdown body (#294, #561).
fn property_tag_chip(s: &State, k: &Kit, row: usize, index: usize, tag: &str) -> El {
    let dest = format!("tag:{tag}");
    let label = filter_by_tag(tag);
    rune::row()
        .key(format!("properties-tag-{row}-{index}"))
        .min_h(20.0)
        .min_w(0.0)
        .shrink()
        .px(s.spaced(7.0))
        .py(s.spaced(2.0))
        .radius(4.0)
        .center_y()
        .fill(k.alpha(k.c.text_accent, 0.10))
        .hover(k.c.hover)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(label)
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .press_on_return()
        .on_press_tx(move |s: &mut State, tx: &mut Tx| s.open_link(&dest, tx))
        .child(
            text(format!("#{tag}"))
                .font(caption(k))
                .color(k.c.text_accent)
                .min_w(0.0)
                .shrink()
                .wrap_anywhere(),
        )
}

/// Every tag name in a `tags`/`tag` value, scalar or list, in file order.
fn property_tag_values(value: &PropertyValue) -> Vec<String> {
    match value {
        PropertyValue::Text(text) => split_tag_values(text),
        PropertyValue::List(items) => items
            .iter()
            .flat_map(|item| split_tag_values(item))
            .collect(),
        PropertyValue::Empty | PropertyValue::Raw(_) => Vec::new(),
    }
}

/// One non-tag list item as a chip, with any wikilinks still clickable.
fn property_item_chip(s: &State, k: &Kit, id: usize, index: usize, n: usize, item: &str) -> El {
    let mut chip = row()
        .key(format!("property-item-{index}-{n}"))
        .min_h(20.0)
        .min_w(0.0)
        .shrink()
        .px(s.spaced(7.0))
        .py(s.spaced(2.0))
        .gap(s.spaced(4.0))
        .radius(4.0)
        .center_y()
        .fill(k.c.layer_02)
        .border(1.0, k.c.border_muted);
    for part in property_text_parts(s, k, id, index * 64 + n, item) {
        chip = chip.child(part);
    }
    chip
}

fn property_value(s: &State, k: &Kit, id: usize, index: usize, property: &PropertyRow) -> El {
    let is_tag = matches!(property.key.to_ascii_lowercase().as_str(), "tags" | "tag");
    let mut cell = row()
        .key(format!("property-value-{index}"))
        .grow(1.0)
        .min_w(0.0)
        .gap(s.spaced(6.0))
        .items_start()
        .flex_wrap();
    match &property.value {
        // An empty value is a present blank row, not a dropped key.
        PropertyValue::Empty => {}
        PropertyValue::Raw(raw) => {
            cell = cell.child(
                text(raw.to_owned())
                    .key(format!("property-raw-{index}"))
                    .font(k.ty.mono)
                    .color(k.c.text_muted)
                    .min_w(0.0)
                    .shrink()
                    .wrap_anywhere(),
            );
        }
        _ if is_tag => {
            for (n, tag) in property_tag_values(&property.value).into_iter().enumerate() {
                cell = cell.child(property_tag_chip(s, k, index, n, &tag));
            }
        }
        PropertyValue::Text(value) => {
            for part in property_text_parts(s, k, id, index, value) {
                cell = cell.child(part);
            }
        }
        PropertyValue::List(items) => {
            for (n, item) in items.iter().enumerate() {
                cell = cell.child(property_item_chip(s, k, id, index, n, item));
            }
        }
    }
    cell
}

fn property_row(s: &State, k: &Kit, id: usize, index: usize, property: &PropertyRow) -> El {
    let key_width = if s.compact() { 104.0 } else { 150.0 };
    row()
        .key(format!("property-row-{index}"))
        .w_full()
        .gap(s.spaced(10.0))
        .items_start()
        .py(s.spaced(3.0))
        .child(
            text(format!("{}:", property.key))
                .key(format!("property-key-{index}"))
                .font(k.ty.ui_compact)
                .color(k.c.text_muted)
                .w(key_width)
                .shrink()
                .wrap_anywhere(),
        )
        .child(property_value(s, k, id, index, property))
}

/// The Read Properties header's Edit button; opens the flat Properties modal.
fn properties_edit_button(s: &State, k: &Kit) -> El {
    Button::new(t(TextKey::PropertiesEditButton))
        .variant(ButtonVariant::Ghost)
        .on_press(|s: &mut State| {
            s.open_properties_edit();
        })
        .build(k)
        .key("properties-edit-button")
        .h(if s.touch_chrome() { 48.0 } else { 28.0 })
        .min_w(if s.touch_chrome() { 48.0 } else { 0.0 })
}

/// The collapsible Properties header row: disclosure toggle plus Edit button.
fn properties_header(s: &State, k: &Kit, collapsed: bool, title: &str, count: usize) -> El {
    let chevron = if collapsed { "▸" } else { "▾" };
    let toggle = row()
        .key("properties-header")
        .grow(1.0)
        .min_w(0.0)
        .gap(s.spaced(8.0))
        .center_y()
        .cursor(Cursor::Pointer)
        .hover(k.c.hover)
        .role("button")
        .expanded(!collapsed)
        .label(t(TextKey::PreviewPropertiesToggle))
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .press_on_return()
        .on_press(|s: &mut State| s.toggle_properties_collapsed())
        .child(
            text(chevron)
                .font(TextStyle::new(10.0, 600.0))
                .color(k.c.text_faint),
        )
        .child(
            text(title)
                .font(TextStyle::new(10.0, 650.0).tracking(0.9))
                .color(k.c.text_muted),
        )
        .child(
            text(count.to_string())
                .key("properties-count")
                .font(caption(k))
                .color(k.c.text_faint),
        );
    row()
        .key("properties-header-row")
        .w_full()
        .min_w(0.0)
        .gap(s.spaced(8.0))
        .center_y()
        .child(toggle)
        .child(properties_edit_button(s, k))
}

/// #561: a compact Properties section above the Markdown body, built from
/// the original parsed frontmatter. Values stay display-only here; the Edit
/// button opens the modal that splices explicit flat edits.
fn properties_block(s: &State, front: &Frontmatter, id: usize, k: &Kit) -> El {
    let visibility = s.properties_visibility();
    if visibility == PropertiesVisibility::Hidden {
        return el();
    }
    let raw_lines = match raw_frontmatter_lines(&s.editor.text) {
        Some(lines) => lines,
        None => return el(),
    };
    let rows = property_rows(&s.editor.text, front);
    if rows.is_empty() && raw_lines.is_empty() {
        return el();
    }
    let collapsed = s.properties_collapsed;
    let title = if visibility == PropertiesVisibility::RawSource {
        t(TextKey::PreviewPropertiesRawTitle)
    } else {
        t(TextKey::PreviewPropertiesTitle)
    };
    let count = if visibility == PropertiesVisibility::RawSource {
        raw_lines.len()
    } else {
        rows.len()
    };
    let header = properties_header(s, k, collapsed, title, count);
    let mut section = col()
        .key("properties")
        .w_full()
        .mt(s.spaced(20.0))
        .mb(s.spaced(24.0))
        .px(s.spaced(14.0))
        .py(s.spaced(10.0))
        .gap(s.spaced(6.0))
        .radius(8.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_muted)
        .child(header);
    if collapsed {
        return section;
    }
    if visibility == PropertiesVisibility::RawSource {
        for (index, line) in raw_lines.iter().enumerate() {
            section = section.child(
                text((*line).to_owned())
                    .key(format!("properties-raw-{index}"))
                    .font(k.ty.mono)
                    .color(k.c.text_muted)
                    .w_full()
                    .wrap_anywhere(),
            );
        }
        return section;
    }
    for (index, property) in rows.iter().enumerate() {
        section = section.child(property_row(s, k, id, index, property));
    }
    section
}

/// A wikilink to no note (`Vault::preview_with_attachments` points it at
/// `missing:`) reads dimmed, in Read and on kanban cards alike.
pub(crate) fn missing_link_style(k: &Kit) -> impl Fn(&str) -> Option<(Span, LinkPaint)> + 'static {
    let faint = k.c.text_faint;
    let rule = k.alpha(faint, 0.5);
    let hover = k.alpha(faint, 0.6);
    move |url| {
        url.strip_prefix("missing:").map(|_| {
            (
                Span::new(0, 0).color(faint).underline(rule),
                LinkPaint::new().color(faint).underline(hover),
            )
        })
    }
}

/// EDT-04: stable block keys for the preview's headings and `^id` blocks.
fn heading_keys(source: &str) -> Vec<(usize, String)> {
    let mut keys: Vec<(usize, String)> = headings(source)
        .into_iter()
        .map(|(offset, _)| (offset, format!("heading-{offset}")))
        .collect();
    for (offset, _) in block_anchors(source) {
        let key = format!("heading-{offset}");
        if keys.iter().all(|(_, existing)| existing != &key) {
            keys.push((offset, key));
        }
    }
    keys
}

/// Kanban slice 3: the sidebar's Kanbans section, between the notes and the
/// Boards. Every kanban note (cached in the index), by title; a row opens it
/// in Kanban mode. Hidden while searching notes and in a vault with none.
fn sidebar_kanbans(s: &State, k: &Kit, filtering: bool) -> El {
    // A locked note's Kanban page is closed in v1, even while it is unlocked
    // here, so it is not offered as a board row; it stays in the notes list.
    let kanbans: Vec<_> = s
        .vault
        .notes
        .iter()
        .filter(|n| n.is_kanban() && !n.is_locked())
        .collect();
    if filtering || kanbans.is_empty() {
        return el();
    }
    let shown = s
        .kanban
        .as_ref()
        .filter(|_| s.mode == Mode::Kanban)
        .map(|shown| shown.rel.as_str());
    let mut list = col()
        .key("sidebar-kanbans")
        .w_full()
        .px(s.spaced(8.0))
        .pb(s.spaced(8.0))
        .gap(s.spaced(2.0))
        .role("list")
        .child(sidebar_section_head(
            s,
            k,
            t(TextKey::SidebarKanbans),
            kanbans.len(),
        ));
    for note in kanbans {
        let id = note.id;
        let current = shown == Some(note.rel.as_str());
        let mut body = row()
            .grow(1.0)
            .min_w(0.0)
            .gap(s.spaced(6.0))
            .center_y()
            .child(
                text(&note.title)
                    .key(format!("sidebar-kanban-title-{id}"))
                    .font(k.ty.ui_compact)
                    .color(if current {
                        k.c.text_accent
                    } else {
                        k.c.text_base
                    })
                    .truncate(),
            );
        if !note.folder().is_empty() {
            body = body.child(
                text(note.folder())
                    .font(caption(k))
                    .color(k.c.text_faint)
                    .truncate(),
            );
        }
        list = list.child(
            pressable(k, format!("sidebar-kanban-{id}"))
                .h(if s.touch_chrome() { 48.0 } else { 30.0 })
                .px(s.spaced(8.0))
                .gap(s.spaced(8.0))
                .center_y()
                .role("button")
                .label(note.title.clone())
                .child(icon(&ic::CHECKLIST, 14.0).color(k.c.icon_muted))
                .child(body)
                .on_press(move |s: &mut State| s.open_kanban(id)),
        );
    }
    list
}

/// A sidebar section's caps title and count (Kanbans, Boards).
fn sidebar_section_head(s: &State, k: &Kit, title: &'static str, count: usize) -> El {
    row()
        .h(28.0)
        .px(s.spaced(8.0))
        .gap(s.spaced(8.0))
        .center_y()
        .child(
            text(title)
                .font(TextStyle::new(10.0, 650.0).tracking(0.9))
                .color(k.c.text_muted),
        )
        .child(
            text(count.to_string())
                .font(caption(k))
                .color(k.c.text_faint),
        )
}

/// Slice 7: the sidebar's Boards section, below the notes. A row opens the
/// board on Board. Hidden while searching notes and in a vault with none.
fn sidebar_boards(s: &State, k: &Kit, filtering: bool) -> El {
    if filtering || s.sidebar_boards.is_empty() {
        return el();
    }
    let mut list = col()
        .key("sidebar-boards")
        .w_full()
        .px(s.spaced(8.0))
        .pb(s.spaced(8.0))
        .gap(s.spaced(2.0))
        .role("list")
        .child(sidebar_section_head(
            s,
            k,
            t(TextKey::SidebarBoards),
            s.sidebar_boards.len(),
        ));
    let open = s.board_open.as_ref().map(|open| open.path.as_path());
    for (i, board) in s.sidebar_boards.iter().enumerate() {
        let path = board.path.clone();
        if s.renaming_board_at(&path, crate::BoardPlace::Sidebar) {
            list = list.child(crate::board_rename::rename_field(s, k));
            continue;
        }
        let menu_path = path.clone();
        let current = s.mode == Mode::Board && open == Some(board.path.as_path());
        // #188: one row builder for the page's picker and this section, so a
        // board's title, folder and detail read the same in both.
        let body = crate::board_view::board_row_body(
            s,
            k,
            &board.title,
            board.folder(),
            (Some(format!("sidebar-board-title-{i}")), None),
            current,
            false,
        );
        list = list.child(
            pressable(k, format!("sidebar-board-{i}"))
                .h(if s.touch_chrome() { 48.0 } else { 30.0 })
                .px(s.spaced(8.0))
                .gap(s.spaced(8.0))
                .center_y()
                // #188: as the Kanban rows are, a named button to a screen
                // reader rather than an anonymous row.
                .role("button")
                .label(board.title.clone())
                .child(icon(&ic::DOT_GRID, 14.0).color(k.c.icon_muted))
                .child(body)
                .on_press(move |s: &mut State| s.open_board_at(path.clone()))
                .on_secondary_press(move |s: &mut State, press, _| {
                    s.open_board_menu(
                        menu_path.clone(),
                        crate::BoardPlace::Sidebar,
                        press.x,
                        press.y,
                    );
                }),
        );
        if s.menu.as_ref().is_some_and(|m| {
            m.target == MenuTarget::Board(board.path.clone(), crate::BoardPlace::Sidebar)
        }) {
            list = list.child(context_menu(s, k));
        }
    }
    list
}

/// DES-02: attachments are real files but not notes, and Rune's Markdown has
/// no image pipeline. The reader therefore lists each embed with its size and
/// an Open button, which hands the canonical path to the platform opener
/// (`State::open_attachment`) instead of faking a preview.
fn attachment_strip(s: &State, current: usize, k: &Kit) -> El {
    let attachments = s.vault.attachments(&s.editor.text, current);
    if attachments.is_empty() {
        return el();
    }
    let mut rows = col().w_full().gap(s.spaced(4.0));
    for (index, attachment) in attachments.iter().enumerate() {
        let target = attachment.target.clone();
        let board = attachment.is_board();
        let board_path = attachment.path.clone().filter(|_| board);
        let size = attachment
            .size_label()
            .unwrap_or_else(|| t(TextKey::PreviewMissingFile).to_owned());
        let mut body = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(s.spaced(1.0))
            .child(
                text(&attachment.name)
                    .font(k.ty.ui_compact)
                    .color(k.c.text_base)
                    .truncate(),
            )
            .child(text(size).font(caption(k)).color(k.c.text_faint));
        if let Some(alias) = &attachment.alias {
            body = body.child(
                text(alias)
                    .font(caption(k))
                    .color(k.c.text_muted)
                    .truncate(),
            );
        }
        rows = rows.child(
            row()
                .key(format!("attachment-row-{index}"))
                .w_full()
                .px(s.spaced(10.0))
                .py(s.spaced(7.0))
                .gap(s.spaced(9.0))
                .radius(7.0)
                .center_y()
                .fill(k.c.layer_01)
                .border(1.0, k.c.border_muted)
                .child(
                    icon(if board { &ic::DOT_GRID } else { &ic::PHOTO }, 15.0)
                        .color(k.c.icon_muted),
                )
                .child(body)
                .child(
                    pressable(k, format!("attachment-open-{index}"))
                        .px(s.spaced(9.0))
                        .py(s.spaced(4.0))
                        .center_y()
                        .border(1.0, k.c.border_muted)
                        .child(
                            text(if board {
                                t(TextKey::PreviewOpenBoard)
                            } else {
                                t(TextKey::PreviewOpen)
                            })
                            .font(caption(k))
                            .color(k.c.text_accent),
                        )
                        .on_press(move |s: &mut State| {
                            // Slice 7: an embedded board opens on Board.
                            match &board_path {
                                Some(path) => s.open_board_at(path.clone()),
                                None => {
                                    s.open_attachment(&target);
                                }
                            }
                        }),
                ),
        );
    }
    col()
        .key("attachments")
        .w_full()
        .mt(s.spaced(28.0))
        .pt(s.spaced(18.0))
        .gap(s.spaced(9.0))
        .child(
            row()
                .w_full()
                .gap(s.spaced(8.0))
                .center_y()
                .child(
                    text(t(TextKey::PreviewAttachments))
                        .font(TextStyle::new(10.0, 650.0).tracking(0.9))
                        .color(k.c.text_muted),
                )
                .child(
                    text(attachments.len().to_string())
                        .font(caption(k))
                        .color(k.c.text_faint),
                )
                .child(spacer())
                .child(
                    text(t(TextKey::PreviewAttachmentsNote))
                        .font(caption(k))
                        .color(k.c.text_faint),
                ),
        )
        .child(divider_h(k))
        .child(rows)
}

fn no_note(k: &Kit) -> El {
    col()
        .key("empty-page")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .gap(spaced_frame(10.0))
        .child(
            text(t(TextKey::TopbarNoNoteSelected))
                .font(k.ty.ui_medium)
                .color(k.c.text_muted),
        )
        .child(
            text(t(TextKey::PreviewStartWriting))
                .font(caption(k))
                .color(k.c.text_faint),
        )
        .child(
            row()
                .key("empty-new-note")
                .h(34.0)
                .px(spaced_frame(13.0))
                .gap(spaced_frame(7.0))
                .radius(8.0)
                .center_y()
                .fill(k.c.layer_01)
                .border(1.0, k.c.border_muted)
                .hover(k.c.hover)
                .press(k.c.pressed)
                .cursor(Cursor::Pointer)
                .child(icon(&ic::PLUS, 14.0).color(k.c.text_accent))
                .child(
                    text(t(TextKey::CommonNewNote))
                        .font(k.ty.ui_compact)
                        .color(k.c.text_base),
                )
                .on_press(|s: &mut State| s.new_note()),
        )
}

fn empty_page(k: &Kit, message: &str) -> El {
    col()
        .key("empty-page")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .child(text(message).font(k.ty.ui).color(k.c.text_faint))
}

/// Visual weight of the save-state indicator. Only failures and in-flight
/// saves colour their text; a clean save stays a calm muted line with a
/// green dot, so the status bar never competes with the note.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StatusTone {
    Danger,
    Warning,
    Notice,
    Saved,
    Calm,
}

impl StatusTone {
    /// Stable suffix for the indicator's test key (`status-state-danger`).
    fn slug(self) -> &'static str {
        match self {
            StatusTone::Danger => "danger",
            StatusTone::Warning => "warning",
            StatusTone::Notice => "notice",
            StatusTone::Saved => "saved",
            StatusTone::Calm => "autosave",
        }
    }

    fn dot(self, k: &Kit) -> Color {
        match self {
            StatusTone::Danger => k.c.danger.fg,
            StatusTone::Warning => k.c.warning.fg,
            StatusTone::Notice => k.c.text_accent,
            StatusTone::Saved => k.c.success.fg,
            StatusTone::Calm => k.c.text_faint,
        }
    }
}

fn status_bar(s: &State, k: &Kit) -> El {
    if s.conflict.is_some() {
        return conflict_bar(s, k);
    }
    let (tone, label, text_color) = if let Some(error) = &s.error {
        (StatusTone::Danger, error.clone(), Some(k.c.danger.fg))
    } else if s.dirty() {
        (
            StatusTone::Warning,
            t(TextKey::StatusSaving).to_owned(),
            Some(k.c.warning.fg),
        )
    } else if let Some(notice) = &s.notice {
        // DES-02: imported attachments have no sidebar row, so the status bar
        // is where their count is reported.
        (StatusTone::Notice, notice.clone(), None)
    } else if s.last_save.is_some() {
        (StatusTone::Saved, t(TextKey::StatusSaved).to_owned(), None)
    } else {
        (
            StatusTone::Calm,
            t(TextKey::StatusAutosaveOn).to_owned(),
            None,
        )
    };
    // The dot and the words carry the same tone on failure or while saving;
    // a clean save keeps the muted text and only lights the dot.
    let indicator = row()
        .key(format!("status-state-{}", tone.slug()))
        .gap(s.spaced(7.0))
        .center_y()
        .child(
            el().key("status-dot")
                .size(6.0, 6.0)
                .radius(3.0)
                .fill(tone.dot(k)),
        )
        .child(
            text(label)
                .key("status-text")
                .font(caption(k))
                .color(text_color.unwrap_or(k.c.text_faint))
                .truncate(),
        );
    let mut bar = row()
        .key("status-bar")
        .h(36.0)
        // At 200% text the right-hand count is the last thing to fit; tighter
        // side padding keeps it inside the window on wider Windows metrics.
        .px(s.spaced(if text_scale(k) > 1.5 { 8.0 } else { 20.0 }))
        .gap(s.spaced(7.0))
        .center_y()
        .child(indicator);
    if s.error.is_some() && s.dirty() {
        bar = bar.child(status_button(
            k,
            t(TextKey::StatusRetry),
            "retry-save",
            State::retry_save,
        ));
    }
    let skipped = s.vault.skipped_count();
    if skipped > 0 {
        bar = bar.child(
            text(files_skipped(skipped))
                .key("skipped-count")
                .font(caption(k))
                .color(k.c.warning.fg),
        );
    }
    if let Some(undo) = &s.trash_undo {
        bar = bar
            .child(
                text(deleted(&undo.label))
                    .font(caption(k))
                    .color(k.c.text_muted)
                    .truncate(),
            )
            .child(status_button(
                k,
                t(TextKey::StatusUndo),
                "trash-undo",
                State::undo_trash,
            ));
    }
    if s.load_ms() >= 5.0 {
        bar = bar.child(
            text(scan_ms(s.load_ms()))
                .key("scan-ms")
                .font(caption(k))
                .color(k.c.text_faint),
        );
    }
    bar.child(spacer()).child(status_meta(s, k))
}

/// A conflict outranks the ordinary status line: while one is pending the
/// only actions are the three explicit resolutions.
fn conflict_bar(s: &State, k: &Kit) -> El {
    let Some(conflict) = &s.conflict else {
        return el();
    };
    // #134: a copy of a locked note cannot be written as plaintext, and a copy
    // sealed under the old id would not open under its new name. The bar keeps
    // Keep mine and Load theirs and shows that refusal in place of Save copy
    // instead of offering a button that can only fail.
    let locked = s
        .vault
        .notes
        .get(conflict.note_id)
        .is_some_and(|note| note.is_locked());
    let mut bar = row()
        .key("conflict-bar")
        .h(36.0)
        .px(s.spaced(20.0))
        .gap(s.spaced(7.0))
        .center_y()
        .child(
            el().key("conflict-dot")
                .size(6.0, 6.0)
                .radius(3.0)
                .fill(k.c.danger.fg),
        )
        .child(
            text(conflict.message())
                .key("conflict-text")
                .font(caption(k))
                .color(k.c.danger.fg)
                .truncate(),
        )
        .child(spacer())
        .child(status_button(
            k,
            t(TextKey::ConflictKeepMine),
            "conflict-keep-mine",
            State::resolve_conflict_keep_mine,
        ))
        .child(status_button(
            k,
            t(TextKey::ConflictLoadTheirs),
            "conflict-load-theirs",
            State::resolve_conflict_load_theirs,
        ));
    if locked {
        bar = bar.child(
            text(t(TextKey::LockConflictSaveCopy))
                .key("conflict-save-copy-locked")
                .font(caption(k))
                .color(k.c.text_muted)
                .truncate(),
        );
    } else {
        bar = bar.child(status_button(
            k,
            t(TextKey::ConflictSaveCopy),
            "conflict-save-copy",
            State::resolve_conflict_save_copy,
        ));
    }
    bar
}

fn status_meta(s: &State, k: &Kit) -> El {
    let count = s
        .selected
        .and_then(|id| s.vault.notes.get(id))
        .map_or(0, |n| n.links.len());
    let back = s
        .selected
        .and_then(|id| s.vault.notes.get(id))
        .map_or(0, |n| n.backlinks.len());
    let words = s.words();
    let reading = format!("{} {}", s.reading_minutes(), t(TextKey::StatusReadingTime));
    text(status_counts(words, count, back))
        .help(reading)
        .font(caption(k))
        .color(k.c.text_faint)
        .truncate()
}

fn status_button(k: &Kit, label: &str, key: &str, action: fn(&mut State) -> bool) -> El {
    let label = label.to_owned();
    let key = key.to_owned();
    let touch = TOUCH_CHROME.with(|touch| touch.get());
    pressable(k, key)
        .px(spaced_frame(8.0))
        .py(spaced_frame(4.0))
        .min_h(if touch { 48.0 } else { 0.0 })
        .min_w(if touch { 48.0 } else { 0.0 })
        .center_y()
        .child(text(label).font(caption(k)).color(k.c.text_base))
        .on_press(move |s: &mut State| {
            let _ = action(s);
        })
}

fn rail(s: &State, k: &Kit, width: f32) -> El {
    let Some(id) = s.selected else {
        return col().w(width).h_full().fill(k.c.bg_deep);
    };
    let note = &s.vault.notes[id];
    let outgoing_len = note.links.len();
    let mut outgoing = col().w_full().gap(s.spaced(2.0));
    for (index, &target) in note.links.iter().enumerate() {
        outgoing = outgoing.child(rail_link(s, k, target, &s.vault, false, id, index));
    }
    if note.links.is_empty() {
        outgoing = outgoing.child(empty(k, t(TextKey::PreviewNoOutgoing)));
    }
    let mut backlinks = col().w_full().gap(s.spaced(2.0));
    for (offset, &from) in note.backlinks.iter().enumerate() {
        backlinks = backlinks.child(rail_link(
            s,
            k,
            from,
            &s.vault,
            true,
            id,
            outgoing_len + offset,
        ));
    }
    if note.backlinks.is_empty() {
        backlinks = backlinks.child(empty(k, t(TextKey::PreviewNoBacklinks)));
    }
    let mut scroll = col()
        .key("rail-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(s.spaced(11.0))
        .py(s.spaced(12.0))
        .gap(s.spaced(18.0))
        .focus_group()
        .role("list")
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    if !headings(&s.editor.text).is_empty() {
        scroll = scroll.child(outline_section(s, k));
    }
    scroll = scroll
        .child(section(
            s,
            k,
            t(TextKey::PreviewOutgoing),
            note.links.len(),
            outgoing,
        ))
        .child(section(
            s,
            k,
            t(TextKey::PreviewBacklinks),
            note.backlinks.len(),
            backlinks,
        ))
        .child(
            col()
                .gap(s.spaced(7.0))
                .child(section(
                    s,
                    k,
                    t(TextKey::PreviewGraph),
                    0,
                    col()
                        .w_full()
                        .gap(s.spaced(6.0))
                        .child(local_graph_button(s, k)),
                ))
                .child(
                    text(t(TextKey::PreviewGraphHint))
                        .font(caption(k))
                        .color(k.c.text_faint),
                ),
        );
    col()
        .key("rail")
        .w(width)
        .h_full()
        .fill(k.c.bg_deep)
        .child(
            row()
                .h(48.0)
                .px(s.spaced(15.0))
                .gap(s.spaced(8.0))
                .center_y()
                .child(
                    text(t(TextKey::PreviewLinks))
                        .font(TextStyle::new(10.0, 650.0).tracking(0.9))
                        .color(k.c.text_muted),
                )
                .child(spacer()),
        )
        .child(divider_h(k))
        .child(scroll)
}

/// Heading nesting level for an offset returned by `muninn_core::headings`.
fn outline_heading_level(source: &str, offset: usize) -> usize {
    let line = source.get(offset..).unwrap_or("");
    let hashes = line.bytes().take_while(|&byte| byte == b'#').count();
    hashes.clamp(1, 6)
}

/// The collapsible Outline section in the links rail: every ATX heading
/// outside frontmatter and fences, in document order. Clicking a row uses
/// [`State::jump_to_heading`] (the deep-link path). Hidden with no headings.
fn outline_section(s: &State, k: &Kit) -> El {
    let entries = headings(&s.editor.text);
    if entries.is_empty() {
        return el();
    }
    let collapsed = s.outline_collapsed;
    let chevron = if collapsed { "▸" } else { "▾" };
    let header = row()
        .key("outline-header")
        .w_full()
        .min_h(if s.touch_chrome() { 48.0 } else { 28.0 })
        .px(s.spaced(4.0))
        .gap(s.spaced(7.0))
        .center_y()
        .cursor(Cursor::Pointer)
        .hover(k.c.hover)
        .role("button")
        .expanded(!collapsed)
        .label(t(TextKey::PreviewOutlineToggle))
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .press_on_return()
        .on_press(|s: &mut State| s.toggle_outline_collapsed())
        .child(
            text(chevron)
                .font(TextStyle::new(10.0, 600.0))
                .color(k.c.text_faint),
        )
        .child(
            text(t(TextKey::PreviewOutline))
                .font(TextStyle::new(10.0, 650.0).tracking(0.9))
                .color(k.c.text_muted),
        )
        .child(spacer())
        .child(
            text(entries.len().to_string())
                .font(caption(k))
                .color(k.c.text_faint),
        );
    let mut body = col()
        .key("outline-list")
        .w_full()
        .min_w(0.0)
        .gap(s.spaced(2.0))
        .role("list");
    if !collapsed {
        for (index, (offset, heading)) in entries.iter().enumerate() {
            let level = outline_heading_level(&s.editor.text, *offset);
            let indent = s.spaced(8.0 + (level.saturating_sub(1) as f32) * 10.0);
            let jump = heading.clone();
            let jump_offset = *offset;
            body = body.child(
                row()
                    .key(format!("outline-link-{index}"))
                    .w_full()
                    .min_w(0.0)
                    .min_h(if s.touch_chrome() { 48.0 } else { 30.0 })
                    .pl(indent)
                    .pr(s.spaced(8.0))
                    .py(s.spaced(4.0))
                    .gap(s.spaced(6.0))
                    .radius(6.0)
                    .center_y()
                    .hover(k.c.hover)
                    .cursor(Cursor::Pointer)
                    .role("button")
                    .label(heading.clone())
                    .focusable(true)
                    .tab_index(1)
                    .focus_ring(2.0, 1.0, k.c.text_accent)
                    .press_on_return()
                    .on_press_tx(move |s: &mut State, tx: &mut Tx| {
                        s.jump_to_outline_heading(jump_offset, &jump, tx);
                    })
                    .child(
                        text(heading.clone())
                            .key(format!("outline-text-{index}"))
                            .font(k.ty.ui_compact)
                            .color(k.c.text_base)
                            .truncate(),
                    ),
            );
        }
    }
    col()
        .key("outline-section")
        .w_full()
        .min_w(0.0)
        .gap(s.spaced(5.0))
        .child(header)
        .child(body)
}

/// Phone fallback for the Links rail: a bottom sheet over the note, with the
/// same outgoing/backlink rows. It stays above the bottom bar and inside the
/// safe rect the root and main column use.
fn links_sheet(s: &State, k: &Kit) -> El {
    let safe = s.safe_area.get();
    let bottom = s.keyboard_inset.get().max(safe[2]);
    // The bottom bar is 56 pt and sits above the same bottom inset; a sheet
    // that reached the window edge would cover it. In Focus mode there is no
    // bar, so the sheet may drop to the inset itself.
    let bar = if s.focus_active() { 0.0 } else { 56.0 };
    let bottom = bottom + bar;
    // 360 pt is the natural height; a short landscape phone must instead fit
    // between the top inset and the bar so the header's Close stays on screen.
    let height = (s.window_height.get() - safe[0] - bottom).clamp(0.0, 360.0);
    col()
        .key("links-sheet")
        .pin(Some(safe[3]), None, Some(safe[1]), Some(bottom))
        .h(height)
        .fill(k.c.bg_deep)
        .border(1.0, k.c.border_muted)
        .radius(12.0)
        .shadow(10.0, 28.0, k.alpha(k.c.black, 0.34))
        .child(
            row()
                .h(48.0)
                .px(s.spaced(15.0))
                .gap(s.spaced(8.0))
                .center_y()
                .child(
                    text(t(TextKey::PreviewLinks))
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .grow(1.0),
                )
                .child(close_button_compact(
                    k,
                    "links-sheet-close",
                    |s: &mut State| {
                        s.close_links_sheet();
                    },
                )),
        )
        .child(
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(rail(s, k, s.window_width.get())),
        )
}

fn section(s: &State, k: &Kit, title: &str, count: usize, body: El) -> El {
    let mut head = row()
        .w_full()
        .px(s.spaced(4.0))
        .gap(s.spaced(7.0))
        .center_y()
        .child(
            text(title)
                .font(TextStyle::new(10.0, 650.0).tracking(0.9))
                .color(k.c.text_muted),
        );
    if count > 0 {
        head = head.child(
            text(count.to_string())
                .font(caption(k))
                .color(k.c.text_faint),
        );
    }
    col().w_full().gap(s.spaced(5.0)).child(head).child(body)
}

fn rail_link(
    s: &State,
    k: &Kit,
    id: usize,
    vault: &Vault,
    with_snippet: bool,
    current: usize,
    index: usize,
) -> El {
    // Duplicate titles need their folder to be distinguishable here too.
    let title = vault.display_label(id);
    let mut body = col().grow(1.0).min_w(0.0).gap(s.spaced(3.0)).child(
        text(title)
            .font(k.ty.ui_compact)
            .color(k.c.text_base)
            .truncate(),
    );
    if with_snippet {
        body = body.child(
            text(vault.snippet(id, current))
                .font(caption(k))
                .color(k.c.text_faint)
                .truncate(),
        );
    }
    row()
        .key(format!("rail-link-{index}-{id}"))
        .w_full()
        .px(s.spaced(8.0))
        .py(s.spaced(if with_snippet { 7.0 } else { 6.0 }))
        .gap(s.spaced(8.0))
        .radius(6.0)
        .center_y()
        .hover(k.c.hover)
        .cursor(Cursor::Pointer)
        // M2 A11Y-01: the editor owns Tab (EDT-05), so the rail's rows are
        // the first stops in the window and Tab from any non-editor field
        // lands here. Up/Down rove the whole rail; Enter/Space open a row.
        .focusable(true)
        .tab_index(1)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .on_press(move |s: &mut State| s.open_from_link(id))
        .child(icon(if with_snippet { &ic::BRANCH } else { &ic::LINK }, 13.0).color(k.c.icon_faint))
        .child(body)
}

fn local_graph_button(s: &State, k: &Kit) -> El {
    row()
        .key("open-local-graph")
        .h(33.0)
        .px(s.spaced(9.0))
        .gap(s.spaced(7.0))
        .radius(7.0)
        .center_y()
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_muted)
        .hover(k.c.hover)
        .press(k.c.pressed)
        .cursor(Cursor::Pointer)
        .child(icon(&ic::SHARE, 13.0).color(k.c.text_accent))
        .child(
            text(t(TextKey::PaletteActionOpenLocalGraph))
                .font(k.ty.ui_compact)
                .color(k.c.text_base),
        )
        .on_press(|s: &mut State| s.open_local_graph())
}

fn empty(k: &Kit, message: &str) -> El {
    text(message)
        .font(caption(k))
        .color(k.c.text_faint)
        .padding(spaced_frame(8.0))
}

fn divider(k: &Kit) -> El {
    el().w(1.0).h_full().fill(k.c.border_muted)
}

pub(crate) fn divider_h(k: &Kit) -> El {
    el().w_full().h(1.0).fill(k.c.border_muted)
}

#[cfg(test)]
mod help_layout_tests {
    use super::{PAGE_PAD_X_DESKTOP, diagnostics_parts, help_layout, shortcut_label};

    #[test]
    fn shortcut_labels_keep_every_chord_and_context() {
        let search = shortcut_label("⌘K / Ctrl+K");
        if cfg!(target_os = "macos") {
            assert_eq!(
                search.chords,
                vec![
                    vec!["⌘".to_owned(), "K".to_owned()],
                    vec!["Ctrl".to_owned(), "K".to_owned()]
                ]
            );
        } else {
            assert_eq!(
                search.chords,
                vec![vec!["Ctrl".to_owned(), "K".to_owned()]],
                "off macOS the glyph and Ctrl variants collapse to one Ctrl chord"
            );
        }
        assert!(search.note.is_none());
        let focus = shortcut_label("⌘+⇧+F / Ctrl+Shift+F");
        if cfg!(target_os = "macos") {
            assert_eq!(focus.chords.len(), 2);
        } else {
            assert_eq!(
                focus.chords,
                vec![vec!["Ctrl".to_owned(), "Shift".to_owned(), "F".to_owned()]]
            );
        }

        let noted = shortcut_label("↑ / ↓ (search)");
        assert_eq!(noted.note.as_deref(), Some("search"));
        assert_eq!(
            noted.chords,
            vec![vec!["↑".to_owned()], vec!["↓".to_owned()]]
        );

        assert_eq!(shortcut_label("[[").chords, vec![vec!["[[".to_owned()]]);
        assert_eq!(shortcut_label("⌘1 / ⌘2 / ⌘3 / ⌘4 / ⌘5").chords.len(), 5);
        assert_eq!(
            shortcut_label("Tab / Shift+Tab").chords,
            vec![
                vec!["Tab".to_owned()],
                vec!["Shift".to_owned(), "Tab".to_owned()]
            ]
        );
        assert_eq!(
            shortcut_label("+ / -").chords,
            vec![vec!["+".to_owned()], vec!["-".to_owned()]]
        );
        assert_eq!(
            shortcut_label("Right-click").chords,
            vec![vec!["Right-click".to_owned()]]
        );
        assert_eq!(
            shortcut_label("Plain label").chords,
            vec![vec!["Plain label".to_owned()]]
        );
        assert_eq!(
            shortcut_label("⌘?").chords,
            if cfg!(target_os = "macos") {
                vec![vec!["⌘".to_owned(), "?".to_owned()]]
            } else {
                vec![vec!["Ctrl".to_owned(), "?".to_owned()]]
            }
        );
    }

    #[test]
    fn column_count_follows_the_main_column() {
        assert_eq!(
            help_layout(840.0, PAGE_PAD_X_DESKTOP).columns,
            1,
            "narrow window"
        );
        assert!(!help_layout(840.0, PAGE_PAD_X_DESKTOP).stacked);
        assert_eq!(
            help_layout(1180.0, PAGE_PAD_X_DESKTOP).columns,
            2,
            "default window"
        );
        assert!(!help_layout(1180.0, PAGE_PAD_X_DESKTOP).stacked);
        assert_eq!(
            help_layout(1600.0, PAGE_PAD_X_DESKTOP).columns,
            4,
            "wide window"
        );
        assert!(help_layout(1600.0, PAGE_PAD_X_DESKTOP).stacked);
        assert_eq!(help_layout(1920.0, PAGE_PAD_X_DESKTOP).columns, 4);
    }

    #[test]
    fn diagnostics_split_keeps_the_log_tail_separate() {
        let (summary, logs) = diagnostics_parts(
            "Muninn 0.3.0 · rune abc\nvault /tmp/notes · 1 notes\nlast log lines:\nline-one\nline-two\n",
        );
        assert_eq!(summary.len(), 2);
        assert_eq!(logs, vec!["line-one".to_owned(), "line-two".to_owned()]);

        let (summary, logs) = diagnostics_parts("Muninn 0.3.0\n(no log lines yet)");
        assert_eq!(summary, vec!["Muninn 0.3.0".to_owned()]);
        assert_eq!(logs, vec!["(no log lines yet)".to_owned()]);
    }
}

/// #186: the title bar's icons must sit in the middle of their 26 pt chips.
///
/// These measure the rasterised ink itself — the same coverage atlas Rune
/// uploads — so a glyph that centres on its path but not on its pixels (or one
/// whose `<g transform>` the painter drops) fails here rather than in a
/// screenshot review. `SIDEBAR` and `SETTINGS_GEAR` are the controls: their
/// chips were measured exactly centred by hand.
#[cfg(test)]
mod icon_centring_tests {
    use super::FOCUS_EXPAND;
    use rune::Icon;
    use rune::text::icon_coverage;

    /// The ink's bounding box at `px` × `px`, in pixels: `(x0, x1, y0, y1)`
    /// with the maxima exclusive, so a box from pixel 3 to pixel 10 ends at 11.
    /// `ink` is the coverage a pixel must reach to count: 1 takes the faint
    /// antialiased fringe, 128 matches the ≥50 % measurement the bug report
    /// used.
    fn ink_bbox(icon: &Icon, px: u32, ink: u8) -> (f32, f32, f32, f32) {
        let cov = icon_coverage(icon, px);
        let (mut x0, mut x1, mut y0, mut y1) = (px as i32, -1, px as i32, -1);
        for y in 0..px as i32 {
            for x in 0..px as i32 {
                if cov[(y * px as i32 + x) as usize] >= ink {
                    x0 = x0.min(x);
                    x1 = x1.max(x);
                    y0 = y0.min(y);
                    y1 = y1.max(y);
                }
            }
        }
        assert!(
            x1 >= x0 && y1 >= y0,
            "{} draws no ink at {px} pt",
            icon.name
        );
        (x0 as f32, (x1 + 1) as f32, y0 as f32, (y1 + 1) as f32)
    }

    /// How far the ink's centre sits from the box's, on each axis, in points.
    fn centre_error(icon: &Icon, px: u32, ink: u8) -> (f32, f32) {
        let (x0, x1, y0, y1) = ink_bbox(icon, px, ink);
        let middle = px as f32 / 2.0;
        ((x0 + x1) / 2.0 - middle, (y0 + y1) / 2.0 - middle)
    }

    #[test]
    fn the_focus_glyph_centres_like_its_neighbours() {
        // The glyph is drawn at 14 pt; the same coverage at 1x, 2x and 4x
        // scale keeps the centre where the layout put it.
        for px in [14, 28, 56] {
            for ink in [1, 128] {
                let (dx, dy) = centre_error(&FOCUS_EXPAND, px, ink);
                assert!(
                    dx.abs() <= 0.5 && dy.abs() <= 0.5,
                    "FOCUS_EXPAND is off-centre by ({dx}, {dy}) pt at {px} pt (ink ≥ {ink})"
                );
            }
        }

        // The width is the one the old 24-unit asset drew through its group:
        // ~8.5 pt of ink at 14 pt, not the ~7 pt the dropped transform left.
        // The 1.35 pt stroke rounds differently at 2x/4x in Rune's current
        // rasteriser, so allow 2 pt; the dropped-transform regression was ~1.5
        // pt and still fails this bound.
        for px in [14, 28, 56] {
            let (x0, x1, y0, y1) = ink_bbox(&FOCUS_EXPAND, px, 128);
            let (w, h) = (x1 - x0, y1 - y0);
            let expected = 8.35 * px as f32 / 14.0;
            assert!(
                (w - expected).abs() <= 2.0 && (h - expected).abs() <= 2.0,
                "FOCUS_EXPAND ink is {w}×{h} pt at {px} pt, expected ~{expected}"
            );
        }

        // The controls are centred in their own chips, so they hold the same
        // contract this test asks of the Focus glyph.
        let sidebar = centre_error(&rune_kit::shell::SIDEBAR, 14, 1);
        assert!(
            sidebar.0.abs() <= 0.5 && sidebar.1.abs() <= 0.5,
            "SIDEBAR is off-centre by {sidebar:?} pt"
        );
        let gear = centre_error(&rune_theme_opencode::icons::SETTINGS_GEAR, 15, 1);
        assert!(
            gear.0.abs() <= 0.5 && gear.1.abs() <= 0.5,
            "SETTINGS_GEAR is off-centre by {gear:?} pt"
        );
    }
}

/// #240 slice 8b: the browser's GitHub Sync tab must lay out every field and
/// action. The desktop draws its own surface, so this renders the web one
/// directly (it is compiled under `test` for exactly this check).
#[cfg(test)]
mod web_sync_tab_tests {
    use super::*;
    use rune::{Env, Runtime};

    fn web_sync_view(s: &State, cx: &mut Cx<State>) -> El {
        let k = crate::omarchy::resolve_kit(s, cx.system_dark());
        col()
            .key("web-sync-test")
            .w_full()
            .child(web_sync_section(s, &k))
    }

    #[test]
    fn the_web_sync_tab_lays_out_every_field_and_action() {
        let root = std::env::temp_dir().join(format!(
            "muninn-web-tab-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let state = State::with_state_home(root.clone(), root.with_extension("state"));
        let mut rt = Runtime::new(state, web_sync_view, (1180.0, 780.0), Env::new(true, 2.0));
        rt.frame(0.0);
        for key in [
            "settings-sync-provider",
            "settings-sync-provider-note",
            "sync-field-github-owner",
            "sync-field-repository",
            "sync-field-branch",
            "sync-field-prefix",
            "sync-field-pat",
            "settings-sync-pat-caption",
            "settings-sync-status",
            "settings-sync-connect",
            "settings-sync-now",
            "settings-sync-cancel",
            "settings-sync-disconnect",
        ] {
            assert!(rt.find(key).is_some(), "{key} is on screen");
        }
        assert!(
            rt.state.web_sync.token.is_secure(),
            "the PAT field is masked, like the Tailnet key"
        );
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(root.with_extension("state"));
    }

    /// Slice 9: the provider control is a real two-option control, and each
    /// provider draws its own fields. Drive has no token field at all: it
    /// authenticates through the GIS popup.
    #[test]
    fn the_web_sync_tab_offers_both_providers_and_drive_has_no_token_field() {
        let root = std::env::temp_dir().join(format!(
            "muninn-web-drive-tab-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut state = State::with_state_home(root.clone(), root.with_extension("state"));
        state.set_web_sync_provider(1);
        assert_eq!(
            state.web_sync.provider(),
            crate::web_sync::WebSyncProvider::Drive
        );
        let mut rt = Runtime::new(state, web_sync_view, (1180.0, 780.0), Env::new(true, 2.0));
        rt.frame(0.0);
        for key in [
            "settings-sync-provider",
            "settings-sync-provider-note",
            "sync-field-store-name",
            "settings-sync-drive-caption",
            "settings-sync-drive-note",
            "settings-sync-status",
            "settings-sync-connect",
            "settings-sync-now",
            "settings-sync-cancel",
            "settings-sync-disconnect",
        ] {
            assert!(rt.find(key).is_some(), "{key} is on screen for Drive");
        }
        for github_only in [
            "sync-field-github-owner",
            "sync-field-repository",
            "sync-field-branch",
            "sync-field-prefix",
            "sync-field-pat",
        ] {
            assert!(
                rt.find(github_only).is_none(),
                "{github_only} is a GitHub field and must not draw for Drive"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(root.with_extension("state"));
    }
}

/// Stage 6-7: the Android host's Drive-only Sync tab. Hooks are installed at
/// boot on a phone; these tests install them headlessly and prove the runtime
/// choice, not a compile-time one.
#[cfg(all(test, feature = "android-sync"))]
mod android_sync_tab_tests {
    use super::*;
    use crate::android_sync::{AndroidSyncHooks, install, uninstall_for_tests};
    use crate::test_support::{remove_temp, temp_state};
    use muninn_sync::{CredentialStore, MemoryCredentialStore, SyncError};
    use rune::{Env, Runtime};
    use std::sync::Arc;

    fn sync_view(s: &State, cx: &mut Cx<State>) -> El {
        let k = crate::omarchy::resolve_kit(s, cx.system_dark());
        col()
            .key("android-sync-test")
            .w_full()
            .child(android_sync_section(s, &k))
    }

    fn host_tab_view(s: &State, cx: &mut Cx<State>) -> El {
        let k = crate::omarchy::resolve_kit(s, cx.system_dark());
        col()
            .key("host-sync-tab-test")
            .w_full()
            .child(settings_sync_tab(s, &k))
    }

    fn hooks() -> AndroidSyncHooks {
        let credentials: Arc<dyn CredentialStore> = Arc::new(MemoryCredentialStore::default());
        AndroidSyncHooks {
            credentials: Some(credentials),
            drive_api: "https://www.googleapis.com".to_owned(),
            drive_upload: "https://www.googleapis.com/upload".to_owned(),
            drive_oauth: "https://oauth2.googleapis.com".to_owned(),
            transport: None,
            authorize: Arc::new(|_| Err(SyncError::Cancelled)),
            clear_authorization: Arc::new(|| {}),
        }
    }

    #[test]
    fn the_android_section_lays_out_every_action_and_the_status() {
        let _guard = crate::android_sync::test_guard();
        install(hooks());
        let (mut state, root) = temp_state("android-tab");
        state.android_sync.status = t(TextKey::SyncStatusSyncStarted).to_owned();
        let mut rt = Runtime::new(state, sync_view, (1180.0, 780.0), Env::new(true, 2.0));
        rt.frame(0.0);
        for key in [
            "settings-sync-android",
            "sync-field-store-name",
            "settings-sync-android-caption",
            "settings-sync-android-note",
            "settings-sync-android-authorization",
            "settings-sync-status",
            "settings-sync-connect",
            "settings-sync-now",
            "settings-sync-cancel",
            "settings-sync-disconnect",
        ] {
            assert!(rt.find(key).is_some(), "{key} is on the Android tab");
        }
        assert!(
            rt.find("settings-sync-provider").is_none(),
            "the Android tab is Drive-only and has no provider switch"
        );
        uninstall_for_tests();
        remove_temp(&root);
    }

    #[test]
    fn every_authorization_state_renders_in_the_drive_card() {
        let _guard = crate::android_sync::test_guard();
        install(hooks());
        let now = crate::android_sync::now_unix_ms();
        for authorization in [
            crate::android_sync::AndroidAuthorizationState::Missing,
            crate::android_sync::AndroidAuthorizationState::Ready {
                expires_at_millis: now + 3_600_000,
            },
            crate::android_sync::AndroidAuthorizationState::Expired {
                expires_at_millis: now,
            },
            crate::android_sync::AndroidAuthorizationState::Failed {
                detail: "Google Play services is unavailable for sign-in.".to_owned(),
            },
        ] {
            let (mut state, root) = temp_state("android-tab-state");
            state.android_sync.authorization = authorization.clone();
            let mut rt = Runtime::new(state, sync_view, (1180.0, 780.0), Env::new(true, 2.0));
            rt.frame(0.0);
            assert!(
                rt.find("settings-sync-android-authorization").is_some(),
                "the Drive card renders {authorization:?}"
            );
            remove_temp(&root);
        }
        uninstall_for_tests();
    }

    #[test]
    fn a_failed_authorization_shows_one_detail_line_and_no_duplicate_status() {
        let _guard = crate::android_sync::test_guard();
        install(hooks());
        let (mut state, root) = temp_state("android-tab-detail");
        let friendly = t(TextKey::AndroidSyncErrorClientMismatch).to_owned();
        state.android_sync.authorization = crate::android_sync::AndroidAuthorizationState::Failed {
            detail: friendly.clone(),
        };
        state.android_sync.sign_in_error = Some(friendly.clone());
        state.android_sync.sign_in_detail =
            Some("code 8: UNREGISTERED_ON_API_CONSOLE: not registered".to_owned());
        // The operation status repeats the same failure in this state; the tab
        // must not draw it a second time.
        state.android_sync.status = friendly;
        let mut rt = Runtime::new(state, sync_view, (1180.0, 780.0), Env::new(true, 2.0));
        rt.frame(0.0);
        assert!(
            rt.find("settings-sync-android-detail").is_some(),
            "the raw detail line is under the friendly copy"
        );
        assert!(
            rt.find("settings-sync-status").is_none(),
            "the same failure is not repeated as a status line"
        );
        uninstall_for_tests();
        remove_temp(&root);
    }

    #[test]
    fn a_stale_detail_from_another_failure_is_not_drawn() {
        let _guard = crate::android_sync::test_guard();
        install(hooks());
        let (mut state, root) = temp_state("android-tab-stale-detail");
        let other_failure = t(TextKey::SyncErrorVaultNotCanonical).to_owned();
        state.android_sync.authorization = crate::android_sync::AndroidAuthorizationState::Failed {
            detail: other_failure.clone(),
        };
        state.android_sync.sign_in_error = Some(t(TextKey::AndroidSyncErrorCancelled).to_owned());
        state.android_sync.sign_in_detail =
            Some("code 8: UNREGISTERED_ON_API_CONSOLE: not registered".to_owned());
        state.android_sync.status = other_failure;
        let mut rt = Runtime::new(state, sync_view, (1180.0, 780.0), Env::new(true, 2.0));
        rt.frame(0.0);
        assert!(
            rt.find("settings-sync-android-detail").is_none(),
            "a detail from an earlier sign-in failure must not sit under another failure"
        );
        uninstall_for_tests();
        remove_temp(&root);
    }

    #[test]
    fn a_friendly_copy_that_already_contains_the_detail_is_not_repeated() {
        let _guard = crate::android_sync::test_guard();
        install(hooks());
        let (mut state, root) = temp_state("android-tab-contained-detail");
        let raw = "code 8: UNREGISTERED_ON_API_CONSOLE: not registered";
        let friendly = format!("Google sign-in failed: {raw}");
        state.android_sync.authorization = crate::android_sync::AndroidAuthorizationState::Failed {
            detail: friendly.clone(),
        };
        state.android_sync.sign_in_error = Some(friendly.clone());
        state.android_sync.sign_in_detail = Some(raw.to_owned());
        state.android_sync.status = friendly;
        let mut rt = Runtime::new(state, sync_view, (1180.0, 780.0), Env::new(true, 2.0));
        rt.frame(0.0);
        assert!(
            rt.find("settings-sync-android-detail").is_none(),
            "the friendly copy already carries the raw detail"
        );
        uninstall_for_tests();
        remove_temp(&root);
    }

    /// A unified workspace build compiles this module into the desktop binary
    /// too. The desktop still draws `sync_ui`; installing the Android hooks
    /// must not move it.
    #[cfg(feature = "native")]
    #[test]
    fn installed_hooks_do_not_change_the_desktop_sync_tab() {
        let _guard = crate::android_sync::test_guard();
        install(hooks());
        let (state, root) = temp_state("android-tab");
        let mut rt = Runtime::new(state, host_tab_view, (1180.0, 780.0), Env::new(true, 2.0));
        rt.frame(0.0);
        assert!(
            rt.find("settings-sync").is_some(),
            "the desktop Sync card still draws"
        );
        assert!(
            rt.find("settings-sync-android").is_none(),
            "the Android card never replaces the desktop's"
        );
        uninstall_for_tests();
        remove_temp(&root);
    }

    #[test]
    fn without_hooks_the_sync_tab_keeps_the_hosts_own_surface() {
        let _guard = crate::android_sync::test_guard();
        uninstall_for_tests();
        assert!(!crate::android_sync::installed());
        let (state, root) = temp_state("android-tab");
        let mut rt = Runtime::new(state, host_tab_view, (1180.0, 780.0), Env::new(true, 2.0));
        rt.frame(0.0);
        assert!(
            rt.find("settings-sync").is_some(),
            "the desktop or browser Sync card still draws"
        );
        assert!(
            rt.find("settings-sync-android").is_none(),
            "the Android card never appears without its hooks"
        );
        remove_temp(&root);
    }
}

#[cfg(test)]
mod vault_storage_tests {
    use super::{VaultStorage, vault_storage, vault_storage_copy, vault_storage_for};
    use muninn_i18n::Key as TextKey;

    #[test]
    fn only_a_folder_vault_gets_the_path_card() {
        assert_eq!(vault_storage_copy(VaultStorage::Folder), None);
        assert_eq!(
            vault_storage_copy(VaultStorage::AndroidPrivate),
            Some((
                TextKey::SettingsVaultsAndroidTitle,
                TextKey::SettingsVaultsAndroidBody
            ))
        );
        assert_eq!(
            vault_storage_copy(VaultStorage::WebPrivate),
            Some((
                TextKey::SettingsVaultsWebTitle,
                TextKey::SettingsVaultsWebBody
            ))
        );
    }

    #[test]
    fn the_storage_mode_follows_the_build_features() {
        assert_eq!(
            vault_storage(),
            vault_storage_for(cfg!(feature = "native"), cfg!(feature = "android-sync"))
        );
        if cfg!(feature = "native") {
            assert_eq!(
                vault_storage(),
                VaultStorage::Folder,
                "native builds keep the typed folder path"
            );
        } else if cfg!(feature = "android-sync") {
            assert_eq!(
                vault_storage(),
                VaultStorage::AndroidPrivate,
                "the phone build explains the app-private vault"
            );
        } else {
            assert_eq!(
                vault_storage(),
                VaultStorage::WebPrivate,
                "the browser build explains the site-private vault"
            );
        }
    }
}

#[cfg(test)]
mod active_vault_name_tests {
    use super::VaultStorage;
    use muninn_i18n::{Key as TextKey, t};

    #[test]
    fn the_web_private_vault_is_named_browser_vault() {
        let (state, root) = crate::test_support::temp_state("active-vault-web");
        assert_eq!(
            state.active_vault_name_for_storage(VaultStorage::WebPrivate),
            t(TextKey::SettingsVaultsWebName)
        );
        assert_eq!(
            state.active_vault_name_for_storage(VaultStorage::WebPrivate),
            "Browser vault"
        );
        crate::test_support::remove_temp(&root);
    }
}

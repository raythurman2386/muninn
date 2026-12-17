//! Issue #460: the Appearance › Density picker has its own control instead of
//! reusing the Settings tab lane. A phone stacks Compact / Comfortable /
//! Spacious as three full-width rows, so a long translation cannot wrap and
//! orphan "Spacious"; a wide page spreads them over one equal row. Every
//! choice keeps a 48 pt phone target, its whole label, and a selected state
//! that is more than a slightly lighter fill: a raised `layer_03` cell with a
//! `border_strong` ring and a check mark.
//!
//! Language is per-runtime copy (`Settings::ui_language`), but Rune's shaping
//! and the i18n process default are global, so every test in this binary takes
//! one mutex.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use muninn_core::testing::TempVault;
use muninn_i18n::Lang;
use muninn_ui::contrast::{UI, meets};
use muninn_ui::{
    Density, LanguageChoice, Settings, State, TEXT, ThemeMode, on_key, poll, resolve_kit, view,
};
use rune::{ElementInfo, Env, Runtime};

static NEXT: AtomicUsize = AtomicUsize::new(0);
static LANGUAGE: Mutex<()> = Mutex::new(());

const PHONES: [(f32, f32); 3] = [(320.0, 700.0), (360.0, 780.0), (390.0, 844.0)];

fn serial() -> MutexGuard<'static, ()> {
    match LANGUAGE.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-density-picker-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    muninn_core::testing::remove_on_thread_exit(&dir);
    dir
}

/// One Appearance page in `lang` at `size`, with `density` already chosen.
fn appearance(
    size: (f32, f32),
    lang: Lang,
    density: Density,
    dark: bool,
) -> (TempVault, Runtime<State>) {
    let vault = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let settings = Settings {
        density,
        ui_language: LanguageChoice::Language(lang),
        theme: if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        ..Settings::default()
    };
    let state = State::with_settings(
        vault.path().to_path_buf(),
        unique_dir("state"),
        unique_dir("config"),
        settings,
    );
    let mut rt = Runtime::new(state, view, size, Env::new(dark, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    if rt.state.compact() {
        click(&mut rt, "phone-settings");
    } else {
        click(&mut rt, "settings-open");
    }
    // Appearance is the third tab: Vaults, Editor, Appearance.
    click(&mut rt, "settings-tabs/segment2");
    (vault, rt)
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    // Let the page's presence fade and the check mark's opacity settle; the
    // geometry and the final state are what this file audits.
    for _ in 0..24 {
        rt.frame(1.0 / 60.0);
    }
}

fn inside(inner: [f32; 4], outer: [f32; 4], slack: f32) -> bool {
    inner[0] >= outer[0] - slack
        && inner[1] >= outer[1] - slack
        && inner[0] + inner[2] <= outer[0] + outer[2] + slack
        && inner[1] + inner[3] <= outer[1] + outer[3] + slack
}

/// The picker options and their label/check children, read from one snapshot.
struct Choice {
    rect: [f32; 4],
    fill: rune::Color,
    border: Option<rune::Color>,
    label: Option<ElementInfo>,
    check: Option<ElementInfo>,
}

fn options(rt: &Runtime<State>) -> (ElementInfo, ElementInfo, Vec<Choice>) {
    let elements = rt.elements();
    let index = elements
        .iter()
        .position(|e| e.key.as_deref() == Some("settings-density") && !e.exiting)
        .expect("the density picker");
    let picker = elements[index].clone();
    let card = elements[picker.parent.expect("the picker card")].clone();
    let mut options = Vec::with_capacity(Density::ALL.len());
    for i in 0..Density::ALL.len() {
        let key = format!("settings-density/option{i}");
        let at = elements
            .iter()
            .position(|e| e.key.as_deref() == Some(key.as_str()) && !e.exiting)
            .unwrap_or_else(|| panic!("missing {key}"));
        // The label is the option's own text child; the check is keyed and
        // only a phone row draws one.
        let label = elements
            .iter()
            .enumerate()
            .find(|(_, e)| e.parent == Some(at) && e.role == "text" && e.text.is_some())
            .map(|(_, e)| e.clone());
        let check = elements
            .iter()
            .find(|e| {
                e.key.as_deref() == Some(format!("settings-density/check{i}").as_str())
                    && !e.exiting
            })
            .cloned();
        let option = &elements[at];
        options.push(Choice {
            rect: option.rect,
            fill: option.fill,
            border: option.border_color,
            label,
            check,
        });
    }
    (picker, card, options)
}

/// #461: the header shares the Appearance cards' density-aware gutter, so
/// the title's left edge and the Close button's right edge sit on the card's
/// edges. Run inside the density sweeps below, on phones and wide pages.
fn assert_header_aligned(rt: &Runtime<State>, card: [f32; 4], size: (f32, f32), density: Density) {
    let title = rt
        .presented("settings-title")
        .unwrap_or_else(|| panic!("the header title at {size:?} {density:?}"))
        .0;
    let close = rt
        .presented("settings-close")
        .unwrap_or_else(|| panic!("the Close button at {size:?} {density:?}"))
        .0;
    let title_gutter = title[0] - card[0];
    assert!(
        title_gutter.abs() <= 0.5,
        "the title sits {title_gutter} pt inside the card at {size:?} {density:?}: \
         title {title:?} vs card {card:?}"
    );
    let close_gutter = (close[0] + close[2]) - (card[0] + card[2]);
    assert!(
        close_gutter.abs() <= 0.5,
        "the Close button ends {close_gutter} pt inside the card at {size:?} {density:?}: \
         close {close:?} vs card {card:?}"
    );
}

/// #460: at 320, 360 and 390 pt, in every shipped language and every density,
/// the three choices are one column of full-width rows inside their card,
/// each at least 48 pt, and no translated label is cut.
#[test]
fn density_choices_stack_whole_on_every_phone_and_language() {
    let _serial = serial();
    for &lang in Lang::SHIPPED {
        for density in Density::ALL {
            for size in PHONES {
                let (_vault, rt) = appearance(size, lang, density, true);
                assert!(rt.state.compact(), "{size:?} is a phone width");
                let kit = resolve_kit(&rt.state, true);
                let (picker, card, options) = options(&rt);
                assert_header_aligned(&rt, card.rect, size, density);
                assert!(
                    inside(picker.rect, card.rect, 0.5),
                    "the picker leaves its card at {size:?} {lang:?}: {:?} in {:?}",
                    picker.rect,
                    card.rect
                );
                assert_eq!(options.len(), Density::ALL.len());
                for (i, option) in options.iter().enumerate() {
                    let choice = Density::ALL[i];
                    assert!(
                        option.rect[2] >= 47.5 && option.rect[3] >= 47.5,
                        "{choice:?} lost its 48 pt target at {size:?} {lang:?}: {:?}",
                        option.rect
                    );
                    assert!(
                        inside(option.rect, card.rect, 0.5),
                        "{choice:?} leaves the card at {size:?} {lang:?}: {:?} in {:?}",
                        option.rect,
                        card.rect
                    );
                    // One full-width row per choice: no wrap, no orphan.
                    assert!(
                        (option.rect[0] - picker.rect[0]).abs() <= 0.5
                            && (option.rect[2] - picker.rect[2]).abs() <= 0.5,
                        "{choice:?} is not a full-width row at {size:?} {lang:?}: {:?} in {:?}",
                        option.rect,
                        picker.rect
                    );
                    if i > 0 {
                        let above = options[i - 1].rect;
                        assert!(
                            option.rect[1] >= above[1] + above[3] - 0.5,
                            "{choice:?} overlaps its neighbour at {size:?} {lang:?}: {:?} after {above:?}",
                            option.rect
                        );
                        let gap = option.rect[1] - (above[1] + above[3]);
                        assert!(
                            (gap - density.spacing(8.0)).abs() <= 0.5,
                            "{choice:?} does not keep the density-scaled row gap at {size:?} {lang:?} {density:?}: {gap}"
                        );
                    }
                    let label = option
                        .label
                        .as_ref()
                        .unwrap_or_else(|| panic!("{choice:?} has no label at {size:?} {lang:?}"));
                    assert_eq!(label.text.as_deref(), Some(choice.label()));
                    assert!(
                        !label.text_cut,
                        "{choice:?} label is cut at {size:?} {lang:?}: {:?}",
                        label.text_size
                    );
                    assert!(
                        inside(label.rect, option.rect, 0.5),
                        "{choice:?} label leaves its row at {size:?} {lang:?}: {:?} in {:?}",
                        label.rect,
                        option.rect
                    );
                    let check = option.check.as_ref().unwrap_or_else(|| {
                        panic!("{choice:?} has no check slot at {size:?} {lang:?}")
                    });
                    // The opacity spring lands within a frame of its target.
                    let expected = if choice == density { 1.0 } else { 0.0 };
                    assert!(
                        (check.opacity - expected).abs() < 0.01,
                        "{choice:?} check state at {size:?} {lang:?}: {}",
                        check.opacity
                    );
                    assert!(
                        inside(check.rect, option.rect, 0.5),
                        "{choice:?} check leaves its row at {size:?} {lang:?}: {:?} in {:?}",
                        check.rect,
                        option.rect
                    );
                    if choice == density {
                        // The raised cell and its ring, not a 1.04:1 shade:
                        // the label and the check mark carry the state.
                        assert_eq!(
                            option.fill, kit.c.layer_03,
                            "{choice:?} is not the raised selected row at {size:?} {lang:?}"
                        );
                        assert!(
                            option.border.is_some(),
                            "{choice:?} has no selected edge at {size:?} {lang:?}"
                        );
                        let ink = label.text_color.expect("the selected label paints");
                        assert_eq!(ink, kit.c.text_base, "{choice:?} selected ink");
                        assert!(
                            meets(ink, option.fill, TEXT),
                            "{choice:?} label is {:.2}:1 on its fill at {size:?} {lang:?}",
                            muninn_ui::contrast_ratio(ink, option.fill)
                        );
                        assert!(
                            meets(kit.c.icon_accent, option.fill, UI),
                            "{choice:?} check is {:.2}:1 on its fill at {size:?} {lang:?}",
                            muninn_ui::contrast_ratio(kit.c.icon_accent, option.fill)
                        );
                    } else {
                        assert_eq!(
                            option.fill, kit.c.layer_01,
                            "{choice:?} paints the selected fill at {size:?} {lang:?}"
                        );
                    }
                }
            }
        }
    }
}

/// #460: a wide page keeps the picker on one equal row. The selected choice
/// paints the raised `layer_03` cell, a `border_strong` edge and the base ink;
/// its label clears 4.5:1 and the check/accent ink clears WCAG's 3:1 non-text
/// floor. The state is legible without relying on the fill difference.
#[test]
fn density_choices_share_one_row_and_a_legible_selected_cell_on_wide_pages() {
    let _serial = serial();
    for &lang in Lang::SHIPPED {
        for density in Density::ALL {
            for dark in [true, false] {
                // The phone check mark is the extra cue; the wide control still
                // has to read as selected through fill, edge and ink.
                let (_vault, rt) = appearance((1180.0, 780.0), lang, density, dark);
                assert!(!rt.state.compact(), "1180 pt is a wide page");
                let (picker, card, options) = options(&rt);
                assert_header_aligned(&rt, card.rect, (1180.0, 780.0), density);
                let kit = resolve_kit(&rt.state, dark);
                assert_eq!(options.len(), Density::ALL.len());
                let row = options[0].rect[1];
                for (i, option) in options.iter().enumerate() {
                    assert!(
                        (option.rect[1] - row).abs() <= 0.5,
                        "{:?} wraps off the one row at {lang:?} {density:?}: {:?} in {:?}",
                        Density::ALL[i],
                        option.rect,
                        picker.rect
                    );
                    if i > 0 {
                        let left = options[i - 1].rect;
                        let gap = option.rect[0] - (left[0] + left[2]);
                        assert!(
                            (gap - density.spacing(2.0)).abs() <= 0.5,
                            "{:?} is not adjacent on the row at {lang:?} {density:?}: {gap}",
                            Density::ALL[i]
                        );
                        assert!(
                            (option.rect[2] - left[2]).abs() <= 0.5,
                            "{:?} does not share the equal column width at {lang:?} {density:?}",
                            Density::ALL[i]
                        );
                    }
                    let label = option.label.as_ref().expect("a label");
                    assert_eq!(label.text.as_deref(), Some(Density::ALL[i].label()));
                    assert!(!label.text_cut, "{lang:?} {density:?} label is cut");
                    let choice = Density::ALL[i];
                    if choice == density {
                        assert_eq!(
                            option.fill, kit.c.layer_03,
                            "{choice:?} is not the raised selected cell at {lang:?}"
                        );
                        assert!(
                            option.border.is_some(),
                            "{choice:?} has no selected edge at {lang:?}"
                        );
                        let ink = label.text_color.expect("the selected label paints");
                        assert_eq!(ink, kit.c.text_base, "{choice:?} selected ink");
                        assert!(
                            meets(ink, option.fill, TEXT),
                            "{choice:?} label is {:.2}:1 on its fill at {lang:?}",
                            muninn_ui::contrast_ratio(ink, option.fill)
                        );
                        assert!(
                            meets(kit.c.icon_accent, option.fill, UI),
                            "{choice:?} check ink is {:.2}:1 on its fill at {lang:?}",
                            muninn_ui::contrast_ratio(kit.c.icon_accent, option.fill)
                        );
                    } else {
                        assert_ne!(
                            option.fill, kit.c.layer_03,
                            "{choice:?} paints the selected fill at {lang:?}"
                        );
                    }
                }
            }
        }
    }
}

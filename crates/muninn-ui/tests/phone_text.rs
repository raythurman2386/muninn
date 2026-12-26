//! Issue #373: at phone widths, supporting copy must wrap or stack instead of
//! painting past the viewport. These drive the real layout with 360dp and
//! 390dp windows and read the rects Rune actually laid out: the Board empty
//! hint, the heading and canvas hint above it, stacked Kanban lanes/cards, and
//! the Help shortcut descriptions (which used to be squeezed by a ~220pt key
//! column). The desktop layout is asserted separately so a phone-only change
//! cannot leak into it.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::TempVault;
use muninn_i18n::{Key as TextKey, t};
use muninn_ui::{Mode, Settings, State, on_key, poll, view};
use rune::{Env, Runtime};

const SMOKE: &str = include_str!("../../muninn-core/tests/fixtures/board/smoke.excalidraw");
const BOARD: &str = "\
---
kanban-plugin: board
---

## To do

- [ ] Ship the locale pack
- [ ] A much longer card title that wraps inside its card when the language grows

## Done

- [x] Finished card
";

/// The issue is device-confirmed at 360dp; 390dp is the other common phone
/// width. Every text assertion is against a 390pt viewport.
const PHONE_SIZES: [(f32, f32); 2] = [(360.0, 780.0), (390.0, 780.0)];
const VIEWPORT: f32 = 390.0;
const ONE_LINE: f32 = 22.0;

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-phone-text-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    muninn_core::testing::remove_on_thread_exit(&dir);
    dir
}

fn runtime(size: (f32, f32), files: &[(&str, &str)]) -> (TempVault, Runtime<State>) {
    let vault = TempVault::new(files);
    let state = State::with_settings(
        vault.path().to_path_buf(),
        unique_dir("state"),
        unique_dir("config"),
        Settings::default(),
    );
    let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    // The root's on_drawn_layout publishes the window size; the compact
    // breakpoint applies on the next commit.
    for _ in 0..12 {
        rt.frame(1.0 / 60.0);
    }
    (vault, rt)
}

fn settle(rt: &mut Runtime<State>) {
    for _ in 0..12 {
        rt.frame(1.0 / 60.0);
    }
}

/// The laid-out rect of a keyed element, as Rune presented it.
fn rect(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    rt.presented(key)
        .unwrap_or_else(|| panic!("missing {key}"))
        .0
}

fn text_of(rt: &Runtime<State>, key: &str) -> String {
    rt.elements()
        .into_iter()
        .find_map(|e| (e.key.as_deref() == Some(key)).then_some(e.text))
        .flatten()
        .unwrap_or_else(|| panic!("{key} has no text"))
}

fn right(rect: [f32; 4]) -> f32 {
    rect[0] + rect[2]
}

fn bottom(rect: [f32; 4]) -> f32 {
    rect[1] + rect[3]
}

/// Every visible string in the live tree stays inside a 390pt viewport. The
/// harness intentionally leaves no allowlist: a hidden mode's text still has
/// a rect, and one that paints past the edge is a bug wherever it lives.
fn assert_text_fits(rt: &Runtime<State>, what: &str) {
    let elements = rt.elements();
    for e in elements.iter() {
        if e.exiting || e.virtual_extent {
            continue;
        }
        // Drawn canvas labels live in world coordinates; the camera may put
        // them anywhere, including outside the viewport. They are not the
        // supporting copy this harness is about.
        let mut parent = e.parent;
        let mut in_world = false;
        while let Some(i) = parent {
            if elements[i].key.as_deref() == Some("board-world") {
                in_world = true;
                break;
            }
            parent = elements[i].parent;
        }
        if in_world {
            continue;
        }
        let Some(text) = e.text.as_deref() else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        assert!(
            e.rect[0] >= -1.0 && right(e.rect) <= VIEWPORT + 1.0,
            "{what}: {:?} key={:?} rect={:?} is outside a {VIEWPORT}pt viewport",
            text.chars().take(48).collect::<String>(),
            e.key,
            e.rect
        );
    }
}

#[test]
fn board_empty_hint_wraps_inside_the_phone_viewport() {
    for size in PHONE_SIZES {
        let (_vault, mut rt) = runtime(size, &[("Alpha.md", "# Alpha\n")]);
        rt.update(|s, _| s.set_mode(Mode::Board));
        settle(&mut rt);
        assert!(rt.state.compact(), "{size:?} should be a phone");
        assert!(
            rt.find("board-placeholder").is_some(),
            "empty Board is shown"
        );

        let hint = rt
            .elements()
            .into_iter()
            .find(|e| {
                e.text
                    .as_deref()
                    .is_some_and(|t| t.contains("A board is an Excalidraw file"))
            })
            .unwrap_or_else(|| panic!("missing the empty-state hint at {size:?}"));
        if size.0 <= 360.0 {
            assert!(
                hint.rect[3] > ONE_LINE,
                "the hint must wrap to more than one line at {size:?}: {:?}",
                hint.rect
            );
        }
        assert!(
            hint.rect[0] >= -1.0 && right(hint.rect) <= VIEWPORT + 1.0,
            "the hint leaves the viewport at {size:?}: {:?}",
            hint.rect
        );
        assert_text_fits(&rt, "Board empty state");
    }
}

#[test]
fn board_heading_and_canvas_hint_wrap_instead_of_truncating() {
    for size in PHONE_SIZES {
        let (_vault, mut rt) = runtime(size, &[("Draw.excalidraw", SMOKE)]);
        rt.update(|s, _| s.set_mode(Mode::Board));
        settle(&mut rt);

        // No board is open: the old heading truncated its detail mid-word in
        // a 36pt strip beside the title. Now each line wraps at page width.
        let detail = rect(&rt, "board-surface-detail");
        assert!(
            detail[0] >= -1.0 && right(detail) <= VIEWPORT + 1.0,
            "heading detail leaves the viewport at {size:?}: {detail:?}"
        );
        assert!(
            text_of(&rt, "board-surface-detail").contains("to see what it holds"),
            "the whole heading detail is drawn, not cut mid-word at {size:?}"
        );
        let title = rect(&rt, "board-surface-title");
        assert!(
            title[1] + title[3] <= detail[1] + 1.0,
            "heading must stack on a phone at {size:?}: {title:?} {detail:?}"
        );

        // With a board open the compact hint sits above the controls; it is
        // one concise sentence, not the desktop shortcut strip.
        rt.update(|s, _| {
            let path = s.vault.root.join("Draw.excalidraw");
            s.open_board_at(path);
        });
        settle(&mut rt);
        let compact_hint = t(TextKey::BoardPageHintCompact);
        let hint = rt
            .elements()
            .into_iter()
            .find(|e| e.text.as_deref().is_some_and(|text| text == compact_hint))
            .unwrap_or_else(|| panic!("missing the canvas hint at {size:?}"));
        assert!(
            hint.rect[0] >= -1.0 && right(hint.rect) <= VIEWPORT + 1.0,
            "canvas hint leaves the viewport at {size:?}: {:?}",
            hint.rect
        );
        assert!(
            hint.rect[3] > 0.0,
            "canvas hint has no height at {size:?}: {:?}",
            hint.rect
        );
        assert_text_fits(&rt, "Board with an open board");
    }
}

#[test]
fn kanban_lanes_and_cards_stack_inside_the_phone_viewport() {
    for size in PHONE_SIZES {
        let (_vault, mut rt) = runtime(size, &[("Alpha.md", "# Alpha\n"), ("Board.md", BOARD)]);
        let id = rt.state.vault.resolve("Board").expect("Board note");
        rt.update(move |s, _| s.open_kanban(id));
        settle(&mut rt);

        let elements = rt.elements();
        let first = rect(&rt, "kanban-lane-0");
        let second = rect(&rt, "kanban-lane-1");
        assert!(
            first[0] >= -1.0 && right(first) <= VIEWPORT + 1.0,
            "first lane leaves the viewport at {size:?}: {first:?}"
        );
        assert!(
            second[0] >= -1.0 && right(second) <= VIEWPORT + 1.0,
            "second lane leaves the viewport at {size:?}: {second:?}"
        );
        assert!(
            second[1] >= bottom(first) - 1.0,
            "lanes must stack on a phone at {size:?}: {first:?} {second:?}"
        );
        assert!(
            first[2] > 200.0,
            "a phone lane fills the available width, not the desktop's 272pt: {first:?}"
        );
        // The header's name/path get full wrapped lines instead of being
        // truncated to zero width beside the view switcher.
        let title = rect(&rt, "kanban-title");
        let detail = rect(&rt, "kanban-detail");
        assert!(
            title[2] > 200.0 && detail[2] > 200.0,
            "Kanban header copy is squeezed at {size:?}: {title:?} {detail:?}"
        );
        for key in ["b0", "kanban-lane-0-title", "kanban-lane-1-title"] {
            for e in elements.iter().filter(|e| e.key.as_deref() == Some(key)) {
                if let Some(text) = e.text.as_deref()
                    && !text.trim().is_empty()
                {
                    assert!(
                        e.rect[0] >= -1.0 && right(e.rect) <= VIEWPORT + 1.0,
                        "Kanban {key} leaves the viewport at {size:?}: {:?} {:?}",
                        text,
                        e.rect
                    );
                }
            }
        }
        let long = elements
            .iter()
            .find(|e| {
                e.key.as_deref() == Some("b0")
                    && e.text
                        .as_deref()
                        .is_some_and(|t| t.contains("much longer card title"))
            })
            .unwrap_or_else(|| panic!("missing the long card at {size:?}"));
        assert!(
            long.rect[3] > ONE_LINE,
            "the long card did not wrap at {size:?}: {:?}",
            long.rect
        );
        drop(elements);
        assert_text_fits(&rt, "Kanban on a phone");
    }
}

#[test]
fn help_descriptions_use_the_full_column_on_a_phone() {
    for size in PHONE_SIZES {
        let (_vault, mut rt) = runtime(size, &[("Alpha.md", "# Alpha\n")]);
        rt.update(|s, _| s.open_help());
        settle(&mut rt);

        let elements = rt.elements();
        let action = rect(&rt, "help-action-0-1");
        let key = rect(&rt, "help-key-0-1-0-label");
        assert!(
            action[2] > 200.0,
            "the description is still squeezed by the key column at {size:?}: {action:?}"
        );
        assert!(
            bottom(key) <= action[1] + 1.0,
            "keys must stack above the description at {size:?}: {key:?} {action:?}"
        );
        // A long chord still wraps inside the section instead of pushing the
        // description off the screen.
        assert!(
            text_of(&rt, "help-action-0-1").contains("highlighted result"),
            "the shortcut copy is intact at {size:?}"
        );
        for e in elements
            .iter()
            .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("help-")))
        {
            if let Some(text) = e.text.as_deref()
                && !text.trim().is_empty()
            {
                assert!(
                    e.rect[0] >= -1.0 && right(e.rect) <= VIEWPORT + 1.0,
                    "Help {:?} leaves the viewport at {size:?}: {:?}",
                    text.chars().take(40).collect::<String>(),
                    e.rect
                );
            }
        }
        drop(elements);
        assert_text_fits(&rt, "Help on a phone");
    }
}

#[test]
fn desktop_help_keeps_its_side_by_side_key_column() {
    let (_vault, mut rt) = runtime((1180.0, 780.0), &[("Alpha.md", "# Alpha\n")]);
    rt.update(|s, _| s.open_help());
    settle(&mut rt);
    assert!(!rt.state.compact(), "the default window is not a phone");
    let action = rect(&rt, "help-action-0-1");
    let key = rect(&rt, "help-key-0-1-0-label");
    assert!(
        (action[1] - key[1]).abs() < 12.0 && action[0] > key[0] + 40.0,
        "desktop Help still puts keys beside the description: {key:?} {action:?}"
    );
}

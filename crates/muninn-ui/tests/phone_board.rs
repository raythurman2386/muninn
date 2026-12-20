//! Issue #481: phone Board is touch-editable. The compact shell mounts the
//! same wrapped 48 dp toolbar as touch tablets, a palette under it, 48 dp
//! bottom controls and selection actions, a mobile text editor with Done,
//! finger-sized handles and long-press selection, all inside the canvas.
//! Touch edits mark the board dirty and save through the existing guards.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::TempVault;
use muninn_core::{Board, Shape};
use muninn_i18n::{Key as TextKey, t};
use muninn_ui::{BoardStatus, BoardTool, Density, Mode, Settings, State, on_key, poll, view};
use rune::{Env, Key, KeyEvent, Mods, Runtime, TouchPhase};

const SMOKE: &str = include_str!("../../muninn-core/tests/fixtures/board/smoke.excalidraw");

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-phone-board-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    muninn_core::testing::remove_on_thread_exit(&dir);
    dir
}

fn runtime(width: f32) -> (TempVault, Runtime<State>, PathBuf) {
    runtime_with((width, 780.0), Density::Comfortable, true)
}

fn runtime_with(
    size: (f32, f32),
    density: Density,
    touch: bool,
) -> (TempVault, Runtime<State>, PathBuf) {
    let vault = TempVault::new(&[("Alpha.md", "# Alpha\n"), ("Draw.excalidraw", SMOKE)]);
    let path = vault.path().join("Draw.excalidraw");
    let settings = Settings {
        density,
        ..Settings::default()
    };
    let state = State::with_settings(
        vault.path().to_path_buf(),
        unique_dir("state"),
        unique_dir("config"),
        settings,
    );
    let mut rt = Runtime::new(state, view, size, Env::new(true, 1.0));
    if touch {
        rt.set_touch_controls(true);
    }
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.update(|s, _| s.open_board_at(path.clone()));
    frames(&mut rt, 120);
    (vault, rt, path)
}

fn frames(rt: &mut Runtime<State>, n: usize) {
    for _ in 0..n {
        rt.frame(1.0 / 60.0);
    }
}

fn rect(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    rt.presented(key)
        .unwrap_or_else(|| panic!("missing {key}"))
        .0
}

fn element(rt: &Runtime<State>, key: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key) && !e.exiting)
        .unwrap_or_else(|| panic!("missing element {key}"))
}

fn canvas_rect(rt: &Runtime<State>) -> [f32; 4] {
    rect(rt, "board-canvas")
}

fn inside(outer: [f32; 4], _key: &str, r: [f32; 4]) -> bool {
    r[0] >= outer[0] - 1.0
        && r[1] >= outer[1] - 1.0
        && r[0] + r[2] <= outer[0] + outer[2] + 1.0
        && r[1] + r[3] <= outer[1] + outer[3] + 1.0
}

fn assert_touch_in(rt: &Runtime<State>, key: &str, outer: [f32; 4]) {
    let r = rect(rt, key);
    assert!(r[2] >= 47.5 && r[3] >= 47.5, "{key} is below 48 dp: {r:?}");
    assert!(
        inside(outer, key, r),
        "{key} leaves its container {outer:?}: {r:?}"
    );
}

fn tap(rt: &mut Runtime<State>, key: &str) {
    let touch = rt.state.touch.get();
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    if touch {
        rt.set_touch_controls(true);
    }
    rt.pointer_up(x, y);
    if touch {
        rt.set_touch_controls(true);
    }
    frames(rt, 2);
}

fn click_point(rt: &mut Runtime<State>, x: f32, y: f32) {
    rt.touch(1, TouchPhase::Started, x, y, 0.0);
    rt.frame(1.0 / 60.0);
    rt.touch(1, TouchPhase::Ended, x, y, 0.0);
    frames(rt, 2);
}

fn touch_drag(rt: &mut Runtime<State>, from: (f32, f32), to: (f32, f32)) {
    rt.touch(1, TouchPhase::Started, from.0, from.1, 0.0);
    rt.frame(1.0 / 60.0);
    for step in 1..=8 {
        let f = step as f32 / 8.0;
        rt.touch(
            1,
            TouchPhase::Moved,
            from.0 + (to.0 - from.0) * f,
            from.1 + (to.1 - from.1) * f,
            f64::from(f) * 0.16,
        );
        rt.frame(1.0 / 60.0);
    }
    rt.touch(1, TouchPhase::Ended, to.0, to.1, 0.2);
    frames(rt, 2);
}

fn canvas_point(rt: &Runtime<State>, fx: f32, fy: f32) -> (f32, f32) {
    let r = canvas_rect(rt);
    (r[0] + r[2] * fx, r[1] + r[3] * fy)
}

fn scene_window(rt: &Runtime<State>, p: [f32; 2]) -> (f32, f32) {
    let r = canvas_rect(rt);
    let s = rt.state.board_view().expect("open").screen(p);
    (r[0] + s[0], r[1] + s[1])
}

fn model(rt: &Runtime<State>) -> &Board {
    rt.state
        .board_open
        .as_ref()
        .and_then(|o| o.model.as_ref())
        .expect("model")
}

fn shape(rt: &Runtime<State>, id: &str) -> Shape {
    model(rt)
        .shape(id)
        .cloned()
        .unwrap_or_else(|| panic!("no {id}"))
}

fn selection(rt: &Runtime<State>) -> Vec<String> {
    rt.state.board_selection().to_vec()
}

fn status(rt: &Runtime<State>) -> BoardStatus {
    rt.state.board_open.as_ref().expect("open").status.clone()
}

fn shape_centre(rt: &Runtime<State>, id: &str) -> (f32, f32) {
    let b = shape(rt, id).bounds().expect("bounds");
    scene_window(
        rt,
        [((b[0] + b[2]) / 2.0) as f32, ((b[1] + b[3]) / 2.0) as f32],
    )
}

fn select(rt: &mut Runtime<State>, id: &str) {
    let (x, y) = shape_centre(rt, id);
    click_point(rt, x, y);
    assert_eq!(selection(rt), vec![id.to_owned()], "tapped {id}");
}

#[test]
fn phone_board_mounts_touch_tools_palette_controls_and_actions_inside_canvas() {
    for width in [320.0, 360.0, 390.0] {
        let (_vault, mut rt, _path) = runtime(width);
        assert!(rt.state.compact());
        let canvas = canvas_rect(&rt);
        let toolbar = rect(&rt, "board-toolbar");
        assert!(
            inside(canvas, "board-toolbar", toolbar),
            "toolbar leaves canvas at {width}: {toolbar:?} in {canvas:?}"
        );
        for key in [
            "board-tool-hand",
            "board-tool-select",
            "board-tool-link-note",
            "board-tool-rectangle",
            "board-tool-diamond",
            "board-tool-ellipse",
            "board-tool-arrow",
            "board-tool-line",
            "board-tool-freedraw",
            "board-tool-text",
            "board-palette-toggle",
        ] {
            assert_touch_in(&rt, key, canvas);
            let r = rect(&rt, key);
            assert!(
                inside(toolbar, key, r),
                "{key} leaves toolbar at {width}: {r:?} in {toolbar:?}"
            );
        }
        for key in [
            "board-undo",
            "board-redo",
            "board-zoom-out",
            "board-zoom-in",
            "board-fit",
        ] {
            assert_touch_in(&rt, key, canvas);
        }
        let controls = rect(&rt, "board-controls");
        let hint = rect(&rt, "board-hint");
        assert!(
            inside(canvas, "board-controls", controls),
            "controls leave canvas at {width}: {controls:?} in {canvas:?}"
        );
        assert!(
            inside(canvas, "board-hint", hint),
            "hint leaves canvas at {width}: {hint:?} in {canvas:?}"
        );
        assert!(
            hint[1] + hint[3] <= controls[1] + 1.0,
            "hint must sit above controls at {width}: hint {hint:?} controls {controls:?}"
        );

        // The palette mounts under the wrapped toolbar on the phone and its
        // 48 dp swatches wrap to the panel width, staying inside the canvas.
        rt.update(|s, _| s.toggle_board_palette());
        frames(&mut rt, 4);
        let palette = rect(&rt, "board-palette");
        let toolbar = rect(&rt, "board-toolbar");
        assert!(
            palette[1] >= toolbar[1] + toolbar[3] - 0.5,
            "palette overlaps toolbar at {width}: toolbar {toolbar:?} palette {palette:?}"
        );
        assert!(
            inside(canvas, "board-palette", palette),
            "palette leaves canvas at {width}: {palette:?} in {canvas:?}"
        );
        for (kind, names) in [
            (
                "stroke",
                &[
                    "black", "grey", "red", "orange", "yellow", "green", "blue", "purple",
                ][..],
            ),
            (
                "fill",
                &[
                    "transparent",
                    "grey",
                    "red",
                    "orange",
                    "yellow",
                    "green",
                    "blue",
                    "purple",
                ][..],
            ),
        ] {
            for swatch in names {
                let key = format!("board-{kind}-{swatch}");
                let r = rect(&rt, &key);
                assert!(
                    r[2] >= 47.5 && r[3] >= 47.5,
                    "{key} swatch is below 48 dp at {width}: {r:?}"
                );
                assert!(
                    inside(palette, &key, r),
                    "{key} leaves palette at {width}: {r:?} in {palette:?}"
                );
            }
        }
        let controls = rect(&rt, "board-controls");
        assert!(
            palette[1] + palette[3] <= controls[1] + 1.0,
            "palette overlaps bottom controls at {width}: palette {palette:?} controls {controls:?}"
        );
    }
}

#[test]
fn touch_action_controls_and_selection_actions_are_named() {
    let (_vault, mut rt, _path) = runtime(360.0);
    for (key, label) in [
        ("board-undo", TextKey::BoardUndo),
        ("board-redo", TextKey::BoardRedo),
        ("board-zoom-out", TextKey::BoardZoomOut),
        ("board-zoom-in", TextKey::BoardZoomIn),
    ] {
        assert_eq!(
            element(&rt, key).label.as_deref(),
            Some(t(label)),
            "{key} label"
        );
    }
    select(&mut rt, "ellipse-blue");
    let canvas = canvas_rect(&rt);
    for (key, label) in [
        ("board-selection-edit-text", TextKey::BoardEditText),
        ("board-selection-link-note", TextKey::BoardLinkTitle),
        ("board-selection-delete", TextKey::CommonDelete),
    ] {
        assert_touch_in(&rt, key, canvas);
        assert_eq!(
            element(&rt, key).label.as_deref(),
            Some(t(label)),
            "{key} label"
        );
    }
    let actions = rect(&rt, "board-selection-actions");
    let controls = rect(&rt, "board-controls");
    assert!(
        actions[1] + actions[3] <= controls[1] + 1.0,
        "selection actions overlap bottom controls: actions {actions:?} controls {controls:?}"
    );
    assert!(
        rt.find("board-hint").is_none(),
        "the hint yields to the selection bar"
    );
}

#[test]
fn touch_tools_draw_shapes_and_freehand_undo_redo_and_save() {
    let (_vault, mut rt, path) = runtime(360.0);
    let before = fs::read(&path).expect("board bytes");
    let initial = model(&rt).live_elements().count();

    tap(&mut rt, "board-tool-rectangle");
    assert_eq!(rt.state.board_tool, Some(BoardTool::Rectangle));
    let from = canvas_point(&rt, 0.20, 0.55);
    let to = canvas_point(&rt, 0.45, 0.70);
    touch_drag(&mut rt, from, to);
    assert_eq!(model(&rt).live_elements().count(), initial + 1);
    let created = model(&rt)
        .elements
        .last()
        .and_then(|e| e.id())
        .expect("rectangle id")
        .to_owned();
    assert_eq!(shape(&rt, &created).kind, muninn_core::ShapeKind::Rectangle);
    assert_eq!(status(&rt), BoardStatus::Unsaved);
    assert!(rt.state.board_dirty());

    tap(&mut rt, "board-tool-freedraw");
    assert_eq!(rt.state.board_tool, Some(BoardTool::Freedraw));
    let from = canvas_point(&rt, 0.55, 0.55);
    let to = canvas_point(&rt, 0.80, 0.68);
    touch_drag(&mut rt, from, to);
    assert_eq!(model(&rt).live_elements().count(), initial + 2);
    let freehand = model(&rt)
        .elements
        .last()
        .and_then(|e| e.id())
        .expect("freehand id")
        .to_owned();
    assert_eq!(shape(&rt, &freehand).kind, muninn_core::ShapeKind::Freedraw);

    // Bottom controls undo and redo the drawn shape.
    tap(&mut rt, "board-undo");
    assert_eq!(model(&rt).live_elements().count(), initial + 1);
    assert!(shape(&rt, &freehand).is_deleted);
    tap(&mut rt, "board-redo");
    assert_eq!(model(&rt).live_elements().count(), initial + 2);
    assert!(!shape(&rt, &freehand).is_deleted);

    // Save the phone drawing through the ordinary save path.
    rt.key(KeyEvent {
        key: Key::Command('s'),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    });
    frames(&mut rt, 2);
    assert_eq!(status(&rt), BoardStatus::Saved);
    let saved = Board::load(&path).expect("saved board");
    assert_eq!(saved.live_elements().count(), initial + 2);
    assert_ne!(fs::read(&path).expect("board bytes"), before);

    // Another touch edit autosaves through the same guarded path.
    tap(&mut rt, "board-tool-ellipse");
    let from = canvas_point(&rt, 0.30, 0.48);
    let to = canvas_point(&rt, 0.42, 0.60);
    touch_drag(&mut rt, from, to);
    assert_eq!(status(&rt), BoardStatus::Unsaved);
    assert_eq!(model(&rt).live_elements().count(), initial + 3);
    frames(&mut rt, 240);
    assert_eq!(status(&rt), BoardStatus::Saved, "autosave wrote the board");
    let autosaved = Board::load(&path).expect("autosaved board");
    assert_eq!(autosaved.live_elements().count(), initial + 3);
}

#[test]
fn touch_select_drag_moves_and_shows_finger_handles() {
    let (_vault, mut rt, _path) = runtime(360.0);
    let view = rt.state.board_view().expect("open");
    select(&mut rt, "ellipse-blue");
    assert!(rt.find("board-selection").is_some(), "selection overlay");
    assert!(rt.find("board-selection-actions").is_some());
    let before = shape(&rt, "ellipse-blue");
    let (x, y) = shape_centre(&rt, "ellipse-blue");
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    for step in 1..=8 {
        let f = step as f32 / 8.0;
        rt.pointer_move(x + 36.0 * f, y + 18.0 * f);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(x + 36.0, y + 18.0);
    frames(&mut rt, 2);
    let after = shape(&rt, "ellipse-blue");
    assert!(
        after.x > before.x + 0.5 && after.y > before.y + 0.5,
        "{after:?}"
    );
    assert_eq!(status(&rt), BoardStatus::Unsaved);
    assert_eq!(rt.state.board_view().expect("open"), view, "no pan");
    assert!(rt.find("board-selection").is_some());
    assert_eq!(selection(&rt), vec!["ellipse-blue".to_owned()]);
}

#[test]
fn touch_selection_handle_press_does_not_move_or_clear_the_selection() {
    let (_vault, mut rt, _path) = runtime(360.0);
    select(&mut rt, "ellipse-blue");
    let b = shape(&rt, "ellipse-blue").bounds().expect("bounds");
    let view = rt.state.board_view().expect("open");
    let r = canvas_rect(&rt);
    let corner = view.screen([b[0] as f32, b[1] as f32]);
    // ANCHOR: touch handles are 24 pt, so 10 pt outside the 4 pt handle
    // centre still hits the handle; desktop's 8 pt handles stop at 6 pt.
    let (x, y) = (r[0] + corner[0] - 14.0, r[1] + corner[1] - 14.0);
    click_point(&mut rt, x, y);
    assert_eq!(
        selection(&rt),
        vec!["ellipse-blue".to_owned()],
        "the finger-size handle took the press"
    );
    assert_eq!(
        status(&rt),
        BoardStatus::Clean,
        "a handle press is not an edit"
    );
    let before = shape(&rt, "ellipse-blue");
    assert_eq!(before.x, 240.0, "the element did not move");
}

#[test]
fn touch_edit_text_action_commits_with_done_and_survives_ime_inset() {
    let (_vault, mut rt, _path) = runtime(360.0);
    select(&mut rt, "text-ink");
    tap(&mut rt, "board-selection-edit-text");
    frames(&mut rt, 4);
    assert!(rt.state.board_text.is_some(), "edit text opened the editor");
    assert!(rt.find("board-text-editor").is_some());
    let canvas = canvas_rect(&rt);
    assert_touch_in(&rt, "board-text-done", canvas);

    // The soft keyboard shrinks the canvas; Done stays above the controls and
    // both the field and Done remain inside the canvas.
    rt.set_keyboard_inset(140.0);
    frames(&mut rt, 12);
    let canvas = canvas_rect(&rt);
    let editor = rect(&rt, "board-text-editor");
    assert!(
        inside(canvas, "board-text-editor", editor),
        "editor leaves canvas with IME inset: {editor:?} in {canvas:?}"
    );
    assert_touch_in(&rt, "board-text-done", canvas);
    let done = rect(&rt, "board-text-done");
    let controls = rect(&rt, "board-controls");
    assert!(
        done[1] + done[3] <= controls[1] + 1.0,
        "Done overlaps controls: done {done:?} controls {controls:?}"
    );
    assert!(
        editor[1] + editor[3] <= done[1] + 1.0,
        "editor overlaps Done with the IME up: editor {editor:?} done {done:?}"
    );
    assert!(
        rt.find("board-toolbar").is_none(),
        "the toolbar yields to the editor and keyboard"
    );
    assert!(
        rt.find("board-surface-title").is_none(),
        "the board heading yields to the editor and keyboard"
    );

    for ch in "!".chars() {
        rt.key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    }
    frames(&mut rt, 2);
    assert!(
        rt.state.board_text_field.text.ends_with('!'),
        "typing reaches the editor: {:?}",
        rt.state.board_text_field.text
    );
    tap(&mut rt, "board-text-done");
    frames(&mut rt, 4);
    assert!(rt.state.board_text.is_none(), "Done closed the editor");
    assert!(rt.find("board-text-editor").is_none());
    assert!(rt.find("board-text-done").is_none());
    let body = shape(&rt, "text-ink").text.expect("text body");
    assert!(body.text.contains("Muninn board!"), "{:?}", body.text);
    assert_eq!(status(&rt), BoardStatus::Unsaved);
}

#[test]
fn touch_edit_text_action_labels_a_shape_container() {
    let (_vault, mut rt, _path) = runtime(360.0);
    select(&mut rt, "rect-red");
    tap(&mut rt, "board-selection-edit-text");
    frames(&mut rt, 4);
    assert!(
        rt.state
            .board_text
            .as_ref()
            .is_some_and(|target| target.container.as_deref() == Some("rect-red")),
        "the editor targets the selected shape's label"
    );
    for ch in "Label".chars() {
        rt.key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    }
    frames(&mut rt, 2);
    tap(&mut rt, "board-text-done");
    frames(&mut rt, 4);
    let label = model(&rt)
        .bound_label("rect-red")
        .expect("the shape gained a label");
    assert_eq!(label.text.as_ref().map(|t| t.text.as_str()), Some("Label"));
    assert_eq!(status(&rt), BoardStatus::Unsaved);
}

#[test]
fn touch_delete_and_undo_redo_actions_work_on_selection() {
    let (_vault, mut rt, _path) = runtime(360.0);
    select(&mut rt, "ellipse-blue");
    tap(&mut rt, "board-selection-delete");
    frames(&mut rt, 2);
    assert!(shape(&rt, "ellipse-blue").is_deleted);
    assert!(selection(&rt).is_empty());
    assert!(rt.find("board-selection-actions").is_none());
    assert_eq!(status(&rt), BoardStatus::Unsaved);

    tap(&mut rt, "board-undo");
    frames(&mut rt, 2);
    assert!(!shape(&rt, "ellipse-blue").is_deleted);
    assert_eq!(selection(&rt), vec!["ellipse-blue".to_owned()]);
    assert!(rt.find("board-selection-actions").is_some());

    tap(&mut rt, "board-redo");
    frames(&mut rt, 2);
    assert!(shape(&rt, "ellipse-blue").is_deleted);
}

#[test]
fn touch_palette_swatch_recolours_selection() {
    let (_vault, mut rt, _path) = runtime(360.0);
    select(&mut rt, "ellipse-blue");
    tap(&mut rt, "board-palette-toggle");
    frames(&mut rt, 4);
    assert!(rt.find("board-palette").is_some());
    tap(&mut rt, "board-stroke-red");
    frames(&mut rt, 4);
    assert!(
        rt.find("board-palette").is_none(),
        "picking a colour closes it"
    );
    assert_eq!(shape(&rt, "ellipse-blue").stroke_color, "#e03131");
    assert_eq!(selection(&rt), vec!["ellipse-blue".to_owned()]);
    assert!(rt.find("board-selection-actions").is_some());
    assert_eq!(status(&rt), BoardStatus::Unsaved);
}

#[test]
fn touch_link_note_action_opens_prompt_links_and_shows_status() {
    let (_vault, mut rt, _path) = runtime(360.0);
    select(&mut rt, "rect-red");
    tap(&mut rt, "board-selection-link-note");
    frames(&mut rt, 4);
    assert!(rt.find("board-note-link-prompt").is_some());
    let canvas = canvas_rect(&rt);
    assert_touch_in(&rt, "board-note-link-field", canvas);
    for ch in "Alpha".chars() {
        rt.key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    }
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    frames(&mut rt, 4);
    assert!(rt.find("board-note-link-prompt").is_none());
    let link = shape(&rt, "rect-red")
        .extra
        .get("link")
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .expect("link written");
    assert!(link.contains("Alpha"), "linked note target: {link}");
    assert!(rt.find("board-selection-actions").is_some());
    let status_hint = element(&rt, "board-link-status");
    assert!(
        status_hint
            .text
            .as_deref()
            .is_some_and(|text| text.contains("Alpha")),
        "link status names the note: {:?}",
        status_hint.text
    );
    assert_eq!(status(&rt), BoardStatus::Unsaved);
}

#[test]
fn long_press_selects_with_finger_slop_and_touching_outside_clears() {
    let (_vault, mut rt, _path) = runtime(360.0);
    let b = shape(&rt, "ellipse-blue").bounds().expect("bounds");
    let view = rt.state.board_view().expect("open");
    let r = canvas_rect(&rt);
    let cy = (b[1] + b[3]) / 2.0;
    let left = view.screen([b[0] as f32, cy as f32]);
    // 16 screen points outside the ellipse is beyond the 8 pt desktop hit
    // slop but within the 24 pt touch long-press slop.
    let px = r[0] + left[0] - 16.0;
    let py = r[1] + left[1];
    rt.touch(1, TouchPhase::Started, px, py, 0.0);
    rt.frame(0.0);
    rt.frame(0.6);
    assert_eq!(
        selection(&rt),
        vec!["ellipse-blue".to_owned()],
        "long press selects with generous finger slop"
    );
    assert!(rt.find("board-selection").is_some());
    assert!(rt.find("board-selection-actions").is_some());
    rt.touch(1, TouchPhase::Ended, px, py, 0.6);
    frames(&mut rt, 2);

    // Tapping empty canvas dismisses the selection and its action bar.
    let (ex, ey) = scene_window(&rt, [720.0, 220.0]);
    click_point(&mut rt, ex, ey);
    assert!(selection(&rt).is_empty());
    assert!(rt.find("board-selection-actions").is_none());
    assert_eq!(status(&rt), BoardStatus::Clean, "selecting is not an edit");
}

#[test]
fn phone_keyboard_tool_and_edit_keys_work_and_escape_clears() {
    let (_vault, mut rt, _path) = runtime(360.0);
    rt.key(KeyEvent {
        key: Key::Text("r".into()),
        mods: Mods::default(),
    });
    frames(&mut rt, 2);
    assert_eq!(rt.state.board_tool, Some(BoardTool::Rectangle));
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    frames(&mut rt, 2);
    assert_eq!(rt.state.board_tool, None);

    select(&mut rt, "ellipse-blue");
    rt.key(KeyEvent {
        key: Key::Delete,
        mods: Mods::default(),
    });
    frames(&mut rt, 2);
    assert!(shape(&rt, "ellipse-blue").is_deleted);
    rt.key(KeyEvent {
        key: Key::Command('z'),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    });
    frames(&mut rt, 2);
    assert!(!shape(&rt, "ellipse-blue").is_deleted);

    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    frames(&mut rt, 2);
    assert!(selection(&rt).is_empty());
    assert_eq!(rt.state.mode, Mode::Board);
}

#[test]
fn desktop_board_keeps_its_editing_tools_and_desktop_controls() {
    let (_vault, rt, _path) = runtime_with((1180.0, 780.0), Density::Comfortable, false);
    assert!(!rt.state.compact());
    assert!(!rt.state.touch_chrome());
    assert!(rt.find("board-tool-rectangle").is_some());
    assert!(rt.find("board-palette-toggle").is_some());
    assert!(
        rt.find("board-undo").is_none(),
        "desktop bottom shelf unchanged"
    );
    assert!(
        rt.find("board-redo").is_none(),
        "desktop bottom shelf unchanged"
    );
    assert!(rt.find("board-hint").is_some());
    let rect_btn = rect(&rt, "board-tool-rectangle");
    assert!(rect_btn[2] <= 30.5 && rect_btn[3] <= 30.5, "{rect_btn:?}");
    let zoom = rect(&rt, "board-zoom-in");
    assert!(zoom[2] <= 24.5 && zoom[3] <= 24.5, "{zoom:?}");
}

#[test]
fn density_changes_board_toolbar_spacing_and_keeps_phone_targets() {
    let mut pads = Vec::new();
    let mut gaps = Vec::new();
    for density in Density::ALL {
        let (_vault, rt, _path) = runtime_with((360.0, 780.0), density, true);
        let canvas = canvas_rect(&rt);
        let toolbar = rect(&rt, "board-toolbar");
        let hand = rect(&rt, "board-tool-hand");
        let select = rect(&rt, "board-tool-select");
        pads.push((hand[0] - toolbar[0], hand[1] - toolbar[1]));
        gaps.push(select[0] - (hand[0] + hand[2]));
        for key in [
            "board-tool-hand",
            "board-tool-select",
            "board-tool-rectangle",
            "board-tool-text",
            "board-palette-toggle",
            "board-undo",
            "board-redo",
            "board-zoom-out",
            "board-zoom-in",
            "board-fit",
        ] {
            assert_touch_in(&rt, key, canvas);
        }
    }
    assert_ne!(pads[0], pads[1], "compact vs comfortable toolbar padding");
    assert_ne!(pads[1], pads[2], "comfortable vs spacious toolbar padding");
    assert_ne!(gaps[0], gaps[1], "compact vs comfortable toolbar gap");
    assert_ne!(gaps[1], gaps[2], "comfortable vs spacious toolbar gap");
}

#[test]
fn short_landscape_touch_board_keeps_chrome_inside_the_canvas() {
    for (w, h) in [(568.0, 320.0), (780.0, 360.0), (640.0, 360.0)] {
        let (_vault, mut rt, _path) = runtime_with((w, h), Density::Comfortable, true);
        assert!(rt.state.compact(), "{w}x{h} uses the phone shell");
        assert!(
            rt.find("board-surface-title").is_none(),
            "short landscape hides the board heading at {w}x{h}"
        );
        assert!(
            rt.find("board-hint").is_none(),
            "short landscape drops the hint at {w}x{h}"
        );
        let canvas = canvas_rect(&rt);
        assert!(
            canvas[3] >= 120.0,
            "short landscape canvas is too short at {w}x{h}: {canvas:?}"
        );
        let toolbar = rect(&rt, "board-toolbar");
        let controls = rect(&rt, "board-controls");
        assert!(
            inside(canvas, "board-toolbar", toolbar),
            "toolbar leaves canvas at {w}x{h}: {toolbar:?} in {canvas:?}"
        );
        assert!(
            inside(canvas, "board-controls", controls),
            "controls leave canvas at {w}x{h}: {controls:?} in {canvas:?}"
        );
        assert!(
            toolbar[1] + toolbar[3] <= controls[1] + 1.0,
            "toolbar overlaps controls at {w}x{h}: toolbar {toolbar:?} controls {controls:?}"
        );
        for key in [
            "board-tool-hand",
            "board-tool-select",
            "board-tool-rectangle",
            "board-palette-toggle",
            "board-undo",
            "board-redo",
            "board-zoom-out",
            "board-zoom-in",
            "board-fit",
        ] {
            assert!(
                inside(canvas, key, rect(&rt, key)),
                "{key} leaves canvas at {w}x{h}"
            );
        }

        // The palette opens between the toolbar and the bottom edge and
        // scrolls inside that space instead of covering the canvas.
        tap(&mut rt, "board-palette-toggle");
        frames(&mut rt, 4);
        let palette = rect(&rt, "board-palette");
        assert!(
            palette[1] >= toolbar[1] + toolbar[3] - 0.5,
            "palette overlaps toolbar at {w}x{h}: toolbar {toolbar:?} palette {palette:?}"
        );
        assert!(
            inside(canvas, "board-palette", palette),
            "palette leaves canvas at {w}x{h}: {palette:?} in {canvas:?}"
        );
        assert!(
            palette[1] + palette[3] <= canvas[1] + canvas[3] + 1.0,
            "palette runs past the canvas bottom at {w}x{h}: {palette:?} in {canvas:?}"
        );
        assert!(
            rt.find("board-controls").is_none(),
            "the short-landscape palette owns the space above the bottom edge at {w}x{h}"
        );
        tap(&mut rt, "board-stroke-red");
        frames(&mut rt, 4);
        assert!(
            rt.find("board-palette").is_none(),
            "picking a swatch closes the palette at {w}x{h}"
        );
        assert!(
            rt.find("board-controls").is_some(),
            "controls return after the palette closes at {w}x{h}"
        );

        // Selection actions share the bottom row with the controls.
        select(&mut rt, "ellipse-blue");
        let actions = rect(&rt, "board-selection-actions");
        let controls = rect(&rt, "board-controls");
        assert!(
            inside(canvas, "board-selection-actions", actions),
            "selection actions leave canvas at {w}x{h}: {actions:?}"
        );
        assert!(
            actions[0] + actions[2] <= controls[0] + 0.5,
            "selection actions overlap controls at {w}x{h}: actions {actions:?} controls {controls:?}"
        );
        for key in [
            "board-selection-edit-text",
            "board-selection-link-note",
            "board-selection-delete",
        ] {
            assert_touch_in(&rt, key, canvas);
        }

        // Done shares that row while the text editor sits above it.
        select(&mut rt, "text-ink");
        tap(&mut rt, "board-selection-edit-text");
        frames(&mut rt, 4);
        let editor = rect(&rt, "board-text-editor");
        let done = rect(&rt, "board-text-done");
        let controls = rect(&rt, "board-controls");
        assert!(
            inside(canvas, "board-text-editor", editor),
            "text editor leaves canvas at {w}x{h}: {editor:?} in {canvas:?}"
        );
        assert_touch_in(&rt, "board-text-done", canvas);
        assert!(
            done[0] + done[2] <= controls[0] + 0.5,
            "Done overlaps controls at {w}x{h}: done {done:?} controls {controls:?}"
        );
        assert!(
            editor[1] + editor[3] <= done[1] + 1.0,
            "editor overlaps Done at {w}x{h}: editor {editor:?} done {done:?}"
        );
    }
}

#[test]
fn touch_edit_text_is_only_offered_when_it_can_act() {
    let (_vault, mut rt, _path) = runtime(360.0);
    for id in ["line-green", "freedraw-orange"] {
        select(&mut rt, id);
        assert!(
            rt.find("board-selection-edit-text").is_none(),
            "Edit text must be hidden for {id}"
        );
        assert!(rt.find("board-selection-link-note").is_some());
        assert!(rt.find("board-selection-delete").is_some());
    }
    rt.update(|s, _| {
        s.set_board_selection(vec!["rect-red".to_owned(), "ellipse-blue".to_owned()]);
    });
    frames(&mut rt, 2);
    assert!(
        rt.find("board-selection-edit-text").is_none(),
        "Edit text must be hidden for a multi-selection"
    );
    rt.update(|s, _| s.set_board_selection(vec!["ellipse-blue".to_owned()]));
    frames(&mut rt, 2);
    assert!(
        rt.find("board-selection-edit-text").is_some(),
        "a container shape can be given a label"
    );
    select(&mut rt, "text-ink");
    assert!(
        rt.find("board-selection-edit-text").is_some(),
        "a text element can be edited"
    );
}

#[test]
fn touch_multiline_text_editor_grows_and_stays_above_done() {
    let (_vault, mut rt, _path) = runtime(360.0);
    for _ in 0..3 {
        tap(&mut rt, "board-zoom-in");
    }
    select(&mut rt, "text-ink");
    tap(&mut rt, "board-selection-edit-text");
    frames(&mut rt, 4);
    let one_line = rect(&rt, "board-text-editor");
    for line in ["second", "third", "fourth"] {
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        for ch in line.chars() {
            rt.key(KeyEvent {
                key: Key::Text(ch.to_string()),
                mods: Mods::default(),
            });
            rt.frame(1.0 / 60.0);
        }
    }
    frames(&mut rt, 4);
    assert!(
        rt.state.board_text_field.text.contains('\n'),
        "Enter added a newline: {:?}",
        rt.state.board_text_field.text
    );
    let editor = rect(&rt, "board-text-editor");
    let canvas = canvas_rect(&rt);
    let done = rect(&rt, "board-text-done");
    let controls = rect(&rt, "board-controls");
    assert!(
        editor[3] >= one_line[3] + 8.0,
        "multi-line editor grew: one line {one_line:?} multi {editor:?}"
    );
    assert!(
        inside(canvas, "board-text-editor", editor),
        "multi-line editor leaves canvas: {editor:?} in {canvas:?}"
    );
    assert!(
        editor[1] + editor[3] <= done[1] + 1.0,
        "multi-line editor overlaps Done: editor {editor:?} done {done:?}"
    );
    assert!(
        done[1] + done[3] <= controls[1] + 1.0,
        "Done overlaps controls: done {done:?} controls {controls:?}"
    );
    tap(&mut rt, "board-text-done");
    frames(&mut rt, 4);
    let body = shape(&rt, "text-ink").text.expect("text body");
    assert!(
        body.text.contains('\n'),
        "newline committed: {:?}",
        body.text
    );
}

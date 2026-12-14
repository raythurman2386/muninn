//! Phone Board is view-only: pan and zoom work, but no tool, palette, inline
//! text editor or edit handle is mounted, and a drag cannot write the file.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use muninn_core::testing::TempVault;
use muninn_i18n::{Key as TextKey, t};
use muninn_ui::{Density, Settings, State, on_key, poll, view};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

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
    runtime_with_density((width, 780.0), Density::Comfortable)
}

fn runtime_with_density(
    size: (f32, f32),
    density: Density,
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
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.update(|s, _| s.open_board_at(path.clone()));
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }
    (vault, rt, path)
}

fn frames(rt: &mut Runtime<State>, n: usize) {
    for _ in 0..n {
        rt.frame(1.0 / 60.0);
    }
}

#[test]
fn phone_board_mounts_only_view_controls() {
    let (_vault, rt, _path) = runtime(390.0);
    assert!(rt.state.compact());
    assert!(rt.find("board-toolbar").is_some());
    assert!(rt.find("board-tool-hand").is_some());
    assert!(rt.find("board-fit").is_some());
    assert!(
        rt.find("board-tool-rectangle").is_none(),
        "no drawing tools"
    );
    assert!(rt.find("board-palette-toggle").is_none(), "no palette");
    for key in ["board-tool-hand", "board-fit"] {
        let e = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"));
        assert!(
            e.rect[2] >= 48.0 && e.rect[3] >= 48.0,
            "{key}: {:?}",
            e.rect
        );
    }
}

#[test]
fn phone_board_drag_pans_without_writing() {
    let (_vault, mut rt, path) = runtime(390.0);
    let before = fs::read(&path).expect("board bytes");
    let rect = rt.presented("board-canvas").expect("canvas").0;
    let (x, y) = (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
    rt.pointer_down(x, y);
    frames(&mut rt, 1);
    for i in 1..=6 {
        rt.pointer_move(x + 10.0 * i as f32, y + 6.0 * i as f32);
        frames(&mut rt, 1);
    }
    rt.pointer_up(x + 60.0, y + 36.0);
    frames(&mut rt, 20);
    assert_eq!(
        fs::read(&path).expect("board bytes"),
        before,
        "phone drag did not write"
    );
}

#[test]
fn editing_keys_cannot_write_on_phone() {
    let (_vault, mut rt, path) = runtime(390.0);
    let before = fs::read(&path).expect("board bytes");
    rt.key(KeyEvent {
        key: Key::Delete,
        mods: Mods::default(),
    });
    frames(&mut rt, 2);
    rt.key(KeyEvent {
        key: Key::Command('z'),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    });
    frames(&mut rt, 2);
    rt.key(KeyEvent {
        key: Key::Text("d".into()),
        mods: Mods::default(),
    });
    frames(&mut rt, 20);
    assert_eq!(
        fs::read(&path).expect("board bytes"),
        before,
        "no edit by key"
    );
}

#[test]
fn desktop_board_keeps_its_editing_tools() {
    let (_vault, rt, _path) = runtime(1180.0);
    assert!(!rt.state.compact());
    assert!(rt.find("board-tool-rectangle").is_some());
    assert!(rt.find("board-palette-toggle").is_some());
}

#[test]
fn tool_keys_cannot_start_a_drawing_on_phone() {
    let (_vault, mut rt, path) = runtime(390.0);
    let before = fs::read(&path).expect("board bytes");
    rt.key(KeyEvent {
        key: Key::Text("r".into()),
        mods: Mods::default(),
    });
    frames(&mut rt, 6);
    assert!(rt.find("board-tool-rectangle").is_none());
    assert_eq!(
        fs::read(&path).expect("board bytes"),
        before,
        "no draw by key"
    );
}

fn rect(rt: &Runtime<State>, key: &str) -> [f32; 4] {
    rt.presented(key)
        .unwrap_or_else(|| panic!("missing {key}"))
        .0
}

#[test]
fn phone_hint_sits_above_the_zoom_controls() {
    let (_vault, rt, _path) = runtime(390.0);
    let hint = rect(&rt, "board-hint");
    let controls = rect(&rt, "board-controls");
    let bottom = hint[1] + hint[3];
    assert!(
        bottom <= controls[1] + 1.0,
        "the hint must not paint over the controls: hint {hint:?} controls {controls:?}"
    );
}

#[test]
fn board_zoom_controls_have_distinct_names() {
    let (_vault, rt, _path) = runtime(390.0);
    let named = |key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .and_then(|e| e.label)
            .unwrap_or_else(|| panic!("missing {key}"))
    };
    assert_eq!(named("board-zoom-in"), t(TextKey::BoardZoomIn));
    assert_eq!(named("board-zoom-out"), t(TextKey::BoardZoomOut));
    assert_ne!(t(TextKey::BoardZoomIn), t(TextKey::BoardZoomOut));
}

#[test]
fn density_changes_board_toolbar_spacing_and_keeps_phone_targets() {
    for size in [(360.0, 780.0), (840.0, 640.0)] {
        let mut spacing: Vec<(f32, f32, f32)> = Vec::new();
        for density in Density::ALL {
            let (_vault, mut rt, _path) = runtime_with_density(size, density);
            frames(&mut rt, 60);
            let toolbar = rect(&rt, "board-toolbar");
            let hand = rect(&rt, "board-tool-hand");
            let pad = (hand[0] - toolbar[0], hand[1] - toolbar[1]);
            if size.0 < 600.0 {
                let fit = rect(&rt, "board-fit");
                for (key, r) in [("board-tool-hand", hand), ("board-fit", fit)] {
                    assert!(
                        r[2] >= 48.0 && r[3] >= 48.0,
                        "{key} lost its 48 pt target under {density:?} at {size:?}: {r:?}"
                    );
                }
                let gap = fit[0] - (hand[0] + hand[2]);
                spacing.push((pad.0, pad.1, gap));
            } else {
                spacing.push((pad.0, pad.1, toolbar[2]));
            }
        }
        if size.0 < 600.0 {
            assert_ne!(spacing[0], spacing[1], "compact vs comfortable at {size:?}");
            assert_ne!(
                spacing[1], spacing[2],
                "comfortable vs spacious at {size:?}"
            );
        } else {
            assert_ne!(
                spacing[1], spacing[2],
                "comfortable vs spacious toolbar at {size:?}"
            );
        }
    }
}

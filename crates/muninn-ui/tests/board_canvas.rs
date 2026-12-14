//! Board slice 3: the read-only board canvas and its camera, headless.
//!
//! The camera is checked through `State::board_view` (scene → canvas
//! points) and the drawn rect of the world element, so a test sees the same
//! placement the screen does.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use muninn_core::testing::TempVault;
use muninn_ui::{BoardView, Density, Mode, Settings, State, on_key, poll, view};
use rune::{Env, Key, KeyEvent, Mods, Runtime, WheelEvent};

const SMOKE: &str = include_str!("../../muninn-core/tests/fixtures/board/smoke.excalidraw");
const EMPTY: &str = r#"{"type":"excalidraw","version":2}"#;

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-board-canvas-{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("temp dir");
    muninn_core::testing::remove_on_thread_exit(&dir);
    dir
}

fn vault() -> TempVault {
    TempVault::new(&[
        ("Alpha.md", "# Alpha\n"),
        ("Smoke.excalidraw", SMOKE),
        ("sketches/Empty.excalidraw", EMPTY),
        ("sketches/Broken.excalidraw", "{ not json"),
    ])
}

struct Session {
    rt: Runtime<State>,
    config: PathBuf,
    state_home: PathBuf,
}

fn launch(root: &Path, config: &Path, state_home: &Path) -> Runtime<State> {
    launch_at(root, config, state_home, (1180.0, 780.0))
}

fn launch_at(root: &Path, config: &Path, state_home: &Path, size: (f32, f32)) -> Runtime<State> {
    let state = State::with_settings(
        root.to_path_buf(),
        state_home.to_path_buf(),
        config.to_path_buf(),
        Settings::load_from(config),
    );
    runtime(state, size)
}

fn launch_at_density(
    root: &Path,
    config: &Path,
    state_home: &Path,
    size: (f32, f32),
    density: Density,
) -> Runtime<State> {
    let mut settings = Settings::load_from(config);
    settings.density = density;
    let state = State::with_settings(
        root.to_path_buf(),
        state_home.to_path_buf(),
        config.to_path_buf(),
        settings,
    );
    runtime(state, size)
}

/// A launch whose scan yields one granule per tick, so the loading page is
/// still up after the first frame. Only the mid-scan board tests need it.
fn launch_chunked(root: &Path, config: &Path, state_home: &Path) -> Runtime<State> {
    let mut state = State::with_settings(
        root.to_path_buf(),
        state_home.to_path_buf(),
        config.to_path_buf(),
        Settings::load_from(config),
    );
    // Mid-scan state must be reachable: the read budget finishes this fixture
    // in the first frame's poll.
    state.set_scan_budget(Duration::ZERO);
    runtime(state, (1180.0, 780.0))
}

fn runtime(state: State, size: (f32, f32)) -> Runtime<State> {
    let mut rt = Runtime::new(state, view, size, Env::new(true, 2.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt
}

fn fresh(tmp: &TempVault) -> Session {
    let (config, state_home) = (unique_dir("config"), unique_dir("state"));
    let rt = launch(tmp.path(), &config, &state_home);
    Session {
        rt,
        config,
        state_home,
    }
}

fn fresh_chunked(tmp: &TempVault) -> Session {
    let (config, state_home) = (unique_dir("config"), unique_dir("state"));
    let rt = launch_chunked(tmp.path(), &config, &state_home);
    Session {
        rt,
        config,
        state_home,
    }
}

fn frames(rt: &mut Runtime<State>, n: usize) {
    for _ in 0..n {
        rt.frame(1.0 / 60.0);
    }
}

fn plain(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        mods: Mods::default(),
    }
}

fn command(c: char) -> KeyEvent {
    KeyEvent {
        key: Key::Command(c),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    }
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(rt, 2);
}

/// Enter Board and open the board titled `title` from the header picker.
fn open(rt: &mut Runtime<State>, title: &str) {
    if rt.state.mode != Mode::Board {
        rt.key(command('4'));
        frames(rt, 2);
    }
    let i = rt
        .state
        .boards
        .iter()
        .position(|b| b.file.title == title)
        .unwrap_or_else(|| panic!("no board {title}"));
    // #188: the list floats under its button; open it, then pick the row.
    click(rt, "board-picker");
    click(rt, &format!("board-row-{i}"));
    // The canvas reports its size once its entry settles; the fit follows.
    frames(rt, 60);
}

fn canvas_rect(rt: &Runtime<State>) -> [f32; 4] {
    rt.presented("board-canvas").expect("board canvas").0
}

fn view_of(rt: &Runtime<State>) -> BoardView {
    rt.state.board_view().expect("an open board")
}

fn near(a: [f32; 2], b: [f32; 2], tol: f32) -> bool {
    (a[0] - b[0]).abs() <= tol && (a[1] - b[1]).abs() <= tol
}

fn bounds(rt: &Runtime<State>) -> [f32; 4] {
    let open = rt.state.board_open.as_ref().expect("open");
    open.scene.as_ref().expect("scene").bounds.expect("bounds")
}

#[test]
fn the_canvas_takes_the_width_the_page_rail_used_to_hold() {
    // #188: 1180×780 used to give 868×597 (a 240 pt list and a 16 pt gap);
    // 840×560 gave 528×377. The header picker reclaims both.
    let tmp = vault();
    for (size, want) in [
        ((1180.0, 780.0), [1124.0, 597.0]),
        ((840.0, 560.0), [784.0, 377.0]),
    ] {
        let (config, state_home) = (unique_dir("config"), unique_dir("state"));
        let mut rt = launch_at(tmp.path(), &config, &state_home, size);
        open(&mut rt, "Smoke");
        let rect = canvas_rect(&rt);
        assert_eq!(
            (rect[0], rect[2], rect[3]),
            (28.0, want[0], want[1]),
            "{size:?}"
        );
    }
    // The app sidebar keeps the page honest when it is reopened on Board.
    let (config, state_home) = (unique_dir("config"), unique_dir("state"));
    let mut rt = launch(tmp.path(), &config, &state_home);
    open(&mut rt, "Smoke");
    rt.update(|s, _| s.toggle_sidebar());
    frames(&mut rt, 90);
    let rect = canvas_rect(&rt);
    assert_eq!((rect[2], rect[3]), (865.0, 597.0), "{rect:?}");
}

#[test]
fn opening_a_board_fits_its_drawing_in_the_canvas() {
    let tmp = vault();
    let mut s = fresh(&tmp);
    open(&mut s.rt, "Smoke");
    let rt = &s.rt;
    let open = rt.state.board_open.as_ref().unwrap();
    let scene = open.scene.as_ref().unwrap();
    assert_eq!(
        (scene.drawn, scene.outlined),
        (7, 0),
        "every smoke element is drawn"
    );
    assert_eq!(scene.texts.len(), 1);
    assert_eq!(scene.texts[0].lines, ["Muninn board"]);

    let canvas = canvas_rect(rt);
    let view = view_of(rt);
    let b = bounds(rt);
    // The content's centre sits at the canvas's centre.
    let centre = view.screen([(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0]);
    assert!(
        near(centre, [canvas[2] / 2.0, canvas[3] / 2.0], 0.5),
        "{centre:?} {canvas:?}"
    );
    assert_eq!(view, BoardView::fitted(Some(b), [canvas[2], canvas[3]]));

    // The world element is drawn where the camera says (Rune scales it
    // about its centre; the camera accounts for that).
    let world = rt.presented("board-world").unwrap().0;
    let top_left = view.screen(scene.origin);
    assert!(
        near(
            [world[0], world[1]],
            [canvas[0] + top_left[0], canvas[1] + top_left[1]],
            0.6
        ),
        "{world:?}"
    );
    assert!((world[2] - scene.size[0] * view.zoom).abs() < 0.6);
    assert!(rt.find("board-text-0").is_some());
    assert_eq!(rt.find("board-placeholder"), None);
}

#[test]
fn a_drag_pans_and_the_wheel_zooms_about_the_pointer() {
    let tmp = vault();
    let mut s = fresh(&tmp);
    open(&mut s.rt, "Smoke");
    let rt = &mut s.rt;
    let canvas = canvas_rect(rt);
    let probe = [100.0, 50.0];
    let before = view_of(rt).screen(probe);

    // A plain drag on empty canvas is the marquee since slice 5; the hand
    // tool (`H`) pans.
    rt.key(plain(Key::Text("h".into())));
    let (x, y) = (canvas[0] + 200.0, canvas[1] + 150.0);
    rt.pointer_down(x, y);
    for step in 1..=10 {
        let f = step as f32 / 10.0;
        rt.pointer_move(x + 120.0 * f, y + 60.0 * f);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(x + 120.0, y + 60.0);
    frames(rt, 2);
    let after = view_of(rt).screen(probe);
    assert!(
        near(after, [before[0] + 120.0, before[1] + 60.0], 0.01),
        "{before:?} → {after:?}"
    );
    let saved = Settings::load_from(&s.config).board.expect("saved board");
    assert_eq!(saved.rel, "Smoke.excalidraw");
    assert_eq!(saved.view, Some(view_of(rt)), "a drag end saves the view");

    // Wheel down (dy < 0 in Rune) zooms in, as in Graph; the scene point
    // under the pointer stays put.
    let (px, py) = (canvas[0] + 300.0, canvas[1] + 200.0);
    let local = [px - canvas[0], py - canvas[1]];
    let under = view_of(rt).scene(local);
    let zoom = view_of(rt).zoom;
    rt.wheel_event(WheelEvent::new(0.0, -40.0).at(px, py));
    frames(rt, 1);
    let v = view_of(rt);
    assert!((v.zoom - zoom * 1.08).abs() < 1e-4, "{} {}", v.zoom, zoom);
    assert!(near(v.scene(local), under, 0.01), "pointer point moved");
    rt.wheel_event(WheelEvent::new(0.0, 40.0).at(px, py));
    frames(rt, 1);
    assert!((view_of(rt).zoom - zoom * 1.08 * 0.93).abs() < 1e-4);

    // Shift+wheel pans instead.
    let z = view_of(rt).zoom;
    let at = view_of(rt).screen(probe);
    rt.wheel_event(WheelEvent::new(0.0, 30.0).at(px, py).mods(Mods {
        shift: true,
        ..Mods::default()
    }));
    frames(rt, 1);
    assert_eq!(view_of(rt).zoom, z);
    assert!(near(view_of(rt).screen(probe), [at[0], at[1] + 30.0], 0.01));
}

#[test]
fn keys_and_buttons_zoom_pan_and_fit() {
    let tmp = vault();
    let mut s = fresh(&tmp);
    open(&mut s.rt, "Smoke");
    let rt = &mut s.rt;
    let canvas = canvas_rect(rt);
    let fitted = view_of(rt);
    let mid = [canvas[2] / 2.0, canvas[3] / 2.0];
    let at_mid = fitted.scene(mid);

    rt.key(plain(Key::Text("+".into())));
    frames(rt, 40);
    assert!((view_of(rt).zoom - fitted.zoom * 1.25).abs() < 1e-4);
    assert!(
        near(view_of(rt).scene(mid), at_mid, 0.01),
        "+ zooms about the centre"
    );
    rt.key(plain(Key::Text("-".into())));
    frames(rt, 40);
    assert!((view_of(rt).zoom - fitted.zoom).abs() < 1e-4);

    let p = view_of(rt).screen([0.0, 0.0]);
    rt.key(plain(Key::Right));
    rt.key(plain(Key::Down));
    frames(rt, 40);
    assert!(near(
        view_of(rt).screen([0.0, 0.0]),
        [p[0] - 60.0, p[1] - 60.0],
        0.01
    ));

    click(rt, "board-zoom-in");
    frames(rt, 40);
    assert!(view_of(rt).zoom > fitted.zoom * 1.2);
    rt.key(plain(Key::Text("0".into())));
    frames(rt, 40);
    assert_eq!(view_of(rt), fitted, "0 refits");
    click(rt, "board-zoom-out");
    click(rt, "board-fit");
    frames(rt, 40);
    assert_eq!(view_of(rt), fitted, "the fit button refits");
}

#[test]
fn leaving_board_keeps_the_view_and_rereads_the_file() {
    let tmp = vault();
    let mut s = fresh(&tmp);
    open(&mut s.rt, "Smoke");
    let rt = &mut s.rt;
    rt.key(plain(Key::Left));
    rt.key(plain(Key::Text("+".into())));
    frames(rt, 40);
    let moved = view_of(rt);

    rt.key(command('1'));
    frames(rt, 2);
    assert_eq!(rt.state.mode, Mode::Editor);
    assert!(rt.find("board-canvas").is_none());
    // Another app adds an element while Board is hidden.
    let path = tmp.path().join("Smoke.excalidraw");
    let mut scene: serde_json::Value = serde_json::from_str(SMOKE).unwrap();
    scene["elements"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "type": "rectangle", "id": "added", "x": 900, "y": 400, "width": 60, "height": 40
        }));
    fs::write(&path, scene.to_string()).unwrap();

    rt.key(command('4'));
    frames(rt, 3);
    let open = rt.state.board_open.as_ref().unwrap();
    assert_eq!(
        open.scene.as_ref().unwrap().drawn,
        8,
        "the file was read again"
    );
    assert_eq!(view_of(rt), moved, "the view did not move");
    // Muninn only read the board.
    assert_eq!(fs::read_to_string(&path).unwrap(), scene.to_string());
}

#[test]
fn each_board_keeps_its_view_for_the_session() {
    let tmp = vault();
    let mut s = fresh(&tmp);
    open(&mut s.rt, "Smoke");
    let rt = &mut s.rt;
    rt.key(plain(Key::Up));
    frames(rt, 40);
    let smoke = view_of(rt);
    open(rt, "Empty");
    assert!(rt.find("board-empty").is_some(), "an empty board says so");
    assert_eq!(view_of(rt).zoom, 1.0);
    open(rt, "Smoke");
    assert_eq!(view_of(rt), smoke);
    open(rt, "Broken");
    assert!(rt.find("board-canvas").is_none());
    assert!(
        rt.find("board-placeholder").is_some(),
        "a broken board is not drawn"
    );
}

#[test]
fn a_restart_reopens_the_last_board_at_its_view() {
    let tmp = vault();
    let mut s = fresh(&tmp);
    open(&mut s.rt, "Smoke");
    s.rt.key(plain(Key::Right));
    s.rt.key(plain(Key::Text("+".into())));
    frames(&mut s.rt, 40);
    let left = view_of(&s.rt);
    // Quit as the app does on close.
    s.rt.state.flush_before_quit();
    drop(s.rt);

    let mut rt = launch(tmp.path(), &s.config, &s.state_home);
    frames(&mut rt, 3);
    assert_eq!(rt.state.mode, Mode::Board, "the last mode");
    let path = rt
        .state
        .board_selected
        .clone()
        .expect("the last board is open");
    assert!(path.ends_with("Smoke.excalidraw"));
    assert_eq!(view_of(&rt), left, "at the view it had");
    assert!(rt.find("board-canvas").is_some());

    // A settings file from slice 2 (no board key) opens nothing.
    let settings = s.config.join("muninn").join("settings.json");
    let mut value: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
    value.as_object_mut().unwrap().remove("board");
    fs::write(&settings, value.to_string()).unwrap();
    let mut rt = launch(tmp.path(), &s.config, &s.state_home);
    frames(&mut rt, 2);
    assert_eq!(rt.state.mode, Mode::Board);
    assert_eq!(rt.state.board_open.as_ref().map(|o| o.path.clone()), None);
    assert!(rt.find("board-placeholder").is_some());
}

#[test]
fn switching_vaults_closes_the_open_board() {
    let tmp = vault();
    let other = TempVault::new(&[("Beta.md", "# Beta\n")]);
    let mut s = fresh(&tmp);
    open(&mut s.rt, "Smoke");
    assert!(s.rt.state.board_open.is_some());
    assert!(s.rt.state.switch_vault(other.path().to_path_buf()));
    assert!(s.rt.state.board_open.is_none());
    assert!(s.rt.state.boards.is_empty());
    assert_eq!(
        s.rt.state.board_session(),
        None,
        "nothing to restore in the new vault"
    );
}

fn text_board(font_size: f64) -> String {
    format!(
        r##"{{"type":"excalidraw","version":2,"elements":[
{{"type":"rectangle","id":"r","x":0,"y":0,"width":400,"height":300,"strokeColor":"#1e1e1e"}},
{{"type":"text","id":"t","x":10,"y":10,"width":80,"height":25,"text":"huge","fontSize":{font_size},"strokeColor":"#1e1e1e"}}]}}"##
    )
}

fn zoom_all_the_way_in(rt: &mut Runtime<State>) {
    for _ in 0..30 {
        rt.key(plain(Key::Text("+".into())));
        frames(rt, 2);
    }
    assert_eq!(view_of(rt).zoom, 8.0, "at the camera's max zoom");
}

#[test]
fn a_huge_font_size_opens_and_zooms_without_panicking() {
    for size in [1e6, 16000.0, 1e300] {
        let tmp = TempVault::new(&[
            ("Alpha.md", "# Alpha\n"),
            ("Huge.excalidraw", &text_board(size)),
        ]);
        let mut s = fresh(&tmp);
        open(&mut s.rt, "Huge");
        let scene =
            s.rt.state
                .board_open
                .as_ref()
                .unwrap()
                .scene
                .as_ref()
                .unwrap();
        assert_eq!(scene.texts.len(), 1, "the text is still drawn");
        assert!(scene.texts[0].font_size <= 2048.0, "{size}: clamped");
        zoom_all_the_way_in(&mut s.rt);
        // Reopening at that zoom (the view is remembered) draws it again.
        s.rt.state.flush_before_quit();
        drop(s.rt);
        let mut rt = launch(tmp.path(), &s.config, &s.state_home);
        frames(&mut rt, 30);
        assert_eq!(
            view_of(&rt).zoom,
            8.0,
            "{size}: reopened at the zoom it had"
        );
        assert!(rt.find("board-text-0").is_some());
    }
}

#[test]
fn a_board_is_remembered_for_the_next_launch_only_once_a_frame_drew_it() {
    let tmp = vault();
    let mut s = fresh(&tmp);
    s.rt.key(command('4'));
    frames(&mut s.rt, 2);
    let i =
        s.rt.state
            .boards
            .iter()
            .position(|b| b.file.title == "Smoke")
            .unwrap();
    click(&mut s.rt, "board-picker");
    let (x, y) = s.rt.find(&format!("board-row-{i}")).unwrap();
    s.rt.pointer_down(x, y);
    s.rt.pointer_up(x, y);
    s.rt.frame(1.0 / 60.0);
    assert!(s.rt.state.board_open.is_some(), "picked");
    // Not drawn yet: a crash now must not reopen this board on every launch.
    assert_eq!(s.rt.state.board_session(), None);
    assert_eq!(Settings::load_from(&s.config).board, None);
    frames(&mut s.rt, 60);
    let saved = Settings::load_from(&s.config)
        .board
        .expect("remembered once drawn");
    assert_eq!(saved.rel, "Smoke.excalidraw");
}

#[test]
fn a_big_vault_reopens_the_last_board_and_its_view_after_the_scan() {
    let mut files: Vec<(String, String)> = (0..160)
        .map(|i| (format!("notes/n{i:03}.md"), format!("# N{i}\n")))
        .collect();
    files.push(("Smoke.excalidraw".into(), SMOKE.into()));
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let tmp = TempVault::new(&refs);
    let mut s = fresh_chunked(&tmp);
    for _ in 0..200 {
        if !s.rt.state.loading() {
            break;
        }
        frames(&mut s.rt, 1);
    }
    open(&mut s.rt, "Smoke");
    s.rt.key(plain(Key::Right));
    s.rt.key(plain(Key::Text("+".into())));
    frames(&mut s.rt, 40);
    let left = view_of(&s.rt);
    s.rt.state.flush_before_quit();
    drop(s.rt);

    // The granule cadence keeps this fixture mid-scan after the first frame.
    let mut rt = launch_chunked(tmp.path(), &s.config, &s.state_home);
    assert!(rt.state.loading(), "a vault this big scans in chunks");
    // Quitting while it scans keeps the board to restore.
    assert_eq!(
        rt.state.board_session().map(|b| b.rel),
        Some("Smoke.excalidraw".to_owned())
    );
    for _ in 0..200 {
        if !rt.state.loading() {
            break;
        }
        frames(&mut rt, 1);
    }
    assert!(!rt.state.loading());
    frames(&mut rt, 30);
    assert_eq!(rt.state.mode, Mode::Board);
    let open = rt
        .state
        .board_selected
        .clone()
        .expect("the last board is open");
    assert!(open.ends_with("Smoke.excalidraw"));
    assert_eq!(view_of(&rt), left, "at the view it had");
    let saved = Settings::load_from(&s.config)
        .board
        .expect("still remembered");
    assert_eq!(saved.rel, "Smoke.excalidraw");
    assert_eq!(saved.view, Some(left));
}

/// #37 review: a big vault relaunched in Write mode scans in chunks and the
/// restored board is never drawn; the scan ending (and any settings write
/// after it) must not forget the board.
#[test]
fn a_big_vault_relaunched_in_write_keeps_the_board_it_would_restore() {
    let mut files: Vec<(String, String)> = (0..160)
        .map(|i| (format!("notes/n{i:03}.md"), format!("# N{i}\n")))
        .collect();
    files.push(("Smoke.excalidraw".into(), SMOKE.into()));
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let tmp = TempVault::new(&refs);
    let mut s = fresh_chunked(&tmp);
    for _ in 0..200 {
        if !s.rt.state.loading() {
            break;
        }
        frames(&mut s.rt, 1);
    }
    open(&mut s.rt, "Smoke");
    s.rt.key(plain(Key::Right));
    frames(&mut s.rt, 40);
    let left = view_of(&s.rt);
    s.rt.key(command('1'));
    frames(&mut s.rt, 2);
    assert_ne!(s.rt.state.mode, Mode::Board);
    s.rt.state.flush_before_quit();
    drop(s.rt);

    // The granule cadence keeps this fixture mid-scan after the first frame.
    let mut rt = launch_chunked(tmp.path(), &s.config, &s.state_home);
    assert!(rt.state.loading(), "a vault this big scans in chunks");
    for _ in 0..200 {
        if !rt.state.loading() {
            break;
        }
        frames(&mut rt, 1);
    }
    assert!(!rt.state.loading());
    frames(&mut rt, 30);
    assert_ne!(rt.state.mode, Mode::Board, "relaunched in Write");
    assert_eq!(
        rt.state.board_session(),
        Some(muninn_ui::BoardSession {
            rel: "Smoke.excalidraw".into(),
            view: Some(left)
        }),
        "the scan ending keeps the board to restore"
    );
    // A settings write in Write (another mode, then quit) keeps it too.
    rt.key(command('2'));
    frames(&mut rt, 2);
    rt.state.flush_before_quit();
    let saved = Settings::load_from(&s.config)
        .board
        .expect("still remembered after the scan and a quit");
    assert_eq!(saved.rel, "Smoke.excalidraw");
    assert_eq!(saved.view, Some(left));
    // And Board shows it there.
    rt.key(command('4'));
    frames(&mut rt, 10);
    assert!(
        rt.state
            .board_selected
            .as_ref()
            .is_some_and(|p| p.ends_with("Smoke.excalidraw"))
    );
    assert_eq!(view_of(&rt), left);
}

#[test]
fn switching_to_a_vault_with_no_boards_lists_none_and_remembers_none() {
    let tmp = vault();
    let other = TempVault::new(&[("Beta.md", "# Beta\n"), ("Gamma.md", "# Gamma\n")]);
    let mut s = fresh(&tmp);
    open(&mut s.rt, "Smoke");
    assert!(s.rt.state.switch_vault(other.path().to_path_buf()));
    s.rt.key(command('4'));
    frames(&mut s.rt, 5);
    assert_eq!(s.rt.state.mode, Mode::Board);
    assert!(s.rt.state.boards.is_empty());
    assert!(s.rt.state.board_open.is_none());
    s.rt.state.flush_before_quit();
    assert_eq!(Settings::load_from(&s.config).board, None);
}

#[test]
fn density_changes_board_palette_and_toolbar_spacing_not_drawing_geometry() {
    let tmp = vault();
    type Drawing = (
        [f32; 2],
        [f32; 2],
        Option<[f32; 4]>,
        usize,
        usize,
        Vec<(String, [f32; 2], f32, f32, Vec<String>)>,
    );
    for size in [(840.0, 640.0), (360.0, 780.0)] {
        let mut toolbar: Vec<(f32, f32, [f32; 4])> = Vec::new();
        let mut palette: Vec<([f32; 4], [f32; 4])> = Vec::new();
        let mut drawing: Option<Drawing> = None;
        for density in Density::ALL {
            let (config, state_home) = (unique_dir("config"), unique_dir("state"));
            let mut rt = launch_at_density(tmp.path(), &config, &state_home, size, density);
            open(&mut rt, "Smoke");
            frames(&mut rt, 60);
            let bar = rt.presented("board-toolbar").expect("toolbar").0;
            let hand = rt.presented("board-tool-hand").expect("hand").0;
            toolbar.push((hand[0] - bar[0], hand[1] - bar[1], bar));
            if size.0 >= 600.0 {
                rt.update(|s, _| s.toggle_board_palette());
                frames(&mut rt, 2);
                let panel = rt.presented("board-palette").expect("palette").0;
                let swatch = rt.presented("board-stroke-black").expect("swatch").0;
                assert!(
                    (swatch[2] - 24.0).abs() <= 0.5 && (swatch[3] - 24.0).abs() <= 0.5,
                    "swatch target scaled under {density:?}: {swatch:?}"
                );
                palette.push((panel, swatch));
            }
            let open = rt.state.board_open.as_ref().expect("open");
            let scene = open.scene.as_ref().expect("scene");
            let geom: Drawing = (
                scene.origin,
                scene.size,
                scene.bounds,
                scene.drawn,
                scene.outlined,
                scene
                    .texts
                    .iter()
                    .map(|t| {
                        (
                            t.id.clone(),
                            t.at,
                            t.font_size,
                            t.line_height,
                            t.lines.clone(),
                        )
                    })
                    .collect(),
            );
            match &drawing {
                None => drawing = Some(geom),
                Some(expected) => assert_eq!(
                    &geom, expected,
                    "board drawing geometry changed under {density:?} at {size:?}"
                ),
            }
        }
        if size.0 < 600.0 {
            assert_ne!(
                toolbar[0].0, toolbar[1].0,
                "compact vs comfortable at {size:?}"
            );
            assert_ne!(
                toolbar[1].0, toolbar[2].0,
                "comfortable vs spacious at {size:?}"
            );
        } else {
            assert_ne!(
                toolbar[1], toolbar[2],
                "comfortable vs spacious toolbar at {size:?}"
            );
            assert_ne!(palette[0].0, palette[1].0, "compact vs comfortable palette");
            assert_ne!(
                palette[1].0, palette[2].0,
                "comfortable vs spacious palette"
            );
            assert_ne!(palette[0].0, palette[2].0, "compact vs spacious palette");
        }
    }
}

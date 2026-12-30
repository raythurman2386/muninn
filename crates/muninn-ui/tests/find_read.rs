//! E3: Find from Read switches to Write instead of leaving a dead bar.

use muninn_core::testing::TempVault;
use muninn_ui::{Mode, State, on_key, poll, view};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

fn runtime(tmp: &TempVault) -> Runtime<State> {
    let mut rt = Runtime::new(
        State::with_state_home(tmp.path().to_path_buf(), tmp.path().with_extension("state")),
        view,
        (1180.0, 780.0),
        Env::new(true, 2.0),
    );
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt
}

fn frame(rt: &mut Runtime<State>) {
    rt.frame(1.0 / 60.0);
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

fn escape() -> KeyEvent {
    KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    }
}

#[test]
fn find_in_read_switches_to_write_and_finds_matches() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n\nAlpha beta alpha.\n")]);
    let mut rt = runtime(&tmp);
    let alpha = rt.state.vault.resolve("Alpha").expect("Alpha");
    rt.update(|s, _| s.open_note(alpha));
    rt.update(|s, _| s.set_mode(Mode::Preview));
    frame(&mut rt);
    assert_eq!(rt.state.mode, Mode::Preview);
    assert!(rt.find("find-bar").is_none());

    // Cmd/Ctrl+F in Read switches to Write and shows a working Find bar.
    rt.key(command('f'));
    frame(&mut rt);
    assert_eq!(rt.state.mode, Mode::Editor, "Read switched to Write");
    assert!(rt.state.find.is_some());
    assert!(
        rt.state.find.as_ref().expect("find").field.focused,
        "the find field owns typing"
    );
    assert!(rt.find("find-bar").is_some(), "the Find bar is mounted");

    rt.update(|s, _| {
        s.find.as_mut().expect("find").field.replace_text("alpha");
    });
    frame(&mut rt);
    let matches = rt.state.find.as_ref().expect("find").matches.clone();
    assert_eq!(matches.len(), 3, "Alpha title + two body matches");
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    frame(&mut rt);
    assert_eq!(rt.state.find.as_ref().expect("find").index, 1);

    rt.key(escape());
    frame(&mut rt);
    assert!(rt.state.find.is_none(), "Escape closes the bar");
    assert!(rt.state.editor.focused, "focus returns to Write");
}

#[test]
fn find_query_survives_a_round_trip_through_read() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n\nAlpha beta alpha.\n")]);
    let mut rt = runtime(&tmp);
    let alpha = rt.state.vault.resolve("Alpha").expect("Alpha");
    rt.update(|s, _| s.open_note(alpha));
    frame(&mut rt);

    rt.key(command('f'));
    frame(&mut rt);
    rt.update(|s, _| {
        s.find.as_mut().expect("find").field.replace_text("beta");
    });
    frame(&mut rt);
    assert_eq!(rt.state.find.as_ref().expect("find").matches.len(), 1);

    rt.update(|s, _| s.set_mode(Mode::Preview));
    frame(&mut rt);
    assert!(
        rt.find("find-bar").is_none(),
        "Read does not draw the Write find bar"
    );
    rt.key(command('f'));
    frame(&mut rt);
    assert_eq!(rt.state.mode, Mode::Editor);
    let find = rt.state.find.as_ref().expect("find");
    assert_eq!(find.query, "beta", "the query is preserved");
    assert!(rt.find("find-bar").is_some());
}

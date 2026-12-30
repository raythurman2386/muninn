//! Editor continuation quality of life: task lists, blockquotes and
//! Shift+Tab outdent, with the existing Tab indent untouched.

use muninn_core::testing::TempVault;
use muninn_ui::{State, on_key, poll, view};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

fn state(text: &str) -> State {
    let tmp = TempVault::new(&[("Note.md", text)]);
    State::with_state_home(tmp.path().to_path_buf(), tmp.path().with_extension("state"))
}

fn enter_at_end(state: &mut State) {
    let end = state.editor.text.len();
    state.editor.set_caret(end);
    state.editor_enter();
}

#[test]
fn enter_continues_task_lists_with_same_bullet_and_indent_unchecked() {
    for (line, expected) in [
        ("- [ ] foo", "- [ ] foo\n- [ ] "),
        ("* [x] bar", "* [x] bar\n* [ ] "),
        ("+ [X] baz", "+ [X] baz\n+ [ ] "),
        ("  - [x] nested", "  - [x] nested\n  - [ ] "),
        ("\t* [ ] tabbed", "\t* [ ] tabbed\n\t* [ ] "),
    ] {
        let mut s = state(line);
        enter_at_end(&mut s);
        assert_eq!(s.editor.text, expected, "input {line:?}");
        assert_eq!(s.editor.focus, expected.len());
    }
}

#[test]
fn enter_on_an_empty_task_marker_removes_the_marker() {
    for line in ["- [ ] ", "* [x] ", "  - [ ]", "  - [ ] "] {
        let mut s = state(line);
        enter_at_end(&mut s);
        assert_eq!(
            s.editor.text, "",
            "empty task {line:?} becomes a blank line"
        );
        assert_eq!((s.editor.anchor, s.editor.focus), (0, 0));
    }
}

#[test]
fn enter_continues_blockquotes_and_removes_an_empty_quote() {
    for (line, expected) in [
        ("> quote", "> quote\n> "),
        ("> > nested", "> > nested\n> > "),
        ("  > indented", "  > indented\n  > "),
        (">no space", ">no space\n> "),
    ] {
        let mut s = state(line);
        enter_at_end(&mut s);
        assert_eq!(s.editor.text, expected, "input {line:?}");
        assert_eq!(s.editor.focus, expected.len());
    }
    for line in ["> ", ">", "  > ", "> > "] {
        let mut s = state(line);
        enter_at_end(&mut s);
        assert_eq!(
            s.editor.text, "",
            "empty quote {line:?} becomes a blank line"
        );
        assert_eq!((s.editor.anchor, s.editor.focus), (0, 0));
    }
}

#[test]
fn existing_list_continuation_and_empty_list_removal_still_work() {
    let mut s = state("- item");
    enter_at_end(&mut s);
    assert_eq!(s.editor.text, "- item\n- ");

    let mut s = state("3. third");
    enter_at_end(&mut s);
    assert_eq!(s.editor.text, "3. third\n4. ");

    let mut s = state("- ");
    enter_at_end(&mut s);
    assert_eq!(s.editor.text, "");
}

#[test]
fn shift_tab_outdents_one_level_and_never_below_zero() {
    for (line, expected) in [
        ("    - item", "- item"),
        ("\t- item", "- item"),
        ("  text", "text"),
        ("      six", "  six"),
        ("plain", "plain"),
    ] {
        let mut s = state(line);
        let end = s.editor.text.len();
        s.editor.set_caret(end);
        s.editor_shift_tab();
        assert_eq!(s.editor.text, expected, "input {line:?}");
        assert_eq!(s.editor.focus, expected.len());
    }
}

#[test]
fn editor_keyboard_handles_shift_tab_while_tab_still_indents() {
    let tmp = TempVault::new(&[("Note.md", "    - item")]);
    let mut rt = Runtime::new(
        State::with_state_home(tmp.path().to_path_buf(), tmp.path().with_extension("state")),
        view,
        (1180.0, 780.0),
        Env::new(true, 2.0),
    );
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt.update(|s, _| {
        s.editor.set_caret(s.editor.text.len());
    });
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.editor.text, "- item",
        "Shift+Tab outdents the line"
    );

    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.editor.text, "- item    ",
        "plain Tab still inserts four spaces"
    );
}

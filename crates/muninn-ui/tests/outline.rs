//! Document outline in the Read links rail: heading order, fences/frontmatter
//! skipping, click-to-scroll, collapse and empty state.

use muninn_core::testing::TempVault;
use muninn_i18n::{Key, t};
use muninn_ui::{Mode, State, on_key, poll, view};
use rune::{ElementInfo, Env, Runtime, Tx};

const NOTE: &str = "\
---
title: Outline
---
# First

Intro.

```md
# Not a heading
```

## Second

More.

### Third
";

fn runtime(tmp: &TempVault, stem: &str, size: (f32, f32)) -> Runtime<State> {
    let state = State::with_state_home(
        tmp.path().to_path_buf(),
        muninn_core::testing::cleaned_up(tmp.path().with_extension("state")),
    );
    let mut rt = Runtime::new(state, view, size, Env::new(true, 2.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    let id = rt.state.vault.resolve(stem).expect("note is indexed");
    rt.update(|s, _| {
        s.open_note(id);
        s.set_mode(Mode::Preview);
    });
    rt.frame(0.0);
    rt
}

fn frame(rt: &mut Runtime<State>) {
    rt.frame(1.0 / 60.0);
}

fn element(rt: &Runtime<State>, key: &str) -> ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element {key}"))
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frame(rt);
}

#[test]
fn outline_lists_headings_outside_frontmatter_and_fences_in_order() {
    let tmp = TempVault::new(&[("Note.md", NOTE)]);
    let rt = runtime(&tmp, "Note", (1180.0, 900.0));
    assert!(rt.find("outline-section").is_some());
    assert!(rt.find("outline-header").is_some());
    let header = element(&rt, "outline-header");
    assert_eq!(header.role, "button");
    assert_eq!(header.label.as_deref(), Some(t(Key::PreviewOutlineToggle)));
    assert_eq!(header.expanded, Some(true));
    assert_eq!(
        element(&rt, "outline-text-0").text.as_deref(),
        Some("First")
    );
    assert_eq!(
        element(&rt, "outline-text-1").text.as_deref(),
        Some("Second")
    );
    assert_eq!(
        element(&rt, "outline-text-2").text.as_deref(),
        Some("Third")
    );
    assert!(rt.find("outline-link-3").is_none());
    assert!(
        rt.elements()
            .into_iter()
            .all(|e| e.text.as_deref() != Some("Not a heading")),
        "fenced headings are not in the outline"
    );
    let labels: Vec<String> = (0..3)
        .map(|i| element(&rt, &format!("outline-link-{i}")).label.unwrap())
        .collect();
    assert_eq!(labels, ["First", "Second", "Third"]);
}

#[test]
fn clicking_outline_jumps_through_the_read_heading_path() {
    let tmp = TempVault::new(&[("Note.md", NOTE)]);
    let mut rt = runtime(&tmp, "Note", (1180.0, 900.0));
    click(&mut rt, "outline-link-1");
    assert_eq!(rt.state.pending_heading.as_deref(), Some("Second"));
    assert!(!rt.state.pending_top);

    // In Write mode the same action places the caret on the heading line.
    rt.update(|s, _| s.set_mode(Mode::Editor));
    frame(&mut rt);
    let found = rt
        .state
        .editor
        .text
        .find("## Second")
        .expect("heading offset");
    let mut tx = Tx::default();
    rt.state.jump_to_heading("Second", &mut tx);
    assert_eq!(rt.state.editor.anchor, found);
    assert_eq!(rt.state.editor.focus, found);
}

#[test]
fn outline_collapses_and_hides_when_the_note_has_no_headings() {
    let tmp = TempVault::new(&[("Note.md", NOTE), ("Plain.md", "Just body text.\n")]);
    let mut rt = runtime(&tmp, "Note", (1180.0, 900.0));
    click(&mut rt, "outline-header");
    assert!(rt.state.outline_collapsed);
    assert!(rt.find("outline-header").is_some());
    assert!(rt.find("outline-link-0").is_none());
    assert_eq!(element(&rt, "outline-header").expanded, Some(false));
    click(&mut rt, "outline-header");
    assert!(!rt.state.outline_collapsed);
    assert!(rt.find("outline-link-0").is_some());

    let plain = rt.state.vault.resolve("Plain").expect("Plain");
    rt.update(|s, _| s.open_note(plain));
    frame(&mut rt);
    assert!(rt.find("outline-section").is_none());
    assert!(rt.find("outline-header").is_none());
}

#[test]
fn touch_links_sheet_reuses_the_outline_with_48dp_rows() {
    let tmp = TempVault::new(&[("Note.md", NOTE)]);
    let mut rt = runtime(&tmp, "Note", (390.0, 844.0));
    rt.set_touch_controls(true);
    rt.frame(1.0 / 60.0);
    rt.update(|s, _| s.toggle_links_sheet());
    frame(&mut rt);
    frame(&mut rt);
    assert!(rt.find("links-sheet").is_some());
    assert!(rt.find("outline-section").is_some());
    let rect = rt.presented("outline-link-0").expect("outline row").0;
    assert!(rect[3] >= 47.5, "outline touch row is 48dp: {rect:?}");
}

#[test]
fn duplicate_outline_headings_jump_to_the_clicked_occurrence() {
    let filler = "Paragraph filler.\n\n".repeat(80);
    let source = format!("# First\n## Notes\n{filler}# Second\n## Notes\n");
    let tmp = TempVault::new(&[("Dup.md", source.as_str())]);
    let mut rt = runtime(&tmp, "Dup", (1180.0, 900.0));
    let second = source.rfind("## Notes").expect("second Notes");
    let mut tx = Tx::default();
    rt.state.set_mode(Mode::Editor);
    rt.state.jump_to_outline_heading(second, "Notes", &mut tx);
    assert_eq!(rt.state.editor.anchor, second);
    assert_eq!(rt.state.editor.focus, second);

    rt.update(|s, _| s.set_mode(Mode::Preview));
    frame(&mut rt);
    frame(&mut rt);
    let notes_keys: Vec<(usize, String)> = rt
        .elements()
        .into_iter()
        .filter(|element| !element.exiting && element.text.as_deref() == Some("Notes"))
        .filter_map(|element| {
            let key = element.key?;
            let offset = key.strip_prefix("heading-")?.parse::<usize>().ok()?;
            Some((offset, key))
        })
        .collect();
    assert_eq!(notes_keys.len(), 2, "both Notes headings are rendered");
    let second_key = notes_keys
        .iter()
        .max_by_key(|(offset, _)| *offset)
        .expect("second heading key")
        .1
        .clone();
    let before = element(&rt, &second_key).rect;
    assert!(
        before[1] > 900.0,
        "second heading starts below the viewport: {before:?}"
    );

    click(&mut rt, "outline-link-3");
    for _ in 0..240 {
        frame(&mut rt);
        let rect = element(&rt, &second_key).rect;
        if rect[1] >= 0.0 && rect[1] + rect[3] <= 900.0 {
            break;
        }
    }
    let after = element(&rt, &second_key).rect;
    assert!(
        after[1] >= 0.0 && after[1] + after[3] <= 900.0,
        "clicking the second Notes scrolls that occurrence into view: {after:?}"
    );
    assert_eq!(rt.state.pending_heading.as_deref(), Some("Notes"));
    assert!(!rt.state.pending_top);
}

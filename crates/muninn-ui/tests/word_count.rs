//! E14: accurate body prose word count and reading time.

use muninn_core::testing::TempVault;
use muninn_ui::{Settings, State};

fn state(tmp: &TempVault) -> State {
    State::with_settings(
        tmp.path().to_path_buf(),
        muninn_core::testing::cleaned_up(tmp.path().with_extension("state")),
        tmp.path().with_extension("config"),
        Settings::default(),
    )
}

#[test]
fn words_skip_frontmatter_fences_markers_and_urls() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let mut state = state(&tmp);

    state
        .editor
        .replace_text("---\ntitle: Ignored\ntags: [one, two]\n---\n");
    assert_eq!(state.words(), 0, "frontmatter-only note has no body words");

    state
        .editor
        .replace_text("\u{feff}---\r\ntitle: Ignored\r\ntags: [a, b]\r\n---\r\nHello world.\r\n");
    assert_eq!(state.words(), 2, "BOM and CRLF are handled");

    state.editor.replace_text(
        "# Heading\n\nOne two.\n\n```rust\nfn main() { let x = 1; }\n```\n\nThree [link](https://example.com/a) https://bare.example/x\n",
    );
    assert_eq!(
        state.words(),
        5,
        "heading prose (1), One two (2), Three link (2); fence and URLs skipped"
    );
}

#[test]
fn reading_minutes_use_about_two_hundred_words_per_minute() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let mut state = state(&tmp);
    state.editor.replace_text("");
    assert_eq!(state.reading_minutes(), 0);
    assert_eq!(state.words(), 0);

    state.editor.replace_text("word ".repeat(200));
    assert_eq!(state.words(), 200);
    assert_eq!(state.reading_minutes(), 1);

    state.editor.replace_text("word ".repeat(201));
    assert_eq!(state.words(), 201);
    assert_eq!(state.reading_minutes(), 2);
}

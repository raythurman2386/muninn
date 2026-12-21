//! Rich Markdown: Mermaid fences draw diagrams, and closed math fences and
//! inline math draw typeset equations once Rune's background render finishes.
//!
//! Math is asynchronous, so the render assertions drive real frames until the
//! math client reports the render (a bounded wait, no fixed sleep). The
//! price/plain-text rule and inline spans are asserted on the parser output,
//! which is deterministic: a parser that treated `$5 and $6` as math would
//! show a `Style::Math` span here, and the UI would poll it.

use std::time::{Duration, Instant};

use muninn_core::testing::TempVault;
use muninn_ui::{State, ThemeMode, on_key, poll, view};
use rune::{Env, Runtime};
use rune_kit::markdown::{Block, Style, parse};

const DIAGRAMS: &str = "\
# Diagrams

```mermaid
flowchart TD
    Idea[Idea] --> Draft[Draft]
    Draft --> Review{Review}
    Review -->|ship| Ship[Ship]
```

```mermaid
sequenceDiagram
    participant Writer
    participant Reader
    Writer->>Reader: Open the note
```

```mermaid
stateDiagram-v2
    [*] --> Draft
    Draft --> Done
    Done --> [*]
```
";

const MATH: &str = "\
# Formulas

```latex
E = mc^2
```

```math
\\frac{d}{dx} e^x = e^x
```

$$
\\int_0^\\infty e^{-x^2}\\,dx = \\frac{\\sqrt{\\pi}}{2}
$$
";

const INLINE: &str = "Euler's identity is $e^{i\\pi} + 1 = 0$.\n";

const PRICES: &str = "Prices such as $5 and $6 stay plain text.\n";

const LINES: &str = "\
Alpha one
Alpha two
Alpha three
Alpha four

Bravo one
Bravo two

Charlie
";

fn runtime(tmp: &TempVault, note: &str, theme: ThemeMode) -> Runtime<State> {
    let mut state =
        State::with_state_home(tmp.path().to_path_buf(), tmp.path().with_extension("state"));
    state.set_theme(theme);
    let id = state.vault.resolve(note).expect("the note is indexed");
    state.open_note(id);
    state.toggle_preview();
    let mut rt = Runtime::new(state, view, (1180.0, 900.0), Env::new(true, 2.0));
    rt.poll = Some(poll);
    rt.on_key = Some(on_key);
    rt.frame(0.0);
    rt
}

fn frame(rt: &mut Runtime<State>) {
    rt.frame(1.0 / 60.0);
}

fn element_keys(rt: &Runtime<State>) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter_map(|element| element.key)
        .collect()
}

fn element_texts(rt: &Runtime<State>) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter_map(|element| element.text)
        .collect()
}

/// Element text without the bidi isolates, zero-width breaks and no-break
/// padding Rune wraps around inline code and other whole runs.
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(*c, '\u{2066}' | '\u{2069}' | '\u{200b}' | '\u{202f}'))
        .collect()
}

/// The labels of drawn display-math images (`rune_kit::math::view` keys each
/// one `math` and labels it with its trimmed TeX source).
fn math_labels(rt: &Runtime<State>) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter(|element| element.key.as_deref() == Some("math"))
        .filter_map(|element| element.label)
        .collect()
}

/// Drives frames until `done` holds. Bounded so a broken integration fails
/// with a message instead of hanging the suite.
fn wait_for(rt: &mut Runtime<State>, what: &str, mut done: impl FnMut(&Runtime<State>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if done(rt) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}; math labels were {:?}",
            math_labels(rt)
        );
        std::thread::yield_now();
        frame(rt);
    }
}

#[test]
fn the_sample_note_holds_closed_supported_diagrams_and_math() {
    let source = include_str!("../../../vault/Rich Markdown.md");
    assert!(
        !source.contains('\u{2014}'),
        "the sample prose uses no em dashes"
    );
    let blocks = parse(source);
    let diagrams: Vec<&str> = blocks
        .iter()
        .filter_map(|block| match block {
            Block::Mermaid(source) => Some(source.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(diagrams.len(), 3, "flowchart, sequence and state diagrams");
    for diagram in diagrams {
        assert!(
            rune_kit::mermaid::supported(diagram),
            "the sample diagram parses:\n{diagram}"
        );
    }
    let math_spans: usize = blocks
        .iter()
        .filter_map(|block| match block {
            Block::Para(inline) => Some(
                inline
                    .spans
                    .iter()
                    .filter(|(_, _, style)| *style == Style::Math)
                    .count(),
            ),
            _ => None,
        })
        .sum();
    assert_eq!(math_spans, 2, "two inline equations");
    let code: String = blocks
        .iter()
        .filter_map(|block| match block {
            Block::Code(source) => Some(source.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    for fence in ["E = mc^2", "\\frac{d}{dx} e^x = e^x", "e^{-x^2}"] {
        assert!(code.contains(fence), "the sample holds the {fence} fence");
    }
}

#[test]
fn mermaid_fences_draw_diagrams_in_light_and_dark() {
    let tmp = TempVault::new(&[("Diagrams.md", DIAGRAMS)]);
    for theme in [ThemeMode::Light, ThemeMode::Dark] {
        let rt = runtime(&tmp, "Diagrams.md", theme);
        let keys = element_keys(&rt);
        assert!(
            keys.iter().any(|key| key == "diagram"),
            "a closed Mermaid fence draws a diagram element ({theme:?})"
        );
        let drawn = element_texts(&rt);
        for source in ["flowchart TD", "sequenceDiagram", "stateDiagram-v2"] {
            assert!(
                drawn.iter().all(|text| !text.contains(source)),
                "the fence source is replaced by the drawing, not shown as code ({theme:?}): {source}"
            );
        }
    }
}

#[test]
fn closed_latex_and_math_fences_become_math_images() {
    let tmp = TempVault::new(&[("Math.md", MATH)]);
    let mut rt = runtime(&tmp, "Math.md", ThemeMode::Dark);
    wait_for(&mut rt, "three display equations", |rt| {
        let labels = math_labels(rt);
        ["E = mc^2", "e^x = e^x", "sqrt{\\pi}"]
            .iter()
            .all(|needle| labels.iter().any(|label| label.contains(needle)))
    });
    let drawn = element_texts(&rt);
    assert!(
        drawn.iter().all(|text| !text.contains("\\frac{d}{dx}")),
        "a rendered fence no longer shows its TeX source"
    );
}

#[test]
fn inline_math_completes_and_its_row_rebuilds() {
    let tmp = TempVault::new(&[("Inline.md", INLINE)]);
    let mut rt = runtime(&tmp, "Inline.md", ThemeMode::Light);
    let id = rt.state.selected.expect("a note is open");
    let rel = rt.state.vault.notes[id].rel.as_str();
    let key = format!("preview-{id}-{rel}");
    wait_for(&mut rt, "the inline equation render", |_| {
        rune_kit::math::version(&key) > 0
    });
    let drawn = element_texts(&rt);
    assert!(
        drawn
            .iter()
            .any(|text| plain(text).contains("Euler's identity")),
        "the preview row drew its prose"
    );
}

#[test]
fn prices_stay_plain_text_and_only_real_delimiters_are_math() {
    // Deterministic parser assertion: `$5 and $6` opens nothing because the
    // closing `$` sits before a word character. A parser change that made it
    // math would put a `Style::Math` span here and the UI would poll it.
    let blocks = parse(PRICES);
    let mut text = String::new();
    let mut math_spans = 0;
    for block in &blocks {
        if let Block::Para(inline) = block {
            text.push_str(&inline.text);
            math_spans += inline
                .spans
                .iter()
                .filter(|(_, _, style)| *style == Style::Math)
                .count();
        }
    }
    assert!(text.contains("$5 and $6"), "the price stays in the text");
    assert_eq!(math_spans, 0, "a price pair is not inline math");

    // The same note rendered: the first frame shows the sentence as text and
    // no math image was requested.
    let tmp = TempVault::new(&[("Prices.md", PRICES)]);
    let rt = runtime(&tmp, "Prices.md", ThemeMode::Light);
    let drawn = element_texts(&rt);
    assert!(
        drawn.iter().any(|text| plain(text).contains("$5 and $6")),
        "the preview draws the price sentence as plain text"
    );
    assert!(math_labels(&rt).is_empty(), "no equation was drawn");
}

#[test]
fn math_renders_in_light_and_dark() {
    // Theme readability: the equation renders under both kits, which choose
    // its ink from Kit (no per-theme setup in the note).
    let tmp = TempVault::new(&[("Math.md", MATH)]);
    for theme in [ThemeMode::Light, ThemeMode::Dark] {
        let mut rt = runtime(&tmp, "Math.md", theme);
        // Inline equations can finish first; wait for the display fence itself
        // so a ready inline span cannot satisfy this theme check early.
        wait_for(&mut rt, "the rendered latex fence", |rt| {
            math_labels(rt)
                .iter()
                .any(|label| label.contains("E = mc^2"))
        });
        assert!(
            math_labels(&rt)
                .iter()
                .any(|label| label.contains("E = mc^2")),
            "the latex fence draws its equation ({theme:?})"
        );
    }
}

/// #517: Read view keeps authored single newlines as compact line breaks
/// inside a paragraph, while blank lines still separate paragraphs; selecting
/// all and copying keeps the same newlines.
#[test]
fn read_view_keeps_single_line_breaks_and_copy_preserves_them() {
    let tmp = TempVault::new(&[("Lines.md", LINES)]);
    let mut rt = runtime(&tmp, "Lines.md", ThemeMode::Light);
    let find = |want: &str| -> rune::ElementInfo {
        rt.elements()
            .into_iter()
            .find(|element| {
                element
                    .text
                    .as_deref()
                    .is_some_and(|text| plain(text) == want)
            })
            .unwrap_or_else(|| panic!("no text element for {want:?}"))
    };
    let four = find("Alpha one\nAlpha two\nAlpha three\nAlpha four");
    let two = find("Bravo one\nBravo two");
    let one = find("Charlie");

    let line = one.rect[3];
    assert!(
        line > 0.0,
        "the one-line paragraph lays out: {:?}",
        one.rect
    );
    assert!(
        four.rect[3] >= line * 3.5 && four.rect[3] <= line * 4.5,
        "four single-newline lines draw on four lines with no paragraph \
         spacing between them: height {} vs one line {line}",
        four.rect[3]
    );
    assert!(
        two.rect[3] >= line * 1.5 && two.rect[3] <= line * 2.5,
        "two single-newline lines draw on two lines: height {} vs one line {line}",
        two.rect[3]
    );

    let gap = two.rect[1] - (four.rect[1] + four.rect[3]);
    assert!(
        gap >= 8.0,
        "a blank line still separates paragraphs: gap {gap} between {:?} and {:?}",
        four.rect,
        two.rect
    );
    let next_gap = one.rect[1] - (two.rect[1] + two.rect[3]);
    assert!(
        next_gap >= 8.0,
        "the next blank-line paragraph is spaced too: gap {next_gap}"
    );

    rt.update(|_, tx| tx.select_all_text("preview-pane"));
    frame(&mut rt);
    assert_eq!(
        rt.selected_text().as_deref(),
        Some("Alpha one\nAlpha two\nAlpha three\nAlpha four\n\nBravo one\nBravo two\n\nCharlie")
    );
}

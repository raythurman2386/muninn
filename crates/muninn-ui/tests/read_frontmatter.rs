//! #556 and #561: Read mode splits leading YAML frontmatter off the Markdown
//! body and draws it as a collapsible, read-only Properties section instead.
//!
//! The tests drive the real Rune runtime against temporary vaults so the
//! assertions cover drawn text, clickable chips, heading deep-link offsets and
//! the fact that opening a note never writes its bytes back.

use std::fs;

use muninn_core::testing::TempVault;
use muninn_i18n::Lang;
use muninn_ui::{
    LanguageChoice, Mode, PropertiesVisibility, Settings, SettingsTab, State, on_key, poll, view,
};
use rune::{ElementInfo, Env, Runtime};

const NOTE: &str = "\
---
# a YAML comment
title: \"Blood - Geospatial Rebuilds\"
status: current
tags: [\"reference\", \"blood\", \"geospatial\"]
owner: \"\"
source: \"[[Target Note]] and notes\"
---
# Blood — Geospatial Rebuilds (Hub)

Body text with #bodytag and a [[Target Note]] link.
";

fn runtime(tmp: &TempVault, stem: &str) -> Runtime<State> {
    let mut settings = Settings::load_from(&tmp.path().with_extension("settings"));
    settings.last_vault = Some(tmp.path().to_path_buf());
    settings.ui_language = LanguageChoice::Language(Lang::EnUs);
    let state = State::with_settings(
        tmp.path().to_path_buf(),
        tmp.path().with_extension("state"),
        tmp.path().with_extension("settings"),
        settings,
    );
    let mut rt = Runtime::new(state, view, (1180.0, 900.0), Env::new(true, 2.0));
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

fn elements(rt: &Runtime<State>) -> Vec<ElementInfo> {
    rt.elements().into_iter().filter(|e| !e.exiting).collect()
}

fn texts(rt: &Runtime<State>) -> Vec<String> {
    elements(rt)
        .into_iter()
        .filter_map(|e| e.text)
        .map(|text| {
            text.chars()
                .filter(|c| !matches!(*c, '\u{2066}' | '\u{2069}' | '\u{200b}' | '\u{202f}'))
                .collect()
        })
        .collect()
}

fn element(rt: &Runtime<State>, key: &str) -> ElementInfo {
    elements(rt)
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element {key}"))
}

fn click(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frame(rt);
}

/// The Read body contains only the Markdown body: no YAML keys, no `---`
/// delimiters, no YAML comment and no setext heading from the last YAML line.
#[test]
fn read_body_has_no_raw_frontmatter_but_the_real_heading_renders_and_deep_links() {
    let tmp = TempVault::new(&[("Front.md", NOTE), ("Target Note.md", "# Target Note\n")]);
    let mut rt = runtime(&tmp, "Front");
    let drawn = texts(&rt);
    assert!(
        drawn
            .iter()
            .any(|t| t.contains("Blood — Geospatial Rebuilds (Hub)")),
        "the real heading renders: {drawn:?}"
    );
    assert!(
        drawn.iter().any(|t| t.contains("Body text with")),
        "the Markdown body renders"
    );
    for forbidden in [
        "---",
        "# a YAML comment",
        "title: \"Blood",
        "status: current",
        "tags: [",
        "source: \"[[",
    ] {
        assert!(
            !drawn.iter().any(|t| t.contains(forbidden)),
            "raw frontmatter leaked into the drawn text: {forbidden:?} in {drawn:?}"
        );
    }
    // The heading sits at offset 0 of the body slice, so its block key is
    // `heading-0` and `goto_heading` resolves against the same body offsets.
    assert!(
        rt.find("heading-0").is_some(),
        "heading keys are computed from the body source"
    );
    rt.update(|s, tx| s.open_link("note:Front#Blood — Geospatial Rebuilds (Hub)", tx));
    assert_eq!(
        rt.state.pending_heading.as_deref(),
        Some("Blood — Geospatial Rebuilds (Hub)"),
        "the deep link resolves to the real heading"
    );
    assert!(!rt.state.pending_top);
}

/// #561: properties are drawn in file order as muted key labels and readable
/// values, with tag chips and clickable wikilinks; empty values stay present.
#[test]
fn properties_render_in_file_order_with_tags_wikilinks_and_blank_rows() {
    let tmp = TempVault::new(&[("Front.md", NOTE), ("Target Note.md", "# Target Note\n")]);
    let rt = runtime(&tmp, "Front");
    assert!(rt.find("properties").is_some(), "the section exists");
    assert_eq!(text_of(&rt, "properties-count"), "5");
    for (index, key) in ["title:", "status:", "tags:", "owner:", "source:"]
        .iter()
        .enumerate()
    {
        assert_eq!(
            text_of(&rt, &format!("property-key-{index}")),
            *key,
            "file order is preserved"
        );
        assert!(rt.find(&format!("property-row-{index}")).is_some());
    }
    assert_eq!(
        text_of(&rt, "property-text-0-0"),
        "Blood - Geospatial Rebuilds"
    );
    assert_eq!(text_of(&rt, "property-text-1-0"), "current");
    assert_eq!(
        element(&rt, "property-value-3").text.as_deref(),
        None,
        "owner: \"\" is a present blank row"
    );
    for (index, tag) in ["reference", "blood", "geospatial"].iter().enumerate() {
        let chip = element(&rt, &format!("properties-tag-2-{index}"));
        assert_eq!(
            chip.label.as_deref(),
            Some(format!("Filter by #{tag}").as_str())
        );
        assert!(texts(&rt).contains(&format!("#{tag}")));
    }
    assert_eq!(
        element(&rt, "property-link-4-0").label.as_deref(),
        Some("Target Note")
    );
    assert_eq!(text_of(&rt, "property-text-4-1"), " and notes");
}

fn text_of(rt: &Runtime<State>, key: &str) -> String {
    element(rt, key)
        .text
        .clone()
        .unwrap_or_else(|| panic!("element {key} has no text"))
}

/// A tag chip inside Properties uses the same `tag:` destination as a body `#tag`.
#[test]
fn a_properties_tag_chip_resolves_and_opens_the_tag() {
    let tmp = TempVault::new(&[("Front.md", NOTE), ("Target Note.md", "# Target Note\n")]);
    let mut rt = runtime(&tmp, "Front");
    assert!(rt.state.note_tag_filter.is_none());
    click(&mut rt, "properties-tag-2-1");
    assert_eq!(
        rt.state.note_tag_filter.as_deref(),
        Some("blood"),
        "clicking a properties tag chip filters by tag"
    );
}

/// A wikilink in a property value goes through `open_link`'s `note:` path.
#[test]
fn a_properties_wikilink_value_opens_the_target_note() {
    let tmp = TempVault::new(&[("Front.md", NOTE), ("Target Note.md", "# Target Note\n")]);
    let mut rt = runtime(&tmp, "Front");
    let target = rt.state.vault.resolve("Target Note").expect("Target Note");
    assert_ne!(rt.state.selected, Some(target));
    click(&mut rt, "property-link-4-0");
    assert_eq!(
        rt.state.selected,
        Some(target),
        "clicking a properties wikilink opens the target note"
    );
    assert_eq!(rt.state.mode, Mode::Preview, "reading stays in Read mode");
}

/// The collapsible header has accessible semantics and hides the rows.
#[test]
fn collapsing_properties_hides_rows_and_the_header_is_accessible() {
    let tmp = TempVault::new(&[("Front.md", NOTE), ("Target Note.md", "# Target Note\n")]);
    let mut rt = runtime(&tmp, "Front");
    let header = element(&rt, "properties-header");
    assert_eq!(header.role, "button");
    assert!(
        header.label.is_some(),
        "the disclosure has an accessible name"
    );
    assert!(rt.find("property-row-0").is_some());
    click(&mut rt, "properties-header");
    assert!(rt.find("properties-header").is_some());
    assert!(rt.find("property-row-0").is_none(), "rows are hidden");
    assert!(rt.find("properties-tag-2-0").is_none());
    click(&mut rt, "properties-header");
    assert!(rt.find("property-row-0").is_some(), "rows come back");
}

/// Hidden visibility omits the section; raw YAML shows the original lines.
#[test]
fn hidden_setting_hides_the_section_and_raw_mode_shows_original_lines() {
    let tmp = TempVault::new(&[("Front.md", NOTE), ("Target Note.md", "# Target Note\n")]);
    let mut rt = runtime(&tmp, "Front");
    rt.update(|s, _| s.set_properties_visibility(PropertiesVisibility::Hidden));
    frame(&mut rt);
    assert!(rt.find("properties").is_none(), "hidden omits the section");
    assert!(
        !texts(&rt)
            .iter()
            .any(|t| t.contains("Blood - Geospatial Rebuilds"))
    );

    rt.update(|s, _| s.set_properties_visibility(PropertiesVisibility::RawSource));
    frame(&mut rt);
    assert!(rt.find("properties").is_some());
    assert!(
        texts(&rt)
            .iter()
            .any(|t| t == "title: \"Blood - Geospatial Rebuilds\"")
    );
    assert!(texts(&rt).iter().any(|t| t == "owner: \"\""));
    assert!(
        rt.find("property-row-0").is_none(),
        "raw mode draws no parsed rows"
    );
    assert!(
        rt.state.properties_visibility() == PropertiesVisibility::RawSource,
        "the visibility choice is persisted in settings"
    );
}

/// Unsupported YAML shapes and empty values never vanish silently, and Read
/// never writes the note's bytes.
#[test]
fn unsupported_shapes_fall_back_to_raw_text_and_read_never_writes() {
    let source = "\
---
title: Kept
owner: \"\"
tags:
nested:
  inner: value
meta: {a: 1, b: 2}
summary: |
  first line

  # second line
items:
  - first
  - second
    detail: value
---
# Real Heading

Body.
";
    let tmp = TempVault::new(&[("Complex.md", source)]);
    let rt = runtime(&tmp, "Complex");
    assert_eq!(text_of(&rt, "property-text-0-0"), "Kept");
    assert_eq!(element(&rt, "property-value-1").text.as_deref(), None);
    assert!(texts(&rt).iter().any(|t| t.contains("  inner: value")));
    assert!(texts(&rt).iter().any(|t| t.contains("{a: 1, b: 2}")));
    let summary = texts(&rt)
        .into_iter()
        .find(|t| t.contains("first line"))
        .expect("raw block scalar");
    assert!(summary.contains("\n\n  # second line"), "{summary:?}");
    let items = texts(&rt)
        .into_iter()
        .find(|t| t.contains("detail: value"))
        .expect("raw list fallback");
    assert!(
        items.contains("  - first") && items.contains("  - second"),
        "the raw fallback keeps earlier list items: {items:?}"
    );
    assert!(fs::read_to_string(tmp.path().join("Complex.md")).expect("read note") == source);
    assert!(
        !rt.state.dirty(),
        "opening and rendering never dirties the note"
    );
}

/// Settings › Editor offers the visibility picker and persists the choice.
#[test]
fn settings_editor_exposes_properties_visibility() {
    let tmp = TempVault::new(&[("Front.md", NOTE)]);
    let mut rt = runtime(&tmp, "Front");
    rt.update(|s, _| {
        s.open_settings();
        s.set_settings_tab(SettingsTab::Editor);
    });
    frame(&mut rt);
    assert!(rt.find("settings-properties-visibility").is_some());
    rt.update(|s, _| {
        s.set_properties_visibility(PropertiesVisibility::Hidden);
        s.close_settings();
    });
    frame(&mut rt);
    assert!(rt.find("properties").is_none());
    rt.update(|s, _| s.set_properties_visibility(PropertiesVisibility::Visible));
    frame(&mut rt);
    assert!(rt.find("properties").is_some());
}

const LONG_SOURCE: &str =
    "Research synthesis (anomalyco/blood v0.0.19; updated for 0.0.22 project round)";

const LONG_VALUES_NOTE: &str = "\
---
source: \"Research synthesis (anomalyco/blood v0.0.19; updated for 0.0.22 project round)\"
mixed: \"Research synthesis (anomalyco/blood v0.0.19; updated for 0.0.22 project round) [[Target Note]] and trailing research synthesis (anomalyco/blood v0.0.19; updated for 0.0.22 project round)\"
link: \"[[Target Note|Research synthesis (anomalyco/blood v0.0.19; updated for 0.0.22 project round)]]\"
tags: [\"research-synthesis-anomalyco-blood-v0-0-19-updated-for-0-0-22-project-round\"]
items:
  - \"Research synthesis (anomalyco/blood v0.0.19; updated for 0.0.22 project round)\"
raw_map: {description: \"Research synthesis (anomalyco/blood v0.0.19; updated for 0.0.22 project round)\"}
---
# Blood

Body text.
";

fn assert_within_x(inner: [f32; 4], outer: [f32; 4], label: &str) {
    let inner_right = inner[0] + inner[2];
    let outer_right = outer[0] + outer[2];
    assert!(
        inner[0] >= outer[0] - 0.5 && inner_right <= outer_right + 0.5,
        "{label} overflows horizontally: inner={inner:?} (right={inner_right:.1}) outer={outer:?} (right={outer_right:.1})"
    );
}

/// #566: long frontmatter property values wrap within the Properties panel and
/// value cell at both desktop and compact (Android-like) widths.
#[test]
fn long_property_values_wrap_within_panel_at_desktop_and_compact_widths() {
    let tmp = TempVault::new(&[
        ("Blood.md", LONG_VALUES_NOTE),
        ("Target Note.md", "# Target Note\n"),
    ]);
    for (label, width, height) in [("desktop", 1180.0, 900.0), ("compact", 390.0, 844.0)] {
        let mut rt = runtime(&tmp, "Blood");
        rt.viewport = (width, height);
        rt.update(|_, _| {});
        frame(&mut rt);
        rt.update(|_, _| {});
        frame(&mut rt);
        assert_eq!(
            rt.state.compact(),
            label == "compact",
            "{label} compact mode mismatch"
        );
        let panel = element(&rt, "properties");

        // 0: plain scalar value (Blood.md example)
        let source_cell = element(&rt, "property-value-0");
        let source_text = element(&rt, "property-text-0-0");
        assert_eq!(source_text.text.as_deref(), Some(LONG_SOURCE));
        assert_within_x(
            source_cell.rect,
            panel.rect,
            &format!("{label} source cell"),
        );
        assert_within_x(
            source_text.rect,
            source_cell.rect,
            &format!("{label} source text"),
        );
        assert!(
            source_text.rect[3] > 24.0,
            "{label} source text stayed on a single line: rect={:?} cell={:?}",
            source_text.rect,
            source_cell.rect
        );

        // 1: plain text before and after a wikilink
        let mixed_cell = element(&rt, "property-value-1");
        let mixed_before = element(&rt, "property-text-1-0");
        let mixed_link = element(&rt, "property-link-1-1");
        let mixed_after = element(&rt, "property-text-1-2");
        assert_within_x(mixed_cell.rect, panel.rect, &format!("{label} mixed cell"));
        assert_within_x(
            mixed_before.rect,
            mixed_cell.rect,
            &format!("{label} mixed before"),
        );
        assert_within_x(
            mixed_link.rect,
            mixed_cell.rect,
            &format!("{label} mixed link"),
        );
        assert_within_x(
            mixed_after.rect,
            mixed_cell.rect,
            &format!("{label} mixed after"),
        );
        assert!(
            mixed_before.rect[3] > 24.0 && mixed_after.rect[3] > 24.0,
            "{label} mixed runs did not wrap: before={:?} after={:?}",
            mixed_before.rect,
            mixed_after.rect
        );

        // 2: long wikilink chip
        let link_cell = element(&rt, "property-value-2");
        let link_chip = element(&rt, "property-link-2-0");
        assert_within_x(
            link_chip.rect,
            link_cell.rect,
            &format!("{label} link chip"),
        );
        assert_within_x(
            link_chip.rect,
            panel.rect,
            &format!("{label} link chip panel"),
        );

        // 3: long tag chip
        let tag_cell = element(&rt, "property-value-3");
        let tag_chip = element(&rt, "properties-tag-3-0");
        assert_within_x(tag_chip.rect, tag_cell.rect, &format!("{label} tag chip"));
        assert_within_x(
            tag_chip.rect,
            panel.rect,
            &format!("{label} tag chip panel"),
        );

        // 4: long list item chip
        let item_cell = element(&rt, "property-value-4");
        let item_chip = element(&rt, "property-item-4-0");
        assert_within_x(
            item_chip.rect,
            item_cell.rect,
            &format!("{label} item chip"),
        );
        assert_within_x(
            item_chip.rect,
            panel.rect,
            &format!("{label} item chip panel"),
        );

        // 5: long raw value fallback
        let raw_cell = element(&rt, "property-value-5");
        let raw_text = element(&rt, "property-raw-5");
        assert_within_x(raw_text.rect, raw_cell.rect, &format!("{label} raw text"));
        assert_within_x(
            raw_text.rect,
            panel.rect,
            &format!("{label} raw text panel"),
        );
        assert!(
            raw_text.rect[3] > 24.0,
            "{label} raw text stayed on a single line: rect={:?} cell={:?}",
            raw_text.rect,
            raw_cell.rect
        );
    }

    // RawSource mode also keeps long lines inside the Properties panel.
    for (label, width, height) in [("desktop", 1180.0, 900.0), ("compact", 390.0, 844.0)] {
        let mut rt = runtime(&tmp, "Blood");
        rt.viewport = (width, height);
        rt.update(|_, _| {});
        frame(&mut rt);
        rt.update(|_, _| {});
        frame(&mut rt);
        rt.update(|s, _| s.set_properties_visibility(PropertiesVisibility::RawSource));
        frame(&mut rt);
        let panel = element(&rt, "properties");
        let raw_line = element(&rt, "properties-raw-0");
        assert_within_x(
            raw_line.rect,
            panel.rect,
            &format!("{label} raw-source line 0"),
        );
    }
}

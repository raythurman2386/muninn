//! Search v2 UI wiring (U1/U4 light): sidebar operators/snippets/diacritics
//! and palette quick-open/search-v2 results.

use muninn_core::testing::TempVault;
use muninn_ui::{PaletteItem, Settings, State, on_key, poll, view};
use rune::{ElementInfo, Env, Runtime};

fn vault() -> TempVault {
    TempVault::new(&[
        ("Café.md", "# Café\n\nA naïve résumé body about espresso.\n"),
        (
            "Work.md",
            "---\ntags: [work]\n---\n# Work\n\nProject notes with cafe references.\n",
        ),
        ("Other.md", "# Other\n\nUnrelated things.\n"),
    ])
}

fn runtime(tmp: &TempVault) -> Runtime<State> {
    let mut rt = Runtime::new(
        State::with_settings(
            tmp.path().to_path_buf(),
            muninn_core::testing::cleaned_up(tmp.path().with_extension("state")),
            tmp.path().with_extension("config"),
            Settings::default(),
        ),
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

#[test]
fn sidebar_search_supports_operators_diacritics_and_exclusion() {
    let tmp = vault();
    let mut rt = runtime(&tmp);
    let cafe = rt.state.vault.resolve("Café").expect("Café");
    let work = rt.state.vault.resolve("Work").expect("Work");

    // tag: operator reaches the sidebar list and excludes non-matching notes.
    rt.update(|s, _| s.search.replace_text("tag:work"));
    frame(&mut rt);
    assert_eq!(rt.state.sidebar_notes(), vec![work]);
    assert_eq!(rt.state.search_results_for("tag:work"), vec![work]);

    // Diacritics fold in both directions.
    for query in ["cafe", "café", "CAFE"] {
        let ids = rt.state.search_results_for(query);
        assert!(ids.contains(&cafe), "{query:?} finds Café: {ids:?}");
        assert!(ids.contains(&work), "{query:?} finds Work body: {ids:?}");
        assert!(!ids.contains(&rt.state.vault.resolve("Other").unwrap()));
    }

    // Negation excludes the note matching the negated term.
    let ids = rt.state.search_results_for("cafe -espresso");
    assert!(ids.contains(&work), "Work still matches: {ids:?}");
    assert!(
        !ids.contains(&cafe),
        "Café is excluded by -espresso: {ids:?}"
    );

    // Body match carries a snippet, rendered on the sidebar row.
    rt.update(|s, _| s.search.replace_text("naïve"));
    frame(&mut rt);
    let hits = rt.state.search_hits_for("naïve");
    assert_eq!(hits.len(), 1);
    assert!(
        hits[0].snippet.contains("naïve"),
        "structured search returns a body snippet: {:?}",
        hits[0].snippet
    );
    let snippet_key = format!("note-row-{cafe}-snippet");
    assert!(
        rt.find(&snippet_key).is_some(),
        "the sidebar row draws the search-v2 snippet"
    );
    let label = rt
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some(snippet_key.as_str()))
        .and_then(|element| element.text.or(element.help))
        .expect("snippet text or help");
    assert!(label.contains("naïve"), "snippet row text: {label:?}");
}

#[test]
fn palette_note_search_uses_quick_open_and_search_v2() {
    let tmp = vault();
    let mut rt = runtime(&tmp);
    let cafe = rt.state.vault.resolve("Café").expect("Café");
    let work = rt.state.vault.resolve("Work").expect("Work");

    rt.update(|s, _| s.open_palette());
    frame(&mut rt);

    rt.update(|s, _| s.palette_field.replace_text("tag:work"));
    frame(&mut rt);
    let items = rt.state.palette_items();
    assert!(items.contains(&PaletteItem::Note(work)), "{items:?}");
    assert!(
        !items.contains(&PaletteItem::Note(cafe)),
        "operator filters the palette too: {items:?}"
    );

    rt.update(|s, _| s.palette_field.replace_text("cafe"));
    frame(&mut rt);
    let items = rt.state.palette_items();
    assert!(items.contains(&PaletteItem::Note(cafe)), "{items:?}");
    assert!(items.contains(&PaletteItem::Note(work)), "{items:?}");

    // Fuzzy quick-open finds the title by subsequence, diacritic-insensitive.
    rt.update(|s, _| s.palette_field.replace_text("cf"));
    frame(&mut rt);
    let items = rt.state.palette_items();
    assert!(
        items.contains(&PaletteItem::Note(cafe)),
        "quick-open subsequence finds Café: {items:?}"
    );

    // The palette row shows the body snippet for a search-v2 body hit.
    rt.update(|s, _| s.palette_field.replace_text("naïve"));
    frame(&mut rt);
    let elements = rt.elements();
    let row = elements
        .iter()
        .find(|element| element.key.as_deref() == Some("palette-item-0"))
        .expect("palette row");
    assert!(
        row.label
            .as_deref()
            .is_some_and(|label| label.contains("Café"))
    );
    assert!(
        elements
            .iter()
            .filter_map(|element| element.text.as_deref())
            .any(|text| text.contains("naïve")),
        "palette draws the search snippet"
    );
}

const MULTILINE_BODY: &str = "# Notes\n\nalpha\n\n## Section\n- one daily task\n- next line\n- another line of context\n- closing line\n";

/// Two notes whose only `daily` match sits in a multi-line body, so a raw
/// source window around the match spans several source lines.
fn multiline_vault() -> TempVault {
    let one = MULTILINE_BODY.replace("# Notes", "# One");
    let two = MULTILINE_BODY.replace("# Notes", "# Two");
    TempVault::new(&[("One.md", one.as_str()), ("Two.md", two.as_str())])
}

/// The runtime uses `Env::new(true, 2.0)`, so the 16 pt caption line is 32 pt.
const CAPTION_LINE: f32 = 32.0;

fn is_descendant(elements: &[ElementInfo], mut index: usize, ancestor: usize) -> bool {
    while let Some(parent) = elements[index].parent {
        if parent == ancestor {
            return true;
        }
        index = parent;
    }
    false
}

#[test]
fn sidebar_snippet_stays_one_line_for_multiline_body_match() {
    let tmp = multiline_vault();
    let mut rt = runtime(&tmp);
    let one = rt.state.vault.resolve("One").expect("One");
    let two = rt.state.vault.resolve("Two").expect("Two");

    rt.update(|s, _| s.search.replace_text("daily"));
    frame(&mut rt);

    let hits = rt.state.search_hits_for("daily");
    assert_eq!(hits.len(), 2, "both multi-line notes match: {hits:?}");
    for hit in &hits {
        assert!(
            hit.snippet.contains("daily"),
            "body match carries a snippet: {:?}",
            hit.snippet
        );
    }

    let elements = rt.elements();
    let mut rows = Vec::new();
    for id in [one, two] {
        let snippet_key = format!("note-row-{id}-snippet");
        assert!(
            rt.find(&snippet_key).is_some(),
            "the sidebar row draws the search-v2 snippet"
        );
        let element = elements
            .iter()
            .find(|element| {
                !element.exiting && element.key.as_deref() == Some(snippet_key.as_str())
            })
            .expect("sidebar snippet element");
        let text = element.text.as_deref().expect("snippet text");
        assert!(text.contains("daily"), "sidebar snippet: {text:?}");
        assert!(
            !text.contains(['\n', '\r']),
            "sidebar snippet must be one line, got newline(s): {text:?}"
        );
        let snippet_rect = rt
            .presented(&snippet_key)
            .unwrap_or_else(|| panic!("missing presented {snippet_key}"))
            .0;
        assert!(
            snippet_rect[3] <= CAPTION_LINE + 0.5,
            "sidebar snippet {snippet_key} is {:.1} pt tall, not one {CAPTION_LINE} pt caption line: {text:?}",
            snippet_rect[3]
        );
        let row_key = format!("note-row-{id}");
        let row_rect = rt
            .presented(&row_key)
            .unwrap_or_else(|| panic!("missing presented {row_key}"))
            .0;
        assert!(
            snippet_rect[1] >= row_rect[1] - 0.5
                && snippet_rect[1] + snippet_rect[3] <= row_rect[1] + row_rect[3] + 0.5,
            "snippet {snippet_rect:?} spills outside its sidebar row {row_rect:?}"
        );
        rows.push((row_key, row_rect));
    }
    rows.sort_by(|a, b| a.1[1].total_cmp(&b.1[1]));
    assert!(
        rows[0].1[1] + rows[0].1[3] <= rows[1].1[1] + 0.5,
        "sidebar rows overlap: {:?} and {:?}",
        rows[0],
        rows[1]
    );
}

#[test]
fn palette_note_subtitle_stays_one_line_for_multiline_body_match() {
    let tmp = multiline_vault();
    let mut rt = runtime(&tmp);
    let one = rt.state.vault.resolve("One").expect("One");
    let two = rt.state.vault.resolve("Two").expect("Two");

    rt.update(|s, _| s.open_palette());
    frame(&mut rt);
    rt.update(|s, _| s.palette_field.replace_text("daily"));
    frame(&mut rt);

    let items = rt.state.palette_items();
    assert!(
        items.contains(&PaletteItem::Note(one)) && items.contains(&PaletteItem::Note(two)),
        "search v2 lists both multi-line notes: {items:?}"
    );

    let elements = rt.elements();
    let mut rows = Vec::new();
    for title in ["One", "Two"] {
        let row_index = elements
            .iter()
            .position(|element| {
                !element.exiting
                    && element
                        .key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("palette-item-"))
                    && element.label.as_deref() == Some(title)
            })
            .unwrap_or_else(|| panic!("palette row for {title}"));
        let row = &elements[row_index];
        let row_key = row.key.clone().expect("palette row key");
        assert!(
            rt.find(&row_key).is_some(),
            "palette row {row_key} is on screen"
        );
        let subtitle = elements
            .iter()
            .enumerate()
            .find(|(index, element)| {
                !element.exiting
                    && is_descendant(&elements, *index, row_index)
                    && element
                        .text
                        .as_deref()
                        .is_some_and(|text| text.contains("daily"))
            })
            .map(|(_, element)| element)
            .unwrap_or_else(|| panic!("palette subtitle on {row_key} shows the snippet"));
        let text = subtitle.text.as_deref().expect("subtitle text");
        assert!(
            !text.contains(['\n', '\r']),
            "palette subtitle must be one line, got newline(s): {text:?}"
        );
        assert!(
            subtitle.rect[3] <= CAPTION_LINE + 0.5,
            "palette subtitle on {row_key} is {:.1} pt tall, not one {CAPTION_LINE} pt caption line: {text:?}",
            subtitle.rect[3]
        );
        let row_rect = rt
            .presented(&row_key)
            .unwrap_or_else(|| panic!("missing presented {row_key}"))
            .0;
        assert!(
            subtitle.rect[1] >= row_rect[1] - 0.5
                && subtitle.rect[1] + subtitle.rect[3] <= row_rect[1] + row_rect[3] + 0.5,
            "palette subtitle {:?} spills outside its row {row_rect:?}",
            subtitle.rect
        );
        rows.push((row_key, row_rect));
    }
    rows.sort_by(|a, b| a.1[1].total_cmp(&b.1[1]));
    assert!(
        rows[0].1[1] + rows[0].1[3] <= rows[1].1[1] + 0.5,
        "palette rows overlap: {:?} and {:?}",
        rows[0],
        rows[1]
    );
}

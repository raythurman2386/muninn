//! Search v2 UI wiring (U1/U4 light): sidebar operators/snippets/diacritics
//! and palette quick-open/search-v2 results.

use muninn_core::testing::TempVault;
use muninn_ui::{PaletteItem, Settings, State, on_key, poll, view};
use rune::{Env, Runtime};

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

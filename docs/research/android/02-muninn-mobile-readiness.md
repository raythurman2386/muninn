# Muninn mobile UI readiness — research

Status: research only, no code or config changed. Date: 2026-12-03.
Scope: **Muninn's own UI and interaction code** (`crates/muninn-ui`, plus the
`muninn-app` window spec). Rune/Android capability analysis and Android platform
integration belong to the sibling research docs; Rune APIs are cited here only
where Muninn calls them.

Legend used below: **[V]** = verified code fact (the file and line state it);
**[I]** = inference about what that means at ~360–430 CSS px, not measured on a
phone; **[U]** = unverified, no evidence found in this repo. Where a symptom is
only inferred, it is marked as such. No phone screenshot or device run was
performed for this doc.

## Executive summary

- **[V]** The app declares `min_size: Some((840.0, 560.0))` and opens at
  1180×780 (`crates/muninn-app/src/main.rs:153-160`; defaults in
  `crates/muninn-ui/src/state.rs:1242-1243`). **[I]** A 360–430 px phone is
  below that floor; how Rune clamps or scales it is **[U]** and belongs to the
  Rune-side research. Every layout observation below therefore describes what
  the current tree *asks* for, not a captured phone rendering.
- **[V]** Navigation is a permanently visible 258 pt sidebar (228 pt below
  900 px), a 58 pt top bar with five labelled mode buttons, and a links rail
  that only appears at ≥980 px (`crates/muninn-ui/src/view.rs:32-33`,
  `:377-385`, `:4911-4995`, `:5121-5198`, `:3141-3143`). **[I]** There is no
  tab bar, drawer, or bottom-sheet hierarchy: the desktop two-column shell is
  the only shell, so navigation needs redesign, not a width tweak.
- **[V]** The primary command surface is chords and pointer gestures: the Help
  map lists ⌘/Ctrl letters, F2/Del, Esc, right-click, double-click, wheel,
  Shift+wheel, Alt+arrows, Cmd+click, and pinch (`crates/muninn-ui/src/keys.rs:16-201`,
  `crates/muninn-ui/src/view.rs:3333-3448`). **[I]** A phone has no physical
  keyboard or right button; only some of these have visible-button equivalents
  today (Kanban card `⋯`, Board toolbar, Settings tabs).
- **[V]** Pinch zoom is already wired on both canvases through Rune's
  `on_magnify` (`crates/muninn-ui/src/graph_view.rs:138-143`,
  `crates/muninn-ui/src/board_view.rs:1485-1497`). This is the strongest reuse
  candidate for touch; whether the Android gesture pipeline actually delivers
  those events is **[U]**.
- **[V]** The closest thing to a responsive rule is a set of *desktop* width
  thresholds: sidebar 900, rail/Settings two-column 980, Kanban compact header
  1000, Help columns 760/1200 of remaining inner width
  (`view.rs:377-381`, `:3141`, `:1551-1565`, `kanban_view.rs:663-667`,
  `view.rs:3255-3274`). **[I]** None of these produces a phone layout; they
  only shed chrome in stages.
- **[V]** The existing geometry harness renders every copy-heavy surface at
  840×640 and 1180×780 (`crates/muninn-ui/tests/text_geometry.rs:1-10`, `:36`;
  `docs/i18n.md:738-769`) and the X11 smoke harness drives real mouse/wheel/key
  input (`scripts/ui-smoke/harness.py:1-30`, `scripts/ui-smoke.sh:1-30`).
  **[I]** These are the cheapest places to add phone-size and touch-gesture
  coverage once a mobile target exists.

## Desktop assumptions inventory

| Area | Symptom on phone | Evidence (file:line) | Severity | Suggested direction |
| --- | --- | --- | --- | --- |
| Window floor | **[V]** Minimum size is 840×560 and initial size 1180×780. **[I]** Phone widths are below the declared floor. | `crates/muninn-app/src/main.rs:153-160`; `crates/muninn-ui/src/state.rs:1242-1243` | Critical | Make the size floor target-dependent; add a phone layout breakpoint before any other fix. |
| Shell / sidebar | **[V]** Sidebar is a fixed 258 pt column (228 pt when `window_width < 900`). **[I]** It consumes ~60–70% of a 360 px phone before the page starts. | `crates/muninn-ui/src/view.rs:32-33`, `:377-385` | Critical | Drawer / sheet / bottom navigation; keep the note list as a separate screen. |
| Top bar | **[V]** 58 pt row with sidebar toggle, Focus, Back/Forward, title/path, optional Kanban button, and five labelled mode tabs; only title/path truncate. **[I]** It will not fit without wrapping or hiding. | `crates/muninn-ui/src/view.rs:4911-4995`, `:5121-5198` | High | Icon-only or bottom tab bar; move history/Focus into a menu. |
| Links rail | **[V]** Deliberately hidden below 980 px. **[I]** Backlinks/links are simply unavailable on a phone-sized window. | `crates/muninn-ui/src/view.rs:3141-3143`, `:6103` | Medium | Reach them from a note-level sheet, not a side rail. |
| Help | **[V]** One-column fallback still reserves a 220 pt key column; 28 pt page padding; width assumes a sidebar is removed from the main column. **[I]** Key rows will overflow or be crushed. | `crates/muninn-ui/src/view.rs:3236-3275`, `:3923-3957` | High | Rewrite Help as gesture cards; drop the key column on phone. |
| Command palette | **[V]** Fixed `w(560).max_w(560)` modal card. **[I]** Wider than a 360–430 px viewport. | `crates/muninn-ui/src/view.rs:3663-3712` | High | Sheet-like full-width minus safe margins. |
| Context menus | **[V]** Menus open from `on_secondary_press` (right-click); note and folder rows have no visible menu button. Menus are 260 pt wide (Kanban) with a height clamp. **[I]** No right button means those actions are undiscoverable/unreachable unless long-press maps to secondary press (**[U]**). | `crates/muninn-ui/src/view.rs:2400-2403`, `:2522-2530`, `:2610-2633`, `:705-712`, `:545-547`; `crates/muninn-ui/src/state.rs:6771-6794` | Critical | Add explicit overflow buttons to note/folder/board rows; keep long-press as an accelerant. |
| Hover-only information | **[V]** Tag info replaces the graph info card only while a tag node is hovered (`on_hover_change`); missing-link styling uses a hover colour; rows use hover as their highlight. **[I]** Hover state does not exist on touch, so that information disappears. | `crates/muninn-ui/src/graph_view.rs:667-700`, `:949-984`; `crates/muninn-ui/src/view.rs:5531-5544`, `:688-694` | Medium | Make tag/info a tap-selected state; do not encode meaning in hover alone. |
| Shortcuts / modifiers | **[V]** Almost all shell actions are `e.is_command(...)`; F2, Del, Esc, `?`, Alt+arrows, Shift+arrows, Cmd+click, Cmd+Enter are first-class. **[I]** Physical-keyboard-only on a phone. | `crates/muninn-ui/src/keys.rs:16-201`; `crates/muninn-ui/src/view.rs:3333-3448`; `crates/muninn-ui/src/kanban_lanes.rs:721-745`; `crates/muninn-ui/src/board_edit.rs:13-22` | Critical | Parallel visible actions for every chord that matters on mobile (save, undo, mode, search, menu). |
| Double-click | **[V]** Canvas fit, node open, card edit, and shape label edit use `on_double_press`. **[I]** Double-tap may or may not be delivered as double-press on touch (**[U]**); even when it is, it is undiscoverable. | `crates/muninn-ui/src/graph_view.rs:149`, `:603`; `crates/muninn-ui/src/board_view.rs:1528-1539`; `crates/muninn-ui/src/kanban_view.rs:1661-1664` | High | Add explicit Open/Edit/Fit buttons in sheets and info cards. |
| Write editor width | **[V]** Body is `max_w(780)` with `px(52)`; completion list is fixed `w(420)`. **[I]** 52+52 pt padding alone eats ~29% of a 360 px screen and the completion list overflows. | `crates/muninn-ui/src/view.rs:5346`, `:5412-5422` | High | Responsive padding and full-width-minus-margin completion sheet. |
| Write editing model | **[V]** Tab indents instead of moving focus; Enter is intercepted for `[[` completion/list continuation; completion claims Up/Down/Enter/Tab/Escape; rich paste is converted to Markdown. | `crates/muninn-ui/src/view.rs:5303-5331`; `crates/muninn-ui/src/state.rs:3002-3110`, `:3425-3486`; `crates/muninn-ui/src/paste.rs:1-27` | Medium | Need a mobile text toolbar (tab, link, list, undo, paste) and a soft-keyboard-aware field. |
| IME / composition | **[U]** No Muninn-side IME/composition/preedit hooks in the editor or board text field; web plan explicitly lists IME as a demo gate. | `crates/muninn-ui/src/view.rs:5295-5331`; `crates/muninn-ui/src/board_text.rs:378-402`; `docs/web.md:162-163`, `:424-425` | High (unknown) | Verify Rune's Android IME path before planning; add composition-safe key gating if needed. |
| Read width | **[V]** Preview column is `max_w(744)` with `px(52).py(36)`. **[I]** Same padding problem as Write; wrapping behaviour of the Markdown renderer on a narrow width is **[U]**. | `crates/muninn-ui/src/view.rs:5472-5528` | High | Responsive padding; narrow-width wrap check in `text_geometry.rs`. |
| Attachments | **[V]** Attachments are listed with an Open button that hands a canonical path to the platform handler because `Tx::open_url` refuses `file:`. **[I]** That handler is desktop-only unless the platform agent supplies an Android equivalent. | `crates/muninn-ui/src/view.rs:5719-5726`; `ARCHITECTURE.md:193-198` | High | Share/preview intent on Android; keep the same placeholder row. |
| Graph canvas input | **[V]** Plain wheel zooms at pointer, Shift+wheel pans, `on_magnify` zooms, primary-button drag pans or drags a node, double-press fits; `pointer_buttons([Primary])`. | `crates/muninn-ui/src/graph_view.rs:116-149` | Medium | Pinch is reusable; pan needs one-finger drag that does not fight node drag; zoom buttons need bigger targets. |
| Graph chrome | **[V]** Top-left row pins scope switch + 174 pt search + Fit/Reset/Isolate chips at x=14 with no wrap; info card is 248 pt pinned bottom-left, stats bottom-right, hint bottom-right. | `crates/muninn-ui/src/graph_view.rs:774-804`, `:807-849`, `:931-1064` | High | Collapse to a top sheet plus a bottom info sheet; keep canvas clear. |
| Graph node targets | **[V]** Node card is a 136 pt labelled card with 12 pt text, low-zoom dots are 28 pt glyphs, and drag starts on the node itself. | `crates/muninn-ui/src/graph_view.rs:51`, `:537-618`, `:621-655` | Medium | Keep low-zoom dots but raise tap slop; add node tap → info sheet. |
| Board toolbar | **[V]** Ten 30×30 pt buttons (hand, select, link, 7 tools, palette) in a pinned 36 pt-high row at (12,12). **[I]** ~330 pt wide with gaps — nearly the whole phone width — and below touch-target guidance. | `crates/muninn-ui/src/board_tools.rs:500-540`, `:542-579`; `crates/muninn-ui/src/board_palette.rs:196-229` | Critical | Horizontal scroll / collapsible tool shelf with ≥44 pt targets. |
| Board palette | **[V]** Swatches are 24×24 pt; panel pinned under toolbar; palette toggle is 30 pt. | `crates/muninn-ui/src/board_palette.rs:114`, `:243-262`, `:286-309` | High | Bottom sheet with larger swatches and an explicit Done. |
| Board edit gestures | **[V]** Hit slop 8 pt, handles 8 pt, click travel 2 pt, no resize (handles are display-only); Shift+click multi-select, Cmd+click opens linked note, marquee on empty canvas, arrows nudge, Delete/⌘Z. | `crates/muninn-ui/src/board_edit.rs:31-57`, `:251-366`, `:569-580` | Critical | Touch needs a selection sheet with multi-select/link/undo/delete; increase slop; resolve marquee-vs-pan. |
| Board canvas input | **[V]** Wheel zoom/Shift-wheel pan, `on_magnify` zoom, primary drag dispatches draw/hand/select, double-press fits or edits. **[U]** Two-finger pan is not wired in Muninn code. | `crates/muninn-ui/src/board_view.rs:1459-1539` | High | One-finger pan gesture, two-finger pan/zoom, explicit Undo/Redo buttons. |
| Board text | **[V]** In-canvas text field is pinned at the text's scene point, width from measured text × zoom, Enter inserts newline, Esc or a click outside commits. | `crates/muninn-ui/src/board_text.rs:363-402` | High | Move to a modal editor that survives the soft keyboard, then commit with Done. |
| Board note-link prompt | **[V]** Prompt is `w(320)`; link opening uses ⌘L/⌘Enter/⌘click. | `crates/muninn-ui/src/board_note_link.rs:239`; `crates/muninn-ui/src/board_tools.rs:581-617`; `ARCHITECTURE.md:279-287` | Medium | Full-width sheet; pick note from a searchable list. |
| Kanban layout | **[V]** Lanes are side-by-side in a `scroll_xy()` row; lane width is clamped to 120–720 pt with 12 pt gaps plus a 52 pt strip; Table view is a fixed 1080 pt wide row. | `crates/muninn-ui/src/kanban_view.rs:903-1010`, `:1364-1370`; `crates/muninn-core/src/kanban/layout.rs:37-39`; `crates/muninn-ui/src/kanban_views.rs:52-60` | Critical | One-lane-at-a-time view with lane tabs/swipe; make Table horizontal-scroll or drop it on phone. |
| Kanban header | **[V]** A single 58 pt row holds title/path/status/conflict/filter/archive/view-switch/settings/open-markdown; labels are dropped below 1000 pt but the row still has no wrap. | `crates/muninn-ui/src/kanban_view.rs:661-788`, `:835-901` | High | Split into stacked header + overflow menu/bottom sheet. |
| Kanban card actions | **[V]** Card has `on_press` select, `on_double_press` edit, `on_secondary_press` menu, `on_drag` move; lane has a similar menu hook. **[V]** A visible card menu button exists (`⋯`), so one action already has a touch path. | `crates/muninn-ui/src/kanban_view.rs:1172-1174`, `:1661-1668`, `:2068-2130` | Medium | Promote `⋯` to all rows; provide Move via picker rather than drag only. |
| Kanban keyboard moves | **[V]** Arrows select, Alt+arrows move card, Alt+Shift+arrows move lane, Space/Enter toggles done. | `crates/muninn-ui/src/kanban_lanes.rs:670-757` | Medium | Card sheet with Move / Done / Edit / Date / Time / Archive. |
| Kanban find/filter/pickers | **[V]** Find bar has a fixed 300 pt field; filter panel uses fixed 240 pt + 160 pt fields; menu-opened date picker is a 232×320 pt modal clamped to the window. | `crates/muninn-ui/src/kanban_search.rs:701-718`, `:765-812`; `crates/muninn-ui/src/kanban_dates.rs:628-659` | High | Full-width filter sheet and date/time sheet with native-style wheels. |
| Settings | **[V]** Six-tab segmented bar wraps (`flex_wrap`); one inner scroll; 28 pt page padding; Appearance switches to a single column below 980 pt. | `crates/muninn-ui/src/view.rs:1151`, `:1164-1224`, `:1261-1304`, `:1549-1565` | Medium | Already partially responsive; add stacked cards and larger tab targets. |
| Sync setup | **[V]** Native tab is a segmented provider control plus 4–5 text fields (owner/repo/branch/prefix/client id or store name/client id); Tailnet adds shared key/host fields. Native sync, keyring and dialogs are feature-gated. | `crates/muninn-ui/src/view.rs:849-937`, `:1006-1135`; `crates/muninn-ui/src/lib.rs:59-62`; `crates/muninn-ui/Cargo.toml:38-52` | High | Wizard-style sheet per provider; decide which providers exist on mobile (platform agent). |
| Small targets generally | **[V]** Repeated 22–30 pt controls: folder +/new-folder 22 pt, sidebar buttons 28 pt, mode buttons 26 pt, view tabs 24 pt, Kanban menu rows 30 pt, Board controls 24 pt, Help keycaps 22 pt. | `crates/muninn-ui/src/view.rs:579`, `:595`, `:760`, `:803-831`, `:869`, `:2539`, `:2574`, `:4404-4409`; `crates/muninn-ui/src/board_view.rs:1614-1630`; `crates/muninn-ui/src/kanban_lanes.rs:603-618` | High | Global touch-target pass; prefer a single token/constant rather than scattered literals. |
| Focus model | **[V]** Rune focus groups, focus return, modal layers and named roles are used throughout (note list, menus, toolbar, settings tabs). **[I]** This is a keyboard/AT model; it is useful scaffolding but not a substitute for touch affordances. | `crates/muninn-ui/src/view.rs:158-167`, `:2522-2532`, `:1275-1295`; `crates/muninn-ui/src/board_tools.rs:502-560`; `crates/muninn-ui/src/overlay.rs:334-369`, `:565-604` | Medium | Reuse focus return and roles when adding sheets; do not treat them as mobile navigation. |

## Detailed findings by surface

### Shell / navigation — needs redesign

- **[V]** The root is exactly two children when the sidebar is visible:
  `sidebar()` then `main_column()` (`crates/muninn-ui/src/view.rs:35-91`).
  Sidebar hidden is still an empty slot, so the main column never moves
  (`view.rs:77-91`). **[I]** This is a desktop split-pane assumption; a phone
  needs one active surface at a time.
- **[V]** Window size is discovered from Rune's drawn-layout callback and stored
  in `State` (`view.rs:57-63`; fields at `crates/muninn-ui/src/state.rs:736-738`).
  **[I]** Muninn already has the input needed for breakpoint logic; the missing
  piece is layout branches, not measurement.
- **[V]** Existing breakpoints are one-way simplifications: sidebar 900
  (`view.rs:377-381`), rail 980 (`view.rs:3141-3143`), Kanban labels 1000
  (`kanban_view.rs:663-667`), Settings two-column 980 (`view.rs:1551-1565`),
  Help columns (`view.rs:3255-3274`). **[I]** No branch selects a different
  navigation hierarchy.
- **[V]** Drop-anywhere file import is bound to the root element
  (`view.rs:64-76`). **[I]** File drag-and-drop has no phone analogue; import
  needs a visible button/picker (the desktop `⌘I` path is native-gated at
  `crates/muninn-ui/src/keys.rs:204-219`).

### Write — needs adaptation

- **[V]** The editor field is a `text_input` with `on_edit`, `on_input_paste`,
  `on_submit`, and `on_input_key` (`view.rs:5291-5331`). It has no visible
  formatting toolbar; Tab is indent, Enter is intercepted, and `[[`/`#`
  completion is driven by caret analysis (`state.rs:3002-3110`,
  `:3425-3486`). **[I]** On a soft keyboard, all of those are either missing
  keys or competing with IME.
- **[V]** Completion rows are 28 pt high in a 420 pt-wide list
  (`view.rs:5409-5469`). **[I]** Above a soft keyboard the visible list height
  shrinks further; no `Tx::scroll_into_view` for the active completion row is
  visible in this code (**[U]** whether Rune does it).
- **[V]** Paste handles `ClipboardContent` and converts rich HTML to Markdown
  (`view.rs:5303-5306`; `crates/muninn-ui/src/paste.rs:1-27`;
  `crates/muninn-ui/src/state.rs:3477-3486`). **[I]** Whether a mobile clipboard
  supplies those content variants is **[U]**, but the plain-text decline path
  means typing stays correct even if it does not.
- **[V]** Focus mode dims all but the caret's paragraph via `spans` and centres
  the caret line (`view.rs:5332-5345`; `crates/muninn-ui/src/focus.rs`). **[I]**
  The feature itself is keyboard-first; it may still be useful in a phone
  editor, but its entry point is a chord (`keys.rs:81-95`).

### Read — needs adaptation

- **[V]** Preview is a memoized `Markdown` view with link handlers, a 744 pt
  max-width column, 52 pt horizontal padding, and an attachment strip
  (`view.rs:5472-5528`). Missing links get a dim style with a hover underline
  (`view.rs:5531-5544`). **[I]** Tap targets for inline links are the text runs
  themselves; there is no link-disambiguation or enlarged hit area in Muninn
  code.
- **[V]** Heading links scroll to block keys computed from the preview source
  (`view.rs:5479-5501`, `:5547-5560`). **[I]** This is a useful deep-link seam
  for a phone layout that opens a note at a heading.
- **[V]** Attachment Open delegates to the platform handler
  (`view.rs:5719-5726`; `ARCHITECTURE.md:193-198`). **[I]** Needs an Android
  intent/share path from the platform agent; Muninn's own row is reusable.

### Graph — needs redesign of chrome, canvas mostly reusable

- **[V]** Wheel/pinch/drag/double-press are all bound on the canvas
  (`graph_view.rs:116-149`). **[I]** Pinch is a real head start; one-finger pan
  works via primary drag on empty canvas, but node drag uses the same pointer,
  so touch disambiguation (long-press to drag a node, immediate drag to pan) is
  a design decision, not yet code.
- **[V]** Controls are a single unpinned-wrap row at the top-left
  (`graph_view.rs:774-804`), search box 174 pt (`:807-849`), info card 248 pt
  bottom-left (`:949-1049`), stats and hint bottom-right (`:931-947`,
  `:1051-1064`). **[I]** On a phone these overlays cover most of the canvas and
  the top row will not fit.
- **[V]** Tag filtering is exposed only through hovering a tag node; the info
  card switches to tag details while hovered (`graph_view.rs:667-700`,
  `:949-984`). **[I]** With no hover, tag discovery and filtering vanish.
- **[V]** Node cards are 136 pt wide with 12 pt text and truncate long titles;
  duplicate titles show only a parent hint (`graph_view.rs:537-618`). **[I]**
  Labels are readable at desktop zoom but small on phone; a tap-to-inspect
  sheet would let the canvas use dots at all zooms.
- **[V]** `graph_key` owns arrows/zoom/fit/isolate (`crates/muninn-ui/src/state.rs:3861-3960`;
  `crates/muninn-ui/src/keys.rs:48-55`). **[I]** All need visible buttons.

### Board — needs redesign

- **[V]** Tool selection is a pinned 10-button toolbar; tool letters (`R`, `D`,
  `O`, `A`, `L`, `P`, `T`, `V`/`1`) are documented as the fast path
  (`crates/muninn-ui/src/board_tools.rs:1-14`, `:500-579`). **[I]** No keyboard
  means the toolbar is the only way in, and it is too dense for a phone.
- **[V]** Selection supports click, Shift+click, drag-move, marquee, arrow
  nudge, Delete, and Cmd+A; handles do not resize
  (`board_edit.rs:1-37`, `:251-366`). **[I]** Multi-select, delete, undo, and
  "open linked note" (Cmd+click at `board_edit.rs:274-285`) all require
  modifiers or keys; none has a visible action today.
- **[V]** Camera controls are 24 pt plus/minus/fit buttons with a 46 pt zoom
  readout, and a keyboard/wheel/pinch path (`board_view.rs:1584-1612`,
  `:1459-1497`). **[I]** Zoom buttons need enlarging; pinching is promising
  but untested on Android.
- **[V]** Board text is an in-canvas field pinned to the scene point; commit
  on Esc, newline on Enter, outside press commits
  (`board_text.rs:363-402`; `board_view.rs:1503-1514`). **[I]** A soft keyboard
  will cover the canvas and the pinned position; a modal editor is safer.
- **[V]** Board save/autosave/recovery rules are model-level and independent
  of pointer input (`ARCHITECTURE.md:243-270`). **[I]** The data safety work
  does not need redoing; only the gesture/action layer does.

### Kanban — needs redesign

- **[V]** The board view is horizontal lanes with `scroll_xy()`, minimum lane
  width 120 pt, and a 52 pt left strip (`kanban_view.rs:903-1010`,
  `:1364-1370`, `:96-98`; `crates/muninn-core/src/kanban/layout.rs:37-39`).
  **[I]** A 360 px phone shows at most one lane at a time; lane switching needs
  first-class UI.
- **[V]** List/Table views use fixed 150/180/76 pt columns and a 1080 pt table
  width (`crates/muninn-ui/src/kanban_views.rs:52-60`). **[I]** Table is
  effectively desktop-only without a dedicated phone mode.
- **[V]** Cards drag by their body and lanes by their header; a press travels
  less than 2 pt stays a click; drop slots come from measured rects
  (`crates/muninn-ui/src/kanban_drag.rs:1-28`, `:124-195`;
  `ARCHITECTURE.md:220-227`). **[I]** Drag is the natural phone gesture, but
  long-press-to-drag must not fight vertical scrolling in a 2 pt click window;
  a Move action on the card sheet is the safer primary path.
- **[V]** The card menu already has a visible `⋯` trigger (as well as
  right-click) and offers Edit, Insert, Duplicate, Done, Date/Time, Split,
  Move, Copy link, New note, Archive, Delete (`view.rs:2441-2494`;
  `kanban_view.rs:2068-2130`). **[I]** This is the best existing mobile
  affordance in the app; make it the model for note/folder/board rows.
- **[V]** Filter and Find use fixed-width fields; the date picker is a
  232×320 pt modal (`kanban_search.rs:701-718`, `:765-812`;
  `kanban_dates.rs:628-659`). **[I]** Replace with stacked sheets.
- **[V]** Card text wraps at spaces with a zero-width-space fallback for long
  runs (`crates/muninn-ui/src/kanban_wrap.rs:1-23`). **[I]** That mitigation is
  valuable on narrow lanes; preserve it.

### Settings — needs adaptation

- **[V]** Settings is a page replacing the main column, with a wrapping six-tab
  segmented bar, one scroll container, and 28 pt padding
  (`view.rs:1164-1224`, `:1261-1304`). **[I]** The wrapping was added for
  narrow desktop columns, so the pattern can be reused directly on phone.
- **[V]** Appearance already collapses its two-card row below 980 pt
  (`view.rs:1549-1565`). **[I]** The remaining work is target sizes, font
  sizes, and stacking the remaining card rows, not a new information
  architecture.
- **[V]** Some settings are permanently unavailable on non-native builds
  (tray, login item, startup, self-update at `view.rs:1701-1850`), and the Sync
  tab switches implementations (`view.rs:1954-1988`). **[I]** A mobile build
  will need an explicit decision about which of these appear; hiding them via
  the existing `native` gate is already possible.

### Sync setup — needs redesign

- **[V]** The native Sync tab builds a provider segmented control and 4–5 text
  fields per provider (`view.rs:849-937`), plus Tailnet host/key fields
  (`view.rs:1006-1135`). **[I]** These are desktop-form conventions; a phone
  needs a stepwise flow and a device-friendly auth story.
- **[V]** Native-only modules include `sync_ui`, `lock_session`, `tray`,
  `import_document`, `self_update`, and the sync transports
  (`crates/muninn-ui/src/lib.rs:7-71`; `crates/muninn-ui/Cargo.toml:38-52`).
  **[V]** The web twin already draws a different Sync surface
  (`view.rs:1988-2086`; `docs/web.md:282-315`). **[I]** That is a useful
  precedent for a mobile-specific surface without forking the rest of the UI.

## Existing leverage points

- **Feature gating.** `muninn-ui` has a default `native` feature; native-only
  modules are `cfg`-gated and the browser build drops them
  (`crates/muninn-ui/src/lib.rs:7-71`; `crates/muninn-ui/Cargo.toml:38-52`).
  **[I]** A mobile build can reuse the shared views and replace OS integrations
  one module at a time. Note the older guidance in `ARCHITECTURE.md:342-347`
  still suggests a separate mobile front end; `docs/web.md:45-59` supersedes it
  for web. The mobile decision is **[U]** and is an open question below.
- **Source / clock seams.** `Vault::from_sources` builds a vault from memory
  (`crates/muninn-core/src/vault.rs:347-352`), `VaultStore` is an object-safe
  trait (`crates/muninn-core/src/store.rs:107-113`), and trash timestamps are
  passed in (`crates/muninn-core/src/vault.rs:1585-1593`). **[I]** These make a
  phone-side vault provider possible without changing UI logic.
- **Web/WASM work.** Rune canvas mounting, a semantic DOM layer, web clipboard,
  `Key::ContextMenu`, and WebGPU/WebGL fallback are recorded in
  `docs/web.md:8-29`; the feature-parity decision is at `docs/web.md:45-59`.
  **[I]** Any phone layout work should stay inside the shared `muninn-ui` tree
  so web and mobile do not fork.
- **Responsive primitives already present.** `window_width`/`window_height` in
  `State` (`crates/muninn-ui/src/state.rs:736-738`), the drawn-layout callback
  (`view.rs:57-63`), `flex_wrap` on Settings tabs (`view.rs:1261-1274`),
  width clamps on menus/pickers (`view.rs:2631-2633`,
  `kanban_dates.rs:649-658`), and the rail's width gate (`view.rs:3141-3143`).
- **i18n.** All UI copy goes through typed catalog keys and helpers
  (`crates/muninn-i18n/src/lib.rs:1-60`); keycap glyphs/words are linted
  (`crates/muninn-ui/tests/pseudo_locale.rs:600-640`;
  `xtask/src/i18n_lint.rs:36-39`). **[I]** New gesture labels should be catalog
  keys, not hardcoded ⌘/Ctrl strings — today's shortcut column is deliberately
  raw geometry (`view.rs:3331-3333`).
- **A11y.** Roles, names, help text, focus groups, focus return, and modal
  layers are already applied to note lists, menus, toolbar, tabs, and pickers
  (`view.rs:158-167`, `:2522-2532`, `:1275-1295`;
  `board_tools.rs:502-560`; `overlay.rs:334-369`, `:565-604`). Recorded AT and
  contrast coverage is in `docs/a11y-checklist.md:18-50`.
- **Reduced motion.** One `State::reduced_motion` value drives Rune transitions
  and graph/board camera motion (`view.rs:36-39`; `state.rs:3756`;
  `docs/a11y-checklist.md:43-45`). **[I]** Reuse it if mobile sheets animate.
- **Tests and harnesses.**
  - Unit/integration: `crates/muninn-ui/tests/ui.rs:42-42` (note open, autosave,
    modes), `:456` (graph wheel/Shift-wheel), `:674` (right-click menu),
    `:716` (F2/Delete); `board_canvas.rs:245` (drag pan + wheel zoom);
    `board_rename.rs:103` (right-click helper); `kanban_a11y.rs`,
    `kanban_drag.rs`, `board_edit.rs`, `paste.rs`, `kanban_views.rs` exist as
    named suites in `crates/muninn-ui/tests/`.
  - Geometry harness: `crates/muninn-ui/tests/text_geometry.rs:1-10`, `:36`
    renders surfaces at 840×640 and 1180×780 in five locales.
  - X11 smoke: `scripts/ui-smoke.sh:1-30`, `scripts/ui-smoke/harness.py:1-30`
    drives keys, clicks, right-clicks, drags, double-clicks and wheel notches on
    a windowed app. **[I]** Extending these to phone sizes and touch events is
    the natural regression net; no touch-specific smoke step exists today
    (**[U]**).

## Likely redesign vs small fix

**Small fixes (localised, low risk)**

1. Replace fixed widths with `min(window_width - margin, cap)` for palette
   (`view.rs:3698-3702`), completion list (`view.rs:5421`), Kanban picker
   (`kanban_view.rs:2627-2633`), board note-link prompt
   (`board_note_link.rs:239`), and Kanban filter/find fields
   (`kanban_search.rs:714`, `:804-810`).
2. Make editor/read padding responsive (`view.rs:5346`, `:5522-5524`) and add a
   360–430 px case to `text_geometry.rs:36`.
3. Add visible overflow buttons to note/folder/board rows that call the same
   `open_*_menu` functions (`state.rs:6771-6794`; `kanban_view.rs:449-467`),
   instead of relying on `on_secondary_press` (`view.rs:545`, `:705`,
   `:5701-5708`).
4. Expand touch targets behind one constant; current literals are listed in the
   inventory (e.g. `view.rs:579`, `:595`, `:760`, `:869`, `:4404-4409`;
   `board_tools.rs:561`; `board_palette.rs:114`, `:206`;
   `board_view.rs:1622`; `kanban_lanes.rs:607`).
5. Reuse `flex_wrap` from Settings tabs (`view.rs:1261-1274`) for the top bar's
   mode switch (`view.rs:5121-5198`) and graph controls
   (`graph_view.rs:774-804`) as an interim step.
6. Let the Settings and Help pages keep their existing scroll containers but
   change padding and column counts at a phone breakpoint
   (`view.rs:1196-1223`, `:3236-3275`, `:3923-3957`).

**Redesigns (new interaction, not just sizing)**

1. **Navigation shell:** replace the always-on 258 pt sidebar + 58 pt top bar
   with a phone hierarchy (drawer/bottom tabs + per-surface sheets). Every
   surface currently assumes the two-column root (`view.rs:35-91`).
2. **Command access:** provide visible equivalents for save, undo/redo, search,
   mode switching, help, focus, rename/delete, multi-select, link opening, and
   fit/reset. The current map is shortcut-driven (`keys.rs:16-201`;
   `view.rs:3333-3448`; `board_edit.rs:13-22`).
3. **Board editing:** a bottom tool shelf, a selection/action sheet, larger hit
   slop, and an explicit pan gesture that does not conflict with marquee/node
   drag (`board_tools.rs:500-540`; `board_edit.rs:31-57`, `:251-366`;
   `board_view.rs:1498-1539`). Handles are display-only and resizing is absent
   (`board_edit.rs:31-34`), so touch users cannot resize at all today.
4. **Kanban:** one-lane-at-a-time navigation, a card action sheet that includes
   Move/Date/Time/Done/Archive, and a touch-friendly card editor. The board's
   drag model and dense header are desktop-first (`kanban_view.rs:661-788`,
   `:903-1010`, `:1661-1668`; `kanban_drag.rs:1-28`).
5. **Graph:** top/bottom sheets for controls and node info, tap-to-select before
   open, and a touch policy for node drag vs canvas pan
   (`graph_view.rs:774-804`, `:949-1049`, `:116-149`).
6. **Text entry:** soft-keyboard-aware editor with a mobile toolbar and a
   composition-safe key gate; verify IME first (**[U]**;
   `view.rs:5291-5331`; `board_text.rs:363-402`; `docs/web.md:424-425`).
7. **Sync setup:** provider wizard with a mobile auth path and a clear decision
   about which native-only providers exist on a phone
   (`view.rs:849-1135`, `:1988-2086`; `docs/web.md:68-77`).

## Open questions

1. **Front-end architecture.** `ARCHITECTURE.md:342-347` still says a future
   mobile front end should consume `muninn-core`/`muninn-graph` directly;
   `docs/web.md:45-59` reverses that recommendation for web by reusing
   `muninn-ui`. Is mobile Option A (reuse the shared UI behind more `cfg`
   seams) or a separate front end? This decision changes the scope of
   everything above.
2. **Rune gesture delivery.** Does the pinned Rune map Android long-press to
   `on_secondary_press`, double-tap to `on_double_press`, two-finger drag to a
   wheel/magnify event, and text selection handles to `TextEdit`? Muninn calls
   `on_secondary_press`, `on_double_press`, `on_wheel`, `on_magnify`, and
   `on_drag` (`view.rs:545`, `:705`; `graph_view.rs:116-149`;
   `board_view.rs:1459-1539`), but the event source is outside this lane and
   remains **[U]** here.
3. **Mobile keyboard / IME.** Does Rune's `TextEdit` preserve composition while
   `on_input_key` claims Enter/Tab/Escape (`view.rs:5309-5331`,
   `board_text.rs:394-401`)? The web plan lists IME as a gate
   (`docs/web.md:162-163`, `:424-425`); no phone evidence exists yet.
4. **Safe areas and keyboard insets.** No inset/safe-area API is referenced in
   `muninn-ui` (**[U]**). Pinned overlays (`view.rs:2631-2633`;
   `board_view.rs:1584-1612`, `:1654-1671`; `graph_view.rs:931-1064`) need to
   know about notches and the soft keyboard.
5. **Minimum size.** Will Rune honour a smaller `min_size` on Android, and what
   happens at 360×640 vs 430×932? Only `crates/muninn-app/src/main.rs:156`
   is authoritative today.
6. **Attachment / file import.** Which Android intent or share path replaces
   `xdg-open`/`open`/`start` and drag-drop import
   (`ARCHITECTURE.md:193-198`; `view.rs:64-76`, `:5719-5726`)? Platform-agent
   territory.
7. **Sync providers on mobile.** Native keyring, loopback OAuth, Tailnet host,
   and self-update are gated out of non-native builds
   (`crates/muninn-ui/src/lib.rs:7-71`; `crates/muninn-ui/Cargo.toml:38-52`;
   `docs/web.md:68-77`). Which of GitHub PAT, Drive GIS, and Tailscale ship on
   phone?
8. **Fonts and text sizes.** The UI uses numeric point sizes (`k.ty.*`, e.g.
   `view.rs:5295`, `:5531-5543`; `board_view.rs:1667`) and there is no
   OS-scaled font-size seam found in `muninn-ui` (**[U]**). Is static point
   sizing acceptable, or is a dynamic type / zoom preference needed?
9. **Touch target standard.** The repo has a 24 pt palette swatch documented as
   "named, focusable" (`docs/a11y-checklist.md:30-31`) but no mobile target
   budget. Pick a number (44 pt?) before doing the scattered-literal pass.

## Sources inspected

Orientation: `ARCHITECTURE.md:1-349` (especially `:193-198`, `:220-227`,
`:243-270`, `:342-347`), `docs/web.md:8-29`, `:45-59`, `:68-77`,
`:134-150`, `:282-315`, `:416-429`, `docs/a11y-checklist.md:8-50`,
`docs/i18n.md:738-769`.

Shell/layout: `crates/muninn-app/src/main.rs:148-172`,
`crates/muninn-ui/src/view.rs:30-91`, `:127-436`, `:510-624`,
`:659-755`, `:1151-1304`, `:1545-1565`, `:2971-3189`, `:3236-3275`,
`:3333-3448`, `:3663-3724`, `:3923-3957`, `:4911-4995`, `:5017-5205`,
`:5285-5528`, `:5562-5717`, `:5916-6008`, `:6103`.

Input/state: `crates/muninn-ui/src/keys.rs:1-219`,
`crates/muninn-ui/src/state.rs:117-123`, `:736-738`, `:1242-1243`,
`:3002-3110`, `:3425-3486`, `:3756`, `:3861-3960`, `:6771-6799`,
`crates/muninn-ui/src/overlay.rs:325-369`, `:555-604`,
`crates/muninn-ui/src/paste.rs:1-27`, `crates/muninn-ui/src/focus.rs`,
`crates/muninn-ui/src/sidebar_drag.rs:1-134`.

Graph: `crates/muninn-ui/src/graph_view.rs:51`, `:100-169`, `:495-655`,
`:667-762`, `:774-1064`; `crates/muninn-ui/src/camera.rs`.

Board: `crates/muninn-ui/src/board_view.rs:930-1135`, `:1440-1582`,
`:1584-1671`; `crates/muninn-ui/src/board_tools.rs:1-14`, `:500-624`;
`crates/muninn-ui/src/board_palette.rs:114`, `:196-309`;
`crates/muninn-ui/src/board_edit.rs:1-70`, `:250-379`, `:569-580`;
`crates/muninn-ui/src/board_text.rs:330-403`;
`crates/muninn-ui/src/board_note_link.rs:207-250`;
`crates/muninn-ui/src/board_camera.rs:1-30`.

Kanban: `crates/muninn-ui/src/kanban_view.rs:661-901`, `:903-1011`,
`:1074-1394`, `:1550-1689`, `:2068-2130`;
`crates/muninn-ui/src/kanban_views.rs:52-60`;
`crates/muninn-ui/src/kanban_drag.rs:1-40`, `:124-195`;
`crates/muninn-ui/src/kanban_lanes.rs:603-618`, `:670-757`;
`crates/muninn-ui/src/kanban_dates.rs:600-659`;
`crates/muninn-ui/src/kanban_search.rs:694-812`;
`crates/muninn-ui/src/kanban_wrap.rs:1-23`;
`crates/muninn-core/src/kanban/layout.rs:37-39`.

Portability/testing: `crates/muninn-ui/src/lib.rs:1-136`,
`crates/muninn-ui/Cargo.toml:1-52`,
`crates/muninn-core/src/vault.rs:347-352`, `:1585-1593`,
`crates/muninn-core/src/store.rs:107-113`,
`crates/muninn-i18n/src/lib.rs:1-60`,
`crates/muninn-ui/tests/pseudo_locale.rs:600-640`,
`crates/muninn-ui/tests/text_geometry.rs:1-36`,
`crates/muninn-ui/tests/ui.rs:42-716`,
`crates/muninn-ui/tests/board_canvas.rs:245`,
`crates/muninn-ui/tests/board_rename.rs:103`,
`scripts/ui-smoke.sh:1-30`, `scripts/ui-smoke/harness.py:1-30`.

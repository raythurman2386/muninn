# Mobile UX requirements for Muninn — research

**Status:** Research complete — 2026-12-03. Read-only deliverable; no source, build, or existing doc files were changed. Evidence cutoff: 2026-12-03.
**Scope:** User-facing mobile UX bar and gap framework only. Rune internals, Muninn code archaeology, and Android packaging/platform integration detail belong to the parallel research tracks.

Throughout this doc: **[G]** = externally sourced guidance (with URL in *Guidance sources*), **[R]** = this author's recommendation, **[F]** = verified repo fact (file:line or named doc). Nothing here asserts a Rune API or a Muninn implementation detail that was not verified.

---

## Executive summary

**[F]** Muninn is described in its own README as "a local-first Markdown notebook with a graph, a whiteboard and a Kanban board" (`README.md:8`). Its five core surfaces are Write, Read, Graph, Board and Kanban (`README.md:88-96`), reached today by `Ctrl/⌘+1`…`+5` (`README.md:274`); Board tools are letter keys (`R D O A L P T V H`, `README.md:285-286`), focus mode is a chord (`README.md:273`), and Help is a chord (`README.md:288`). It has `[[` completion, a backlinks rail, autosave after ~0.55 s, manual "Sync Now", a working Reduce motion setting, and per-note encryption with Kanban closed for locked notes (`README.md:52-59`, `66`, `68-71`). **[F]** `docs/a11y-checklist.md` records a real AT-SPI tree pass on 2026-11-15 and notes Board palette buttons are **24 pt targets** and that bare-URL link names are an upstream Rune limitation.

**[G]** Current Android guidance makes "comfortable" a set of measurable properties, not a size class: ≥48×48 dp touch targets with ~8 dp separation (≈9 mm), no interactive targets inside system gesture insets, `adjustResize`/IME insets so the focused field is never covered, reflow (not horizontal panning) at 200% text scaling, ≥4.5:1 text and 3:1 non-text contrast, TalkBack reachability with explicit custom actions for gesture-only flows, bottom navigation for compact widths (<600 dp) and a rail/drawer at ≥840 dp, cold start <500 ms with 16.7/11/8 ms frame budgets at 60/90/120 Hz, and a genuinely offline local source of truth.

**[R]** The bar below defines "comfortable" as: **all five core surfaces reachable and usable one-handed on a 360 dp-wide phone, in both orientations, with the IME open, at 200% text scale, in airplane mode, and with TalkBack on — without horizontal scrolling, hidden-only gestures, or losing in-flight text on backgrounding.** For a credible v1, Write/Read/Graph/Kanban should be fully usable; Board can ship as "view + light edit" if Excalidraw-fidelity edit gestures cannot be made touch-safe in time. The P0 list is dominated by UI-layer work (touch navigation, reachable toolbars, accessible alternatives to drag/keyboard gestures), with two hard cross-layer gates: Android integration must supply insets/IME/lifecycle behavior, and Rune upstream must expose whatever text-input, gesture, and semantics primitives the UI needs. This doc does not adjudicate those framework/platform questions.

---

## The comfort bar

Each row is a testable criterion. "Verify in this repo" names the existing harness or a proposed extension; it is a proposal, not a claim that the check exists today.

| ID | Criterion (testable) | Threshold / target | Source | Verify in this repo |
|---|---|---|---|---|
| C1 | One-handed reach of primary destinations and primary actions | 3–5 top-level destinations in a bottom bar; new/search/save/undo reachable without shifting grip; top app bar limited to a single overflow + at most one action | **[G]** layout/nav patterns, adaptive nav, adaptive codelab; **[R]** threshold | Screenshots at 360/390/430 px with a thumb-reach overlay; walkthrough with a single hand; tree dump confirms nav item count and order |
| C2 | Touch targets | Every interactive element ≥48×48 dp, ≥8 dp gap; visual icon may be smaller but hit area is not | **[G]** *Make apps more accessible*, *Minimum touch target sizes*, M3 grids & spacing, accessibility help | Extend `scripts/ui-smoke/harness.py` (`tree_rect`) to assert min rect size after dp conversion; on-device Accessibility Scanner pass |
| C3 | No hover-only actions | Every action reachable by tap, long-press, sheet, or custom accessibility action; tooltip text has a tap-visible equivalent | **[G]** accessibility principles (custom actions), motor-skill guidance; **[R]** criterion | Tree audit for elements whose only affordance is hover; manual tap-only walkthrough of each surface |
| C4 | IME never covers the focused field | Window resizes for IME (`adjustResize` concept / IME insets), caret + `[[` completion list + bottom toolbar all visible; back dismisses IME before navigating | **[G]** IME visibility, keyboard control, Compose edge-to-edge setup | On-device at 360×640 with IME open; assert focused rect does not intersect IME inset; capture `--snap` + `--tree` with IME shown |
| C5 | No horizontal scrolling in core flows | Write, Read, Kanban card list, Settings have no horizontal overflow at 360 dp; graph/board canvases are exempt but must expose a visible Fit/Reset | **[G]** scalable-content/reflow guidance; **[R]** explicit exemption for infinite canvases | Screenshots at 360/390/430 px; tree check `scrollWidth <= viewport`; pixel diff for clipped text |
| C6 | Readable at 200% text scaling | All text scales (sp-equivalent), no clipping/overlap/lost actions; layout reflows; portrait **and** landscape | **[G]** Android 14 non-linear 200% scaling, scalable content, text-scaling help | Device font size set to max; screenshot matrix (5 surfaces × 3 widths × 2 orientations); check no rect overlap in tree |
| C7 | Orientation / resize survives | Rotate or resize mid-edit: note text, caret position, mode, board camera and Kanban scroll restored; no state lost | **[G]** activity lifecycle, save UI states | Smoke step: type → rotate → assert file bytes and tree state; repeat for Board camera and Kanban selection |
| C8 | Safe areas and gesture conflicts | No tap/drag target under status/nav/cutout; no edge-swipe canvas pan competing with system Back; drawer and board/graph pan keep gesture insets clear | **[G]** edge-to-edge views/design, Android 15 behavior changes, gesture-nav compatibility, system bars | Edge-to-edge screenshots with gesture nav and 3-button nav; tree rects vs `safeGestures`; manual edge-swipe test |
| C9 | TalkBack core flows | With TalkBack: create a note, type, follow a `[[` link, switch mode, move a Kanban card, save; all controls named; drag-only actions have a custom action | **[G]** accessibility testing/principles, motor-skill guidance; **[R]** flow list | Add a TalkBack column to the `docs/a11y-checklist.md` walkthrough boxes (existing ORCA tree pass is not a speech pass) |
| C10 | Dark mode / system theme | Follows system light/dark; 4.5:1 text and 3:1 non-text contrast in both; no color-only status cue | **[G]** mobile color, themes, AEP dark theme | Toggle system dark on device; screenshots; reuse existing contrast test matrix (per `docs/a11y-checklist.md`) |
| C11 | Reduced motion | System "Remove animations" and in-app Reduce motion both eliminate graph glide, board camera animation, Kanban drag animation, Find outline | **[G]** animation-scale setting; **[F]** `docs/a11y-checklist.md` says Muninn already has a working Reduce motion setting (PR #87) | Set animation scale to 0; video/screenshot before-and-after; extend `crates/muninn-ui/tests/reduce_motion.rs` coverage via the mobile harness |
| C12 | Smooth interaction | Cold start <500 ms, warm <200 ms, hot <150 ms; no frame >700 ms; frame times within 16.7/11/8 ms at 60/90/120 Hz | **[G]** performance overview, slow rendering, startup | Macrobenchmark + Perfetto FrameTimeline on a low-end device; record p50/p95/p99 |
| C13 | Offline write path | Create/edit/save note, board and Kanban card with network disabled; sync status visible and manual; no spurious network failure dialogs | **[G]** offline-first architecture; **[F]** README.md:68 "Sync when you choose" | Airplane-mode smoke step; assert vault file bytes after write; assert offline indicator |
| C14 | No data loss on backgrounding | Home → wait → force-stop → relaunch: in-flight text, selection, camera and unsaved board edits are intact or recovered; no partial/corrupt file | **[G]** activity lifecycle (`onStop` save point), save UI states | Force-stop after typing; check vault file and recovery folder; reuse `ui-smoke`'s post-run vault assertions |
| C15 | Battery-neutral background behavior | No foreground service or wake-lock for note writing/sync; any background sync is deferred/constrained | **[G]** Doze/App Standby, background work, battery optimization | Battery-usage screen + forced Doze test; code review for wake-lock/FGS usage (platform track) |
| C16 | Accessible text input | IME supports composition/CJK; `[[` completion and suggestion strip do not cover the caret; hardware keyboard still works | **[G]** IME visibility, scalable content; **[R]** criterion | Device IME test with non-Latin input; `--snap` with completion popup open; existing web slice-5 gate measures IME typing (`docs/web.md`) |

**Out-of-scope-for-the-bar:** pixel-perfect Excalidraw parity, 320 dp phones, foldable-specific postures, and 120 Hz visual effects are explicitly *not* part of the v1 comfort definition (see gap list).

---

## Guidance sources

All URLs accessed **2026-12-03**. Version/date notes are included where the source itself states one. These are external guidance, not project facts.

| Topic | URL | Note |
|---|---|---|
| Touch targets | https://developer.android.com/guide/topics/ui/accessibility/apps | 48×48 dp minimum; page last updated 2026-11-23 |
| Compose API defaults / targets | https://developer.android.com/develop/ui/compose/accessibility/api-defaults | `minimumInteractiveComponentSize` = 48 dp |
| Touch target help | https://support.google.com/accessibility/android/answer/7101858?hl=en | 48×48 dp ≈9 mm, ≥8 dp separation |
| M3 grids & spacing | https://m3.material.io/foundations/layout/grids-spacing/density | Never scale targets below 48×48 dp by default |
| Edge-to-edge (Views) | https://developer.android.com/develop/ui/views/layout/edge-to-edge | Insets: system bars, display cutout, system gestures |
| Edge-to-edge design | https://developer.android.com/design/ui/mobile/guides/layout-and-content/edge-to-edge | Avoid tap/drag targets under gesture insets |
| Window insets (Compose) | https://developer.android.com/develop/ui/compose/system/insets | `safeDrawing` / `safeGestures` / `safeContent` |
| Android 15 behavior changes | https://developer.android.com/about/versions/15/behavior-changes-15 | Edge-to-edge enforced when targeting SDK 35 |
| Gesture navigation compatibility | https://developer.android.com/develop/ui/views/touch-and-input/gestures/gesturenav | Back from screen edges; selective exclusion; predictive back (Android 13+) |
| System bars | https://developer.android.com/design/ui/mobile/guides/foundations/system-bars | No interactions under gesture-navigation insets |
| IME visibility | https://developer.android.com/develop/ui/views/touch-and-input/keyboard-input/visibility | `adjustResize` keeps bottom controls accessible; page updated 2026-11-13 |
| IME control | https://developer.android.com/develop/ui/views/layout/sw-keyboard | Observe `WindowInsets.Type.ime()` |
| Android 14 features (200% scaling) | https://developer.android.com/about/versions/14/features | Non-linear font scaling to 200%; updated 2026-12-01 |
| Scalable content | https://developer.android.com/develop/ui/compose/accessibility/scalable-content | Reflow preferred over two-dimensional panning |
| Mobile accessibility design | https://developer.android.com/design/ui/mobile/guides/foundations/accessibility | ≥12 sp body, 4.5:1 text, 3:1 non-text, TalkBack, Switch Access |
| Text scaling help | https://support.google.com/accessibility/android/answer/12159181?hl=en | Test max font size in portrait and landscape |
| Layout & navigation patterns | https://developer.android.com/design/ui/mobile/guides/layout-and-content/layout-and-nav-patterns | 3–5 bottom-nav destinations; avoid drawer on compact |
| Adaptive navigation | https://developer.android.com/develop/adaptive-apps/guides/build-adaptive-navigation | Bottom bar on compact, rail on expanded |
| M3 navigation bar | https://m3.material.io/components/navigation-bar/overview | Compact <600 dp; M3 Expressive update May 2025 |
| M3 navigation drawer | https://m3.material.io/components/navigation-drawer/overview | Drawer no longer recommended in M3 Expressive (May 2025) |
| Adaptive Compose codelab | https://codelabs.developers.google.com/jetpack-compose-adaptability | Thumb-reach ergonomics; updated 2026-03-27 |
| Accessibility testing | https://developer.android.com/guide/topics/ui/accessibility/testing | TalkBack linear/explore-by-touch; Accessibility Scanner |
| Accessibility principles | https://developer.android.com/guide/topics/ui/accessibility/principles | Custom actions for gesture-only flows; labeled long-press |
| Performance overview | https://developer.android.com/topic/performance/measuring-performance | Cold <500 ms, warm <200 ms, hot <150 ms; 90 Hz target |
| Slow rendering | https://developer.android.com/topic/performance/issues/render | 16.7/11/8 ms frames; >700 ms = frozen frame |
| Startup | https://developer.android.com/topic/performance/issues/launch-time | TTID vs TTFD; `reportFullyDrawn` |
| Mobile color | https://developer.android.com/design/ui/mobile/guides/styles/color | Light + dark schemes, contrast, no color-only cues |
| AEP dark theme | https://developer.android.com/distribute/aep/aep-req-dark-theme | 100% screens, 4.5:1, react to `uiMode` |
| Offline-first data layer | https://developer.android.com/topic/architecture/data-layer/offline-first | Local source of truth; local-first writes; reconciliation |
| Activity lifecycle | https://developer.android.com/guide/components/activities/activity-lifecycle | `onStop` is the documented save point |
| Save UI states | https://developer.android.com/topic/libraries/architecture/views/saving-states-views | Process death; transient vs persistent state |
| Doze / App Standby | https://developer.android.com/training/monitoring-device-state/doze-standby | Network/jobs deferred; test in Doze |
| Background work | https://developer.android.com/develop/background-work | WorkManager vs foreground services; battery constraints |

---

## Per-surface interaction patterns

All items in this section are **[R]** unless explicitly marked **[F]** (a verified repo fact) or **[G]** (guidance already cited above). They are design recommendations, not assertions about current Rune capabilities.

### Write (editor) — `README.md:53` **[F]**: focused editor with `[[` completion

- **Works on touch:** tap to place caret; OS long-press selection handles; IME typing; vertical scroll; tap a link to follow it.
- **Needs alternate affordance:** a persistent, reachable text toolbar (bold/italic/link/list/heading), explicit **Undo/Redo** buttons, an **Insert `[[link]]`** action, and a tappable completion list for `[[` suggestions (a keyboard-arrow-only popup is not a touch affordance). Save-now can stay automatic given ~0.55 s autosave **[F]**, but a visible "Saved / Unsaved" state is still needed.
- **Hide on small screens:** chord hints (`⌘⇧F` focus mode **[F]**), keycap legends, hover previews. Focus mode becomes a toolbar toggle; the full shortcut map **[F]** becomes a scrollable Help sheet.
- **Risk:** any completion popup must respect IME insets (C4) or it will cover the caret exactly when it is most needed.

### Read (preview) — `README.md:53-54` **[F]**: resolves links, outgoing-links + backlinks rail

- **Works on touch:** tap links; scroll; tap to open a missing link (creates the note, `README.md:52`).
- **Needs alternate affordance:** the backlinks rail should collapse into a bottom sheet below ~600 dp instead of a permanent side column; long-press a link for a preview/open-in-new action; give the Back action its own reachable control so it does not depend on the system Back gesture competing with edge pans.
- **Known gap to carry forward:** **[F]** `docs/a11y-checklist.md` records that bare-URL Markdown links are announced as the URL and that there is no per-link label API upstream — this must be tracked as a Rune-side accessibility item, not worked around locally.
- **Hide:** hover previews and side-by-side editor + rail on narrow screens.

### Graph — `README.md:52`, `88-91` **[F]**: whole-vault graph and local graph, pannable/zoomable, Find-node field

- **Works on touch:** one-finger pan, pinch zoom, tap node to focus/open. This is a canvas, so the "no horizontal scroll" bar does not apply; Fit/Reset must still be a visible button.
- **Needs alternate affordance:** start pans with a margin so the system Back edge-swipe still works (C8); make Find node a search field in a top/bottom sheet with result rows as tap targets; provide a **list fallback** (neighbors/backlinks) for TalkBack and for nodes too small to hit at 48 dp; turn isolate/global-local toggles into labeled buttons rather than keys.
- **Hide/defer:** keyboard zoom/fit/isolate keys **[F]** (`README.md:282-285`), Electric-effect intensity tuning on small screens; animations must collapse under Reduce motion (C11).

### Board (whiteboard) — `README.md:55-57` **[F]**: `.excalidraw` editing, shapes, freehand, text, selection, undo

- **Works on touch:** finger freehand drawing, tap select, pinch zoom, two-finger pan, tap to open a linked note (replaces `⌘click` **[F]**).
- **Needs alternate affordance:** tool palette as a bottom sheet or horizontally scrollable bottom bar with ≥48 dp targets; **[F]** `docs/a11y-checklist.md` says the current palette buttons are **24 pt targets** — that is a concrete C2 gap. Add visible Undo/Redo, a Fit/"panic" reset, a long-press context menu for selection actions, and an explicit **Edit text** action replacing double-click-to-edit **[F]**. Selection handles must be finger-sized; text editing must coexist with the IME (C4).
- **Hide/defer:** letter tool shortcuts **[F]** (`R D O A L P T V H`, `V`/`H`), keyboard nudge/marquee, exact Excalidraw multi-select fidelity. Board is the recommended candidate for "view + light edit" in v1 if these conflict.

### Kanban — `README.md:58-59`, `95-96` **[F]**: lanes, cards, dates, tags, archive, filters, Board/List/Table views

- **Works on touch:** vertical lane scroll, tap card to open/edit, view switcher as tabs, date/tag pickers as modal bottom sheets.
- **Needs alternate affordance:** cross-lane drag competes with vertical scrolling — use long-press-to-pick-up with a highlighted drop target, and always expose a **"Move to lane…"** sheet as the TalkBack/Switch Access equivalent **[G]** custom-action guidance. Give filters, archive and add-card their own reachable buttons; keep the conflict bar readable at 200% text.
- **Hide/defer:** keyboard roving-focus hints **[F]**; Table view can horizontally scroll as a non-core view with an explicit hint; locked-note Kanban is already out of scope in v1 **[F]**.

### Settings — `docs/settings-tabs/` **[F]** (Appearance, Editor, Graph, Sync, Vaults)

- **Works on touch:** single-column vertical list, rows with ≥48 dp hit areas, switches/sliders per **[G]** API defaults.
- **Needs alternate affordance:** tabs become scrollable top tabs or a grouped index; long descriptions move into expandable rows; OAuth/sign-in must return cleanly to the app (platform-layer question, not detailed here).
- **Hide/defer:** advanced provider/host fields behind an "Advanced" section; side-by-side panes at compact widths.

### Sync — `README.md:68` **[F]**: GitHub, Google Drive or Tailscale with a manual "Sync Now"

- **Works on touch/offline:** the vault is local Markdown **[F]**, so reading and writing need no network; that is a strong starting point for **[G]** offline-first "local source of truth".
- **Needs alternate affordance:** a visible status row (last synced, pending, offline, conflict count) rather than ambient state; "Sync Now" as a prominent button; conflict resolution as a clear bottom sheet with explicit choices; progress and cancellation for long syncs.
- **Defer/out of scope:** Tailscale host setup on a phone and any background auto-sync that would fight Doze/App Standby **[G]**; manual sync is the documented contract **[F]**.

---

## Prioritized gap list

Owner layer is a routing label only; it does not duplicate the parallel deep dives.

### P0 — must-have for a credible v1 mobile experience

| # | Gap | Owner layer | Why P0 |
|---|---|---|---|
| P0.1 | Touch-native primary navigation (bottom bar for the five modes + More/Settings) replacing `Ctrl+1`…`+5` **[F]** | **Muninn-UI** | Without it, half the app is unreachable on a phone. **[G]** 3–5 bottom-nav destinations for compact widths |
| P0.2 | Safe-area, cutout and gesture-inset handling; no target in gesture regions; edge-to-edge correctness under target SDK 35 | **Android integration** (+ **Rune upstream** if insets are not exposed) | **[G]** edge-to-edge is enforced at SDK 35; unhandled insets make controls untappable and break Back |
| P0.3 | IME-safe editor: resize/IME insets, caret visible, `[[` completion as tap targets, reachable formatting + Undo/Redo toolbar | **Muninn-UI** + **Android integration** (IME) + **Rune upstream** (text input primitives) | Writing is the app's primary task; **[G]** keyboard must never hide the focused field |
| P0.4 | Touch-scale canvas controls for Graph and Board: Fit, zoom, tool palette ≥48 dp, finger-size selection handles, double-tap/long-press text edit, grow the 24 pt palette **[F]** | **Muninn-UI** | **[G]** 48 dp targets; **[F]** current 24 pt palette fails C2 |
| P0.5 | Kanban long-press drag plus an accessible "Move to lane…" alternative | **Muninn-UI** | Drag is the core Kanban gesture and is both scroll-conflicting and gesture-only **[G]** |
| P0.6 | 200% text scaling with reflow; no clipping/overlap; sp-equivalent sizing throughout | **Muninn-UI** (+ **Rune upstream** if text metrics are not scalable) | **[G]** Android 14 supports 200%; fixed-size layouts lose content |
| P0.7 | Flush autosave / recover in-flight text on `onStop`, process death and rotation | **Android integration** + **Muninn-UI** (save policy) | **[G]** `onStop` is the documented save point; C14 is a trust gate for a notebook |
| P0.8 | TalkBack naming and custom actions for the core flows, at least matching the existing AT-SPI tree pass **[F]** | **Muninn-UI** + **Rune upstream** (semantics) | **[G]** gesture-only flows need accessible alternatives; **[F]** current pass was tree-level, not spoken |
| P0.9 | Offline read/write verified end-to-end; explicit offline/sync status | **Android integration** (network state) + **Muninn-UI** (status UI) | **[G]** offline-first baseline; the vault is already local **[F]** |

### P1 — nice-to-have / fast-follow

| # | Gap | Owner layer |
|---|---|---|
| P1.1 | System light/dark bridging and contrast re-verification on device **[G]** | **Android integration** + **Muninn-UI** |
| P1.2 | Bridge system "Remove animations" to the existing Reduce motion setting **[F]** | **Android integration** |
| P1.3 | Adaptive rail/drawer for landscape, tablets and foldables **[G]** | **Muninn-UI** |
| P1.4 | Startup and jank budgets measured and tracked on a low-end device **[G]** | **Android integration** + **Rune upstream** |
| P1.5 | Link long-press previews and contextual menus | **Muninn-UI** |
| P1.6 | Attachment viewing/import on phone (README lists local import **[F]**) | **Muninn-UI** + **Android integration** |
| P1.7 | Haptic confirmation for drag/drop and destructive actions **[G]** | **Android integration** |
| P1.8 | Queued background sync with constrained scheduling **[G]** — *changes the documented manual-sync contract* **[F]** | **Android integration** |

### P2 — explicitly out of scope for a credible v1

- Full Excalidraw editing parity on touch (marquee multi-select, keyboard nudge, exact shape handles).
- Tailscale host / self-hosted relay setup on the phone; advanced provider configuration beyond sign-in.
- Tray icon, start-at-login, global shortcut and self-update **[F]** — no phone analogue (the web plan treats the same class as OS integration with no browser meaning, `docs/web.md`).
- Locked-note Kanban (already v1-out-of-scope **[F]**) and any new mobile-specific encryption UX.
- Foldable/multi-window postures, 320 dp minimum width, 120 Hz effect tuning, and Electric graph animations on mobile.
- Replacing the existing desktop keyboard/AT behavior; mobile is additive, not a rewrite of the desktop contract.

---

## Verification plan

This is a proposal; the harness was inspected but **not modified**.

1. **Extend the existing headless smoke layer.** `scripts/ui-smoke.sh` already drives Rune's `--script` input replay, `--snap` PNG and `--tree` element JSON (`scripts/ui-smoke.sh:16-17`, e.g. `:487-489`), and `scripts/ui-smoke/harness.py` already exposes `walk`, `tree_rect`, `tree_center` and `tree_text`. Add a `headless_mobile` / `mobile_ux` step that emits snapshots at **360×800, 390×844, 430×932 and 800×360**, plus a 200%-text variant, across all five modes and Settings.
2. **Confirm what `--scale` means.** Smoke scripts pass `--scale 1`; whether this is render scale, logical viewport, or font scale was **not** verified here. Until confirmed, use real-device screenshots for the dp/200% criteria and treat headless snapshots as layout-regression evidence only. (Open question below.)
3. **Automatable tree assertions.** Flag any interactive rect below the dp threshold; flag rects overlapping the unsafe inset band (requires inset data to be exposed — framework question); assert no horizontal overflow in Write/Read/Kanban-list/Settings; assert selected/focused element remains visible when the IME is shown.
4. **On-device manual matrix (required; headless is not a substitute).** Gesture nav + 3-button nav; IME open with `[[` completion; TalkBack linear and explore-by-touch; max font size in both orientations; system dark; Remove animations; airplane mode; Home → force-stop → relaunch after typing. Mirror the walkthrough boxes in `docs/a11y-checklist.md`, which explicitly states the 2026-11-15 pass did not listen to speech output.
5. **Data-safety checks.** Reuse the smoke harness's "check the vault files afterwards" pattern: after each background/kill test, assert the note/board/Kanban file bytes and the recovery folder state; negative controls should fail, as in `headless_edit`/`headless_draw`.
6. **Performance and battery.** Macrobenchmark cold/warm/hot starts and Perfetto FrameTimeline on a low-end device against C12; forced Doze and Battery-usage check against C15.
7. **Evidence storage.** Keep new screenshots/trees under `target/ui-smoke/` (or a dedicated evidence folder) and reference them from this doc's future updates; do not commit private note contents.

---

## Open questions for the user

1. Which surfaces must be **fully editable** on phone in v1? Is Board "view + light edit" acceptable as a first cut?
2. Is the target a native Android app via Rune, the WASM/PWA path in `docs/web.md`, or both? This determines who owns insets, IME and navigation — and therefore the P0 owner labels.
3. Are keyboard-only features (Focus chord, full shortcut map, graph isolate/effect keys, Board letter tools, Kanban Table view) acceptable to **hide** on mobile rather than re-implement?
4. Minimum Android version and target SDK? Targeting SDK 35 forces edge-to-edge (P0.2).
5. Is TalkBack parity a **launch gate** or P1? The existing AT work is a tree-level ORCA pass, not a spoken pass.
6. Minimum width: is 360 dp the floor, or must 320 dp phones work?
7. Mobile sync expectation: manual-only (current contract) or queued background sync? The latter changes the documented behavior and fights Doze.
8. Is the current ~0.55 s autosave sufficient for C14, or is an explicit `onStop` flush required before any text can be lost?
9. Are locked notes / encryption in the mobile v1 scope? (Kanban is closed for them today.)
10. Does Rune's headless `--scale` change logical viewport, font scale, or render resolution? Needed to make C2/C6 automatable.

---

## Sources inspected

**Repo (read only):** `README.md` (surface list, shortcuts, autosave, sync, encryption scope); `docs/a11y-checklist.md` (AT-SPI pass, 24 pt palette, reduced motion, bare-URL name gap); `docs/web.md` (WASM port state, desktop-only OS integration, IME gate); `docs/i18n.md` (locale seam, RTL status); `docs/compatibility.md` (format contracts); `docs/demos/README.md` (headless replay tooling); `docs/settings-tabs/` (five tab screenshots); `scripts/ui-smoke.sh` and `scripts/ui-smoke/harness.py` (existing smoke capabilities).

**External:** all URLs in *Guidance sources*, accessed 2026-12-03.

**Not inspected by design:** Rune internals, Muninn UI/source implementation, Android packaging/manifest/workflow detail — those belong to the parallel research tracks. No source files, Cargo manifests, build files, or existing docs were modified.

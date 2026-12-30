# Competitive research 04 — UX, information architecture, navigation, keyboard/workflow, and quality-of-life

**Scope owner:** UX / IA / navigation / QoL swarm lane
**Repo baseline:** `/mnt/development/muninn` on `main`, version 0.22.1 (CHANGELOG top entry, 2026-12-26)
**Date:** 2026-12-30

## 1. Scope & method

This report audits Muninn's user-facing shell and workflow quality-of-life surface: the sidebar,
topbar, five-mode switcher (Write / Read / Graph / Board / Kanban), status bar, command palette,
search, note/folder management, rename/move/delete/trash, Settings IA, Help/onboarding, shortcut
map, Focus mode, density/theme/appearance, feedback/notifications, undo/redo boundaries, window
management, tray/global shortcut, and mobile/touch behaviour.

**Method and limits.** The audit began as a local-only review (no network); a follow-up **live web
validation pass on 2026-12-30** used targeted web search and official documentation/release-note
fetches for competitor capabilities (see §4.1 and the web source list in §10). The validation checks
public docs and release notes, not installed builds or every niche feature; competitor claims are
therefore **"known public feature set, validated 2026-12-30 against official docs/release notes
where cited"**. I avoid competitor pricing and unverified roadmap promises. Muninn claims are
grounded in the checked-out repository at this revision; no Muninn source was changed. I read
`README.md`, `ARCHITECTURE.md`, `docs/compatibility.md`, `CHANGELOG.md`, `docs/android.md`,
`docs/research/android/04-mobile-ux-requirements.md`, `docs/research/android/06-parity-status.md`,
`docs/a11y-checklist.md`, `docs/state-machines.md`, `docs/i18n.md`, and the relevant
`crates/muninn-ui/src` modules (`state.rs`, `view.rs`, `keys.rs`, `mode.rs`, `overlay.rs`,
`focus.rs`, `sidebar_drag.rs`, `settings.rs`, `tray.rs`, `global_shortcut.rs`, `board_new.rs`,
`poll.rs`), plus `muninn-core` search/vault code and `muninn-app/src/main.rs`.

Evidence is tagged **Verified [V]** when read directly in source/docs/tests, and **Inference [I]**
when it follows from code structure, product reasoning, or competitor generalisation without a
directly tested user outcome. Line numbers are from this checkout.

---

## 2. Executive summary

### Top 10 quality-of-life wins Muninn already has

1. **Focus mode is unusually complete for a small app.** One chord (`⌘⇧F` / `Ctrl+Shift+F`) hides
   the sidebar, topbar, mode switcher, and links rail, dims non-caret paragraphs with spans, and
   keeps the caret line centred; reduced motion snaps the chrome transition; touch users get a
   48 dp exit chip plus a palette chip (`crates/muninn-ui/src/focus.rs:1-18,121-163`;
   `crates/muninn-ui/src/view.rs:7190-7284`). [V]
2. **One command palette for notes and actions, not two disconnected launchers.** `⌘⇧P` /
   `Ctrl+Shift+P` opens a modal with sectioned results (Recent, Notes, Actions, Kanbans, images),
   localized keywords/synonyms, arrow-key wrapping, focus return on Escape, and a fixed action list
   (`crates/muninn-ui/src/overlay.rs:120-357`; `crates/muninn-ui/src/state.rs:2930-3034`). [V]
3. **Keyboard-first sidebar search with real focus handling.** `⌘K`/`Ctrl+K` reveals a hidden or
   Focus-hidden sidebar and focuses search; Up/Down wrap ranked results; Enter opens the highlighted
   result; search is filtered by tags and shows OCR image hits
   (`crates/muninn-ui/src/state.rs:3545-3680,4188-4195`; `crates/muninn-ui/src/view.rs:699-721`). [V]
4. **Safe CRUD with link-impact choice and drag-to-folder.** Inline name-first creation for notes
   and folders; F2 rename and Delete confirmation; Move picker; right-click/overflow menus; note
   drag onto folder headers; inbound wikilink rewrite offered on rename/move/folder rename
   (`crates/muninn-ui/src/state.rs:6986-7090,7411-7598`; `crates/muninn-ui/src/sidebar_drag.rs:1-171`;
   `crates/muninn-ui/src/view.rs:4286-4485`). [V]
5. **Multiple undo boundaries that respect context.** Per-note editor undo stacks survive note
   switches (24-note LRU, text-match guarded); Board has its own 100-edit bounded history; Kanban
   restores whole note text; deletion has a trash + one-step Undo
   (`ARCHITECTURE.md:143-149`; `ARCHITECTURE.md:267-272`; `crates/muninn-ui/src/state.rs:617-629,3181-3205`). [V]
6. **History and position memory.** Path-keyed Back/Forward history (100 entries, caret restored,
   forward branch truncated on new open) plus persistent last vault/note/mode/scope and collapsed
   folders (`crates/muninn-ui/src/state.rs:3445-3534`; `crates/muninn-ui/src/settings.rs:965-1055`). [V]
7. **A settings surface with broad real coverage.** Theme (Omarchy/System/Dark/Light), five accent
   presets, density (Compact/Comfortable/Spacious), five UI languages, autosave delay, note
   template, date/time formats, Read properties visibility, OCR, Graph effects and motion,
   Kanban defaults, sync, backups/startup/tray/global shortcut/updates
   (`crates/muninn-ui/src/settings.rs:965-1080`; `crates/muninn-ui/src/view.rs:2441-3291`). [V]
8. **Help is a real in-app page, not just a README.** Grouped shortcut map for six areas, locked-note
   rules, autosave/version, diagnostics with copy, and trash size/Empty trash; reachable via `⌘?`,
   `?`, or sidebar `?` (`crates/muninn-ui/src/view.rs:5112-5229,5811-6226`). [V]
9. **Mobile/touch shell is more than a squeezed desktop.** Below 600 dp (or short touch landscape)
   the sidebar becomes a full-width drawer, the five modes move to a 56 pt bottom bar, topbar gets
   notes/links/palette/focus/settings buttons, links rail becomes a bottom sheet, safe-area/IME
   insets are applied, and touch targets are 48 dp across the shell, palette, Board, Graph, Kanban
   and Settings (`crates/muninn-ui/src/focus.rs:178-200,209-255`;
   `crates/muninn-ui/src/view.rs:4603-4765`; `docs/research/android/06-parity-status.md:26-45`). [V]
10. **Feedback is honest about data safety.** Distinct Saved/Saving/Error status tones, Retry on
    failed save, a three-way conflict bar (Keep mine / Load theirs / Save copy), crash-recovery
    banner, startup scan failure page, skipped-file count, welcome banner, update banner, and
    explicit quit refusal when a board/Kanban cannot be saved or recovered
    (`crates/muninn-ui/src/view.rs:8681-8841`; `ARCHITECTURE.md:111-135`;
    `crates/muninn-app/src/main.rs:166-191`). [V]

### Highest-friction UX gaps

1. **No tabs, split panes, or multi-window workspaces.** Deliberately rejected in M2 in favour of
   Back/Forward history (`crates/muninn-ui/src/state.rs:665-669`; `CHANGELOG.md:2006-2009`). This is
   a defensible simplicity choice, but it is the single biggest workflow gap against Obsidian,
   Bear, Craft, Heptabase, Ulysses, and IDEs — especially for comparing/writing between two notes.
   **2026 validation:** tabs/multi-window are now even more standard: Anytype shipped tabs in
   desktop 0.54 (Feb 2026), Craft shipped Windows tabs/multi-window (Jan 2026), AppFlowy
   redesigned tabs (Jun 2026), Joplin shipped multi-window (Jan 2025), and Obsidian/Ulysses/SiYuan
   have tab groups/split editors (§4.1).
2. **No favorites, pins, or persistent note recents.** The only "recent notes" are session history
   shown in the palette when the query is empty (max 6); the only persistent "recents" are vaults
   (MRU max 5) (`crates/muninn-ui/src/state.rs:2930-3034,421`; `crates/muninn-ui/src/settings.rs:53-54,1252-1260`). [V]
   **2026 validation:** pins/favorites are near-universal — Apple Notes, Bear, Notion, Craft,
   Reflect, iA Writer, Anytype, AppFlowy, Capacities, Obsidian, and Logseq all expose pins,
   favorites, or starred/recent sections (§4.1).
3. **Search is substring-only and results lack snippets.** `Vault::search` lowercases and scans
   title + body for a literal substring; ranking is title-match first then alphabetical; the UI
   intentionally omits body excerpts (`crates/muninn-core/src/search.rs:44-75`;
   `crates/muninn-ui/src/state.rs:3538-3547`). No fuzzy matching, operators, folder filter, saved
   searches, or search history. [V]
4. **The command palette is still a short fixed list.** It has no rename, move, delete, duplicate,
   folder creation, copy-wikilink, sidebar toggle, theme/density/language switch, or Settings-tab
   deep links; `Switch vault` is one row, not a quick vault picker
   (`crates/muninn-ui/src/overlay.rs:142-228`; `crates/muninn-ui/src/state.rs:3127-3170`). [V]
5. **Trash is a toast, not a trash.** Only the most recent note deletion can be undone, and that
   Undo expires on the next note navigation; there is no restore browser for older trash entries;
   folder deletion is permanent/empty-only; Empty trash is a single unconfirmed press buried in
   Help (`crates/muninn-ui/src/state.rs:3237-3243,7411-7535`;
   `crates/muninn-core/src/vault.rs:1642-1643,1939-1953`; `crates/muninn-ui/src/view.rs:6162-6219`). [V]
6. **Settings IA resets every visit and hides sections on phones.** Every open forces the Vaults
   tab (`crates/muninn-ui/src/overlay.rs:447-472`); there is no settings search; Appearance returns
   early on compact layouts before tray, startup, and updates sections
   (`crates/muninn-ui/src/view.rs:2704-2728`). [V]
7. **Onboarding is a banner, not a path.** The welcome banner appears only when the vault folder
   was newly created at launch and is empty, not for any empty existing vault; there is no tour,
   checklist, template picker, or What's New screen (`crates/muninn-ui/src/state.rs:1418,3173-3175`;
   `crates/muninn-ui/src/view.rs:4940-5013`). [V]
8. **Inline confirmations look mouse-only.** Delete-confirm and link-impact confirm rows build
   pressable rows without `role`, `focusable(true)`, `press_on_return()`, or an explicit focus
   transfer, unlike the rest of the app's controls (`crates/muninn-ui/src/view.rs:4352-4435,4437-4485`). [V code; I that Rune will not focus them by default]
9. **Platform chord copy is inconsistent.** Several hints hardcode `⌘` on every OS (`⌘K` sidebar
   footer, palette New note/Preview/Board hints, README table, Help rows) even though Kanban,
   Focus, and Import have platform-aware helpers (`crates/muninn-ui/src/view.rs:805`;
   `crates/muninn-ui/src/overlay.rs:16-20,262-289`; `crates/muninn-ui/src/view.rs:5112-5229`). [V]
10. **Mobile launch gates remain open.** Rotation to landscape blanks the window in the pinned
    Rune host (#514); TalkBack, on-device 200% text, and gesture-nav checks are still pending; Write
    still lacks the visible mobile formatting/undo affordances the mobile UX requirements asked for
    (`docs/research/android/06-parity-status.md:31-45,147-168`;
    `docs/research/android/04-mobile-ux-requirements.md:96-97,147-150`). [V for repo status]

**Live-validation takeaway (2026-12-30):** the 2025–2026 market moved toward *tabs/splits and
multi-window*, *fuzzy/diacritic-tolerant quick open with snippets and filters*, *first-class
pins/favorites/recents*, *OS-level quick capture and daily notes*, *searchable command palettes
with pinned commands/aliases*, and *restorable trash/history*. Muninn's calm single-editor model and
safe file workflows remain coherent, but its gaps on navigation, favorites/recents, search UX,
quick capture, and trash/restore are now clearly behind the baseline rather than merely "nice to
have." Reflect Open (July 2026) also makes "local-first Markdown files" a competitive arena Muninn
no longer owns alone (§4.1).

---

## 3. What Muninn has today (evidence)

### 3.1 Shell and mode IA

- **Fixed two-column shell:** sidebar (width `SIDEBAR`, narrowed under 900 pt) + divider + main
  column; sidebar hidden in Focus and replaced by a drawer below 600 dp; links rail appears at
  ≥980 pt and has a phone bottom-sheet equivalent (`crates/muninn-ui/src/view.rs:256-291,415,748-752,4906`;
  `crates/muninn-ui/src/focus.rs:165-200`). [V]
- **Five top-level modes** persisted in settings: Write (`Editor`), Read (`Preview`), Graph, Board,
  Kanban; `Mode::as_key` defines the saved spellings and `set_mode` owns all transition cleanup
  (flush, commit in-progress editors, close pickers/find, leave Focus for non-note modes, persist)
  (`crates/muninn-ui/src/mode.rs:12-39,54-176`). Write/Read share one editor/note; Graph/Board/
  Kanban replace the note page and return to the last note mode (`mode.rs:34-38`; `view.rs:4861-4910`). [V]
- **Topbar:** sidebar toggle, Focus toggle (note modes only), Back/Forward chips, title + dirty
  dot + active vault, optional "Open as kanban" button on Kanban notes, and the five-button mode
  switch; below 900 pt / above 150% text the mode labels become icons with accessible names
  (`crates/muninn-ui/src/view.rs:6878-7076,7329-7437`). [V]
- **Status bar:** save state / error / notice / Saved / Autosave on, Retry when a dirty save failed,
  skipped-file warning, trash undo, scan timing, and word/link/backlink counts
  (`crates/muninn-ui/src/view.rs:8681-8872`). [V]
- **Active-vault control:** persistent topbar/strip control opens Settings › Vaults; phone also has
  a compact vault strip (`CHANGELOG.md:69`; `view.rs:6840-6877`). [V]
- **Mode chording:** `⌘1`–`⌘5` map to Write/Read/Graph/Board/Kanban; `⌘E` toggles Write/Read;
  `⌘G` toggles Graph; `⌘L` toggles graph scope or Board link mode (`crates/muninn-ui/src/keys.rs:208-230`). [V]

### 3.2 Navigation, search, palette

- **Back/Forward only note history:** path-keyed deque capped at 100, dedupes consecutive visits,
  stores caret, skips deleted notes, does not record a forward branch after a new open
  (`crates/muninn-ui/src/state.rs:3445-3534`; `ARCHITECTURE.md:136-142`). It does **not** track
  mode switches, graph scope, board selection, or a per-note scroll offset beyond caret. [V]
- **Sidebar search:** title+body substring, title-first then alphabetical; results grouped by folder;
  Up/Down highlight, Enter opens; `Escape` blurs search; no snippets (`state.rs:3545-3680`;
  `search.rs:44-75`). Search field is visible at the top of the sidebar; `⌘K` reveals sidebar and
  leaves Focus if needed (`state.rs:4188-4195`; `board_new.rs:46-55`). [V]
- **Tag filter:** clicking a tag in Read or Graph (or tag chip) filters the sidebar to that tag;
  one filter at a time; search text wins when present (`state.rs:3565-3596`). [V]
- **Broken-links dashboard:** sidebar chip opens a panel listing unresolved targets and referrers;
  clicking a target creates it; empty state says all links resolve (`view.rs:6472+`, referenced in
  `CHANGELOG.md:1951-1954`). [V]
- **Vault index page:** command palette action opens a read-only page of every file with folder
  path; notes, boards, attachments; Refresh; cached and rebuilt on change; caps display at 1000
  with a notice (`CHANGELOG.md:130`, `view.rs:4922-4939`). [V]
- **Command palette:** modal at root with safe-area/IME handling, max 560 pt, scrollable results,
  footer count/hint that drops when space is tight, sections, keyboard Up/Down/Enter/Escape, does
  not restore focus after executing an item (`overlay.rs:565-633`; `view.rs:5468-5662`;
  `state.rs:3095-3125`). Empty query shows actions + up to 6 recently opened notes from this
  session; typing runs note search (title-first) + OCR image hits + matching kanbans + actions
  with keyword synonyms (`state.rs:2930-3034`). [V]
- **Find in note:** `⌘F` opens a bar with live count `n/total`, Enter/Shift+Enter wrap, Escape closes
  and returns typing to editor; no replace (`keys.rs:168-180`; `view.rs:7450-7536`;
  `state.rs:3686-3779`). Kanban has its own Find/filter (`keys.rs:174-179`). [V]
- **Wikilink insertion/completion:** `⌘P` opens insert-link picker; typing `[[` opens up to 8
  ranked candidates with duplicate disambiguation; `[[` can be auto-closed on Enter
  (`keys.rs:162-167`; `CHANGELOG.md:1941-1946`). [V]
- **Escape stack:** one `Layer` enum defines topmost-to-bottom dismissal order (palette, settings,
  help, vault index, prompts, menus, phone drawer, etc.) (`overlay.rs:25-67,635-778`;
  `docs/state-machines.md`). [V]
- **Focus/Find/Filter discoverability:** Help page documents every group; README documents the core
  chords (`README.md:278-308`; `view.rs:5112-5229`). [V]

### 3.3 Sidebar, notes/folders, trash, and undo

- **Sidebar sections:** search, New note, note list grouped by folder, tag summary, Kanbans
  section, Boards section, footer summary with broken-links chip and a hardcoded `⌘K` hint
  (`view.rs:662-806,8322-8487`). No favorites/pins/starred/recents section. [V]
- **Folder headers:** collapse/expand (persisted), new note `+`, new folder button, count, context
  menu (new note here, new folder, rename, delete); right-click or touch overflow; notes can be
  dragged to folder headers with the same safety checks as Move (`view.rs:885-990`;
  `sidebar_drag.rs:1-171`). [V]
- **Folder create/rename/delete:** create under parent; rename with link-impact confirmation;
  delete is `remove_dir` only and permanently refuses non-empty folders (documented as "out of
  scope") (`crates/muninn-core/src/vault.rs:1839-1953`; `view.rs:4329-4349`). [V]
- **New note flow:** inline field appears in target folder, expands collapsed folder, empty name
  cancels, creates note (exclusive create), prepends single global template if set, opens Write at
  end of text (`state.rs:6997-7039,8072-8108`). New note defaults to selected note's folder or root
  (`state.rs:8043-8050`). [V]
- **Rename/move/delete:** F2 inline rename; Move picker lists folders with current check; both
  prompt for inbound-link rewrite (count + toggle, default on) when referrers exist; delete shows
  inline confirmation; deleted notes move atomically to `.muninn-trash/<timestamp>/<rel>` and
  offer one Undo in the status bar until the next note action; trash pruned to 500 files / 100 MiB;
  Help shows size and Empty trash; nested folder paths preserved on restore (`state.rs:7041-7090,
  7411-7588`; `ARCHITECTURE.md:191-199`; `vault.rs:1629-1791`). [V]
- **Undo boundaries:** per-note Rune `TextEdit` undo stack cached for 24 notes, invalidated if
  disk text no longer matches; Board 100-edit / 32 MiB history; Kanban snapshot-based undo; no
  global undo for rename/move/folder operations; trash undo only one note and cleared on note
  navigation (`state.rs:617-629,3237-3243`; `ARCHITECTURE.md:143-149,267-272`). [V]
- **Context menu actions for a note:** Open externally, Reveal (native), Lock/Unlock note, Rename,
  Move, Delete; locked-note restrictions enforced (`view.rs:3973-3999`; `state.rs:7949+`). [V]
- **Copy wikilink:** available on Kanban cards ("Copy link"), not on note rows; [V] (no menu item
  in `view.rs:3973-3999`). [I: gap for note-to-note linking workflow]

### 3.4 Settings, Help, onboarding, shortcuts

- **Settings tabs:** Vaults, Editor, Appearance, Graph, Sync, Kanban; tab-selected control is
  ephemeral and resets to Vaults on every open; opened as a page replacing the main column while
  sidebar remains; Escape closes and restores the field that opened it
  (`overlay.rs:69-118,441-478`; `view.rs:1615-1760`). [V]
- **Appearance contents:** Language, Density, Theme + Accent cards, tray/show/close-to-tray,
  Startup (start at login, fixed `Ctrl+Alt+M` show shortcut), Updates (notify-only check) — but on
  compact layouts tray/startup/updates are omitted (`view.rs:2704-2728,3107-3266`). [V]
- **Editor contents:** Read properties visibility, autosave delay (0.05–10 s stepper; default
  0.55 s), default note template single textarea, insert date/time formats + weekday/month names,
  OCR toggle/models/status (`settings.rs:45-54`; `view.rs:2441-2620`). [V]
- **Help:** six grouped shortcut cards, locked-note card, autosave/version card, diagnostics log
  + Copy diagnostics, trash card with Empty trash; also About/issue link
  (`view.rs:5112-5229,5811-6226`). No interactive tutorial/onboarding flow inside Help. [V]
- **Onboarding:** first-run banner only when a new empty vault folder was created at launch; it
  offers New note, Dismiss, and a Graph pill (`state.rs:1418,3173-3175`;
  `view.rs:4940-5013`). Sample/tutorial vault is mentioned in README only (`README.md:206-212`). [V]
- **Shortcut map and key handling:** centralized in `keys.rs`; edits F2/Delete suppressed while
  typing; Escape peels one layer; page overlays own keyboard; no custom keybindings; global show
  shortcut is fixed `ctrl+alt+m` (`keys.rs:16-235`; `global_shortcut.rs:1-27`). [V]
- **Tray/OS integration:** opt-in tray (Linux/Windows only), menu Show/New note/Sync now/status/Quit,
  Close to tray only when tray live; start at login (XDG/Windows Run); global show shortcut via
  Rune; single-instance lock forwards `--vault` and activation token, `--new-instance` bypasses
  (`tray.rs:1-18,78-117`; `tray.rs:113-117`; `main.rs:140-145,205-225`; `instance.rs:1-27`). [V]
- **Window/theme/density:** fixed initial window 1180×780, min 840×560; geometry persistence is
  documented **blocked** by Rune lacking live size/position getters (`main.rs:156-165`;
  `ARCHITECTURE.md:160-174`). Theme follows Omarchy/System/Dark/Light; accent five presets; density
  three levels scaling spacing app-wide; OS text scale clamped 1.0–2.0; reduced motion honoured
  (`settings.rs:965-1118`; `view.rs:181-209,329-413`; `CHANGELOG.md:42,63,74,128`). [V]

### 3.5 Mobile/touch

- **Shell:** <600 dp or short touch (height <480) gets compact shell: topbar title + compact icon
  buttons (notes, links, palette, focus, settings), full-width drawer with the desktop sidebar
  inside, five-destination bottom nav (52 pt targets), links bottom sheet, and Focus exit/palette
  chips (`focus.rs:178-200,209-255`; `view.rs:4603-4765,6989-7051`). [V]
- **Touch tablets (≥600 dp, height ≥480):** desktop layout with 48 pt targets, visible palette
  entry, two-row topbar, 48 pt mode switch (`CHANGELOG.md:70`; `view.rs:6923-6980`). [V]
- **Touch affordances:** overflow `⋯` buttons on note/folder rows open the same context menu;
  Board has full touch toolbar, palette, selection actions, Done button, 24 pt handles, long-press
  select; Graph has phone chrome with bottom-sheet node card; Kanban headers wrap; settings controls
  hit 48 pt (`CHANGELOG.md:52,57,70,243`; `view.rs:3931-3959`; `06-parity-status.md:31-45,129-145`). [V]
- **Known gaps:** rotation/landscape blank window (#514), TalkBack pass not run, on-device 200%
  text pending, gesture-nav conflict untested, full IME field sweep pending, and the mobile UX doc's
  P0.3 formatting/undo toolbar for Write is not present in code (`06-parity-status.md:31-45,147-168`;
  `04-mobile-ux-requirements.md:96-97,147-150`). [V]

---

## 4. Competitive baseline table

Competitor column = **known public feature set, validated 2026-12-30 against official docs/release
notes where cited** (see §4.1 and §10.3); unvalidated details remain training knowledge and are
labelled. Status for Muninn is **[V]** verified in repo unless marked [I]. Severity: P0 blocks a core
workflow or risks data; P1 is high-friction/table-stakes gap; P2 is polish/differentiation.

| Workflow / capability | Leaders (validated 2026-12-30 where cited) | Muninn status | Gap | Notes |
|---|---|---|---|---|
| Tabs / split panes / multi-window | Obsidian (tab groups, drag out to pop-out window, mobile tab switcher/bottom nav); Craft (tabs macOS/iPad + Windows Jan 2026, drag-out multi-window, restore tabs); Anytype (tabs Feb 2026: reorder, pin, drag out, restore); AppFlowy (tab shortcuts, pin/reopen, Ctrl+T new tab); Joplin (multi-window Jan 2025); Ulysses (split editor + multi-window); SiYuan (tabbed containers, split LR/TB); Notion (tabs share one app process, new-tab search); Heptabase (tabs, including web tabs) | **Missing** — single editor; history only; tabs deliberately rejected (`state.rs:665-669`) | P1 (P2 if positioning pure focus) | Biggest workflow gap for cross-note writing; multiple leaders shipped/expanded tabs in 2025–2026. [V] |
| Quick switcher / command palette | Obsidian (Cmd/Ctrl+O fuzzy quick switcher, aliases; 1.15 diacritic-insensitive; 1.16 command palette pinned commands/hotkeys/aliases); Craft (Quick Open Cmd/Ctrl+O across spaces/views/daily notes); Notion (new-tab search/Command Search globally with customizable shortcut); iA Writer Windows (Dec 2026 Quick Search + command palette); SiYuan (unified command registry/panel with recency, contextual commands, mobile palette); Capacities (Search 2.0 + command palette); AppFlowy (command palette); Reflect (Cmd/Ctrl+K + date commands); Tana (compact Cmd+K menu); Logseq (Quick add/quick capture) | **Partial** — palette with notes+actions, keywords, sections; `⌘K` focuses sidebar search, not a modal switcher (`state.rs:2930-3034`) | P1 | Leading quick open is modal, fuzzy/diacritic-tolerant, and indexes names/aliases; Muninn is substring and sidebar-bound. [V] |
| Full-text search UX | Capacities Search 2.0 (offline/on-device exact ranking, quotes, `^` anchor, tags, non-Latin, block-link `((`); Reflect advanced search filters on mobile (pinned, tags, linked-to/by, dates, daily notes) and persistent results ~10 min; iA Writer Windows Quick Search across names/paths/headings/body + Smart Folders/hashtags (Dec 2026); Apple Notes Smart Folders by tags/mentions/checklists/dates + pinned sort; Obsidian quick switcher diacritics; Bear OCR search in photos/PDFs (Pro) | **Partial** — substring title+body, title-first alphabetical, no snippets, tag filter, OCR image hits (`search.rs:44-75`; `state.rs:3538-3547`) | P1 | No snippets, fuzzy/diacritic tolerance, saved filters or operators; competitors moved to offline structured search. [V] |
| Favorites / pins / bookmarks | Apple Notes (pin to top, multi-select, drag pin/unpin); Bear (pinned section, local/global pins, pin tags, multi-select pin); Notion Favorites/sidebar shortcuts; Craft Starred; Anytype My Favorites/Shared Pins/Recently Edited/Bin; AppFlowy Favorites & Recent; Capacities multiple custom pinned sidebar sections; Reflect pinned notes; iA Writer Favorites/Starred; Obsidian bookmarks (files/folders/searches/headings/blocks/groups); Logseq favorites/pins | **Missing** — no pin/favorite/star; Kanbans/Boards fixed sections only (`view.rs:415-807`) | P1 | Table stakes for daily notes with 500+ notes; confirmed across nearly every competitor. [V] |
| Recent notes / continue working | Apple Notes (default recently edited sort); Notion Recents/Home; Craft Quick Open recent/Starred; Anytype Recently Edited; AppFlowy Favorites & Recent; Reflect pinned/calendar; iA Writer favorites/smart folders; Tana Recents view (2025) | **Partial** — last note restored; palette shows ≤6 session-history recents; no persistent recents list (`state.rs:3016-3034`) | P1 | Restart loses recent-note memory beyond last note. [V] |
| Folders & tags organization | Notion (unlimited nesting, drag reorder, sidebar tabs/sections, manual or last-edited sort, resizable/hideable); Apple Notes folders/subfolders + tags + Smart Folders; Bear hierarchical tags + pin tags; Obsidian folders/tags; SiYuan block refs/outline/daily notes; Capacities pinned sections/object types/tags | **Partial** — folder tree from disk, create/rename/delete-empty/move notes, collapse persisted, tag click filtering; no tag management, folder move, sort controls, or multi-select | P1 | Good plain-folder baseline; weak bulk/tag/sidebar customization. [V] |
| Daily notes / templates / quick capture | Craft Quick Entry (Ctrl+Space macOS, widgets/Shortcuts/share sheet; New Document/Task/Add to Daily Note/Document, customizable shortcut) + Daily Notes; Logseq DB Quick add modal/current journal + Linux native global Quick Capture + mobile bottom tabs; Reflect daily notes + voice + calendar/contacts; Heptabase Quick Capture, Inbox, mobile widget search/quick write/voice; Capacities quick capture desktop/mobile + voice; Tana native iOS/Android capture widgets (one-tap voice); SiYuan mobile app-icon shorthands (3.7) + daily notes by date (3.8.7); Apple Notes Quick Note + widgets; Notion templates/Notetaker | **Partial** — one default note template, insert date/time commands, tray New note; no daily note command, template picker, OS quick-capture/share target, or widgets | P2 (P1 for capture-heavy users) | Single template/capture is adequate but behind 2025–2026 capture norm. [V] |
| Trash / restore / version history | Notion Trash (search/view/restore, 30-day default); AppFlowy Trash restore for database row pages (0.13); Anytype Bin; Joplin trash folder + note history desktop/mobile (3.4 Sep 2025); Obsidian File recovery core plugin; Heptabase trash/restore cards/whiteboards; Apple Notes Recently Deleted | **Partial** — vault trash + one-step Undo, Help shows size/Empty trash; no browse/restore list; folder delete permanent/empty-only; Empty trash unconfirmed | P1 (P0 for unconfirmed permanent delete) | Data safe on note delete, recovery UX thin and destructive action risky; competitors expose restorable bins/history. [V] |
| Rename/move/delete safety | Most apps inline-rename, drag-move, confirm destructive deletes; Obsidian prompts on broken links | **Strong** — link-impact choice, drag-to-folder, locked-note guards, inline confirmations | P2 | Ahead of many; keyboard focus on confirm rows needs fixing. [V] |
| Focus / writing modes | iA Writer (Sentence / Paragraph / Typewriter separately, Windows Ctrl+Shift+D, typewriter scrolling independent); Ulysses 39 (Nov 2025) replaced Typewriter Mode with line marker/fixed scrolling and "Hide Interface" Cmd+.; 2026 customizable toolbar; Craft/Heptabase focus; Ulysses split editor | **Partial/Strong** — Focus hides chrome, dims other paragraphs, centres caret, touch chips; no mode selection (sentence/paragraph/typewriter), dim strength/line width; status bar stays; Read not dimmed (`view.rs:4555-4588`; `focus.rs:121-163`) | P2 | Differentiated start, thin configurability; iA Writer/Ulysses offer explicit focus/typewriter choices. [V] |
| Shortcut discoverability & customization | Obsidian Settings→Hotkeys searchable editor + command palette aliases/hotkeys (1.16); Joplin shortcut editor; Craft configurable Quick Entry shortcut + Quick Open; Notion customizable Command Search shortcut; Ulysses customizable toolbar (Dec 2026); iA Writer command palette (Windows Dec 2026) | **Partial** — Help map + palette hints; no remapping; no native menu bar on Linux; several hardcoded `⌘` labels (`view.rs:5811-5814`) | P1 | Cross-platform copy inconsistency hurts Linux/Windows trust; custom keymap is standard. [V] |
| Settings IA & discoverability | iA Writer Windows redesigned Settings (2026); Craft/Notion sidebar/Quick Open customization; Obsidian settings search; Ulysses tabs/Quick Open | **Partial** — six clear tabs, immediate persistence, good controls; resets to Vaults, no search, phone hides startup/updates, no general/shortcuts tab | P1 | Content is good; navigation/discoverability is not. [V] |
| Onboarding / help / tutorial | Obsidian sample vault + help; Notion 50+ templates; Craft widgets/quick entry; Heptabase onboarding demo whiteboards; Logseq daily journal default; Reflect opens on today's daily note | **Partial** — Help page excellent as reference, welcome banner first-run only for newly created empty vault, tutorial vault in repo (`README.md:206-212`; `state.rs:1418`) | P1 | New users get little guidance inside the app. [V] |
| Themes / typography / density | iA Writer typography/authoring options + Style Check; Ulysses themes/custom toolbar/editor customization; Heptabase system themes + zoom memory across pages/windows (80–125%); Craft custom colors; Obsidian themes/CSS; Apple Notes text styles; Joplin themes/CSS | **Partial** — theme, accent, density, language, reduced motion, OS text scale; no font family/size/line-height/reading width, no custom theme import, no print typography | P2 | Visual identity is coherent; reader/writer tuning is limited. [V] |
| Status / notifications / feedback | Notion desktop push notifications + Inbox/badges; Ulysses export-completion notification with open result/location (Windows Dec 2026); Heptabase "changes may not be saved" warning + refresh notification messages; Reflect persistent search results (10 min); Joplin plugin toast API | **Partial** — honest save/conflict/error/retry banners + status bar; single-slot error/notice; no notification center, toast stack, or background sync notification | P2 | Safety feedback is strong; ephemeral messaging infrastructure is minimal. [V] |
| Undo/redo boundaries | Obsidian undo per editor; Notion undo; Whiteboard apps undo stacks; most apps don't globally undo file moves, but restore bins cover deletion | **Partial/Strong** — per-note undo cache, Board/Kanban undo, trash undo; no global undo for move/rename; single undo step for delete | P2 | Good context-local design; trash undo needs persistence. [V] |
| Window management / OS integration | Notion/Obsidian/Craft/Anytype/Joplin/SiYuan multi-window; Notion Command Search from menu bar/taskbar; Craft/Heptabase mobile/desktop widgets; Logseq global Quick Capture; Obsidian mobile navigation bar; customizable global shortcuts (Craft, Notion) | **Partial** — single-instance + `--new-instance`, fixed 1180×780, no geometry persistence (Rune-blocked), tray, autostart, fixed global show shortcut | P2 | Constrained by Rune (no live window geometry; tray flat menu; single window); competitors invest heavily in OS integration. [V] |
| Mobile touch UX | Obsidian mobile bottom nav/tab switcher + quick switcher; Craft Quick Entry widgets/share sheet; Heptabase mobile toolbar, bottom search, Quick Capture voice, widget; Joplin customisable mobile toolbar + mobile note history (3.4); SiYuan long-press app-icon shorthand; Reflect iOS advanced search/voice; AppFlowy mobile views | **Partial** — compact drawer/bottom nav/IME insets/48dp/touch Board; rotation blank (#514), TalkBack pending, no Write formatting/undo toolbar, no share/quick-capture | P0 (launch gates) / P1 | Strong foundation; unfinished gates block "comfortable" claim. [V] |
| Local-first / privacy UX | Obsidian/Logseq/Joplin/Anytype local-first; Reflect Open (Jul 2026, open-source, plain Markdown files, local index, optional AI with own key, iCloud/Git sync, no account); Notion/Craft/Apple Notes cloud-first | **Strong** — plain folder vault, manual sync, per-note encryption, local OCR optional, no telemetry, transparent updater | — | Now contested: Reflect Open brings open-source local Markdown + daily notes + backlinks + CLI; Muninn must sharpen its unique file-native modes/encryption. [V] |

### 4.1 Live web validation (2026-12-30)

Targeted validation used official documentation, release notes, and official community/repo pages
retrieved on **2026-12-30** (no app installs, no competitor account sign-in, no pricing analysis).
Findings that changed or sharpened the report:

- **Tabs/panes became table stakes in 2025–2026.** Obsidian documents tab groups, drag-out
  pop-out windows, tab history, and mobile tab switcher/navigation bar
  (`help.obsidian.md/tabs`, `help.obsidian.md/navigation`, `help.obsidian.md/sidebar`). Craft
  shipped tabs on macOS/iPad and **Windows tabs + multi-window + restore + focus mode** on
  2026-01-28 (`support.craft.do/en/introduction/navigation/tabs`, Craft 3.3.7 release post).
  Anytype Desktop 0.54 (2026-02-16) added tabs with reorder, pin, drag-out windows, and relaunch
  restore (`community.anytype.io/t/anytype-desktop-0-54-0-focus-flow/30076`;
  `doc.anytype.io/anytype/features/tabs`). AppFlowy 0.12.5 (2026-06-25) redesigned tabs with
  Ctrl/Cmd+T/W/Tab, pin/reopen, and close-left/right; Ulysses has a split editor and multi-window;
  Joplin 3.2 (2025-01-14) added multi-window note editing; SiYuan has tabbed containers and split
  views; Notion desktop tabs share one app process and can open Search on new tab
  (`notion.com/help/notion-for-desktop`). **Claim changed:** previously "tabs are a gap against
  Obsidian/Craft/Heptabase"; now the gap is against nearly every desktop competitor, including
  local-first Anytype/AppFlowy/Joplin/SiYuan.
- **Quick open/switcher norm is modal, fuzzy, and rich.** Obsidian Quick Switcher is Cmd/Ctrl+O,
  fuzzy (letters in order), searches names/aliases, and falls back to simple matching above 10k
  items (`help.obsidian.md/plugins/quick-switcher`); Obsidian 1.15 (2026-11-02) ignores diacritics
  across link suggestions/Quick switcher/palette/Bases, and 1.16.2 (2026-12-21) adds pinned
  commands + hotkey jumps + command aliases in the palette/help search. Craft Quick Open
  (Cmd/Ctrl+O) opens documents/folders/spaces/views/daily notes by name across spaces; Notion
  supports Cmd/Ctrl+K search, Cmd/Ctrl+P search, and OS-level Command Search with a customizable
  shortcut; iA Writer Windows 3.0 (2026-12-01) added command palette + Quick Search across file
  names, paths, headings, and document text; SiYuan 3.8.3/3.8.4 added a unified command registry
  and command palette with recency/context/mobile improvements; AppFlowy advertises a command
  palette + natural-language search. **Claim changed:** Muninn's palette is not merely
  "partial" in features; its substring-only note matching and sidebar-focused Cmd+K are now behind
  a fuzzy/diacritic-insensitive quick-switcher norm.
- **Search 2.0 is local and structured elsewhere.** Capacities rebuilt search offline/on-device
  with exact ranking, quotes, `^` anchor search, tag queries, non-Latin support, and `((` block
  linking (`capacities.io/whats-new/release-58`). Reflect shipped Advanced Search filters on mobile
  (pinned, published, tags, linked to/by, created/updated, daily notes) on 2025-08-19 and persistent
  search results for 10 minutes (2025-03-16). iA Writer Windows 3.0 Quick Search covers filename,
  path, headings, and body plus Smart Folders/hashtags. Apple Notes Smart Folders filter by tags,
  mentions, checklists, and created/edited dates (`support.apple.com/guide/notes/use-smart-folders-apd58edc7964/mac`).
  **Claim confirmed/strengthened:** Muninn's substring search with no snippets/filters is a
  top-tier P1 gap, not polish.
- **Pins/favorites/recents are universal.** Apple Notes pins notes to top (multi-select, drag pin/unpin)
  and sorts by date (`support.apple.com/guide/notes/sort-and-pin-notes-apdb54e469b6/mac`); Bear
  2.4 (May 2025) added a global Pinned section with local/global pins and tag pinning
  (`bear.app/faq/pin-notes-and-tags`, Bear 2.4 blog); Notion has Favorites, Recents, sidebar tabs
  and customizable sections (`notion.com/help/navigate-with-the-sidebar`); Anytype has My
  Favorites/Shared Pins/Recently Edited/Bin; AppFlowy 0.13 (2026-07) made database rows
  favoritable and added Favorites/Recent; Capacities has multiple custom pinned sidebar sections
  with drag reorder; Reflect pins notes; iA Writer has Favorites/Smart Folders; Obsidian Bookmarks
  covers files/folders/searches/headings/blocks/groups. **Claim strengthened:** "missing
  favorites/pins + persistent recents" is a clear table-stakes P1.
- **Quick capture + daily notes moved into the OS.** Craft Quick Entry (Ctrl+Space on Mac, widgets,
  Share Sheet, Shortcuts, Control Center) captures New Document / New Task / Add to Daily Note /
  Add to Document with a customizable shortcut and typed Markdown (`support.craft.do/en/introduction/quick-entry`).
  Logseq DB added Quick add modal sent to current journal and a Linux native global Quick Capture
  shortcut/path in late 2025 (`logseq.com/weekly`, `github.com/logseq/logseq/pull/15549`,
  `discuss.logseq.com/t/logseq-db-changelog/30013`). Heptabase has Quick Capture, Inbox, mobile
  widgets (search/quick write/voice), and voice input; Capacities has desktop/mobile quick capture
  and voice; Tana added native iOS/Android capture widgets (2025 wk 46-47) and Recents (wk 48-49);
  SiYuan 3.7 (2026-06) added mobile long-press app-icon shorthands; Reflect is daily-note-first
  with voice capture; Apple Notes has Quick Note/widgets. **Claim changed:** this was "P2; template
  tooling adequate"; it should be at least **P1 for capture-heavy and phone users** because
  competitors now meet users outside the app window while Muninn only has tray New note on
  desktop and no daily-note command.
- **Trash/restore and note history are explicit surfaces.** Notion's Trash lets users search/view/
  restore (30-day default); Joplin 3.2 added a trash folder with retention and 3.4 (2025-09-22)
  brought note history restoration to mobile; Obsidian has File recovery core plugin; AppFlowy
  0.13 moves deleted row pages to Trash with restore; Heptabase restores trashed cards/whiteboards;
  Anytype has a Bin. **Claim confirmed:** Muninn's one-step ephemeral trash Undo is behind the
  baseline; Empty trash without confirmation is the standout safety bug.
- **Focus/writing controls are explicit, not binary.** iA Writer offers Sentence / Paragraph /
  Typewriter focus modes independently plus Typewriter Scrolling on Windows
  (`ia.net/writer/support/editor/focus-mode`). Ulysses 39 (2025-11-17) removed "Typewriter Mode"
  in favor of line marker/fixed scrolling and Hide Interface; Ulysses 42 (Oct 2026) added iPhone
  Duo support; Dec 2026 added customizable toolbar; Ulysses still supports split editor
  (`ulysses.app/release-notes`, `help.ulysses.app/split-view`). **Claim refined:** Muninn's Focus
  is good for one list, but competitors expose multiple focus modes (sentence/paragraph/typewriter)
  and user-selectable writing geometry.
- **Command palettes are expanding beyond notes/actions.** Obsidian 1.16.2 (2026-12-21) lets users
  pin commands and jump to hotkeys, adds command aliases; SiYuan built a unified command registry
  with command history/recency and contextual commands; iA Writer added a Windows command palette
  (Dec 2026); Craft Quick Open surfaces views/daily notes/Starred; Notion Command Search works
  outside the app window. **Claim sharpened:** Muninn's fixed 12-action desktop palette and no
  Settings-tab deep links or recent/frecency weighting is underpowered for keyboard-first users.
- **Reflect Open changes the local-first competitive frame.** On 2026-07-14 Reflect announced
  Reflect Open: open-source (MIT), plain Markdown graph folder, daily notes, live-preview Markdown,
  wiki links/backlinks/tags/templates, local search (title/content/tags/backlinks + optional
  on-device semantic), per-note private flag blocking AI/service reads, own API keys, iCloud/Git
  sync, CLI (`reflect today/search/show`), Mac beta + iPhone TestFlight; existing Reflect stays
  separate (`reflect.app/blog/reflect-open`). **Claim changed:** "plain Markdown local-first" is no
  longer a Muninn-only pitch; Muninn still differentiates on file-native integrated Graph/Board/
  Kanban + per-note encryption + single Rust/Rune desktop-and-Android UI + no account + manual
  sync choice, while Reflect Open leads on daily notes, AI-native search, voice capture, and CLI.
- **Confirmed unchanged:** Apple Notes/Google Keep/OneNote remain capture/simple-organization
  leaders (Apple Notes pin/sort/smart folders/tags/Quick Note; Keep labels/pins/colors/archive/
  trash; OneNote notebooks/sections/pages + Copilot/search/notebooks in refreshed 2025–2026
  OneNote). These are not the main tabs/workflow threat but set the low-friction capture bar.
  Joplin remains the closest file/Markdown desktop analog with trash, history, multi-window,
  plugins, mobile custom toolbar, WCAG/a11y work, and frequent 2025–2026 releases (through 3.7,
  Aug 2026). Lastly, Google Keep's 2025 reminder move to Google Tasks and iOS 26 Apple Notes
  natural-language search are secondary-source claims and not load-bearing for this report
  (excluded from the table).

---

## 5. Where Muninn falls short (prioritised)

### P0 — blocks a core promise or risks permanent loss

1. **Mobile is not yet a complete comfortable surface (Verified).** Rotation to landscape blanks the
   window in the pinned Rune host (`#514`); the comfort criteria explicitly require both
   orientations, TalkBack, on-device 200% text, and gesture-nav checks
   (`docs/research/android/06-parity-status.md:31-45,147-168`). Muninn's own mobile UX requirements
   also call for a persistent formatting/undo toolbar in Write and tap-based `[[` completion; the
   Board pass landed those affordances, Write did not
   (`04-mobile-ux-requirements.md:96-97,147-150`). Desktop is unaffected, but this is a release gate
   for the Android story.
2. **Empty trash is a one-tap permanent deletion with no confirmation (Verified).** The Help card's
   Empty trash button calls `empty_trash()` directly; the core renames the trash folder aside and
   removes it (`view.rs:6186-6210`; `vault.rs:1685-1703`). A mis-tap in Help destroys every trashed
   note. This is a small, high-value fix.
3. **Keyboard users cannot obviously reach inline Delete / rename / move confirmations (Verified
   code; Inference on Rune default focus).** `delete_confirm_row` and `link_impact_row` create
   pressable rows without focus/role/keyboard activation, and opening Delete/rename does not move
   focus to the confirm row (`view.rs:4352-4435,4437-4485`; `state.rs:7411-7414,7083-7089`). Other
   dialogs in the app are explicitly focusable and modal; these are the outliers. If Rune's
   pressables are not focusable by default, keyboard-only users are stranded at confirmation.

### P1 — high-friction, table-stakes gaps

4. **No favorites/pins and no persistent recent notes (Verified).** `PaletteItem::Recent` comes
   only from the current session's history (max 6) and resets on relaunch; the only persisted
   recent list is vault MRU (max 5) (`state.rs:3016-3034,421`; `settings.rs:53-54`). Users with
   large vaults must re-find daily notes every session. **2026 validation:** pins/favorites and
   recent/starred sections are now standard in Apple Notes, Bear, Notion, Craft, Reflect, iA
   Writer, Anytype, AppFlowy, Capacities, Obsidian, and Logseq (§4.1).
5. **Search is literal and excerpt-free (Verified).** Body matches produce no context in the sidebar
   or palette; there is no fuzzy typo tolerance, no folder/tag/date filter operators, no "title:"
   syntax, no search history or saved searches (`search.rs:44-75`; `state.rs:3538-3547`). On large
   vaults the per-query `to_lowercase()` over every note is also an unmeasured performance risk
   [I]; the sidebar rebuild is documented as 1–3 ms at 2,000 notes for the filter, but search itself
   lowercases bodies (`view.rs:422-424`; `search.rs:53-65`). **2026 validation:** Capacities Search
   2.0 runs offline with exact ranking, quotes, `^` anchors, tag queries, block linking, and
   non-Latin support; Reflect ships structured advanced filters and persistent results; iA Writer
   Windows Quick Search covers filenames/paths/headings/body; Obsidian ignores diacritics in Quick
   switcher/palette; Apple Notes has Smart Folder criteria (§4.1).
6. **No quick-switcher layer separate from sidebar focus (Verified).** `⌘K` focuses the sidebar
   search and reveals the sidebar; on desktop this shifts layout rather than presenting a modal
   switcher; the palette is `⌘⇧P` and its empty state is actions-first, note-recents second
   (`state.rs:4188-4195`; `overlay.rs:160-228`; `view.rs:5468-5662`). **2026 validation:**
   Obsidian Cmd/Ctrl+O is a fuzzy, alias-aware, diacritic-insensitive modal Quick switcher; Craft
   Cmd/Ctrl+O Quick Open spans spaces/views/daily notes; Notion uses Cmd/Ctrl+K/P search plus
   OS-level Command Search; iA Writer Windows added Quick Search + palette; SiYuan has a command
   registry/palette with recency and contextual commands (§4.1). Muninn's Cmd/Ctrl+P is already
   taken by insert-wikilink, a real conflict worth resolving deliberately.
7. **Command palette coverage is narrow (Verified).** Only 12 always-available actions on desktop
   plus context actions; missing rename/move/delete/duplicate/folder-create, toggle sidebar,
   copy-note-wikilink, theme/accent/density/language switching, settings-tab jumps, and "recent
   notes" persistence (`overlay.rs:141-228`; `state.rs:2930-3011,3127-3170`). No `>` mode or
   category prefixes; no frecency; no command aliases beyond keywords.
8. **Sidebar management stops short of folder maintenance (Verified).** Non-empty folder deletion is
   permanently refused with an error ("recursive deletes … out of scope") and folders cannot be
   moved/re-parented or drag-reordered; only notes can be dragged to folders
   (`vault.rs:1939-1953`; `sidebar_drag.rs:1-17`; `view.rs:4000-4005`). There is no multi-select or
   bulk move/delete, no tag list section (tags only filter on click), and no sort/recent mode.
9. **Trash lacks a recovery browser and retention visibility (Verified).** Only the last delete's
   Undo exists and it is cleared on the next note open (`state.rs:3237-3243,7473`); the rest of the
   trash is visible only as a count/size in Help. There is no list of trashed notes, timestamps, or
   per-entry restore (restore API exists in core, `vault.rs:1746-1791`). A power-cut, app restart,
   or accidental open after delete silently removes the Undo affordance even though the file is
   still recoverable.
10. **Settings IA and discoverability (Verified).** Settings always resets to Vaults, so adjusting
    theme/density repeatedly requires two clicks each time (`overlay.rs:467`); no search/filter over
    settings; no shortcut customization; no "reset to defaults"; on compact layouts Appearance
    returns before Startup/Updates entirely, so the update-check switch is unreachable on phones
    (`view.rs:2719-2728`). Help and Settings split related things (trash and diagnostics live in
    Help; sync lives in Settings; shortcuts only in Help).
11. **Onboarding is thin and conditional (Verified).** Only a newly created empty vault gets a
    banner; an existing empty folder or a vault with three notes gets no guidance (`state.rs:1418`;
    `view.rs:4940-4948`). There is no "What's new" after upgrade, no checklist, no in-app path to the
    tutorial content, and Help's shortcut map is reference rather than onboarding. [I: new users
    arriving from Obsidian/Notion expect a sample vault/tour.]
12. **Mobile Write affordances incomplete (Verified).** The mobile UX requirements list persistent
    formatting + undo/redo toolbar and tappable completion; the code has bottom nav/drawer/palette
    and Board touch editing, but no equivalent Write toolbar or explicit mobile undo/redo controls
    (`04-mobile-ux-requirements.md:96-97`; `06-parity-status.md:129-145`;
    `keys.rs:16-235`). Android also lacks share/quick-capture integration and has no tray/global
    shortcut, which is expected by design.
13. **Platform chord copy inconsistency (Verified).** The sidebar footer hardcodes `⌘K`, and palette
    hints for New note/Preview/Board/Toggle Graph use `⌘N`/`⌘E`/`⌘4`/`⌘G` literals even though
    `KANBAN_CHORD`, `FOCUS_CHORD`, and `IMPORT_CHORD` are platform-aware
    (`view.rs:805`; `overlay.rs:16-20,262-289`; `keys.rs:80-100,160-230`). The Help map also lists
    only `⌘` variants in a single combined cell for several actions, so Windows/Linux users must
    translate mentally. README uses both forms.
14. **Focus mode is binary and leaves status/find chrome (Verified).** Focus hides topbar/sidebar/
    rail but the page still includes `status_bar` and an open find bar (`view.rs:4555-4588,4891-4903`;
    `focus.rs:121-163`). There is no dim amount, line-width/reading-width control, typewriter
    toggle, or per-mode focus persistence (session-only). Dimming only applies in Write
    (`focus.rs:252-257`). **2026 validation:** iA Writer exposes separate Sentence/Paragraph/
    Typewriter modes plus independent typewriter scrolling; Ulysses exposes line marker/fixed
    scrolling and Hide Interface plus a split editor; Craft/Heptabase offer focus modes (§4.1).
15. **No daily notes or OS-level quick capture (Verified; validation 2026-12-30).** Muninn has one
    note template, Insert date/time, and a desktop tray "New note"; there is no daily-note command,
    template picker, phone share target/widget, or configured quick-capture destination. Craft
    Quick Entry (global shortcut/widgets/share sheet into docs/tasks/daily notes), Logseq global
    Quick Capture on Linux, Heptabase/Capacities/Tana mobile capture + widgets/voice, SiYuan mobile
    app-icon shorthands, Reflect daily-note-first capture, Apple Notes Quick Note and Notion
    templates/Notetaker set the 2025–2026 bar (§4.1). This is **P1 for capture-heavy and phone
    users**, P2 for a desktop-only writer.

### P2 — polish, depth, and differentiation gaps

16. **No tabs/splits/secondary pane (Verified missing, deliberate).** Big capability ask; at minimum
    a "recently closed" list or read-only peek would ease the friction without breaking the
    one-editor invariant. **2026 validation:** tab groups/pop-outs (Obsidian), Windows/macOS tabs
    and multi-window (Craft), tabs (Anytype/AppFlowy/Heptabase), multi-window (Joplin), and split
    editors (Ulysses/SiYuan) are now broadly standard (§4.1). Consider promoting a lightweight
    "recently closed"/single secondary pane in the 30–90 day slice.
17. **No document outline/TOC, reading progress, or heading breadcrumb (Verified absent in view
    surface; heading deep-links exist for navigation).** `heading_keys` supports `[[Note#Heading]]`
    jumps, but no outline UI appears in Read or the rail (`view.rs:8305-8320`; `CHANGELOG.md:1947-1950`).
    Heptabase ships hierarchical whiteboard TOC/mind-map tools and iA Writer/Ulysses expose
    document outlines; this is a cheap writer/reader win (§4.1).
18. **Typography/theme depth (Verified limited).** No editor/reading font size, family, line height,
    reading measure, high-contrast option, custom theme import, per-mode density, or print/PDF
    typography; theme choices are Omarchy/System/Dark/Light + accent + 3 densities
    (`settings.rs:965-1118`; `view.rs:2730-3106`). RTL locale is not shipped and app-side mirroring
    is not wired (`docs/i18n.md`). Competitors ship typography controls (iA Writer), editor
    customization/themes (Ulysses), zoom memory 80–125% across windows (Heptabase 2026), and custom
    colors (Craft).
19. **Notification/feedback depth (Verified limited).** One `error`/`notice` slot in State; notices
    can be overwritten; there is no toast stack, notification center, or background sync
    notification when the window is hidden (`state.rs:876-880`; `view.rs:8681-8775`). Sync status
    appears in tray/settings, not in the topbar. Notion desktop has push notifications + Inbox;
    Ulysses shows completion notifications with open-result action; Heptabase warns when changes
    may not be saved; Reflect persists search results ~10 min (§4.1).
20. **Per-vault workspace isolation is partial (Verified code; Inference on collision risk).**
    Settings store one global `last_vault`, `selected_rel`, `mode`, `scope`, and a flat
    `collapsed: Vec<String>` across vaults; switching vaults preserves theme but shares collapsed
    folder names and last-mode/scope (`settings.rs:965-987`; `COMPATIBILITY.md:102-107`). With many
    vaults, workspace state is not per-vault.
21. **Accessibility AT completeness (Verified status).** Headless/AccessKit roles/names and contrast
    are strong, 48 dp touch coverage is broad, but a spoken Orca pass is not recorded, TalkBack on
    Android is pending, Rune has a bare-URL accessible-name limitation, and AccessKit text
    direction is not exposed (`docs/a11y-checklist.md`; `06-parity-status.md:31-45`). Inline
    confirmation controls (item 3) are the concrete regression to fix.
22. **No keybinding customization and no native menubar discoverability.** Linux has no native
    menubar path at the pinned Rune (per Help's rationale), so shortcuts/palette/Help carry all
    discoverability; a Settings › Shortcuts tab or custom keymap would reduce dependence on the
    `?` chord (`view.rs:5811-5814`; `keys.rs`). Obsidian has a searchable hotkey editor plus
    palette pin/hotkey jump/aliases; Craft and Notion let users customize capture/search shortcuts;
    Joplin has a shortcut editor; Ulysses added a customizable toolbar in Dec 2026 (§4.1).
23. **Destructive/rare flows lack confirmation consistency.** Empty trash unconfirmed (P0 above);
    folder delete refuses non-empty with only an error; remove-vault on Android may drop grants;
    these should share the app's otherwise careful confirm pattern.

---

## 6. What Muninn can do better / differentiate

- **Calm, bounded surface vs feature-bloated workspaces.** Notion/Capacities/Tana/AppFlowy add
  databases, relations, AI, and block models; Obsidian adds a plugin ecosystem. Muninn's pitch can
  be "the whole notebook is one screen and a folder": one note surface with five built-in modes and
  a short, predictable command set. Keep the command palette curated rather than plugin-scriptable;
  favour a small set of high-quality commands, clearly sectioned.
- **Files-first trust and safety as an experience, not a footnote.** Trash, conflict bar,
  crash-recovery banner, locked notes, atomic writes, local OCR, and manual sync are real
  differentiators against cloud-first Notion/Craft and against plugins-for-everything Obsidian.
  Surface this in onboarding and empty states ("your notes are files here; deleted notes go to
  .muninn-trash…") and make recovery/trash a first-class, boring, trustworthy surface.
- **Writing focus.** Focus mode + typewriter centring + clean Markdown editor + KaTeX/Mermaid can
  make Muninn a credible iA Writer/Ulysses-adjacent writing app, not only a knowledge tool. Expose
  just enough controls (dim strength, measure, typewriter toggle) without turning Settings into a
  cockpit.
- **Integrated modes without lock-in.** Graph, Board (Excalidraw-native `.excalidraw`), and Kanban
  (Markdown frontmatter) are first-class but live in ordinary files. Obsidian needs plugins/format
  choices for these; Heptabase is whiteboard-first; Notion is database-first. Muninn can own
  "one vault, all views, all plain files."
- **Speed as UX.** Local scans, deterministic graph, chunked loading, a single Rust UI across
  desktop/Android/web. Double down on perceived speed: instant quick-switcher, snippet-rich search
  with a budget, no layout jump in palette. Avoid network waits in the core loop.
- **Honest, non-cloud mobile story.** A shared local-first vault on Android with manual sync is
  different from cloud-locked mobile apps; finish the comfort gates (rotation, TalkBack, Write
  toolbar) before marketing parity.
- **Privacy by architecture — but no longer alone.** No account, no telemetry, local models only
  when requested, manual sync choice, and per-note encryption still differentiate from cloud-first
  apps. However, Reflect Open (July 2026) is now open-source, plain-Markdown, local-first, and
  optional-AI with its own keys, iCloud/Git sync, daily notes, backlinks, and CLI (Mac beta/iPhone
  TestFlight; no Windows/Android yet) (§4.1). Muninn should stop treating "plain files local-first"
  as a unique moat and lead with **integrated file-native Graph/Board/Kanban + per-note encryption
  + single Rust cross-desktop/Android UI + no account and no AI required**. A small
  Settings/Onboarding "how your data stays yours" card turns that into product trust.

---

## 7. Recommended fixes & QoL features

Sizes: **S** ≈ ≤1 week / localized; **M** ≈ 2–6 weeks / new module or state model; **L** ≈ quarter+
/ architectural. Acceptance criteria are concrete and should land in the existing headless test
suite (`crates/muninn-ui/tests`). Rune constraints and platform differences are called out.

### P0 — do first

1. **Confirm Empty trash and make it recoverable-ish (S).**
   Scope: Empty trash opens the app's modal/confirm pattern ("Permanently delete N files (X MB)?")
   with Cancel default; keep Help card but move/duplicate a "Trash…" entry point near
   Settings › Vaults or sidebar footer. Acceptance: no trash file is removed until explicit confirm;
   Esc/cancel does nothing; status notice on success; headless test. [Server/Rune: no new primitive
   needed.]
2. **Fix inline confirmation keyboard/AT (S).**
   Scope: `delete_confirm_row` and `link_impact_row` (rename/move/folder rename) use real focusable
   buttons with role/label/focus ring, auto-focus the safest/cancel or confirm control, support
   Enter/Space, and return focus to the originating row/menu on cancel/confirm. Acceptance:
   keyboard-only delete/rename/move flow completes; Escape stack unchanged; AT names exist;
   headless tests.
3. **Android comfort gates (M, partially upstream-blocked).**
   Scope: track/fix Rune rotation (#514) or provide a documented fallback; run on-device TalkBack,
   200% text, gesture-nav, IME field sweep, landscape Board/palette gates; add Write mobile
   formatting/undo toolbar (see item 9). Acceptance: the C1–C16 evidence table in
   `06-parity-status.md` updated with device pass results; no blank rotation; TalkBack core flows
   pass.

### P1 — next

4. **Platform-correct chord rendering everywhere (S).**
   Scope: one helper for chord labels (macOS `⌘`, Linux/Windows `Ctrl`), use it in sidebar footer,
   all palette hints, Help rows, Settings shortcut copy, README; add a test that no hardcoded `⌘`
   appears in non-macOS rendered chrome. Acceptance: Linux/Windows screenshots/readouts show Ctrl;
   macOS unchanged; i18n catalog keys stay consistent.
5. **Palette completeness and discoverability (S–M).**
   Scope: add commands — New folder, Rename, Move, Duplicate, Delete, Copy wikilink, Toggle sidebar,
   Toggle Focus (exists), Theme cycle / Dark / Light / System, Density picker, Open Settings tabs
   (Vaults/Editor/Appearance/Graph/Sync/Kanban), Open Help, Export/Import (host-dependent), optional
   Daily note; add `>` prefix or sections so empty state stays action-first and typing prioritizes
   notes, with frecency/recents later. Acceptance: all commands findable by label + localized
   keywords; context-dependent commands hidden when invalid; palette stays ≤ visible rows with
   scroll on phone; tests for matching and execution; no destructive command without confirm.
6. **Favorites/Pins + persistent note recents (M).**
   Scope: pin/unpin from note context menu, palette command, and a small star/pin affordance on
   note rows; pinned section at top of sidebar (before folders), collapsible; recent notes list
   (settings.json per-vault, capped ~20, pruned when files disappear); note: avoid mutating note
   files because `frontmatter` is read-only by contract (`docs/compatibility.md:52-64`) — store
   UI metadata in `settings.json` under a new optional per-vault key (additive minor; old builds
   ignore unknown keys). Mobile: pin in overflow menu; pinned rows 48 dp; locked notes can be pinned
   by title. Acceptance: survives restart/vault switch; missing paths pruned; no notes added to
   vault; per-vault isolation; tests.
7. **Quick switcher / unified launcher (M).**
   Scope: resolve the `⌘K` vs `⌘⇧P` vs `⌘P` overlap deliberately. Recommended: keep `⌘K` sidebar
   search (muscle memory, list filtering) and add `⌘O` (or make `⌘⇧P` open a note-first modal that
   switches to command mode on `>`) reusing the palette modal's IME/safe-area/scroll code; include
   persistent recents at top when empty, `>` for commands, `#` tag filter, `in:` folder filter; on
   touch the existing palette chip opens this launcher. Validated target (Obsidian/Craft/iA
   Writer 2026): subsequence/fuzzy matching, diacritic-insensitive matching, aliases, and title-first
   with recency boost. Acceptance: modal overlays without layout shift; arrows/Enter/Esc; fuzzy
   `dn` finds "Daily notes"; `cafe` finds "café"; no conflict with `⌘P` insert-link; phone keyboard
   stays above IME; tests. Rune constraint: no native global quick-capture window; keep in-window.
8. **Search quality upgrade (M).**
   Scope: result rows in sidebar and palette show folder + underlined match snippet (deferred-by-
   design comment at `state.rs:3538-3543`); rank exact/prefix title > title contains > heading/alias
   > body; case- and diacritic-insensitive; add subsequence fuzzy matching for quick open (but keep
   exact substring ranking above fuzzy body hits); debounce/measure on large vaults (performance
   budget: p95 < 16 ms for 2,000 notes or clear debounce); optional `tag:` / `in:` filters, quoted
   phrase and `^` prefix search (Capacities/Reflect 2026 norm); search history in palette.
   Acceptance: snippets render in sidebar and palette, matched via safe spans; fuzzy/diacritic
   tests; locked note bodies never searched; OCR hits still grouped separately; tests + a
   large-vault benchmark test. Mobile: cap result rows and wrap/truncate safely at 200% text.
9. **Trash browser & folder safety (M).**
   Scope: replace ephemeral-only Undo with a read-only "Trash" page listing time, original path,
   size, with Restore / Restore all / Empty trash (confirmed); keep status Undo for immediate
   action and make it survive note navigation or at least until replaced. Add non-empty folder
   delete flow: explain contents and either move all notes to trash then remove empty dirs, or
   refuse with an actionable message; never silent permanent loss. Acceptance: any trashed entry can
   be restored without overwrite; locked bytes restored verbatim; retention budget surfaced; tests
   including folder-with-notes path.
10. **Sidebar management parity (M).**
    Scope: allow folder drag/re-parent and folder context Move to…; add optional multi-select
    (Ctrl/Shift or touch long-press) with bulk Move/Delete; add a Tags section (or tag drawer) with
    rename/delete? (tag rename touches files, scope carefully — maybe filter-only list first);
    folder Delete only after the safe flow; keep drag-to-folder on touch via menu (touch has no
    hover). Acceptance: folder move rewrites inbound links using existing impact dialog; bulk
    actions confirm and go through trash; touch overflow exposes same actions at 48 dp; tests.
11. **Settings IA polish (S–M).**
    Scope: remember last-used Settings tab for the session; context-aware opens (active-vault
    control → Vaults; palette "Settings › Appearance" deep link); add a search/filter field over
    settings rows (S/M); add "Reset section to defaults"; keep Startup/Updates reachable on phones
    (at least Updates toggle + Shortcut unavailable explanation, instead of hiding silently);
    surface Trash/diagnostics link from Vaults/Help consistently. Acceptance: opening Settings twice
    returns to prior tab; search filters to matching cards, no dead controls; phone shows update
    setting; tests and phone snapshot.
12. **Onboarding & What's New (S–M).**
    Scope: show a compact first-run checklist for any empty vault (existing or new) with New note,
    Open tutorial vault / import, Open Help; add "What's New" card after version change reading a
    concise changelog summary (no network); empty sidebar state links to New note + Help
    (`view.rs:562-583`); optional 3-step tour overlay (M). Acceptance: dismiss persisted per
    install/version; never blocks writing; accessible names; phone layout at 200%; tests.
13. **Focus & typography controls (M).**
    Scope: Settings › Editor/Appearance: Focus dim strength, reading measure (line width), typewriter
    scrolling toggle for Write, hide status bar in Focus option; ensure Find bar also hides when
    idle in Focus; Read applies a comparable calm state; keep reduced-motion honoured.
    Acceptance: settings persist; live preview/undo unchanged; tests at desktop and phone; no
    per-frame layout cost (`focus.rs` spans approach preserved).
14. **Mobile Write toolbar (M).**
    Scope: a compact 48 dp accessory bar above IME / bottom of editor with Undo, Redo, Bold, Italic,
    Heading, List, Link (`[[` picker), and Done/keyboard dismiss; actions use existing editor
    selection transforms; only shown on touch Write with keyboard/field focus; respects
    `keyboard_inset()`. Acceptance: no overlap with IME, 48 dp targets, works at 200% text, keeps
    undo stack, headless phone tests + device pass. Rune constraint: text-field selection API is
    what `editor.rs` already uses; avoid needing new Rune primitives where possible.

### P2 — later / differentiation

15. **Tabs or a secondary pane (L, optional).** Factor `State` into panes only after a design
    decision; start with "recently closed" + middle-click open in new pane (desktop only) rather
    than breaking the one-editor invariant. **2026 validation** makes tabs/multi-window more
    competitive pressure (Obsidian, Craft, Anytype, AppFlowy, Joplin, Ulysses, SiYuan), but it
    remains a deliberate product tradeoff. Rune constraint: single `AppSpec` window; true separate
    OS windows are not a solved path in this codebase (inference from `AppSpec`/single `WINDOW`).
16. **Outline/TOC + reading progress (S).** Add heading outline in Read rail and current-section
    highlight; helps long notes and replaces absent TOC. (iA Writer/Ulysses/Heptabase expose
    outlines/dashboard navigation, §4.1.)
17. **Keybinding customization (L).** Table-driven shortcut map in `State`/settings with conflict
    warnings; Rune constraint: key events route through `keys.rs` and field handlers, so centralize
    before exposing remaps; global show shortcut fixed by Rune chord. (Obsidian searchable hotkey
    editor + palette hotkey jump/aliases; Craft/Notion customizable capture/search shortcuts; §4.1.)
18. **Per-vault workspace state (M).** Move `collapsed`, last note/mode/scope, favorites/recents
    under a per-vault map; additive settings key; migration default for existing keys.
19. **Notification/feedback log (S–M).** Keep a small "Activity" list in Help or status popover (last
    N notices/errors with timestamps), toast for transient notices with dismiss, optional sync
    completion notice; never let a new notice overwrite an unresolved error.
20. **Daily notes + template picker + quick capture (M; promote toward P1 for mobile/capture-heavy
    users).** Built-in YYYY-MM-DD daily note command (configurable folder/format) and named template
    chooser; a dedicated capture destination (append to today's daily note or a chosen folder) from
    tray/global shortcut, and on Android from a share intent/app shortcut if host work is funded.
    Extends current single template and insert-date and matches Craft/Logseq/Reflect/SiYuan/Obsidian
    expectations (§4.1). Acceptance: daily note command opens/creates today in configured folder;
    template picker; capture flow appends without clobbering conflicts; tests; phone share target
    when Android host supports it. Rune constraint: single in-app window—no floating OS panel
    without new host/Rune window support.

---

## 8. Suggested roadmap slices

### Next release (0.23-ish, 2–4 weeks)

- P0: Empty-trash confirmation; keyboard/AT fixes for inline confirmations; fix chord-label helper.
- P1 quick wins: palette completeness (S); first-run checklist for any empty vault + What's New
  card; Settings remember last tab; search snippets in sidebar/palette (if budget allows) or at
  least folder + body-match indication.
- Verification: headless tests for confirm focus/Escape, palette commands, chord copy on Linux;
  refresh phone snapshots.

### 30–90 days

- Favorites/Pins + persistent recents with per-vault settings state.
- Unified quick switcher/launcher design (`⌘O`/palette modes) with persistent recents; fuzzy and
  diacritic-insensitive matching (Obsidian/Craft/iA Writer norm).
- Trash browser with Restore; non-empty folder delete-to-trash; folder move/drag; optional
  multi-select.
- Search quality upgrade (snippets, ranking, filters, quoted/prefix search) + large-vault
  performance test.
- Mobile Write toolbar; Android rotation upstream fix/tracking; run TalkBack/200%/gesture-nav
  device gates; update parity table.
- Settings search/reset, phone Startup/Updates reachability; Focus/typography controls (Sentence/
  Paragraph/Typewriter modes, dim, measure, scrolling).
- Daily notes + capture design spike (daily note command, template picker, append-to-daily capture
  destination) and decide whether Android share/app-shortcut belongs in the host.

### 90–180 days

- Optional tabs/secondary pane after explicit design decision (start with recently-closed /
  peek), keybinding customization table, per-vault workspace state, outline/TOC + reading progress.
- Daily notes + template picker + quick-capture implementation, activity/notification log, full
  Orca spoken pass and RTL wiring if an RTL locale ships, mobile share/quick capture if Android host
  work is funded.
- Polish competitive baseline: cross-platform shortcut copy audit, onboarding tour revamp, print/
  export typography if a user need is confirmed.

---

## 9. Risks, trade-offs, and open questions

- **Tabs vs. one-editor invariant.** `State` is built around a single editor, one dirty buffer, one
  focus owner, and deliberate history-only navigation (`state.rs:665-669`; `CHANGELOG.md:2006-2009`).
  Adding panes touches dirty buffering, focus return, autosave, recovery, and sync conflicts; an
  under-designed tab model risks data safety and regressions. Do not treat it as pure chrome.
  Start with read-only peek / recently-closed if the simplicity is valuable.
- **Favorites storage trade-off.** Writing pins into note frontmatter would conflict with the
  read-only frontmatter contract (`docs/compatibility.md:52-64`) and modify user files; storing in
  `settings.json` is local-first and migration-safe but not portable across machines/vault copies.
  An explicit `.muninn/` dot-folder could be portable but needs a compatibility decision; ask.
- **Search performance and rebuild choreography.** Sidebar results currently rebuild from query per
  frame and note search lowercases note sources (`search.rs:53-65`; `view.rs:422-424`). Snippets
  add layout cost; measure large-vault p95 and debounce before shipping. The app's invariant is
  no side database; keep search in-memory.
- **Confirming Empty trash vs. friction.** A confirmation modal is consistent with note Delete;
  an inline confirm row is lighter. Choose one pattern (probably the same inline/modal language as
  Delete) so the app feels consistent; do not leave the current unconfirmed one-tap path.
- **Trash retention surprises.** Pruning at 500 files/100 MiB is documented (`ARCHITECTURE.md:193-197`)
  but invisible in Help beyond current size. Show oldest-entry policy and warn when pruning could
  discard entries; surfacing "last delete" restore only is misleading.
- **Rune/pinned-framework constraints.** Window geometry persistence is blocked (no live size/
  position getter); tray menus are flat (no submenus/checkmarks); no native menubar on Linux at this
  revision; tray unsupported on macOS; global shortcut is one fixed chord with Wayland consent
  dialog; AccessKit lacks text direction and per-link names; Android rotation (#514) is a host/
  surface issue. Plan UX work within these seams and keep upgrades pinned with tests. [V]
- **Mobile vs. desktop.** 48 dp targets and stacked layouts should not inflate desktop density;
  compact settings intentionally hide tray/startup/updates, which should be an explicit "not
  available on this device" message rather than silent disappearance (at least for Updates).
  Touch-only interaction needs visible affordances for every important chord: Write formatting/
  undo is the clearest remaining gap; keep palette as the universal touch escape hatch.
- **Palette growth.** Adding commands is cheap; keeping the empty state trustworthy is not. Notes
  should remain the default when the user types, with commands reachable via `>` or a section that
  does not steal the first row on note titles. Translations must cover new keywords in all five
  catalogs (copy is catalog data, `overlay.rs:290-327`).
- **Differentiation scope.** Chasing Notion databases/Capacities objects or Obsidian plugins would
  undermine Muninn's simple, local-first positioning; invest instead in focus/writing polish,
  trustworthy file workflows, search speed, and integrated modes.
- **Local-first is contested (validated 2026-12-30).** Reflect Open (Jul 2026) is open-source,
  plain-Markdown, local-first on Mac/iPhone with daily notes, backlinks, local search, tasks,
  voice capture, optional own-key AI, iCloud/Git sync, and a CLI; Anytype/AppFlowy/Joplin/SiYuan
  keep shipping local-first UX. Muninn's "folder of `.md` files" story needs sharper
  differentiation (integrated graph/whiteboard/Kanban + encryption + Rust desktop/Android + manual
  sync/no-AI-required) and better baseline QoL, not just privacy messaging.
- **OS capture vs. single-window Rune constraint.** Craft/Notion/Logseq/Heptabase/Reflect/SiYuan
  invest in global quick capture, mobile share targets, widgets, and app-icon shortcuts. Rune's
  pinned single-window `AppSpec` and host integration make a floating quick-capture panel or
  Android share target a host/platform project rather than a pure UI tweak; scope it explicitly
  and avoid promising OS-level capture until a host path exists.
- **Tabs/panes scope creep.** Competitor pressure is high, but full tabs/multi-window would touch
  dirty buffers, recovery, focus ownership, and sync conflict semantics. If adopted, cap scope
  (e.g. two panes or one secondary peek, desktop first) and preserve the one-buffer-per-note
  invariants with explicit tests; mobile should stay single-pane.

**Open questions**

1. Is tabs/splits a deliberate permanent non-goal, or should a small secondary-pane/peek be
   revisited? If tabs, what is the maximum and how do unsaved buffers/conflicts behave?
2. Should favorites/recents live only in local `settings.json`, or is portability across
   vault copies/sync required (which would need a file/dot-folder contract)?
3. What are the performance targets for search and quick switcher on 2k/10k-note vaults?
4. Should `⌘K` become the modal quick switcher (freeing sidebar filter to plain inline filtering),
   or remain sidebar focus with a new `⌘O` launcher?
5. Is Android launch gating on the remaining comfort criteria (rotation/TalkBack/200% text/Write
   toolbar)? Which can be resolved in Muninn UI vs. must wait for Rune?
6. Should folder delete trash its contents recursively (with confirmation) or continue refusing
   non-empty folders with guidance to move/delete notes?
7. How much keyboard customization is wanted given Rune's centralized key routing and the
   single fixed global shortcut?
8. Is a "What's New" surface acceptable offline (bundled changelog summary), and what is the right
   first-run path for existing empty vaults?
9. Should Help remain the home of Trash/Diagnostics, or should Trash move under Vaults/Settings for
   discoverability?

---

## 10. Evidence / source list

**Repo documents**
- `README.md:44-88` (feature summary, focus, update check, tray/global shortcut), `:206-236`
  (sample vault, Settings, language), `:278-308` (shortcut table).
- `ARCHITECTURE.md:93-99` (overlay/state machines), `:111-135` (save, recovery, external changes),
  `:136-149` (navigation, undo), `:151-174` (settings, window geometry blocked), `:191-199`
  (trash invariants), `:239-314` (boards/kanban sync/conflict), `:323-343` (wikilink parsing).
- `docs/compatibility.md:14-26` (surface contract), `:52-64` (frontmatter/unknown preservation),
  `:92-110` (settings keys and forgiving load), `:269-292` (not stable surfaces).
- `CHANGELOG.md:7-30` (0.22.x), `:42-85` (touch/Focus/compact/palette), `:128-139` (density, insert
  date/time, vault index), `:1781-1817` (palette/focus/welcome/status), `:1925-2009` (undo, markdown
  comfort, CRUD, completion, deep links, broken links, rename impact, trash, recovery, history).
- `docs/android.md` and `docs/research/android/06-parity-status.md:26-45` (C1–C16 comfort status),
  `:147-168` (device verification, rotation #514).
- `docs/research/android/04-mobile-ux-requirements.md:20-41` (comfort criteria), `:96-97,116-117,125-150`
  (Write/Board/Settings mobile needs, P0 list).
- `docs/a11y-checklist.md` (AT pass status, contrast, reduced motion, Rune limitations).
- `docs/state-machines.md` (Escape stack, mode/scope/theme semantics).
- `docs/i18n.md` (locale packs, RTL status).

**Source**
- `crates/muninn-ui/src/state.rs`: `617-629` editor undo cache; `665-669` tabs rejected/history;
  `876-880` error/notice slots; `2930-3034` palette items/recent note ids; `3095-3170` palette
  execution; `3181-3205` stash/take editor; `3237-3262` load/record/history; `3445-3534`
  history; `3545-3680` search/selection; `3686-3779` find; `4188-4195` focus_search;
  `6986-7090` new/rename flows; `7041-7197` rename apply; `7411-7535` delete/trash/undo;
  `7540-7645` move; `8043-8108` current folder/create note/template.
- `crates/muninn-ui/src/view.rs`: `181-325` root/shell; `415-807` sidebar/search/list/footer;
  `885-990` folder header/actions; `2441-2620` Editor settings; `2704-3291` Appearance/Startup/
  Updates settings; `3931-4485` overflow/context menu/move picker/impact/delete confirm;
  `4541-4765` main/Focus/phone nav/drawer; `4861-5013` main body/rails/welcome; `5112-5229`
  shortcuts map; `5468-5662` palette layer; `5815-6226` Help/trash; `6878-7076` topbar;
  `7190-7284` focus chips; `7329-7437` mode switch; `7450-7536` find bar; `8681-8872` status bar;
  `8874+` links rail.
- `crates/muninn-ui/src/keys.rs:16-235` (shortcut table, Escape stack, F2/Delete, chords).
- `crates/muninn-ui/src/mode.rs:12-176` (Mode/Scope, transitions).
- `crates/muninn-ui/src/overlay.rs:25-118` (Layer/SettingsTab), `141-357` (PaletteAction/Item),
  `414-478` (Help/Settings open/close + tab reset), `565-633` (palette open/close), `635-778`
  (topmost/dismiss).
- `crates/muninn-ui/src/focus.rs:1-18` (Focus design), `121-200` (toggle/compact/touch),
  `205-255` (phone drawer/sheets).
- `crates/muninn-ui/src/sidebar_drag.rs:1-171` (drag-to-folder design and hit-testing).
- `crates/muninn-ui/src/settings.rs:45-54` (autosave range, recent-vault cap), `965-1118`
  (fields/defaults), `1252-1260` (recent MRU).
- `crates/muninn-ui/src/tray.rs:1-18,78-117` (tray menu, capabilities), `global_shortcut.rs:1-27`
  (fixed chord, phases), `board_new.rs:16-55` (sidebar show/toggle/reveal).
- `crates/muninn-ui/src/poll.rs:390-412` (notice behavior test).
- `crates/muninn-core/src/search.rs:44-75` (search semantics), `crates/muninn-core/src/vault.rs:1629-1791`
  (trash/restore/empty), `1839-1953` (folder create/rename/delete constraints).
- `crates/muninn-app/src/main.rs:140-145,156-165,199-225` (single-instance, window size, tray/
  autostart/shortcut/update setup), `instance.rs:1-27` (instance lock/forwarding).
- Tests: `crates/muninn-ui/tests/command_palette.rs`, `navigation.rs`, `focus_mode.rs`,
  `phone_shell.rs`, `state_layers.rs`, `help_copy.rs`, `a11y_names.rs`, `sidebar_drag.rs`,
  `phone_board.rs`, `tablet_touch.rs`, `settings_appearance.rs`, `tray.rs`, `welcome_status.rs`,
  `status_copy.rs`, `focus_mode.rs` and related suites.

**Live web sources (retrieved/validated 2026-12-30)**

These official docs, release notes, and repository pages were consulted during the live validation
pass; inline citations in §4.1 refer to them.

- **Obsidian:** `https://help.obsidian.md/tabs`, `https://help.obsidian.md/navigation`,
  `https://help.obsidian.md/sidebar`, `https://help.obsidian.md/plugins/quick-switcher`,
  `https://obsidian.md/help/plugins/bookmarks`, `https://obsidian.md/help/hotkeys`,
  `https://obsidian.md/changelog/2026-11-02-desktop-v1.15.0/`,
  `https://obsidian.md/changelog/2026-12-21-desktop-v1.16.2/`,
  `https://obsidian.md/changelog/`.
- **Bear:** `https://bear.app/faq/pin-notes-and-tags/`,
  `https://bear.app/faq/how-to-search-notes-in-bear/`,
  `https://blog.bear.app/2025/05/bear-2-4-update-better-encryption-smarter-todo-and-more`.
- **Craft:** `https://support.craft.do/en/introduction/quick-entry`,
  `https://support.craft.do/en/organize-and-find/search/quick-open`,
  `https://support.craft.do/en/introduction/navigation/tabs`,
  `https://www.craft.do/blog/craft-update-3-3-7`.
- **Notion:** `https://www.notion.com/help/notion-for-desktop`,
  `https://www.notion.com/help/navigate-with-the-sidebar`,
  `https://www.notion.com/releases/2026-03-30`.
- **Capacities:** `https://capacities.io/whats-new/release-58`,
  `https://docs.capacities.io/reference/search`, `https://capacities.io/whats-new`.
- **Tana:** `https://tana.inc/releases/2025-wk05`, `https://tana.inc/releases/2025-wk48-49`,
  `https://outliner.tana.inc/releases/2025-wk46-47`,
  `https://outliner.tana.inc/blog/whats-new-in-tana-2025-product-updates`.
- **Heptabase:** `https://heptabase.com/changelog`, `https://wiki.heptabase.com/changelog/2025`,
  `https://wiki.heptabase.com/newsletters/2025-11-06`, `https://heptabase.com/roadmap`.
- **Logseq:** `https://github.com/logseq/docs/blob/master/pages/Logseq%20Protocol.md`,
  `https://github.com/logseq/logseq/pull/15549`,
  `https://discuss.logseq.com/t/logseq-db-changelog/30013/32`, `https://logseq.com/weekly`,
  `https://github.com/logseq/docs/blob/master/db-version.md`.
- **Anytype:** `https://community.anytype.io/t/anytype-desktop-0-54-0-focus-flow/30076`,
  `https://doc.anytype.io/anytype/features/tabs`,
  `https://doc.anytype.io/anytype/basics/sidebar/pins-and-favorites`,
  `https://doc.anytype.io/anytype/basics/sidebar/sections`.
- **Apple Notes:** `https://support.apple.com/guide/notes/use-smart-folders-apd58edc7964/mac`,
  `https://support.apple.com/guide/notes/sort-and-pin-notes-apdb54e469b6/mac`,
  `https://support.apple.com/en-us/102288`.
- **Google Keep:** `https://support.google.com/keep/`, `https://workspace.google.com/products/keep/`
  (official support detail fetch was blocked; labels/pins/archive/trash/reminders behavior
  confirmed via official product page and secondary coverage only—treat as not load-bearing).
- **OneNote:** `https://support.microsoft.com/en-us/onenote/welcome-to-copilot-in-onenote`,
  `https://support.microsoft.com/en-us/onenote/take-notes-with-copilot-in-onenote`,
  `https://support.microsoft.com/en-us/onenote/moving-to-onenote-on-windows`,
  `https://techcommunity.microsoft.com/blog/microsoft365insiderblog/do-more-in-the-refreshed-onenote/4580408`.
- **Reflect:** `https://reflect.app/blog/reflect-open`,
  `https://reflect.app/blog/advancede-search-on-mobile`,
  `https://reflect.app/blog/reflect-update-massive-speed-bump`,
  `https://reflect.app/blog/reflect-update-in-line-voice-transcriber`,
  `https://reflect.academy/how-to-use-reflect`.
- **Ulysses:** `https://ulysses.app/release-notes`, `https://ulysses.app/releases`,
  `https://help.ulysses.app/split-view`, `https://ulysses.app/features/table`.
- **iA Writer:** `https://ia.net/writer/support/editor/focus-mode`,
  `https://ia.net/writer/support/help/version-history/windows`,
  `https://ia.net/writer/support/basics/shortcuts`,
  `https://ia.net/writer/support/help/version-history/apple`.
- **Joplin:** `https://joplinapp.org/news/20250114-release-3-2`,
  `https://joplinapp.org/news/20250922-release-3-4`,
  `https://joplinapp.org/news/page/2` (trash/history index), `https://joplinapp.org/help/about/changelog/desktop/`.
- **AppFlowy:** `https://appflowy.com/guide/v0-13-0-New-Features-and-Bug-Fixes`,
  `https://appflowy.com/blog/appflowy-updates-tab-management-database-row-comments-board-colors-and-more`,
  `https://appflowy.com/features`,
  `https://github.com/AppFlowy-IO/AppFlowy/releases/tag/0.13.0`.
- **SiYuan:** `https://github.com/siyuan-note/siyuan/releases/tag/v3.7.0`,
  `https://github.com/siyuan-note/siyuan/releases/tag/v3.8.3`,
  `https://github.com/siyuan-note/siyuan/releases/tag/v3.8.4`,
  `https://github.com/siyuan-note/siyuan/releases/tag/v3.8.7`,
  `https://github.com/siyuan-note/siyuan`.

**Validation limits:** Official pages can lag app releases, marketing pages omit edge cases, and
secondary coverage was used only where marked (Google Keep, iOS 26 Apple Notes natural-language
search). No competitor app was downloaded or exercised, so implementation nuances (e.g. exact
fuzzy algorithm, conflict handling, paid-tier gating) remain unverified; recommendations are
grounded in the local Muninn source and the confirmed public feature direction.

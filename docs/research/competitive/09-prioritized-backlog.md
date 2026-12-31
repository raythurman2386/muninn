# Prioritized backlog — fixes, QoL features, and next-level work

**Source:** deduplicated from reports [01](01-editor-markdown.md)–[08](08-competitor-landscape-positioning.md), synthesized in [00-MASTER-REPORT.md](00-MASTER-REPORT.md).  
**Date:** 2026-12-30 · **Muninn:** 0.22.1 · Research only; no code changes yet.

**Priority:** **P0** = must fix/ship now to protect data or reach baseline credibility · **P1** = high-impact table stakes / retention · **P2** = differentiation and polish  
**Effort (rough):** **S** ≤1 week · **M** 2–6 weeks · **L** >1 quarter / cross-cutting  
**Wave:** **0** next release (0–6 weeks) · **1** 30–90 days · **2** 90–180+ days  
**Evidence:** `[07]` etc. links to the full report where file:line evidence and acceptance criteria live.

---

## Wave 0 — Trust first, then daily-use blockers (next release, ~0–6 weeks)

### 0A. Correctness, data integrity, and security fixes (do before/with any feature)

| ID | Pri | Area | Item | Effort | Evidence |
|---|---|---|---|---|---|
| C-01 | P0 | Save/conflict/nav | Never drop a dirty/conflicted buffer on note switch, create/rename/move/delete, folder ops, import/drop, board rename. Add `flush_or_refuse()`; keep conflict until resolved; preserve parked dirty buffers. | M | [07 C-01](07-bugs-correctness-audit.md#c-01--unsaved-text-dropped-after-failed-flush-on-navigationmutation) |
| H-01 | P0 | Encryption | Record locked-note revision high-water mark after every sealed save and Keep mine, not only unlock/rename. Add save→rollback test. | S/M | [07 H-01](07-bugs-correctness-audit.md#h-01--rollback-high-water-mark-stale-after-saves) |
| H-02 | P0 | Store seam | Replace direct `std::fs` in conflict Save copy/Load theirs, missing-note recovery, template insertion, New Kanban, Convert-to-Kanban with `VaultStore`/`doc_sync`; fix `kanban_written` stale editor. | M | [07 H-02](07-bugs-correctness-audit.md#h-02--shared-flows-bypass-vaultstore-with-stdfs) |
| H-03 | P0 | Encryption/reload | Preserve/reinstall unlocked plaintext overlays across every reopen/refresh/rescan; clear stale sessions for missing notes. | M | [07 H-03](07-bugs-correctness-audit.md#h-03--unlocked-locked-note-overlay-lost-on-reloadrefreshrescan) |
| H-04 | P0 | Index/selection | Rebind `selected` by path/rel in `refresh_index_only` and all reopen paths. | S/M | [07 H-04](07-bugs-correctness-audit.md#h-04--refresh_index_only-leaves-stale-positional-selection) |
| M-01 | P1 | Atomic writes | Route conflict copy, recovery restore, template insertion through atomic store writes; add exclusive-create/claim for note/board/Kanban creation. | M | [07 M-01](07-bugs-correctness-audit.md#m-01--atomic-write-invariant-broken-on-copyrecoverytemplatecreate) |
| M-02 | P1 | Wikilinks | Ambiguous `/`-qualified wikilinks return missing (not first candidate); mirror in old-layout resolver. | S | [07 M-02](07-bugs-correctness-audit.md#m-02--ambiguous-suffix-wikilink-resolves-arbitrarily) |
| M-03 | P1 | Vault safety | Add `require_inside`/symlink containment to note create and move (and post-`create_dir_all`). | S | [07 M-03](07-bugs-correctness-audit.md#m-03--symlink-containment-gaps-in-note-createmove) |
| M-04 | P1 | Trash | Never prune the just-created trash slot; keep newest over-budget slot until next delete/Empty; add undo test. | S | [07 M-04](07-bugs-correctness-audit.md#m-04--trash-budget-can-delete-the-just-deleted-note-and-undo) |
| M-05 | P1 | Sync safety | Block Sync Now on dirty Board/Kanban; populate `protected`; pause board/kanban autosave while sync runs. | S/M | [07 M-05](07-bugs-correctness-audit.md#m-05--sync-does-not-guard-dirty-boardkanban-or-pause-their-autosave) |
| M-06 | P1 | Sync/lock | Refuse/defer lock action while sync batch is running. | S | [07 M-06](07-bugs-correctness-audit.md#m-06--lock-action-writes-during-a-running-sync-batch) |
| M-07 | P1 | Heading links | Unicode-aware lowercase comparison for heading fragments (`café`/`CAFÉ`); add tests. | S | [07 M-07](07-bugs-correctness-audit.md#m-07--non-ascii-heading-links-use-ascii-only-case-matching) |
| KM-1 | P0 | Wikilinks | Parse table-escaped alias `[[Note\|alias]]`; preserve escape style on rewrite/preview. | S | [02 §5–§7](02-knowledge-graph-linking.md#5-where-muninn-falls-short) |
| KM-2 | P0 | Heading links | Resolve nested heading paths `[[Note#H1#H2]]` against heading hierarchy, case-insensitive, outside fences; caret/scroll to deepest heading. | S | [02 §7](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features) |
| KM-4 | P0 | Board links | Retarget `muninn://note/...` board links on note rename/move via atomic board save; report failures; optionally show linked-from-boards rail. | M | [02 §7](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features) |
| KM-5 | P1 | Frontmatter links | Pin/document/test property-wikilink indexing and quote-preserving rewrite; contract consistency. | S | [02 §7](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features) |
| KM-20 | P1 | Links diagnostics | Surface ambiguous duplicate-title targets; suggest path-qualified fixes; missing-fragment suggestions in completion. | S/M | [02 §7](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features) |
| A11Y-1 | P0 | Accessibility | Fix inline delete/link-impact confirmation rows: real focusable roles, Enter/Space, focus ring, safe default, focus return. | S | [04 P0](04-ux-navigation-qol.md#p0--do-first) |
| A11Y-2 | P0 | Trash UX | Confirm Empty trash via modal with N files/size and Cancel default; surface Trash near Settings/Vaults. | S | [04 P0](04-ux-navigation-qol.md#p0--do-first) |
| UI-1 | P1 | Platform chords | Centralize platform-correct chord labels (`⌘` vs `Ctrl`) across sidebar, palette, Help, Settings, README. | S | [04 §7](04-ux-navigation-qol.md#7-recommended-fixes--qol-features) |
| DOC-1 | P1 | Docs drift | Fix stale claims: Rune rev, Windows sync rename, i18n `set_locale`, atomic creation, settings contract keys, watcher wording, web Tailscale decision, per-note-encryption slice prose, trash promise. | S | [07 §7](07-bugs-correctness-audit.md#7-doccode-inconsistencies-and-stale-claims) |

**Regression test gate for 0A:** tests listed in [07 §9](07-bugs-correctness-audit.md#9-verification-plan) (`conflict`, `lock_session`, `lock_rename`, `recovery_watch`, `kanban_sync`, `kanban_open`, core/saf conformance, sync conflict kinds, Unicode headings).

### 0B. Recovery, backup, and data-safety UX

| ID | Pri | Area | Item | Effort | Evidence |
|---|---|---|---|---|---|
| R1 | P0 | Trash | Real Trash page: list timestamp/path/size, preview title, Restore/Restore all/Empty, per-item restore without overwrite; keep immediate Undo toast; folder delete flow moves notes to trash or explains refusal. | M | [03 R1](03-sync-security-platforms.md#7-recommended-fixes-and-qol-features), [04 §7](04-ux-navigation-qol.md#7-recommended-fixes--qol-features) |
| R2 | P0 | Sync recovery | Apply remote sync deletes by moving local file to Trash/history instead of `remove_file`; test delete→restore→sync convergence. | M | [03 R2](03-sync-security-platforms.md#7-recommended-fixes-and-qol-features) |
| R3 | P0 | Version history | Persistent local history/snapshots for every save/overwrite/delete/import/sync apply: browse, diff, restore; retention budget; locked notes store envelopes only. Decide state-dir vs hidden vault folder first. | L | [03 R3](03-sync-security-platforms.md#7-recommended-fixes-and-qol-features) |
| R4 | P0 | Locked conflicts | Locked conflict-copy recovery action: prompt password, verify original `note=` id, re-seal under copy's new id (`seal_as`), update high-water mark; explain `WrongNote`. | M | [03 R4](03-sync-security-platforms.md#7-recommended-fixes-and-qol-features) |
| R6 | P0 | Export/import safety | Exclude `.muninn-trash` from default archive; optional include-trash with warning; pre-import diff/confirm and automatic pre-import snapshot; conflict copies instead of overwrite. | M | [03 R6](03-sync-security-platforms.md#7-recommended-fixes-and-qol-features) |
| R7 | P0 | Desktop backup | Wire `muninn-transfer` vault zip Export/Import into desktop UI with dirty guard; optional backup-age reminder/snapshot. | M | [03 R7](03-sync-security-platforms.md#7-recommended-fixes-and-qol-features), [06 S2](06-extensibility-ecosystem.md#s--small-days-low-risk) |
| S1 | P0 | Web backup copy | Fix "Export in Settings" false copy in docs/web/UI; either add Export button in Settings › Vaults or correct copy to palette location; update all locales. | S | [06 S1](06-extensibility-ecosystem.md#s--small-days-low-risk) |
| E9a | P0 | Templates atomic | Create note with template in one `VaultStore` atomic write (`create_note_with_body_in`); make templates work on SAF/OPFS. | S | [01 E9a](01-editor-markdown.md#p1), [07 H-02](07-bugs-correctness-audit.md#h-02--shared-flows-bypass-vaultstore-with-stdfs) |
| R13 | P1 | Sync health | Show last successful sync (time/head), conflict-copy count, exclusions/limits; offer re-attach after vault folder move. | S | [03 R13](03-sync-security-platforms.md#7-recommended-fixes-and-qol-features) |

### 0C. Export/print, daily-use loop, and table-stakes basics

| ID | Pri | Area | Item | Effort | Evidence |
|---|---|---|---|---|---|
| E1a | P0 | Export | Per-note Export Markdown and self-contained offline HTML (styles, images, math/Mermaid assets local; locked notes obey lock). Add palette actions. | S/M | [01 E1](01-editor-markdown.md#p0), [06 L2](06-extensibility-ecosystem.md#l--large-quarter-only-with-explicit-scope) |
| E1b | P0 | Print/PDF | Per-note Print/PDF via local/system print or browser-engine path; no cloud converter. Add docs/acceptance for table/math/Mermaid/images. | M/L | [01 E1](01-editor-markdown.md#p0) |
| S4 | P1 | Export/share | "Copy note as Markdown" / "Copy selection as Markdown" palette/menu actions; locked notes never leak plaintext. | S | [06 S4](06-extensibility-ecosystem.md#s--small-days-low-risk) |
| E9b | P0 | Templates | File-based template system: templates folder in vault, variables `{{title}}`, `{{date}}`, `{{time}}`, `{{cursor}}`, picker, per-folder default; fallback to existing `note_template`. | M | [01 E9b](01-editor-markdown.md#p1), [02 KM-17](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features), [06 M1](06-extensibility-ecosystem.md#m--medium-weeks) |
| KM-17 | P0 | Daily notes | Daily note command ("Open today"), configurable folder/name/date format (English/ASCII filenames), template; idempotent create. | M | [02 KM-17](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features), [04 §7](04-ux-navigation-qol.md#7-recommended-fixes--qol-features), [06 M8](06-extensibility-ecosystem.md#m--medium-weeks) |
| CAP-1 | P0 | Quick capture | In-app capture destination (append to today's daily note or Inbox) reachable from desktop shortcut/palette; Android `ACTION_SEND` share target; PWA share target design; URI/file open. | M/L | [04 §7](04-ux-navigation-qol.md#7-recommended-fixes--qol-features), [06 M2/M5/M8](06-extensibility-ecosystem.md#m--medium-weeks) |
| E3 | P0 | Find Read | Fix Read-mode Find: hide/disable in Read, switch to Write, or map source offsets to rendered blocks; never show a dead Find bar. | S | [01 E3](01-editor-markdown.md#p0) |
| E2 | P0 | Markdown fidelity | Raw HTML fallback in Read: show source/placeholder instead of silently dropping `<details>`, `<mark>`, `<br>`, `<img>` payloads (never alter bytes). | S/M | [01 E2](01-editor-markdown.md#p0) |
| E5 | P1 | Paste | Paste fidelity: HTML tables→GFM, images, task checkboxes, code language, inline code, fix nested-list paragraph break. | M | [01 E5](01-editor-markdown.md#p1) |
| E6 | P1 | Images | Image drop/paste inserts `![[file]]` at caret and copies atomically; clipboard image support if Rune exposes bytes; remote images show visible placeholder. | S/M | [01 E6](01-editor-markdown.md#p1) |
| E7 | P1 | Editing QoL | Formatting shortcuts (bold/italic/link/heading/quote/code), Shift+Tab outdent, task-list and quote continuation, auto-pairing. | S/M | [01 E7](01-editor-markdown.md#p1) |
| E8 | P1 | Outline | Document outline/TOC from headings; click scroll/caret; active heading highlight; debounce/memoize. | M | [01 E8](01-editor-markdown.md#p1) |
| E4 | P1 | Find/Replace | Replace one/all with undo, match-case/whole-word, wrap indicator, persistent query; Unicode-safe. | M | [01 E4](01-editor-markdown.md#p1) |
| E11 | P1 | Attachments | Dedupe inline images from attachment strip; remote-image placeholder with alt/url. | S | [01 E11](01-editor-markdown.md#p1) |
| E14 | P2→easy | Word count | Count body prose after frontmatter, exclude fence markers/URLs; add reading time; unit tests. | S | [01 E14](01-editor-markdown.md#p1) |
| U1 | P1 | Search/snippets | Search snippets in sidebar/palette with folder + highlighted match; rank exact/prefix title > title contains > heading/alias > body; case/diacritic-insensitive. | S/M | [02 KM-7](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features), [04 §7](04-ux-navigation-qol.md#7-recommended-fixes--qol-features) |
| U2 | P1 | Quick switcher | Unified quick switcher/launcher: persistent recents, fuzzy/diacritic matching, `>` commands, `#` tags, `in:` folder; resolve `⌘K`/`⌘P`/`⌘⇧P` overlap; keep touch palette chip. | M | [04 §7](04-ux-navigation-qol.md#7-recommended-fixes--qol-features) |
| U3 | P1 | Favorites/recents | Pins/favorites + persistent per-vault recents (~20, pruned); stored in settings not note files; pinned sidebar section; 48dp touch. | M | [04 §7](04-ux-navigation-qol.md#7-recommended-fixes--qol-features) |
| U4 | P1 | Palette | Palette completeness + sections: New folder, Rename, Move, Duplicate, Delete, Copy wikilink, Toggle sidebar, Theme/Density, Settings-tab deep links, Open Help, Export/Import, Daily note; context hiding; keyboard tests. | S/M | [04 §7](04-ux-navigation-qol.md#7-recommended-fixes--qol-features) |
| U5 | P1 | Onboarding | First-run checklist for any empty vault (new/existing), tutorial/import action, What's New card, empty sidebar CTA. | S/M | [04 §7](04-ux-navigation-qol.md#7-recommended-fixes--qol-features) |
| U6 | P1 | Settings IA | Remember last Settings tab for session; context-aware opens; settings search; phone reachability for Updates/Startup; Trash/diagnostics links. | S/M | [04 §7](04-ux-navigation-qol.md#7-recommended-fixes--qol-features) |

### 0D. Platform truth and mobile gates

| ID | Pri | Area | Item | Effort | Evidence |
|---|---|---|---|---|---|
| P1 | P0 | Android | Fix Rune Android surface reconfigure on rotation (#514); bump pin; device gate for portrait↔landscape edit, caret, board camera, Kanban scroll; no blank frame. | M (upstream) | [05 P1](05-platform-parity-quality.md#71-platform-parity) |
| P2 | P0 | Android | Device test script + recorded gates: TalkBack core flows, 200% text, gesture nav, IME field sweep, force-stop/resume, airplane mode, 16 KB page-size emulator/device. | M | [05 §7–§8](05-platform-parity-quality.md#7-recommended-fixes-and-qol-features), [04 P0](04-ux-navigation-qol.md#p0--do-first) |
| P3 | P0 | iOS/PWA | Publish explicit iOS stance; harden PWA: Safari `createWritable` fallback or clear read-only mode, tested browser matrix, offline/eviction copy. | M | [05 P3](05-platform-parity-quality.md#71-platform-parity) |
| P6 | P1 | Windows | Decide Windows update story: Keep Store-only or signed zip self-update; Settings copy must match truth; no misleading Update button. | S | [05 P6](05-platform-parity-quality.md#71-platform-parity) |
| P8 | P1 | Web/Tailscale | Record Tailscale decision (desktop door vs relay) in docs/web and Sync tab; no implied browser support. | S | [05 P8](05-platform-parity-quality.md#71-platform-parity) |
| P7 | P1 | SAF | Surface SAF folder-vault capabilities honestly (no atomic replace/live watcher/sync); explicit Refresh; recovery copy visible; consider ContentObserver. | M | [05 P7](05-platform-parity-quality.md#71-platform-parity) |

---

## Wave 1 — Workspace completeness, PKM depth, ecosystem basics (30–90 days)

### 1A. Navigation, editing, and structured data

| ID | Pri | Area | Item | Effort | Evidence |
|---|---|---|---|---|---|
| NAV-1 | P1 | Tabs/panes | Tabs or at least secondary split pane/session restore; design around one dirty-buffer/conflict model; recently closed; per-pane note/scroll; validate Rune window/layout limits. | L | [04 §7](04-ux-navigation-qol.md#7-recommended-fixes--qol-features), [05 §7.6](05-platform-parity-quality.md#76-qol-and-differentiation-features) |
| E10 / KM-16 | P1 | Properties | Typed editable Properties via byte-preserving flat-YAML line splice (add/edit/remove key, preserve unknown YAML/comments/order/quoting; CRLF/BOM; conflict guard). Contract change + docs/tests. | M/L | [01 E10](01-editor-markdown.md#p1), [02 KM-16](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features) |
| KM-19 | P1 | Views/queries | Deterministic read-only Bases-like property views/query blocks (`table`/list/card/count) over frontmatter/tags/links/orphans/tasks; shared grammar with search; no side DB/plugin runtime. | L | [02 KM-19](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features), [08 §8.2](08-competitor-landscape-positioning.md#82-should-have-retentiondepth) |
| U7 | P1 | Search v2 | Search grammar: phrases, `-term`, `tag:`, `path:`, `file:`, `in:body\|title`, `has:link`, `is:orphan`, `prop:key`; hint popover; shared sidebar/palette. | M | [02 KM-6](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features) |
| U8 | P1 | Search cache | In-memory tokenized search/mention cache keyed by `Vault::revision`; p95 <~16 ms at 2k notes; no disk DB. | M | [02 KM-8](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features) |
| U9 | P1 | Saved searches | Named saved searches (settings or vault Markdown); corrupt entries ignored; keyboard accessible. | S/M | [02 KM-9](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features) |
| KM-10 | P1 | Completion | Complete `#heading` and `^block` in wikilinks; "Create note …" row; prefer linked/backlinked notes; code-fence safe. | S/M | [02 KM-10](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features) |
| E12 | P1 | Spellcheck | Verify Rune spellcheck on desktop; add Settings toggle/language/custom dictionary or local Hunspell overlay; no conflict with native menu. | S/M | [01 E12](01-editor-markdown.md#p1) |
| E13 | P1 | Typography | Editor/Read typography controls: font size, measure/line width, line height, serif/sans/mono; focus dim/typewriter settings; persist; honor system scale. | S/M | [01 E13](01-editor-markdown.md#p1), [04 §7](04-ux-navigation-qol.md#7-recommended-fixes--qol-features) |
| E15 / KM-18 | P1 | Transclusion | Read-only `![[Note]]`, `![[Note#Heading]]`, `![[Note#^block]]` embeds with depth cap/cycle guard/lock refusal/relative attachments; source untouched. | M/L | [01 E15](01-editor-markdown.md#p1), [02 KM-18](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features) |
| E16 | P2→1 | Tables | Insert-table skeleton/grid, Tab cell nav, alignment; pair with HTML table paste. | M | [01 E16](01-editor-markdown.md#p2) |
| E17 | P1 | Callouts | `> [!note]` callout pre-pass or upstream Rune styled blockquote; skip code; tolerate spacing/case; fold markers if feasible. | M | [01 E17](01-editor-markdown.md#p2) |
| E18 | P1 | Rune compat | Upstream Rune PRs/issues: footnotes, `==mark==`, sup/sub with renderer styles, raw HTML fallback, syntax highlighting, Mermaid types, image width/alt, print API. | M/L | [01 E18](01-editor-markdown.md#p2) |
| E19 | P2 | Split/live preview | Side-by-side Write+Read or active-paragraph live preview on wide windows; validate perf. | L | [01 E19](01-editor-markdown.md#p2) |
| E20 | P2 | PDF viewer | PDF embed placeholder/page links first; decide renderer/annotations later with bundle/privacy tradeoffs. | L | [01 E20](01-editor-markdown.md#p2) |
| MOBILE-1 | P1 | Mobile Write | Touch Write accessory bar: Undo/Redo, bold, italic, heading, list, `[[` link, Done; 48dp, IME-safe, 200% text. | M | [04 §7](04-ux-navigation-qol.md#7-recommended-fixes--qol-features) |

### 1B. PKM depth, graph, tags, and hygiene

| ID | Pri | Area | Item | Effort | Evidence |
|---|---|---|---|---|---|
| KM-3 | P1 | Lint/CLI | Built-in link/hygiene cache (missing links/fragments, duplicates, orphans, unused attachments); additive `--lint [--json]` and dashboard tabs; keep `--check`/`--list-links` contract unchanged. | M | [02 KM-3](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features), [06 S3](06-extensibility-ecosystem.md#s--small-days-low-risk) |
| KM-11 | P1 | Unlinked mentions | Scan readable notes for title/stem mentions outside code/existing links/frontmatter; context rows + Link/Ignore actions; locked/Unicode aware. | M | [02 KM-11](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features) |
| KM-12 | P1 | Graph filters | Tag/folder/orphan/hide-tags filters, local depth 1–3, color groups; deterministic layout for visible subset; persist prefs. | M | [02 KM-12](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features) |
| KM-13 | P1 | Graph search | Ranked note+tag match list navigable Up/Down/Enter with match count; keyboard/phone fit. | S | [02 KM-13](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features) |
| KM-14 | P1 | Hygiene panel | Tabs: Orphans, Duplicates (rename/merge canonical→rewrite+trash), Unused attachments (reveal/trash), Broken fragments, Unlinked mentions; atomic/trash/confirm. | M | [02 KM-14](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features) |
| KM-15 | P1 | Tags | Tag pane/tree with hierarchy/counts, multi-tag include/exclude filters, rename/merge with rewrite preview, colors; preserve unsupported YAML. | M | [02 KM-15](02-knowledge-graph-linking.md#7-recommended-fixes--qol-features) |

### 1C. Sync, security, and backup trust

| ID | Pri | Area | Item | Effort | Evidence |
|---|---|---|---|---|---|
| R5 | P1 | Sync conflict | Per-file conflict picker (Keep local/Use remote/Keep both) before apply; persist decisions; cleanup resolved copies; locked-note path uses R4; cloud conflict center. | M | [03 R5](03-sync-security-platforms.md#7-recommended-fixes-and-qol-features) |
| R8 | P1 | Sync automation | Opt-in scheduled/on-launch/on-quit sync (default off, visible state, obeys dirty buffers/leases/concurrency); manual-only remains default. | M | [03 R8](03-sync-security-platforms.md#7-recommended-fixes-and-qol-features), [05 §7.6](05-platform-parity-quality.md#76-qol-and-differentiation-features) |
| R9 | P1 | Web creds | Memory-only token/PAT session option; shorter persisted lifetime; warning; clear on sign-out; zeroization tests. | S/M | [03 R9](03-sync-security-platforms.md#7-recommended-fixes-and-qol-features) |
| R10 | P1 | Lock ergonomics | Lock all notes, immediate lock, optional lock on screen-lock/background/idle, password strength meter, change-password flow (fresh salt/nonce); biometric Android unlock via Keystore wrap. | M | [03 R10](03-sync-security-platforms.md#7-recommended-fixes-and-qol-features), [05 §7.6](05-platform-parity-quality.md#76-qol-and-differentiation-features) |
| R14 | P1 | Verification gates | Recorded real-account/keychain/GitHub App/Google/Drive appdata/Tailscale/OAuth smoke runs before release; update "unverified" docs. | M | [03 R14](03-sync-security-platforms.md#7-recommended-fixes-and-qol-features) |
| R15 | P1 | Read-only sharing | Export note/vault to Markdown/HTML/PDF zip with explicit share wording; no hidden trash/state; no account/network. | S/M | [03 R15](03-sync-security-platforms.md#7-recommended-fixes-and-qol-features) |
| AND-GH | P2 | Android sync | Evaluate GitHub provider on Android; keep Drive-only if scope too large; clarify folder-vault sync limits. | M/L | [03 §8](03-sync-security-platforms.md#8-suggested-roadmap-slices), [05 §7.6](05-platform-parity-quality.md#76-qol-and-differentiation-features) |

### 1D. Ecosystem, automation, capture, themes

| ID | Pri | Area | Item | Effort | Evidence |
|---|---|---|---|---|---|
| S2 | P0→1 | Desktop export | (Also Wave 0) Desktop vault zip export/import via shared codec; palette + Settings entry; guarded import. | M | [06 S2](06-extensibility-ecosystem.md#s--small-days-low-risk) |
| S3 | P1 | CLI/JSON | `--check`/`--list-links` JSON schema v1; complete heading/block fragment checks; exit codes unchanged; docs. | S | [06 S3](06-extensibility-ecosystem.md#s--small-days-low-risk) |
| CLI-1 | P1 | Headless workflows | Add `--search <vault> <query> [--json]`, `--convert <file> [--out]` (local only), `--new-note <vault> <rel>` (template/atomic writer), `--export-zip`; no writes outside specified dirs. | M | [06 M3](06-extensibility-ecosystem.md#m--medium-weeks) |
| M7 | P1 | Local MCP | Opt-in local **stdio MCP / agent bridge** wrapping CLI/core: search/read/list/lint; guarded create/append respecting templates, atomic writes, conflict guards; locked notes never exposed, no socket, no auto-start; read-only first. | M | [06 M7](06-extensibility-ecosystem.md#m--medium-weeks), [08 §8.2](08-competitor-landscape-positioning.md#82-should-have-retentiondepth) |
| M2 | P1 | Deep links/OS | Positional `.md`/`.excalidraw` open + `--open <vault> <rel#heading>`; single-instance forwarding; `.desktop` `%F`/MIME; optional validated `muninn://` URI. | M | [06 M2](06-extensibility-ecosystem.md#m--medium-weeks) |
| M4 | P1 | Themes/config | User TOML palette/theme files validated through contrast pipeline; settings import/export without secrets. | M | [06 M4](06-extensibility-ecosystem.md#m--medium-weeks) |
| M5 | P1 | Android share | Android `ACTION_SEND` text/markdown/image → note/attachment in selected vault/inbox; unique names, atomic, dirty flush first. | M | [06 M5](06-extensibility-ecosystem.md#m--medium-weeks) |
| M6 | P1 | Obsidian compat | `.excalidraw.md` read/write decision; flat frontmatter edit; embed placeholder; document unsupported constructs; round-trip fixtures. | M | [06 M6](06-extensibility-ecosystem.md#m--medium-weeks) |
| IMP-1 | P1 | Importers | Switcher importers: Obsidian vault (frontmatter/Bases-aware), Notion zip, Logseq OG, Reflect Open, ENEX/Apple Notes, Joplin; local only. | M | [08 §8.2](08-competitor-landscape-positioning.md#82-should-have-retentiondepth), [06 L4](06-extensibility-ecosystem.md#l--large-quarter-only-with-explicit-scope) |
| CLIP-1 | P2 | Web clipper | Local-first clipper: bookmarklet/extension/clipboard-to-Markdown or opt-in loopback endpoint (auth/CSRF/size limits); reuse paste converter; no cloud. | L | [06 L3](06-extensibility-ecosystem.md#l--large-quarter-only-with-explicit-scope) |
| THEME-1 | P1 | Themes | Official theme pack/CSS snippets support (declarative, safe) — cheap customization expected by switchers. | M | [08 §8.2](08-competitor-landscape-positioning.md#82-should-have-retentiondepth) |

### 1E. Platform, accessibility, i18n, performance, release quality

| ID | Pri | Area | Item | Effort | Evidence |
|---|---|---|---|---|---|
| P4 | P1 | Window geometry | Persist window size/position/maximized once Rune exposes live getters; clamp to visible monitors. | M (upstream+app) | [05 P4](05-platform-parity-quality.md#71-platform-parity) |
| P5 | P1 | macOS autostart | "Start at login" via SMAppService/login item or launch agent; explicit reason when unavailable. | S/M | [05 P5](05-platform-parity-quality.md#71-platform-parity) |
| F1 | P1 | Perf harness | CI/scheduled perf harness: cold/warm start, first frame for 100/1k/10k notes, graph frame time at 2k, RSS, web bytes; regression budget. | M | [05 F1](05-platform-parity-quality.md#72-performance-and-scalability) |
| F2 | P1 | Graph perf | Faster 2k+ graph settle (earlier dormancy, progressive/lazy layout, respect reduce motion/low power); deterministic snapshots. | M | [05 F2](05-platform-parity-quality.md#72-performance-and-scalability) |
| F3 | P1 | Watcher | Adaptive watcher interval by vault size/focus; pause hidden/minimized; cache image list; consider notify on desktop; p95 UI tick budget. | M | [05 F3](05-platform-parity-quality.md#72-performance-and-scalability), [07 L-04](07-bugs-correctness-audit.md#3-issue-register) |
| F4 | P1 | Web bundle | Web bundle budget enforced; wasm-opt/lazy worker/font subsetting; throttled mobile first paint. | M | [05 F4](05-platform-parity-quality.md#72-performance-and-scalability) |
| F5 | P1 | Android perf | Macrobenchmark/FrameTimeline on low-end device; record p50/p95; address jank. | S/M | [05 F5](05-platform-parity-quality.md#72-performance-and-scalability) |
| F6 | P1 | Memory | Memory profile 10k vault + 10MB board + OCR; cap/evict caches; 30-min soak. | S/M | [05 F6](05-platform-parity-quality.md#72-performance-and-scalability) |
| A1 | P1 | Spoken a11y | Spoken Orca/VoiceOver/Narrator/TalkBack passes; close walkthrough checklist items; file/fix issues. | M | [05 A1](05-platform-parity-quality.md#73-accessibility), [04 §7](04-ux-navigation-qol.md#7-recommended-fixes--qol-features) |
| A2 | P2 | Upstream a11y | Rune per-link accessible name for bare URLs; Board per-shape a11y where Rune allows; focus/contrast audits. | M | [05 A2–A6](05-platform-parity-quality.md#73-accessibility) |
| I1 | P1 | RTL | Wire `El::dir(Rtl)`/logical alignment at layout root; mirror chrome only; keep code/files/canvases unmirrored; snapshot suite. | M/L | [05 I1](05-platform-parity-quality.md#74-i18n) |
| I2 | P2 | RTL pack | First RTL locale pack after I1; overflow harness/AT check. | M | [05 I2](05-platform-parity-quality.md#74-i18n) |
| I3 | P1 | Locale detection | Verify System language on Dock macOS/Windows; show detected language hint; fix fallback. | S | [05 I3](05-platform-parity-quality.md#74-i18n) |
| I5 | P2 | CJK packs | zh-Hans/ja/ko packs with font fallback and phone-width overflow/IME checks. | M/L | [05 I5](05-platform-parity-quality.md#74-i18n) |
| REL-1 | P1 | Release gates | Make secret canary + Android/web/release checks required; complete Windows clean-VM matrix; local diagnostics export bundle; release device matrix. | M | [05 §7.5](05-platform-parity-quality.md#75-release-and-distribution) |
| SIGN-1 | P1 | Signing | Decision + budget for macOS Developer ID/notarization and Windows direct signing (or explicit Store-only policy). | M | [05 R2](05-platform-parity-quality.md#75-release-and-distribution) |

---

## Wave 2 — Depth, privacy innovation, platform maturity (90–180 days+)

| ID | Pri | Area | Item | Effort | Evidence |
|---|---|---|---|---|---|
| R11 | P2 | Crypto v3 | Optional recovery key/key wrapping (two-level data key), Argon2 parameter profiles/NFC normalization, v3 envelope with v2 reader; off-by-default recovery key shown once. | L | [03 R11](03-sync-security-platforms.md#7-recommended-fixes-and-qol-features) |
| R12 | P2 | Encrypted archive/sync | Passphrase-encrypted export archive; evaluate optional vault-wide encrypted sync/blob mode + key management/conflict design (decision gate, security review). | L | [03 R12](03-sync-security-platforms.md#7-recommended-fixes-and-qol-features) |
| LOCK-EXT | P2 | Lock scope | Extend per-note lock to attachments/boards (or document clearly); optional encrypted titles (breaks wikilinks, likely out of scope). | L | [03 §5.2](03-sync-security-platforms.md#52-security-and-privacy-risks) |
| AI-1 | P2 | Local AI | Opt-in local semantic search (on-device embeddings) and optional local model/BYOK assistant; off by default, no telemetry, private/locked excluded; explicit model download; no cloud fallback. | L | [08 §8.3](08-competitor-landscape-positioning.md#83-wow-later-only-with-clear-pull), [05 §7.6](05-platform-parity-quality.md#76-qol-and-differentiation-features) |
| MCP-WRITE | P2 | Agent writes | MCP write tools behind per-tool consent/audit log; no auto-start; tests and security doc. | M/L | [06 M7](06-extensibility-ecosystem.md#m--medium-weeks), [08 §9](08-competitor-landscape-positioning.md#9-three-horizon-roadmap) |
| PUB-1 | P2 | Static publish | Build static HTML site subset locally (no hosted service/account); export/share pipeline reuse. | M/L | [08 §8.2–§8.3](08-competitor-landscape-positioning.md#82-should-have-retentiondepth) |
| SHARE-1 | P2 | Sharing | Selective encrypted sharing/export with documented threat model if demand; no multi-user CRDT now. | L | [03 §9](03-sync-security-platforms.md#9-risks-tradeoffs-and-open-questions), [08 §8.3](08-competitor-landscape-positioning.md#83-wow-later-only-with-clear-pull) |
| EXT-1 | P2 | Extensibility | Declarative workspace commands/JSON/TOML local hooks (opt-in, trust prompt, no embedded runtime) vs explicit "no plugins" stance; ADR + security doc. | L | [06 L1](06-extensibility-ecosystem.md#l--large-quarter-only-with-explicit-scope) |
| IOS-1 | P2 | iOS | After two green Android releases, evaluate native Rune iOS host vs formal PWA-only + hardened Safari path. | L | [05 §8](05-platform-parity-quality.md#8-suggested-roadmap-slices) |
| BOARD-1 | P2 | Boards | Images/frames/basic Excalidraw parity, templates; keep compatibility/preservation; not a Miro clone. | M/L | [08 §8.2](08-competitor-landscape-positioning.md#82-should-have-retentiondepth), [01 E18](01-editor-markdown.md#p2) |
| VOICE-1 | P2 | Voice capture | Optional local-only voice memo + on-device transcription; no cloud default. | L | [05 §7.6](05-platform-parity-quality.md#76-qol-and-differentiation-features) |
| KEY-1 | P2 | Keybindings | Table-driven customizable shortcuts with conflict warnings; per-vault workspace state; activity/notification log. | L | [04 §7](04-ux-navigation-qol.md#7-recommended-fixes--qol-features) |
| SEC-1 | P2 | Code health | Split `state.rs`/`view.rs` around session/reopen hooks; enforce `VaultStore` seam and a `std::fs` boundary lint; expand conformance tests. | L | [07 §6](07-bugs-correctness-audit.md#6-technical-debt--maintainability-risks) |
| R15-PLUS | P2 | Switcher/onboarding | Promise-led README/Store/site/onboarding refresh ("Your notes are a folder. Not a platform."), switcher import demos, 2026 positioning. | S/M | [08 §7.3](08-competitor-landscape-positioning.md#73-messaging) |

---

## Explicit non-goals / do-not-build now

- Cloud account, Muninn-hosted note service, required sync, or cloud AI dependency.
- General Notion-style relational database/formula engine (lightweight property views only).
- Real-time multiplayer/CRDT/comments/permissions in the next four quarters.
- Early plugin marketplace/arbitrary-code runtime (prefer templates/themes/CLI/MCP).
- Outliner/block-ref rewrite or spaced-repetition/flashcards.
- Native iOS before two green Android-parity releases.
- Full PDF annotation/study suite, email client, spreadsheet, or Typst/typesetting engine.
- Chasing Apple Notes/Google Keep default-capture ubiquity or enterprise team wikis.

---

## Suggested success metrics

| Area | Metric / gate |
|---|---|
| Data safety | Zero data-loss regressions; all report-07 regression tests green; trash/version restore tests; rollback test for locked saves |
| Daily use | Time-to-first-note <2 min; daily-note/template adoption week 1; notes opened via search/links; week-4 retention for vaults >10 notes |
| Export/recovery | Export usage; backup age/last backup; restore success; sync conflict resolution rate |
| Sync | Multi-device sync adoption; median sync success/time; conflicts resolved; real-account verification checklist green |
| Mobile | Android crash/ANR-free sessions; rotation/TalkBack/200%/force-stop device gates pass; rating trend |
| Performance | Cold/warm start & frame budgets at 1k/10k notes; graph 2k settle; p95 search <16 ms; web bundle budget |
| Quality | Spoken a11y findings closed; RTL/CJK coverage; docs drift zero for contracts; reduced-motion coverage |
| Ecosystem | CLI/MCP/export usage; community themes/importers; support burden per user |

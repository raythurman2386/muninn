# Implementation status

Last updated: 2026-12-30  
Baseline: `0.22.1`, branch `main` (implementation prepared on `feat/competitive-hardening`). The research baseline is in [00-MASTER-REPORT.md](00-MASTER-REPORT.md) and the companion reports.

## Build safety policy

- Rust builds and tests run through one serialized cargo lane on a shared target directory so parallel work cannot race the lockfile or exhaust disk.
- Verification uses ripwire for orientation, impact/uses, edit-check and quality-delta, plus CodeRabbit for review.

## Completed and verified

### Round 1 — correctness, recovery safety, trust fixes

- C-01 dirty-buffer drop on navigation/mutation: `flush_or_refuse`, parked drafts, conflict retained.
- H-01 locked rollback high-water mark after save/Keep mine.
- H-02 state.rs direct fs paths routed through `VaultStore`/atomic writes; symlink containment on recovery restore.
- H-03 unlocked overlays survive reload/rescan; sessions retained/pruned.
- H-04 selection/conflict rebinding by rel/path after refresh/rescan.
- M-01 `VaultStore::create_new` + FsStore/MemoryStore exclusive create; note/board/Kanban create-safe loops.
- M-02 ambiguous path suffix resolves missing; M-03 note create/move containment; M-04 trash prune protects newest/undo slot.
- M-05/M-06 sync guards: dirty Board/Kanban refuse desktop/web/Android Sync Now, protected paths, autosave/conflict/lock writes paused while Running.
- M-07 Unicode heading case fold; KM-1 escaped aliases; KM-2 nested heading paths; KM-5 frontmatter property-link rewrite tests.
- Inline confirmations accessible/keyboard; Empty-trash confirmation; platform chord labels; web export copy + Settings vault backup card.
- Verification: workspace tests pass; fixed trash test hook, board/kanban clean-save sync semantics, phone chord clipping.

### Round 2 — CLI/transfer/store/sync safety

- CLI `--json` for `--check`/`--list-links`, deterministic schema, heading/block fragment lint (broken fragments exit 1), text/exit contracts preserved.
- Archive export excludes `.muninn-trash` by default with explicit opt-in; import preview/changed-paths helper + tests.
- Search v2 core backend: operators, phrases/negation, snippets/ranges, diacritic folding, quick-open fuzzy, locked-aware; ripwire refactored to clear complexity/tangle/verbosity gates.
- Exclusive `create_new` overrides for OPFS/SAF/WorkerVaultStore; conformance tests; store-backed conflict copies/discard/metadata; import/board watcher store seams.
- Sync remote deletes now move local files into `.muninn-trash/<timestamp>/<rel>` with collision suffix/convergence tests.
- Verified with workspace tests and wasm-check.

### Round 3 — daily-use UI + core export/trash helpers + seams

- Daily notes (`Daily/YYYY-MM-DD.md`, configurable folders, atomic store creation, template fallback).
- File templates folder (`Templates/`), `{{title}}/{{date}}/{{time}}/{{cursor}}`, modal picker, generic note atomic creation.
- Favorites/pins + persistent per-vault recents (settings, pruning, sidebar pinned section, palette ordering).
- Search v2 UI wiring: sidebar/palette snippets, quick-open, locked rules, OCR grouping preserved.
- Accurate word count (frontmatter/fences/URLs excluded) + reading time; Read-mode Find switches to Write; palette completeness; context menus.
- Core HTML export renderer (single-file HTML with inline CSS and no scripts or external stylesheets; attachment embeds use vault-root-relative paths, so the exported HTML must stay at the vault root for those images to resolve — ordinary Markdown image paths are not rewritten and may not resolve, remote HTTP/HTTPS images can trigger requests when opened, and bundling attachments is follow-up work; safe escaping/URLs/frontmatter/tables/code/callouts), trash list/restore APIs.
- Worker/import/board metadata remaining store seams; Android archive docs; CHANGELOG Unreleased.
- Verified with full workspace tests (after test fixture/HTML assertion fixes).

### Round 4 — export/trash UI + frontmatter/lock helpers + Markdown fidelity

- Per-note Export Markdown/HTML palette actions via Rune save dialog; locked-closed refusal; unlocked locked note plaintext overlay export; tests.
- Trash browser modal (`Layer::Trash`): cached list, restore/restore-all, confirmed Empty trash, Help/palette entry, keyboard/AT/phone layout; restored locked envelopes verbatim.
- Byte-preserving frontmatter `set_property`/`remove_property` (flat scalar/list rules, quoting, CRLF/BOM/comments/unknown preservation, typed refusal of nested/duplicate/block shapes).
- `note_lock::rebind_envelope` for locked conflict-copy rebinding (session/seal_as, fresh nonce, revision, tests).
- Read raw-HTML fallback (HTML blocks/inline visible as safe code fallbacks); rich paste tables/images/tasks/code language/nested list/caption fixes.
- Verified with full workspace tests (after Trash modal height fix + test corrections).

### Round 5 — properties editor, outline, editing QoL, CLI workflows, history core

- Editable Properties modal (`Layer::PropertiesEdit`): flat edit/add/remove/rename through byte-preserving splices, dirty-buffer save, conflict/sync/locked refusals, unsupported YAML read-only; compatibility contract updated.
- Collapsible Outline/TOC in Read rail/touch sheet with jump; task/blockquote continuation + Shift+Tab outdent.
- CLI `--search`, `--new-note`, `--export-zip` (deterministic JSON/text, safe paths, atomic output); desktop vault Export/Import hooks via Rune file dialogs with worker poll loop.
- `HistoryStore` core over `StateHome` (hex-safe keys, per-note versions, limits/prune, locked envelope opaque) with tests.
- Verified full workspace tests + clippy fixes.

### Round 6 — history UI, transclusion/callouts

- UI history integration: native `StateHome` over XDG state home / registered browser home, per-vault re-keying, preimage snapshots on note overwrite/property edit/Keep mine/delete/rename/move, History modal (list/restore, guards, locked refusal, phone layout), palette/context-menu entry, docs/CHANGELOG.
- Read transclusion: `![[Note]]`, heading paths, block slice, frontmatter strip, quote boundary, depth/cycle/size/lock guards; callout fallback (`> [!type]`).
- Verified: full workspace tests (149 test targets), clippy `-D warnings`, fmt check, layers, i18n lint, wasm-check.

## Current verification status

- `cargo fmt --all -- --check`: pass
- `cargo clippy --workspace --all-targets -- -D warnings`: pass (only vendored sctk-adwaita/winit warnings)
- `cargo test --workspace --all-targets`: pass
- `cargo run -p xtask -- layers`: pass (15 crates)
- `cargo run -p xtask -- i18n-lint`: pass
- `cargo run -p xtask -- wasm-check`: pass
- `ripwire . --quality-delta --legend=compact --quality-kinds=complexity,tangle,verbosity`: all production gating rows cleared; 11 remaining rows are test-module verbosity only.
- `coderabbit review --uncommitted --include-untracked --dir crates --agent`: completed with 11 major findings, all fixed and regression-tested (HTML attachment paths, paste table recursion/size bounds, desktop queued import vault binding, parked drafts on quit/sync, export/pending vault binding, history conflict safety, stale unlocked overlay invalidation, lock removes plaintext history, sync finish stale index/watcher).
- Dependency advisories: updated `zvariant` 5.15.1 → 5.15.2 / `zvariant_utils` 4.2.0 → 4.2.1 for RUSTSEC-2026-0741 and `zbus` 5.19.1 → 5.19.2 / `zbus_macros` for RUSTSEC-2026-0740; `cargo deny --locked check advisories licenses sources bans` passes.
- `xtask check` constituents: fmt, clippy, workspace tests, layers, i18n-lint, wasm-check, cargo-deny and secret-canary all pass; offline shell fixtures run separately and pass.
- CodeRabbit 11/11 major findings fixed with regressions; no unresolved CodeRabbit blockers.
- Release binary rebuilt and installed locally (previous binary backed up); release `--version`, `--help`, `--check/--check --json`, `--list-links`, `--search --json`, `--new-note`, and `--export-zip` exercised on an isolated vault.
- UI smoke (headless debug binary, 25 steps): 23 passed, including boards, kanban, safety, sync, and new-kanban. `headless_new_kanban` also passes when the isolated-HOME run uses the system `cc` (the local `~/.local/bin/cc` wrapper assumes the real HOME). `headless_draw` and `headless_edit` pass all functional/file assertions; their strict "untouched pixels identical" checks detect subpixel antialiasing drift on old elements when Rune's scene origin shifts after adding/moving content (pre-existing renderer sensitivity, not a functional failure). Full X11 steps remain blocked here because `Xvfb` is not installed.
- Additional headless end-to-end pass on an isolated vault exercised Read properties, callout rendering, `![[Note]]` transclusion, raw-HTML fallback, outline, daily-note creation from a template (and idempotence), property editing with byte-preserving YAML + history snapshot, version-history restore, UI delete to trash, and trash restore.

## Known remaining gaps / follow-ups

- Board/Kanban history preimage hooks and vault archive import overwrite preimages; history rename/move key migration.
- Locked conflict-copy UI action wiring using `rebind_envelope`.
- Import preview confirmation/snapshot UI wiring on web/Android/desktop (helper exists).
- Graph filters/local depth, unlinked mentions, tag pane, hygiene/orphan/duplicate dashboard, tag rename/merge.
- Bases-like property views/query blocks; callouts are display-only fallback; tables editing, spellcheck, typography controls, image sizing, formatting shortcuts.
- CLI `--convert`/`--import-zip`, stdio MCP/agent bridge, share targets/URI/file associations.
- Platform/upstream items: Android rotation #514, spoken a11y passes, RTL/CJK, perf CI harness, window geometry getter, signing/Windows updater policy, iOS decision, tabs/split panes.
- `WorkerVaultStore` now exclusive; remaining host-only `std::fs` usages are state/recovery/settings/self-update/OCR/omarchy/autostart/board watcher docs paths and are reviewed separately.

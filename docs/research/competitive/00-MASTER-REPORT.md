# Muninn competitive research — master report

**Date:** 2026-12-30  
**Muninn baseline:** `main` at `02e82ff`, workspace version **0.22.1**  
**Method:** eight parallel DeepSeek V4.1 Flash research agents, each auditing one product area against the local repository and then validating competitor/market claims with targeted live web research (official vendor pages, changelogs, pricing, docs; reviews/community only where labelled secondary).  
**Scope:** research and prioritization only. No app code, tests, git history, or remote repositories were modified.  
**Companion reports:** [01](01-editor-markdown.md) · [02](02-knowledge-graph-linking.md) · [03](03-sync-security-platforms.md) · [04](04-ux-navigation-qol.md) · [05](05-platform-parity-quality.md) · [06](06-extensibility-ecosystem.md) · [07](07-bugs-correctness-audit.md) · [08](08-competitor-landscape-positioning.md)  
**Action backlog:** [09-prioritized-backlog.md](09-prioritized-backlog.md)

> Competitor features and pricing change fast. Facts here were checked on 2026-12-30 from official sources where available; re-verify before publishing any comparison outside this repository. Muninn claims cite repository files/lines in the companion reports.

---

## 1. Executive verdict

Muninn is no longer a bare Markdown editor with a graph. It is a genuinely broad **local-first notebook**: plain `.md` vaults, wikilinks/backlinks/graph, Excalidraw boards, Markdown Kanban, local document import and OCR, per-note Argon2id/AES-GCM encryption, crash recovery, optional GitHub/Drive/Tailscale sync, five UI languages, desktop/web/Android hosts, and a real headless core. Its biggest strengths are **ownership, integrated breadth without plugins, privacy defaults, and unusually careful save/conflict engineering** ([08 §5](08-competitor-landscape-positioning.md#5-where-muninn-stands-today)).

Its biggest weakness is that **the product now has table-stakes gaps and a handful of data-integrity defects that undermine the very trust story it should own.** The market moved in 2025–2026: tabs/multi-window, quick switchers, favorites/recents, editable properties, structured Markdown views (Obsidian Bases), version history, local APIs/MCP, quick capture, and real export are now normal. At the same time, rivals are exposing pain Muninn can exploit: Obsidian plugin/setup complexity and mobile friction, Logseq's risky 2.0 database transition, Notion's AI-credit/price creep and partial offline mode, Bear's Apple/iCloud and web limits, and subscription fatigue.

**Strategic verdict:** Muninn should not chase Notion databases, cloud AI, real-time multiplayer, or a plugin marketplace. It should become **"the calm, complete, recoverable notebook that lives in a folder you own"** — fix the data-integrity bugs first, close the daily-use/table-stakes gaps (export/print, daily notes/templates/capture, search, navigation, editable properties, version history/trash, sync trust, mobile parity), and then differentiate on **local-first privacy + integrated file-native graph/board/Kanban + opt-in local automation/agent access**.

---

## 2. What Muninn gets right today

| Strength | Why it matters | Evidence |
|---|---|---|
| **Plain files as the source of truth** | Every note is UTF-8 `.md`; no side database/migration; diffable, grep-able, backup-friendly. Logseq's 2026 split into file-based OG vs SQLite DB beta and Reflect's rebuild as a local-Markdown app validate the file-first direction. | `README.md:22-25,44-47`; `ARCHITECTURE.md:3-7`; `docs/compatibility.md:28-64`; [08 §11.1](08-competitor-landscape-positioning.md#111-major-changes-20252026-that-alter-the-landscape) |
| **Integrated breadth without plugins** | Graph/backlinks, Excalidraw boards, Kanban (Board/List/Table), import (Word/PPT/Excel/ODF/RTF/EPUB/CSV/PDF), local OCR, Mermaid, LaTeX, paste-as-Markdown, focus mode, command palette. | `README.md:51-88`; `CHANGELOG.md:36-38,156-158`; [01 §3](01-editor-markdown.md#3-what-muninn-has-today-verified-unless-noted), [02 §3](02-knowledge-graph-linking.md#3-what-muninn-has-today), [06 §3](06-extensibility-ecosystem.md#3-what-muninn-has-today) |
| **Safety engineering** | Guarded autosave, atomic writes, external-change watcher, conflict bars, crash recovery, trash, per-note undo, board/Kanban guards. This is a real differentiator if the defects in §4.1 are fixed and the guarantees are enforced consistently. | `ARCHITECTURE.md:111-149,219-314`; [07 §3–§6](07-bugs-correctness-audit.md#3-issue-register) |
| **Selective per-note encryption** | Argon2id + AES-256-GCM envelope; locked body excluded from search/graph/tags/sync; key held only in memory 15 idle minutes; no account/escrow. Rare in a plain-file vault and a sharp wedge for mixed sensitive/normal notes. | `README.md:310-328`; `docs/per-note-encryption.md`; [03 §3.4](03-sync-security-platforms.md#34-per-note-encryption-muninn-note-lock-v2) |
| **Fast, portable core** | `muninn-core`/`muninn-graph` compile clean to wasm; deterministic graph layout; chunked large-vault scan; headless `--check`/`--list-links`; optional `muninn-vault-lint` companion. | `ARCHITECTURE.md:44-85`; `docs/vault-lint.md`; [05 §3](05-platform-parity-quality.md#3-current-parity-and-evidence) |
| **Honest privacy posture** | No account, no note telemetry, optional sync off by default, BYO storage, local OCR/models downloaded only on request, explicit security docs. | `PRIVACY.md`; `SECURITY.md`; `docs/sync-safety.md`; [03 §3.5](03-sync-security-platforms.md#35-credentials-and-privacy-documentation) |
| **Localization/accessibility foundation** | Five locales (EN/ES/FR/DE/PT-BR), theme/accent/density controls, reduced motion, contrast tests, AT roles/names and keyboard-first shell. | `README.md:226-236`; `docs/a11y-checklist.md`; [04 §2](04-ux-navigation-qol.md#2-executive-summary), [05 §3.2](05-platform-parity-quality.md#32-shared-quality-systems-that-do-exist) |
| **Zero-cost, open distribution** | MIT license; Linux/macOS/Windows zip/Store/AppImage/deb/AUR; Android APK/AAB; installable PWA; signed self-update on Linux/macOS tarballs/AppImage. | `README.md:102-188`; `docs/compatibility.md:202-225` |

---

## 3. What changed in the market (2025–2026) that raises the bar

> Summarized from official sources checked 2026-12-30; full URLs are in [08 §11.4](08-competitor-landscape-positioning.md#114-source-urls-checked-2026-12-30) and the other reports.

| Product | 2025–2026 shift | Implication for Muninn |
|---|---|---|
| **Obsidian** | **Bases** core database views over Markdown properties (table/cards/list/map/kanban), CLI, Headless Sync beta, Notion/CSV/Airtable import, mobile quick capture/widgets, faster indexing. Still **no official web app**; async shared vaults up to 20 (no live co-editing); no built-in AI. Sync $4/$8 per user/mo annual. | The bar for local Markdown is now **structured property views + CLI + real mobile capture**. Obsidian's plugin/setup complexity and mobile friction remain the opening. |
| **Logseq** | Split in April 2026 into maintenance-mode **Logseq OG** (file-based Markdown) and **Logseq 2.0 DB beta** (SQLite-canonical, typed properties/tags, CLI, worker/RTC sync alpha). Data-loss warnings, migration/import pain, whiteboards temporarily absent in DB version. Sync paid beta with `age` E2EE. | A major rival moved away from plain files; **Logseq OG refugees are a concrete wedge** for Muninn's plain-file promise. |
| **Bear** | **Bear Web** launched Nov 24, 2026 (Pro $3.99/mo or $39.99/yr; requires Apple ID/iCloud, breaks with Advanced Data Protection, no web export/encrypted notes). Still Apple-native; free tier local-only without sync; 9 export formats behind Pro; no per-note version history documented. | Bear owns polished Apple writing but not cross-platform ownership. Muninn beats it on Windows/Linux/Android file-first use and per-note lock in an open vault. |
| **Anytype** | Tabs (0.54), advanced filters, toggled headings; 0.58 added **AI apps/MCP**, global P2P device sync, local API; E2EE by default; free self-host/local-only; Plus $4/Pro $8/Ultra $16. | Object workspace complexity is still high; local-first + privacy is contested, and **local API/MCP** is becoming expected. |
| **Notion** | Agents/Custom Agents, AI credits on Business ($20/seat annual; $24 monthly), Notion Notetaker, MCP; partial offline on desktop/mobile; no E2EE/local files; history 7/30/90 days or unlimited by plan. | Don't chase relational DBs or cloud AI. Notion's price/credit creep and cloud dependence are positioning ammunition. |
| **Craft** | Offline, API/MCP, Craft Agents, AI incl. optional BYOK/local, tabs/multi-window; cloud-proprietary and no E2EE; pricing promos/changes; Android weak/contested. | Polished writing/docs is a high bar, but cloud lock-in remains; Muninn should match export/typography/editor polish. |
| **Capacities / Tana / Heptabase / Reflect** | Object PKM, AI credits/MCP, meeting agents (Tana split out Tana Outliner vs agentic Tana), whiteboards/cards (Heptabase), **Reflect Open** (July 2026: open-source local Markdown Mac app, daily notes, backlinks, BYOK AI, CLI). Reflect has reported sync-loss issues. | Structured PKM and AI are crowding the top; **local-Markdown + daily notes + agent access** is now contested. Muninn must pair plain files with daily-use polish and reliability. |
| **Joplin** | 3.7 (Aug 2026): AI chat (cloud or local Ollama/LM Studio, off by default), semantic search, built-in MCP server, desktop whiteboards, better table editor, sync reliability; note history 10-min/90-day; optional E2EE; Joplin Cloud $2.99–$9.99. | Direct open-source privacy/whiteboard rival; its AI/MCP and history raise expectations. Muninn's edge is plain files + selective per-note lock + integrated graph/Kanban/Board. |
| **Apple Notes** | iOS/macOS 26 Markdown import/export; iOS 27 paste/copy Markdown, section links, Siri AI note editing; ADP E2EE; still Apple-only, proprietary, no per-note version history (30-day Recently Deleted only), no public API. | Default capture is Apple's moat, not a reason to chase iOS early. Muninn's PWA/desktop/Android remain the cross-platform option. |
| **Google Keep / OneNote / SiYuan / Trilium / Zettlr / Typora / iA Writer / Ulysses** | OS/cloud integration, free-form/ink, block refs + databases + E2EE (SiYuan), scripting/self-host (Trilium), Pandoc export/citations (Zettlr), best-in-class writing polish (Typora/iA/Ulysses). | Confirms **export**, **tabs**, **search/query**, **version history**, **local API**, and **polish** as table stakes across categories. |

**Market-level shifts:**

1. **Local-first is competitive again.** Reflect Open, Logseq OG, Anytype self-host, Joplin local AI, and Obsidian's continued dominance mean "plain Markdown local-first" alone is no longer a unique claim. Muninn must pair it with **complete daily workflow + reliability + integrated features**.
2. **AI/agent access is the new integration layer.** API/MCP/CLI is shipping across Joplin, Anytype, SiYuan, Tana, Craft, Capacities, Heptabase, and Notion. Muninn's local Rust core is well placed to offer a **safe opt-in stdio MCP/CLI** without a plugin runtime or cloud AI.
3. **Users are tired of plugin assembly, subscriptions, AI credits, and cloud lock-in.** The winning message is calm completeness, ownership, and recoverability — not feature count.
4. **Version history and real trash are now baseline.** Obsidian, Notion, OneNote, Joplin, Notesnook, Standard Notes, Craft, AppFlowy, SiYuan, Anytype, and Trilium all expose some revision/recovery; Apple Notes is the notable exception.
5. **Tabs/multi-window and quick switchers are baseline on desktop.** Anytype, Craft, AppFlowy, Joplin, Obsidian, SiYuan, Ulysses all have tabs/splits/multi-window; favorites/pins/recents are near-universal.
6. **Writing polish still decides writers.** Find/replace, spellcheck, typography controls, outline, tables, callouts/footnotes, image workflows, and export/print separate a usable daily writer from a PKM tool.

---

## 4. Where Muninn is falling short

Reports are numbered; details and file:line evidence are in each companion report. The backlog [09](09-prioritized-backlog.md) turns these into tracked items.

### 4.1 Fix first: correctness and data-integrity defects (report 07)

These are not feature requests. They undermine the "safe local-first" promise and should ship before or with the next feature release.

| ID | Severity | Issue | Why it matters |
|---|---|---|---|
| **C-01** | **Critical** | Unsaved text can be dropped after a failed save/conflict when navigating, creating, renaming, moving or deleting (`load_note` calls `flush()` without checking `dirty()`, then clears the conflict; parked editor snapshot discarded). | A conflicted or failed-save buffer can vanish without the recovery copy having been written yet. This is the highest-priority fix in the entire audit. |
| **H-01** | High | Locked-note rollback high-water mark is not raised on save or Keep mine. | Saving revision 2 then restoring revision 1 bypasses `UnlockError::Rollback` — weakens an advertised anti-rollback guarantee. |
| **H-02** | High | Shared flows bypass `VaultStore` with direct `std::fs` (conflict Save copy/Load theirs, missing-note recovery, template insertion, New Kanban, Convert-to-Kanban). | Fail outright on web OPFS and Android SAF folder vaults; on native bypass atomic-write guarantees. |
| **H-03** | High | Any generic reload/refresh/rescan drops unlocked locked-note plaintext overlays while keeping session keys. | Unlocking a note is undone by editing another note, Refresh, import, or external change; tags/links/search disappear while UI thinks it is still unlocked. |
| **H-04** | High | `refresh_index_only` keeps stale positional `selected` id after rescans. | Web sync path can point selection at another note after sorted index shift, risking wrong-note writes/conflicts. |
| **M-01** | Medium | Several paths use non-atomic `fs::write` (conflict copy, recovery restore, template); note/board creation checks existence then writes (race can overwrite). | Breaks documented atomic-write/never-overwrite invariants. |
| **M-02** | Medium | Ambiguous path-qualified wikilinks (`[[shared/note]]`) resolve to first candidate instead of missing. | Arbitrary link target in preview/graph/renames; contradicts deterministic resolution docs. |
| **M-03** | Medium | Note creation/move lack symlink containment checks. | A folder replaced by an out-of-vault symlink can redirect new-note/import/move writes. |
| **M-04** | Medium | Trash pruning can remove the just-deleted note (e.g. >100 MiB slot), breaking Undo. | README promises undoable trash. |
| **M-05** | Medium | Sync Now ignores dirty Board/Kanban and doesn't pause their autosave; `protected` list empty. | Can race sync apply and violate `docs/sync-safety.md`. |
| **M-06** | Medium | Lock action can write during a running sync batch. | Same race class. |
| **M-07** | Medium | Non-ASCII heading links use ASCII-only case matching. | `[[Note#café]]` misses `## Café`/`## CAFÉ`. |
| **KM link defects** | **P0** | `[[Note\|alias]]` in Markdown tables resolves target with trailing `\`; `[[Note#H1#H2]]` never resolves; missing heading/block fragments are invisible in-app (only external lint catches them); board note links are not indexed/backlinked and not retargeted on note rename; files with `.excalidraw` embeds/notes in `.excalidraw.md` unsupported. | Real-world Obsidian/Foam vaults break silently or create wrong links. |

Additional data-trust gaps from report 03:
- **No durable user-facing version history / browse-restore**; sync checkpoints are transient run state.
- **Sync remote deletes bypass `.muninn-trash`** (`remove_file` directly), so a mistaken delete synced from another device is not undoable in-app.
- **Trash is a toast, not a browser**; folder delete is permanent/empty-only; only the latest note delete is undoable and expires on next note navigation.
- **Export archive includes `.muninn-trash`** (deleted notes leak into backups) and import can overwrite newer files without preview/backup.
- **Locked conflict copy is an in-app dead end** (`(remote)` copy keeps old `note=` id and reports `WrongNote`; renaming externally may be impossible on Android app-private/Web OPFS).
- **Crypto limits:** no recovery key/password change flow; lock protects only note body/frontmatter (attachments/boards/unlocked notes plaintext); metadata (title/folder/size/mtime) visible; rollback record local-only.
- **Docs drift:** Windows rename claim, Rune rev, i18n self-contradiction, atomic-creation overclaim, settings contract key list stale, `docs/web.md` open Tailscale decision while code refuses it (report 07 §7).

### 4.2 Table-stakes product gaps (reports 01–06, 08)

| Area | What is missing / weak | Competitor bar (2026) | Priority |
|---|---|---|---|
| **Export / print / sharing** | No per-note export/print/HTML/PDF anywhere; desktop has no vault zip export/import (web/Android do); web copy says "Export in Settings" but only palette rows exist; archive is plaintext/stored zip and includes hidden trash. | Every comparator exports per-note (PDF/HTML/Markdown/Office/epub); Bear/Notion/Joplin/Obsidian all provide shareable output; version history and encrypted backup are common. | **P0** |
| **Navigation & capture** | No tabs/split panes/multi-window (history only, deliberate in M2); no favorites/pins or persistent note recents; no daily notes, template picker/variables/per-folder templates, quick capture, web clipper, Android share target, URI/file associations. | Tabs/splits/multi-window standard on desktop; pins/favorites/recents near-universal; daily notes (Obsidian/Logseq/Reflect/Capacities/Anytype), quick capture (Craft/Logseq/Capacities/Notion/Obsidian 1.16 mobile). | **P0/P1** |
| **Search & quick open** | Substring-only title/body scan; no snippets in sidebar; no operators (`tag:`, `path:`, `prop:`, `has:link`, `is:orphan`, phrases, negation); no history/saved searches; no fuzzy/diacritic-insensitive quick switcher. | Obsidian search operators + Bases; Foam Queries; Capacities Search 2.0; Reflect advanced filters; quick switchers with fuzzy/diacritic matching. | **P0/P1** |
| **Markdown writing/reading** | Find is Write-only in behavior (Read bar does nothing visible), no replace/options; Read drops raw HTML content; no callouts/footnotes/`==mark==`/sup/sub/definition lists/syntax highlighting/table editing; paste loses tables/images/tasks/code language; image drop doesn't embed, no resize/captions; no formatting shortcuts, task/quote continuation, Shift+Tab, outline/TOC, spellcheck/grammar, typography controls, live preview; word count includes YAML. | Writers expect find/replace, tables, callouts/footnotes, images, spellcheck, typography, outline; Typora/iA/Bear/Obsidian/Zettlr/Ulysses/AppFlowy all cover most. | **P0/P1** |
| **Properties & structured views** | Frontmatter is read-only by contract; no typed edit/rename/delete, no `prop:` filter/query; no Bases-like table/card/list views or deterministic live query blocks; nested YAML ignored. | Obsidian Bases/Properties are core; Foam Queries; Logseq DB typed properties; Notion/Anytype/AppFlowy databases. | **P1** (contract change; design first) |
| **PKM depth** | Backlinks note-level only with one snippet; no unlinked mentions/context; graph lacks filters/groups/local depth/orphan/tag toggles/match list; tags lack pane/tree/rename/merge/multi-select/colors; no note transclusion; hygiene fragmented (no orphan/duplicate/unused-attachment/broken-fragment dashboard); no headless `--lint --json`. | Obsidian graph filters/groups/local depth/search, typed properties; Foam block IDs/embeds/orphans/placeholders/queries; Logseq/SiYuan node embeds; Reflect daily notes/backlinks. | **P1** |
| **Sync & backup trust** | Manual Sync Now only; one provider per vault; Android Drive-only; Android folder vaults cannot sync; no background/interval sync; keep-both only, no per-file conflict picker/cleanup/conflict center; no in-app version history; real keychain/OAuth/Tailscale/opener paths unverified at runtime; Drive history unbounded; Android SAF lacks atomic replace/reliable watcher/cross-app lock. | Obsidian Sync background + version history + async shared vaults; Joplin multiple sync targets + history + E2EE option; Anytype P2P; Notion/Apple/OneNote auto-sync. | **P0/P1** |
| **Extensibility/automation** | CLI only `--check`/`--list-links` human text; no JSON schema, search/new/export/convert; no local API/MCP; fixed palette/actions; no user themes/palettes or keybinding customization; templates one string; no Obsidian/Notion/Logseq/ENEX importers; document import desktop-only; no web clipper. | Joplin MCP + plugins + clipper; Anytype local API/MCP; SiYuan REST/MCP/CLI; Obsidian CLI/clipper/Headless Sync; Reflect Open CLI; Notion APIs/agents. | **P1/P2** |
| **Mobile/platform quality** | Android rotation blanks window (#514); TalkBack/200%/landscape/IME/force-stop/16KB device gates open; no native iOS (PWA experimental; Safari 15.2–16.3 read-only); window geometry blocked on Rune getter; macOS/Windows direct builds unsigned; Windows self-update unsupported; macOS autostart missing; no ARM64 Windows/Intel macOS; Android app-private vault hidden from other editors and deleted on uninstall (Auto Backup off). | Competitors mostly cross-platform and auto-sync; mobile capture/OCR/share targets expected; Obsidian/Anytype/Notion/Craft all polished mobile; Bear Web limited but exists. | **P0/P1** |
| **Accessibility / i18n** | No spoken screen-reader pass (Orca/VoiceOver/Narrator/TalkBack); bare-URL accessible name needs Rune API; per-shape Board a11y limited; RTL layout unwired although `El::dir` exists and no RTL pack; five LTR locales only, no CJK; System-locale detection gaps on macOS/Windows; settings/Help/chord copy sometimes English-only/⌘-only. | Five+ languages, RTL, high contrast, reduced motion, accessibility claimed by majors; Notion/Craft/Anytype accessibility investments. | **P1/P2** |
| **Quality gates / tech debt** | No CI-enforced cold-start/frame/RSS/bundle perf budgets; 2,000-note graph settles ~frame 2,600; watcher walks images every 1.5s (plus metadata); `state.rs` ~9,030 lines and `view.rs` ~9,702 lines with 13 `flush()` sites; direct `std::fs` leakage; many docs out of sync. | Competitors publish/monitor performance; large-vault scalability is a key switching factor. | **P1/P2** |

---

## 5. Condensed capability comparison

**Muninn status key:** ✅ strong/verified · 🟡 partial/needs work · ❌ missing/weak  
**Leaders:** representative apps that set the expectation, not an exhaustive list.

| Capability | Muninn | Leaders | Notes |
|---|---|---|---|
| Plain Markdown vault, no account | ✅ | Obsidian, Typora, iA Writer, MarkText, Logseq OG, Reflect Open | Muninn's sharpest structural advantage; must stay true in every new feature. |
| Local-first graph + backlinks | ✅ core / 🟡 controls | Obsidian, Foam, Logseq, Anytype | Add filters/groups/local depth/match list/unlinked mentions. |
| Integrated boards + Kanban | ✅ | Heptabase/Canvas, Joplin (new whiteboards), Notion boards | Keep note-linked and Markdown-native; don't chase project management. |
| Per-note encryption in open vault | ✅ | Rare (Bear per-note; mostly vault E2EE elsewhere) | Fix rollback/conflict limits; extend to attachments/boards eventually. |
| Local OCR + document import | ✅ | Joplin, Bear Pro, Capacities Pro, Apple Notes | Extend to Android/web where feasible; keep local/privacy-honest. |
| Markdown writing polish | 🟡 | Typora, iA Writer, Ulysses, Bear, Obsidian, Zettlr | Missing find/replace, spellcheck, tables, callouts/footnotes, images, outline, typography. |
| Editable properties / structured views | ❌/🟡 | Obsidian Bases, Notion, Anytype, AppFlowy, Foam Queries | Read-only flat Properties exists; write path/contract change needed. |
| Daily notes / templates / capture | ❌/🟡 | Obsidian, Logseq, Reflect, Capacities, Notion, Craft | Single settings template + date insert only; no daily/capture workflow. |
| Tabs / split panes / recents/pins | ❌/🟡 | Obsidian, Anytype, Craft, AppFlowy, Joplin, Ulysses, SiYuan | History-only; no favorites/recents. Biggest switcher friction. |
| Search / quick switcher | 🟡 | Obsidian, Capacities, Reflect, Foam, Craft | Substring only, no snippets/operators/fuzzy. |
| Export / print / PDF / HTML | ❌ | Universal across 12 comparators | Top P0 adoption blocker. |
| Version history / backup / trash | ❌/🟡 | Obsidian, Notion, Joplin, Notesnook, Standard Notes, Anytype, Craft, AppFlowy, SiYuan | Transient sync checkpoints and toast trash only; no history UI. |
| Sync convenience / automation | 🟡 | Obsidian Sync, Notion, Bear, Joplin, Anytype, Apple/OneNote/Keep | Manual BYO sync is principled but too manual; no per-file conflict picker/history. |
| Mobile parity / capture | 🟡 | Obsidian, Bear, Notion, Anytype, Craft, Apple Notes | Android shipped; rotation/TalkBack/200% gates open; no iOS; no share target. |
| Local API / MCP / CLI / automation | ❌/🟡 | Joplin, Anytype, SiYuan, Obsidian CLI, Tana Outliner, Reflect Open, Notion APIs | Headless lint exists; no JSON/search/write or MCP; big safe opportunity. |
| Extensibility / themes / plugins | ❌ (intentional) | Obsidian, Logseq, Joplin, SiYuan | Stay plugin-free, but add declarative themes/templates and guarded local automation. |
| Accessibility / i18n / RTL | 🟡 | Notion, Craft, Anytype, Bear, Obsidian | Five locales, contrast/keyboard/AT roles; no spoken pass, RTL, CJK. |
| Performance / large vault | 🟡 | Obsidian, Joplin, Zettlr, Foam | Good architecture and 2k graph bounds; no public benchmark/perf CI; watcher overhead. |

---

## 6. What Muninn can do better — strategy and positioning

### 6.1 The wedge

> **"Your notes are a folder. Not a platform."**  
> A calm, complete, private Markdown notebook with wikilinks, graph, whiteboard, Kanban, and per-note encryption — no account, no database, no lock-in. Works with any editor, and with any local agent you choose.

**Three proof pillars:**
1. **Ownership without assembly** — plain `.md`/`.excalidraw`/Markdown Kanban, graph + boards + Kanban + import/OCR out of the box, no plugin curation, no proprietary store.
2. **Safety and recoverability** — atomic saves, conflict handling, real trash, version history, encrypted backups, per-note locks, no telemetry; trust earned through predictable recovery, not marketing.
3. **Calm native craft** — fast Rust core, integrated workspace, focus mode, keyboard-first palette, accessibility/i18n commitments, desktop/web/Android from one UI.

**Ideal users (ordered):**
1. **Privacy-conscious professionals/researchers** with mixed sensitive and ordinary notes across desktop/Android who value plain files, selective locks, local OCR/import, and storage they already trust.
2. **Technical PKM users leaving Obsidian plugin sprawl or Logseq DB/sync friction**, who want links/graph/daily notes/templates/Kanban/whiteboard without assembly.
3. **Writers/students** who need calm Markdown, diagrams/math, import, export/print, and mobile capture — once the writing/export gaps close.

### 6.2 What not to build (guardrails)

- **No cloud account, hosted note store, or cloud AI dependency.** Optional local/BYOK AI only, off by default, with private/locked notes excluded.
- **No general Notion-style relational database/formula engine.** Lightweight deterministic property views/queries over Markdown are in scope; a DB platform is not.
- **No real-time multiplayer/CRDT/comments/permissions in the next four quarters.** Obsidian's async shared vaults and read-only export/publish capture validated demand at a fraction of the complexity.
- **No early plugin marketplace/runtime.** Prefer declarative themes/templates + guarded CLI/stdio MCP; avoid arbitrary-code security/support burden.
- **No outliner/block-ID rewrite or spaced repetition.** Logseq/RemNote own that data model.
- **No native iOS before two green Android-parity releases.** Harden PWA and state the stance honestly first.
- **No full PDF annotation/study suite, email client, or spreadsheet.**

### 6.3 Differentiation opportunities after table stakes

- **"Recoverable local-first":** real trash browser, version history/diff/restore, remote-delete-to-trash, encrypted archive, per-note lock conflict recovery, sync health — a trust story few rivals tell coherently.
- **Selective privacy:** per-note lock inside an otherwise open plain-file vault is rare; extend to attachments/boards and optional recovery key in a versioned envelope.
- **File-native agent access:** a read-only-by-default local stdio MCP/CLI over the fast Rust core. No cloud AI, no telemetry, no plugin runtime; writes require explicit consent, locked notes excluded. This is a strong 2026 answer to Joplin/Anytype/SiYuan/Notion MCP without betraying the promise.
- **Zero-plugin built-ins:** deterministic query blocks, link lint, OCR search, templates in vault files, offline export with bundled math/diagram assets — all reproducible and scriptable.
- **Switcher story:** "Bring your vault from Obsidian/Markdown; your files stay files." Importers for Obsidian (including frontmatter/Bases awareness), Logseq OG, Reflect Open, Notion zip, ENEX/Apple Notes, Joplin.

---

## 7. Recommended roadmap

The detailed deduplicated backlog is in [09-prioritized-backlog.md](09-prioritized-backlog.md). This is the sequencing and the "why".

### 7.0 Top QoL features to ship (ranked by expected user impact)

1. **Daily notes + file-based templates with variables/picker** (`{{title}}`, `{{date}}`, per-folder default) — turns Muninn into a daily habit.
2. **Quick capture + Android share target** (inbox/daily-note destination, OS share/open, quick switcher) — capture is where competitors win mobile/casual use.
3. **Search v2 + quick switcher** — snippets, operators/filters, fuzzy/diacritic-insensitive matching, recents/history; current substring search is the biggest navigation ceiling.
4. **Per-note export/print/PDF/HTML** — a notebook you cannot share or print is not a primary notebook.
5. **Tabs or a secondary split pane** — the single biggest desktop switcher expectation; preserve one dirty-buffer/conflict model by design.
6. **Favorites/pins + persistent recents** — near-universal expectation; store as UI metadata in settings, never mutate note files.
7. **Real Trash browser + version history/restore** — replaces toast-only undo and makes recovery visible and trustworthy.
8. **Find/Replace + Read Find fix + document outline** — daily writer basics that competitors treat as core.
9. **Formatting shortcuts, task/quote continuation, Shift+Tab, paste fidelity, image drop inserts embed** — closes the "editor feels thin" gap.
10. **Editable Properties + Bases-like property views** — typed property editing with byte-preserving YAML splice, then deterministic table/card/list views.
11. **Command palette completeness + platform-correct chords + Settings search/remember-tab + onboarding/What's New** — cheap discoverability and polish.
12. **Typography/focus controls + spellcheck verification + accurate word count/reading time** — writers judge feel and reading comfort.
13. **Graph filters/local depth + unlinked mentions + tag pane + hygiene panel** — turns graph/PKM from visual demo into a daily navigation tool.
14. **Mobile Write toolbar + share target + biometric unlock** — makes Android/PWA feel first-class, not a squeezed desktop.
15. **Sync health/conflict picker + opt-in scheduled sync; JSON CLI + read-only local MCP** — convenience and power-user trust without a cloud account.

### Wave 0 — Trust first, then daily-use blockers (next release, ~0–6 weeks)

**Theme: "Never lose work; make it usable every day."**

1. **Fix the correctness/data-integrity register.** C-01, H-01–H-04, M-01–M-07; link correctness (escaped pipes, nested headings, fragment diagnostics, board-link retargeting, ambiguous suffix, non-ASCII heading case); add regression tests from report 07 §9. No new feature should land ahead of C-01/H-01.
2. **Recovery & backup trust:** trash browser + per-item restore; remote sync deletes to trash; export excludes `.muninn-trash`; import preview/backup; desktop vault zip export/import; web "Export in Settings" copy/navigation fix; locked conflict-copy re-seal flow; persistent local version-history MVP (record each overwritten/deleted save outside the vault; browse/restore; locked notes keep envelopes only).
3. **Export/print v1:** per-note Markdown/HTML export offline (self-contained assets/images/math/Mermaid); print/PDF via platform/browser print path or clearly scoped local renderer; copy-note-as-Markdown; locked-note handling.
4. **Daily-use essentials:** daily notes ("Open today" + configurable folder/date format); file-based templates with `{{title}}/{{date}}/{{time}}` + picker + per-folder defaults; quick capture (in-app shortcut + Android share target if Android host work fits); search v2 (snippets in sidebar/palette, operators `tag:/path:/prop:/has:link/is:orphan`, fuzzy/diacritic quick switcher, history); favorites/pins/persistent recents; palette completeness + platform-correct chords; document outline; Find/Replace + fix Read Find; raw HTML visible fallback; paste/image-drop fixes; formatting shortcuts/task/quote continuation; word-count fix; onboarding checklist/What's New.
5. **Mobile trust gates:** fix Rune rotation (#514) upstream; run and record TalkBack, 200% text, landscape, IME, force-stop/resume, airplane-mode, 16 KB page-size device tests; publish explicit iOS/PWA stance + harden Safari save fallback; honest Windows update/macOS signing notes.

**Success metrics:** zero data-loss regressions; time-to-first-note <2 min; daily-note/template adoption in week 1; export usage; search-to-open rate; Android crash/ANR-free sessions and parity table updated; conflict/remote-delete recovery success.

### Wave 1 — Workspace completeness and ecosystem basics (~30–90 days)

**Theme: "Make the workspace feel complete and trustworthy."**

- **Navigation:** tabs or at least a secondary split pane (preserve one dirty-buffer/conflict model via design first); recently closed/reopen; session restore.
- **Properties & structured data:** typed editable Properties preserving unknown YAML/comments/order byte-for-byte; `prop:` filters; deterministic read-only Bases-like table/card/list views over frontmatter (no formulas v1); query grammar shared with search.
- **PKM depth:** graph filters/color groups/local depth/orphans/tag hide/match list; unlinked mentions; tag pane/tree/multi-filter; hygiene panel (broken fragments, orphans, duplicates, unused attachments, ambiguity repair) + `--lint --json` additive CLI; note transclusion with depth/cycle/lock guards; callouts/footnotes/upstream Rune PRs; table editing; typography controls; spellcheck verification/controls; image resize/embed polish.
- **Sync/security:** opt-in scheduled/on-change desktop sync (default off) + status/last success/conflict center; per-file conflict picker (Keep local/Use remote/Keep both); Web memory-only token option; lock-all/change-password/idle policy; real-account/keychain/Tailscale/OAuth verification gates; export encrypted archive option; Android GitHub if feasible/folder-vault sync decision.
- **Automation:** versioned JSON for `--check`/`--list-links`; CLI `--search`, `--convert`, `--new-note`, `--export-zip`; opt-in read-only-by-default **stdio MCP/agent bridge**; positional file/note open + single-instance forwarding + `.desktop` MIME/`%F`; user theme palette file + settings import/export.
- **Platform/quality:** perf harness with CI budgets (cold/warm start, 10k-note vault, graph 2k, RSS, web bytes); adaptive watcher; graph settle tuning; spoken Orca/VoiceOver/Narrator/TalkBack passes; RTL wiring + first RTL pack; Windows clean-VM matrix/signing decision; macOS autostart; SAF durability UX; PWA Android/web share target; importers (Obsidian/Markdown, Notion zip, Logseq OG, Reflect Open, ENEX).

**Success metrics:** D30 retention, multi-device sync adoption, median sync success/conflicts resolved, search-to-open and daily-note usage, export usage, p95 startup/frame budgets, spoken a11y findings closed, sync verification checklist green.

### Wave 2 — Depth, privacy innovation, and platform maturity (~90–180 days)

- **History & encryption:** full version history/diff/restore with retention; encrypted backup archives; optional vault-wide encrypted sync mode decision; crypto v3 optional recovery key/key wrapping + Argon2 profiles/NFC; extend lock to attachments/boards; biometric unlock on Android via Keystore wrapping.
- **Local intelligence (opt-in only):** local semantic search with on-device embeddings; optional local model download or BYOK AI; off by default; no telemetry; private/locked notes excluded; MCP write tools behind per-tool consent/audit.
- **Sharing/publish:** static HTML publish/export subset locally; selective encrypted sharing/export threat model if demanded; read-only query blocks/live views; declarative workspace commands vs explicit "no plugins" decision.
- **Platform:** iOS decision after two green Android releases; RTL/CJK locale packs and translations; custom themes/keybinding customization; per-vault workspace state; activity/notification log; optional local voice capture; Windows/macOS/ARM64 distribution decisions.
- **Polish:** Web clipper with explicit opt-in transport; Board images/frames/more Excalidraw parity; PDF viewer/annotation decision; Obsidian compatibility completion (`.excalidraw.md`, frontmatter writes, embed handling, callouts).

---

## 8. Top 12 immediate actions (one screen)

1. **Fix C-01** — never drop a dirty/conflicted buffer on navigation/mutation; make `flush_or_refuse()` mandatory and add regression tests.
2. **Fix H-01/H-02/H-03/H-04** — locked rollback marks, `VaultStore` seam everywhere, preserve unlock overlays on reopen, rebind selection by path.
3. **Fix M-01–M-07 + link correctness defects** (atomic writes/exclusive create, symlink containment, trash pruning, sync/board/Kanban guards, Unicode heading case, escaped pipes/nested headings/fragments, board-link retargeting).
4. **Ship per-note HTML/Markdown export + print/PDF path** offline; fix desktop archive export and web "Export in Settings".
5. **Make recovery real:** trash browser/restore, remote deletes to trash, export excludes hidden trash, import preview/backup, local version-history MVP; locked conflict-copy re-seal action.
6. **Daily notes + templates + quick capture** (vault template files, variables, picker, Android share target) — the biggest switcher gap.
7. **Search v2 + quick switcher** (snippets, operators, fuzzy/diacritic, history/saved searches) and **favorites/pins/persistent recents**.
8. **Writing/reading QoL pass:** Find/Replace + Read Find fix, raw HTML fallback, paste tables/images/tasks/code, image drop inserts embed, formatting shortcuts/list continuation/outline, word count, typography controls, spellcheck verification.
9. **Palette completeness + platform chords + keyboard/AT fix** for inline confirmations and Empty-trash confirmation; Settings last-tab/search.
10. **Android parity gate:** rotation #514 fix, TalkBack/200%/landscape/force-stop/16 KB device pass, iOS/PWA stance, Windows update/signing truth.
11. **Structured views / editable Properties** design + contract update (byte-preserving flat-YAML splice) and read-only Bases-like property views; graph filters + unlinked mentions + tag pane + hygiene panel.
12. **Safe local automation:** JSON CLI + opt-in stdio MCP read-only bridge + file associations/share targets; prepare for local semantic search later.

---

## 9. Risks, constraints, and decisions needed

- **Rune ceiling:** print/PDF APIs, rich Markdown styles (footnotes/mark/sup/sub/raw HTML/syntax highlighting), window geometry getters, Android surface rotation (#514), IME/a11y primitives, and possibly image sizing/tables need upstream work. Track pins; do not fork parsers in ways that lose text (`docs/rich-markdown-findings.md`).
- **Contract changes need explicit versions/migration:** writable frontmatter (`docs/compatibility.md:52-64` currently promises no write path); new settings keys; CLI `--json` additive; sync schema v2 if history/conflict/resolution state is persisted/transmitted; crypto v3 for recovery keys; archive format for encrypted backups.
- **History/privacy tension:** snapshots/trash/backups must never store locked-note plaintext. Decide whether history lives in XDG state (machine-local, lost on Android uninstall) or a hidden vault folder (user-visible/backed up). Document backup semantics separately from sync.
- **Sync semantics:** remote-delete-to-trash/restore can look like a new add to sync; test delete→restore→sync convergence. Auto-sync increases conflicts/battery; conflict UX must ship before auto-sync becomes default (keep manual default).
- **Vault-wide E2EE vs plain-file promise:** optional encrypted archive is low-risk; encrypted sync blobs break Git-native review and need key management/conflict design. Decide deliberately; do not imply whole-vault secrecy from per-note lock.
- **Scope/capacity:** small team; every added platform/feature multiplies test/support cost. Prefer calm completeness and reliability over feature breadth; defer iOS, CRDT, plugin runtime, arbitrary DBs.
- **Docs drift:** update compatibility/architecture/i18n/sync docs alongside fixes; stale guarantees are a trust bug for a safety-positioned app.

**Open product decisions for the owner:**
1. Primary persona order: privacy-sensitive professional vs Obsidian/Logseq refugee vs writer/student?
2. Minimum navigation step: tabs, split pane, or multi-window? How much can history + quick switcher cover?
3. Is writable frontmatter/Properties in scope before 1.0, and what preservation contract?
4. Version history: local state dir only, hidden vault folder, or synced? Retention defaults?
5. Optional recovery key for locked notes: add in crypto v3 or preserve strict unrecoverable-by-design?
6. Vault-wide encrypted sync/backup: offer optional mode, or per-note lock + encrypted archives only?
7. iOS: PWA-only stance or native host after Android gates?
8. Local AI/MCP: read-only automation first? Off by default and local/BYOK only?
9. Sync automation: opt-in scheduled/on-change vs keep manual-only as brand promise?
10. Sharing/publishing: read-only static export only, or async shared vault later?

---

## 10. Companion report index and key sources

| # | Report | Focus |
|---|---|---|
| 01 | [Editor & Markdown](01-editor-markdown.md) | Write/Read, Markdown fidelity, export, properties, templates, images, find, writing QoL |
| 02 | [Knowledge graph & linking](02-knowledge-graph-linking.md) | Wikilinks, backlinks, graph, search, tags, daily notes/templates, embeds, queries, hygiene |
| 03 | [Sync, security & platforms](03-sync-security-platforms.md) | Sync, version history/backup/trash, encryption, credentials, sharing, trust |
| 04 | [UX, navigation & QoL](04-ux-navigation-qol.md) | Shell/IA, tabs/recents/favorites, search/palette, onboarding, settings, mobile touch, QoL |
| 05 | [Platform parity & quality](05-platform-parity-quality.md) | Android/web/desktop parity, performance, a11y, i18n/RTL, distribution, CI |
| 06 | [Extensibility & ecosystem](06-extensibility-ecosystem.md) | CLI/CP/MCP, import/export, capture, interop, templates/themes, plugin stance |
| 07 | [Bugs & correctness audit](07-bugs-correctness-audit.md) | Issue register, data-integrity/data-loss risks, technical debt, doc drift, tests |
| 08 | [Competitor landscape & positioning](08-competitor-landscape-positioning.md) | Market map, competitor snapshots, pain points, wedge, portfolio, 3-horizon roadmap |
| 09 | [Prioritized backlog](09-prioritized-backlog.md) | Deduplicated action table: priority, area, fix/feature, effort, evidence, wave |

**Primary external validation sources (checked 2026-12-30; full per-report URLs in each report):**
- Obsidian changelog/roadmap/pricing/help: `obsidian.md/changelog`, `obsidian.md/roadmap`, `obsidian.md/pricing`, `obsidian.md/sync`, `obsidian.md/help` (Bases, Web Clipper, Sync, collaboration, version history), `obsidian.md/2026`.
- Logseq: releases `github.com/logseq/logseq/releases`, Logseq DB guide/discussions, pricing/community posts.
- Bear: `bear.app/faq/bear-web-requirements-and-limitations/`, `blog.bear.app/2026/11/hello-bear-web`, pricing pages.
- Notion: `notion.com/pricing`, `notion.com/releases`, help center (history/backup/offline).
- Anytype: `anytype.io/pricing`, `doc.anytype.io/anytype/data/sync-and-backup`, GitHub releases `anytype-ts` (0.54–0.58).
- Joplin: `joplinapp.org/news`, release notes 3.7 (AI, MCP, semantic search, whiteboards), `joplinapp.org/help/apps/note_history`, pricing/plans.
- Capacities, Tana, Heptabase, Craft, Reflect Open, Apple Notes (iOS 26/27 support pages), Google Keep, OneNote, SiYuan, Trilium, Zettlr, Typora, iA Writer, Ulysses — official pricing/changelog/support pages as cited in reports 01–06 and 08 §11.4.

**Repository evidence:** see each report's evidence/source section for exact `file:line` citations. The most load-bearing files are `README.md`, `ARCHITECTURE.md`, `CHANGELOG.md`, `docs/compatibility.md`, `docs/per-note-encryption.md`, `docs/sync-*.md`, `docs/web.md`, `docs/android.md`, `docs/research/android/06-parity-status.md`, `docs/a11y-checklist.md`, `docs/i18n.md`, `docs/rich-markdown-findings.md`, `crates/muninn-core/src/{vault,wikilink,search,preview,frontmatter,note_lock}.rs`, `crates/muninn-ui/src/{state,view,overlay,settings,poll,lock_session,recovery,kanban*,board*}.rs`, and `crates/muninn-sync/src/*`.

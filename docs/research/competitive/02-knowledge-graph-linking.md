# Competitive Research 02 — Knowledge Management, Links, Graph, Search, Tags & PKM Workflows

Repo: `/mnt/development/muninn` (`main`, around v0.22.1, commit `02e82ff`).
Report date: 2026-12-30.

## 1. Scope & method

Initial pass was local-only; on **2026-12-30** web/network validation was allowed and added as
§11 with dated source URLs and revised claims. No competitor account or live app trial was
used, and pricing is not compared. **[V]** = verified in this repo by reading source/tests/docs
or the sample vault; **[I]** = inference; **[W]** = validated from live web sources in §11.
Read: `README.md`, `ARCHITECTURE.md`, `docs/compatibility.md`, `docs/vault-lint.md`,
`CHANGELOG.md`, `vault/`, `crates/muninn-core` (`vault.rs`, `wikilink.rs`, `search.rs`,
`tags.rs`, `frontmatter.rs`, `preview.rs`, `note.rs`), `crates/muninn-graph` (`layout.rs`,
`camera.rs`), and `crates/muninn-ui` (`state.rs`, `graph_view.rs`, `view.rs`, `overlay.rs`,
`insert_date.rs`, `board_note_link.rs`, tests).

## 2. Executive summary — top 8 findings

1. **Core linking is real and well engineered [V]:** deterministic wikilink resolution,
   rebuilt `links`/`backlinks` indexes, backlink snippets, cached broken-link groups, inline
   `[[` completion, `⌘P` link picker, and rename/move rewriting preserving `#heading`/`|alias`
   plus folder-rename replay (`vault.rs:444-530`, `640-678`, `881-1090`, `1957-1980`;
   `state.rs:3787-3962`, `7069-7740`).
2. **Link correctness has sharp edges [V]:** `[[Note\|alias]]` in Markdown tables parses the
   target as `Note\` (`wikilink.rs:22-35`), nested headings `[[Note#H1#H2]]` never match
   (`wikilink.rs:140-167`), and the built-in dashboard misses missing heading/block fragments
   because it only validates note targets (`vault.rs:607-635`). The optional Blood companion
   exists for fragment/line/JSON checks (`docs/vault-lint.md:8-20`).
3. **Backlinks are note-level; no unlinked mentions [V]:** the Read rail shows outgoing,
   backlinks and one snippet line (`view.rs:8840-8950`), but there is no block backlink view,
   per-link contexts, or "unlinked mentions" workflow.
4. **Graph is a differentiator on determinism/scale, thin on controls [V]:** notes and tags
   are nodes, edges undirected/deduplicated, layout deterministic, dense vaults use grid/LOD/
   packing and settle in bounded time (`layout.rs:577-663`, `712-850`;
   `ARCHITECTURE.md:62-85`). Missing: filters/groups, local depth, orphan/hide-tags toggles,
   multi-match find; tag nodes only filter the sidebar (`state.rs:5092-5172`).
5. **Search is substring only [V]:** linear title-then-body scan, title-first ordering
   (`search.rs:44-75`); no operators, snippets in sidebar results, saved searches or history
   (`state.rs:3536-3547`; `view.rs:422-425`). Opt-in local OCR image search is distinctive
   (`search.rs:77-128`; `CHANGELOG.md:37-38`).
6. **Tags are first-class but shallow [V]:** frontmatter/body tags, case-insensitive,
   hierarchical `/` accepted, completion in Write/Kanban, clickable in Read, sidebar filter,
   graph nodes (`tags.rs:17-111`; `state.rs:3565-3596`). Missing: tag pane/tree, rename/merge,
   multi-tag Boolean filters, colors.
7. **Metadata and PKM workflows are incomplete [V]:** flat read-only Properties panel in Read
   (`view.rs:7729-7817`, `8195-8280`; `frontmatter.rs:1-14`); no typed editing/query, daily
   notes, vault template files, note transclusion, saved queries/live views, or contextual
   link suggestions. Templates are one settings string prepended verbatim
   (`state.rs:8097-8112`).
8. **Hygiene is fragmented [V]:** duplicates detected/disambiguated/reported by `--check`,
   broken-link dashboard creates/opens notes (`vault.rs:809-842`; `view.rs:6472-6590`). No
   orphan/duplicate dashboard, merge, or unused-attachment report; board `muninn://note/...`
   links are not indexed into backlinks/graph and not retargeted on note rename
   (`vault.rs:957-999`; `board_note_link.rs:1-16`).

**Live validation update [W]:** the bar rose. Obsidian now has **Bases** as a core database-view
plugin, rich Search operators/property queries and embeddable `query` blocks, typed editable
Properties, Canvas, and graph filters/groups/orphans/local depth. Foam has **Foam Queries**,
block IDs/embeds, hierarchical tags, orphan/placeholder panels and escaped-pipe aliases.
Logseq's DB version is public beta with typed properties/tags; Reflect relaunched as
open-source local Markdown (**Reflect Open**); Dendron is maintenance-only. P0 link fixes are
confirmed; live queries move from P2 to P1.

## 3. What Muninn has today

### 3.1 Wikilinks, aliases, headings, blocks
Forms: `[[Note]]`, `[[Note|alias]]`, `[[Note#heading]]`, `[[Note#heading|alias]]`,
`[[#heading]]`; trailing `.md` stripped; inline code/fenced blocks ignored
(`docs/compatibility.md:35-39`; `wikilink.rs:21-96`). `unclosed_link` detects open `[[query`
outside code for completion (`wikilink.rs:98-138`). Resolution order: path-qualified exact
stem, then unique `/`-tail (no bare fallback), then unambiguous title, then lexicographically
smallest `rel` for duplicates (`vault.rs:13-32`, `640-678`; `ARCHITECTURE.md:325-343`).
Heading deep links match ATX headings case-insensitively outside fences and move caret/scroll;
missing headings open at top (`wikilink.rs:140-154`; `state.rs:8445-8466`). Block ids
(` ^id` or standalone `^id` naming previous non-blank line) jump via `#^id`
(`wikilink.rs:156-252`).
Gaps verified: escaped table pipes fail (`split_once('|')`, `wikilink.rs:22-28`); nested heading
path is one string and fails (`wikilink.rs:140-154`); `note_outgoing` ignores fragment validity
(`vault.rs:607-635`). Frontmatter link asymmetry [V]/[I]: `preview_note` excludes frontmatter
from link rewriting (`preview.rs:113-146`), but `note_outgoing` parses whole source, so property
wikilinks are indexed as links/backlinks/graph edges (`vault.rs:602-607`; `wikilink.rs:70-96`).

### 3.2 Backlinks, snippets, broken links
`Vault::reindex` rebuilds title/path maps, unique sorted `links`/`backlinks`, grouped
`broken_links` and tag index in one pass over `readable_source` (`vault.rs:444-530`). Locked
notes without session plaintext contribute no body links/tags/kanban; backlinks to them still
resolve by title/path (`vault.rs:446-450`, `596-604`). Read rail lists outgoing and backlinks
with folder-disambiguated labels and one-line snippets (`view.rs:8840-8950`;
`vault.rs:1957-1980`). Sidebar footer always shows a broken-links chip opening a cached
dashboard grouped by target, with referrer counts; click target to create missing note
(folder-aware), click referrer to open (`view.rs:853-879`, `6472-6590`; `state.rs:8431-8510`).
Existing attachment/board embeds are skipped (`vault.rs:621-629`). Headless `--check` reports
counts/broken/duplicates/skipped/depth; `--list-links` prints sorted `referrer -> target` with
`missing:`; stable exit codes 0/1/2 (`docs/compatibility.md:143-164`). Companion Blood lint
adds missing heading/block fragments, line numbers, `--json`, `--no-fragments`, compatible
`--list-links` (`docs/vault-lint.md:8-20`, 55-75).

### 3.3 Completion, picker, rename/move rewrite
Inline `[[` completion works in Write and Kanban card editor (up to 8, ranked title-prefix,
stem-prefix, title-contains, stem-contains; duplicate full-stem insert; pointer/Escape/code
rules, `state.rs:3787-3935`; `vault.rs:844-879`; `crates/muninn-ui/tests/links.rs:79-207`).
`⌘P` opens picker at caret (`state.rs:3937-3962`). `#` completion surfaces vault tags in both
editors (`state.rs:3820-3853`, `3914-3934`; `tags.rs:78-111`). No `#` heading/block completion
(`unclosed_link` rejects `#`, `wikilink.rs:127-137`), no create-new row, name-only ranking.
Rename/move prompts show referrer count and rewrite toggle (default on), preserve alias/heading,
only rewrite bare duplicates that resolved here, atomic per-file writes, report failures without
rollback (`state.rs:7069-7162`, `7540-7643`; `vault.rs:881-999`; tests `links.rs:289-405`).
Folder rename replays pre-rename resolution, canonicalizes targets, skips unsaved kanban and
reports it (`vault.rs:1001-1090`; `state.rs:7820-7935`). Case-only rename uses two-hop temp
rename (`CHANGELOG.md:577-580`). Board rename rewrites note embeds to `.excalidraw`
(`vault.rs:1455-1545`). Locked notes: unlocked locked notes re-encrypt on rename/move, but
links inside locked notes not rewritten; folder with a locked note refuses rename
(`README.md:324-328`; `vault.rs:886-891`, `952-956`).

### 3.4 Graph
`Graph::sync` creates one node per note plus tag nodes appended after notes (index
`notes.len() + ordinal`, `rel = "#tag"`), edges note→tags; note edges are undirected
deduplicated pairs from `links`, no self-edges (`layout.rs:256-306`, `341-392`, `577-663`).
Positions keyed by `rel` keep duplicates/tag reorder stable (`layout.rs:599-654`). Tag nodes
participate in physics/LOD/isolate; clicking filters sidebar (`graph_view.rs:312-364`,
`1040-1112`). Global vs Local: Local is selected note + one-hop links/backlinks (no depth) and
that set's tags (`state.rs:5132-5172`). Isolate (`I`) dims non-neighbours; find-node ranks
title exact/prefix/contains then path and selects single best (`state.rs:5083-5129`); keyboard
nav, fit/reset, drag pin, edge emphasis, dense card packing, reduced-motion settle exist
(`graph_view.rs:90-365`; `CHANGELOG.md:22-28`, `134`). Layout is deterministic: exhaustive ≤200
nodes, fixed-order grid above, orphan/hub gravity, heat/probe/wall stops; tests compare settled
positions (`layout.rs:398-507`, `690-850`, `2061-2135`; `ARCHITECTURE.md:62-85`, `184-186`).
No filter panel (tag/folder/date/orphan/attachments), groups/colors, arrows, tag co-occurrence,
or hide-tags; search doesn't filter or list matches.

### 3.5 Search
`Vault::search` is case-insensitive substring over title or full readable source, title hits
first, stable title/rel order (`search.rs:44-75`). Locked titles match; bodies only when
unlocked (`search.rs:48-51`, test). Sidebar re-scans per call with explicit no-debounce note
(~1–3 ms at 2,000 notes) and no result snippets (`view.rs:422-425`; `state.rs:3536-3547`).
Palette shares note order, adds kanban notes, actions, recents, image hits
(`state.rs:2990-3013`). OCR search is opt-in/local; derived text + line boxes live in state
home (outside vault); `search_attachments` matches text only when attachment SHA matches cache,
hides attachments only referenced by closed locked notes, returns snippet + embedding note
(`search.rs:77-128`, `171-198`; `CHANGELOG.md:37-38`). No search operators, filters, saved
searches, history, replace, or query blocks.

### 3.6 Tags and properties
Tags from frontmatter `tags`/`tag` (scalar/list, quotes, leading `#`) and body `#tag` outside
code/fences at boundary, chars letters/digits/`_`/`-`/`/`, not all digits; display keeps first
case, matching case-insensitive (`tags.rs:1-76`; shared scanner with Kanban). `tag_index` is
sorted `BTreeMap` key→first spelling+note ids; `suggest_tags` prefix-before-contains
(`vault.rs:540-589`). Read renders tags as `tag:` links; click filters sidebar (single active
tag; clears search); graph tag nodes; completion in editors (`state.rs:3565-3596`;
`preview.rs:115-146`). Frontmatter parser is minimal flat read-only: key/value, quoted escapes,
`|`/`>` scalars, lists, comments, CRLF/BOM; nested YAML ignored/preserved; no write path
(`frontmatter.rs:1-14`, `25-110`; `docs/compatibility.md:52-64`). Read Properties panel (v0.22.1)
shows leading frontmatter collapsibly in file order, wrapping values, tag chips, clickable
wikilinks, visibility Properties/Hidden/Raw YAML; never modifies bytes
(`CHANGELOG.md:9-13`; `view.rs:8195-8280`). Kanban linked-page metadata reads flat keys
(`kanban/metadata.rs:6`).

### 3.7 Organization, daily notes, templates
Only `.md` files are notes; scan to 12 levels skipping dot-dirs; non-UTF-8/unreadable skipped and
counted (`vault.rs:9-11`; `docs/compatibility.md:30-34`). Sidebar folder groups, collapse,
drag-move, new note/folder, rename/move/delete, duplicate-copy menu action, vault index page,
`--check` depth warning (`view.rs:400-520`, `4018`; `CHANGELOG.md:557-565`, vault index entry).
Boards `.excalidraw` are files, not notes (`ARCHITECTURE.md:239-248`). Template = one global
`settings.json` string (default empty, clamped) prepended verbatim to new notes; outside vault
and sync; no template files/variables/per-folder (`settings.rs:184-196`, `999`, `1097`;
`state.rs:8097-8112`). Daily notes feature absent: only Insert date/time at caret
(`insert_date.rs:1-10`, `70-95`) and Kanban `@[[YYYY-MM-DD]]`/`link-date-to-daily-note`
convention that creates missing note like any link (`docs/kanban-format.md:164`, `327`;
`vault/Daily Notes.md` is ordinary note). No saved searches/query blocks/dataview.

### 3.8 Orphans, duplicates, embeds
Duplicates = case-insensitive title collisions; detected/disambiguated in labels/rail/graph,
reported by `--check` and companion lint, distinct graph nodes (`vault.rs:809-834`;
`layout.rs:599-602`). No merge or in-app duplicate dashboard. Orphans exist only as layout mask
(kept near main cluster) and faint degree-0 dots; no list/filter/`--check` orphan count
(`layout.rs:398-507`; `graph_view.rs:916-928`). Attachment embeds `![[pic.png]]` become inline
Markdown images; other files/board embeds become placeholders with Open;
`attachment_path` resolves note folder→root→scanned folders by path/basename, refuses
`..`/absolute; attachments not in note index (`preview.rs:156-310`, `342-394`;
`ARCHITECTURE.md:200-205`). `![[Note]]` is **not** transclusion—rewrites as ordinary link
(`preview.rs:273-274`, test `531-532`); no heading/block embeds. Board elements link via
Excalidraw `link` = `muninn://note/<stem>` but are not in links/backlinks/graph
(`board_note_link.rs:1-16`; `board/link.rs:32-64`; `ARCHITECTURE.md:286-294`).

## 4. Competitive baseline table

Live-validated public feature summary 2026-12-30; sources §11. Severity: P0 trust/data
integrity/core linking; P1 table-stakes; P2 polish/differentiation.

| Capability | Leaders (validated 2026-12-30) | Muninn | Severity | Notes |
| --- | --- | --- | --- | --- |
| Wikilinks/aliases/headings/blocks | Obsidian, Logseq, Roam, SiYuan, Dendron, Foam | **Exists + edges** | P0/P1 | Table `\|` and nested headings fail; fragments unvalidated (`wikilink.rs:22-35`, `140-154`; `vault.rs:607-635`). Foam explicitly supports `[[wikilink\|alias]]`, block IDs, section diagnostics. |
| Backlinks with context | Obsidian, Logseq, Roam, SiYuan, Foam, Trilium, Anytype | **Partial** | P1 | Rail + first-line snippet; no per-link contexts, block backlinks, filters (`view.rs:8840-8950`). Foam Connections shows each source line. |
| Unlinked mentions | Obsidian, Logseq, SiYuan, Roam | **Missing** | P1 | No plain-text mention scan/link action. |
| Link completion/picker | Obsidian, Logseq, SiYuan, Roam, RemNote, Foam | **Partial** | P1 | `[[` + `⌘P`; no `#` heading/block completion, create-new, context ranking (`state.rs:3787-3962`). |
| Broken-link dashboard/lint | Obsidian, SiYuan, Foam, Logseq | **Partial** | P1 | Cached dashboard/create/open + CLI; no fragment rows; companion Blood lint covers (`view.rs:6472-6590`; `docs/vault-lint.md:8-20`). Foam has orphan/placeholder panels + lint JSON. |
| Rename/move link rewrite | Obsidian, Foam, Dendron | **Strong** | P2 | Prompt/rewrite, folder replay, case-safe, alias/heading preserved; locked and board-note-link gaps (`vault.rs:942-1090`). |
| Graph global/local, tags as nodes | Obsidian, Logseq, Foam, SiYuan, Trilium maps, Roam, Anytype | **Partial** | P1 | Deterministic layout, 1-hop local, tags, isolate, find-node; no depth/filters/groups/orphans (`layout.rs:577-663`; `state.rs:5132-5172`). Obsidian Graph: search-syntax filter, tags/attachments/existing-only/orphans toggles, color groups, arrows, forces, local depth. |
| Graph filtering / find results | Obsidian, Logseq, SiYuan, Foam, Anytype | **Missing** | P1 | Single-best find only; no match list/typedef filters. Anytype has Type filters, link-vs-property edge toggles, arrows, orphan toggle, match highlight/cycle. |
| Full-text search quality | Obsidian, Logseq, SiYuan, Anytype, AppFlowy, Trilium | **Partial** | P1 | Substring scan, no sidebar snippets/highlighting; Obsidian shows context/sort/recent/explain; Trilium saved searches. |
| Search operators/filters | Obsidian, Logseq, SiYuan | **Missing** | P1 | Only one tag filter. Obsidian: `file:`, `path:`, `content:`, `tag:`, `line:`, `block:`, `section:`, `task:`, `[prop:value]`, phrases, `OR`, parentheses, negation, regex, `query` block. |
| Image OCR search | Capacities Pro, add-ons | **Exists (local niche)** | P2 | Local opt-in OCR, SHA cache, locked-aware, line boxes (`search.rs:77-128`). Capacities Pro reads screenshot/whiteboard/handwriting/PDF text; local privacy is differentiator. |
| Tags: pane/hierarchy/rename/merge | Obsidian, Logseq, SiYuan, Trilium, Anytype, Foam, Capacities | **Partial** | P1 | Index/completion/filter/graph; no pane/tree, merge, multi-tag Boolean, colors (`tags.rs`; `state.rs:3565-3596`). Foam hierarchical tags/Tag Explorer; Logseq DB tag classes. |
| Properties/typed metadata | Obsidian, Anytype, Capacities, Tana, Logseq DB, Reflect, AppFlowy, Foam | **Partial read-only** | P1 | Flat parser + Properties panel; no edit/types/query (`frontmatter.rs`; `view.rs:8195-8280`). Obsidian typed/editable/renamable/searchable/template-merge; nested props also unsupported there. |
| Embeds/transclusion | Obsidian, Logseq, Roam, RemNote, SiYuan, Dendron, Foam | **Partial attachments** | P1 | Inline images/placeholders; no `![[Note]]`/heading/block transclusion (`preview.rs:156-310`). Foam/Logseq/RemNote/Obsidian embed notes/blocks/portals. |
| Daily notes | Obsidian, Logseq, Roam, Reflect, Capacities, Tana, SiYuan, Anytype, Foam | **Missing** | P1 | Date insert only; Kanban date convention (`insert_date.rs`; `docs/kanban-format.md:164`). Obsidian core plugin: configurable folder/date format, template, date-property links. |
| Templates | Obsidian, Foam, Logseq, SiYuan, Capacities, Anytype, Dendron | **Partial** | P1 | One settings string, prepended verbatim, outside sync (`state.rs:8097-8112`). Obsidian template folder + `{{title}}/{{date}}/{{time}}`, property merge; Foam `.foam/templates` variables/JS. |
| Saved searches/queries/live views | Obsidian Bases + `query`/Dataview, Foam Queries, Logseq queries, SiYuan SQL, Trilium saved search, Tana/Anytype | **Missing** | **P1 (raised)** | No saved queries/live blocks. Obsidian Bases core (`.base` or embedded code block, filters/formulas, table/cards/kanban/list, edit from table); Foam `foam-query`/`foam-query-js`. |
| Contextual link suggestions | Obsidian, Roam/Logseq | **Missing** | P2 | Completion name-only. |
| Orphan/duplicate/unused hygiene | Obsidian, Foam, SiYuan, Trilium | **Partial** | P1 | Duplicates detected/reported; no orphan/duplicate dashboard, merge, unused attachment (`vault.rs:809-842`). Foam orphan/placeholder panels and ambiguity diagnostics. |
| Note/folder organization | All peers | **Exists** | P2 | Folders/collapse/drag/folder ops/vault index; no saved views (`view.rs:400-520`). |
| Local-first plain files, no DB | Obsidian, Foam, Dendron (maintenance), Reflect Open, Logseq OG | **Exists (strength)** | — | Only `.md` notes, derived indexes, atomic writes, no side note DB (`ARCHITECTURE.md:3-7`, `176-205`). Logseq DB/SiYuan/Trilium/Anytype are DB/object stores; Reflect Open is new local-Markdown peer. |

## 5. Where Muninn falls short

### P0 — correctness/trust
1. **Escaped pipes in tables break links [V]:** `[[Note\|alias]]` resolves target `Note\`
   (`wikilink.rs:22-28`); Foam explicitly supports this form [W].
2. **Nested heading paths & heading/block completion [V]:** `[[Note#H1#H2]]` fails
   (`wikilink.rs:29-35`, `145-154`); `#` disables completion (`wikilink.rs:127-137`). Obsidian
   Canvas/Foam/Logseq treat headings/blocks as first-class [W].
3. **Board note links outside graph and stale on rename [V]:** `muninn://note/...` is written
   in Excalidraw `link` (`board/link.rs:32-64`); note rename/move rewrites only `.md` links
   (`vault.rs:957-999`; `state.rs:7127-7162`), unlike board rename which rewrites note embeds
   (`vault.rs:1455-1545`). Not in backlinks/graph.
4. **Missing fragments invisible in-app [V]:** `[[Note#Missing]]` counts resolved, creates
   backlink/edge, opens at top silently (`vault.rs:607-635`; `state.rs:8445-8466`). Only
   external Blood lint catches it (`docs/vault-lint.md:8-20`).

### P1 — table-stakes PKM gaps
5. **Search lacks query language and context [V]:** substring only (`search.rs:44-75`); no
   sidebar snippets (`state.rs:3536-3547`); no operators/negation/phrase/property/orphan
   predicates, saved searches, history, query blocks. Obsidian Search documents rich operators,
   property queries, regex, context/sort/recent and embeddable `query` blocks; Foam Queries
   embeds live lists/tables/counts; Trilium has Saved Search notes [W].
6. **Graph lacks analysis controls [V]:** no tag/folder/orphan/hide-tags filters, local depth,
   groups/colors, or match list; tag click leaves graph to filter sidebar. Obsidian Graph has
   search-syntax filters, toggles, color groups, arrows/forces/depth; Anytype has edge/type/
   orphan toggles and match cycling [W].
7. **No unlinked mentions [V]:** can show existing links but not plain-text title mentions;
   backlinks show only first context line. Obsidian/Logseq/SiYuan/Foam surface contexts [W].
8. **Tags not a taxonomy [V]:** one active tag, setting it clears search
   (`state.rs:3565-3576`); no pane/tree, rename/merge, multi-tag AND/OR/negation, colors;
   hierarchical `/` is lexical only. Foam hierarchical tags; Logseq DB tag classes; Obsidian
   tags/property workflows [W].
9. **Properties read-only/unqueryable [V]:** must edit raw YAML in Write; no typed property
   editing, rename, property search/filter, or property-driven views. Obsidian Properties are
   typed/editable/renamable/searchable/template-merged; nested properties are also unsupported
   there, so typed editing/querying is the gap, not nested YAML [W].
10. **No note transclusion [V]:** `![[Note]]` is ordinary link (`preview.rs:273-274`); no
    heading/block embeds. Foam/Logseq/RemNote/Obsidian/SiYuan embed notes/blocks/portals [W].
11. **No daily notes or vault templates [V]:** date insert is not a daily-note workflow;
    single settings-string template outside sync, no variables/folders
    (`state.rs:8097-8112`; `settings.rs:999`). Obsidian Daily notes/Templates core plugins, Foam,
    Reflect, Capacities, Logseq, Tana, Anytype, SiYuan all ship daily-note flows [W].
12. **Hygiene incomplete [V]:** no orphan list/filter, duplicate merge, unused-attachment
    report, bulk broken-link repair, or broken-link context. Foam has Orphans/Placeholders
    panels and ambiguity diagnostics; duplicate merge remains plugin/script territory even for
    leaders—an opportunity [W].
13. **Live queries/views now table stakes [W]:** Obsidian Bases core plugin (`.base`/embedded,
    filters/formulas/views/editing) and Foam Queries raise item 15 from P2 to P1.

### P2 — differentiation/polish
14. **Frontmatter-link contract consistency [V]/[I]:** property wikilinks indexed but excluded
    from Read body rewrite; test/document and guard rename rewriting.
15. **Tag colors/graph grouping:** Kanban `tag-colors` exists but no editor; app-wide colors
    could connect graph/sidebar/Kanban.
16. **Query blocks/live views (raised to P1):** deterministic in-vault tables/lists for
    tags/links/orphans/tasks, no plugin sandbox/side DB.
17. **In-memory search/mention cache:** lowercased/tokenized source keyed by `Vault::revision`,
    no persisted DB; useful at 10k notes.
18. **Block-id preview/embeds:** ` ^id` parsed/jumpable but not hidden/transcluded in Read;
    Foam hides markers and embeds blocks.

## 6. What Muninn can do better / differentiate

- **Plain files + deterministic graph:** promise portable `.md` vaults (unlike SiYuan/Trilium/
  Anytype/Logseq DB) and reproducible layout (same vault/order → same settled positions,
  `ARCHITECTURE.md:176-186`; `layout.rs:2061-2135`). Protect with tests; surface stable layout
  and exports. Reflect Open is a closer local-Markdown peer but lacks deterministic graph
  guarantees.
- **Privacy-aware index:** per-note encryption integrated into links, tags, search, graph text
  and OCR attachment visibility (`vault.rs:446-450`, `596-604`; `search.rs:77-128`; README
  `317-328`). Preserve this when adding unlinked mentions, transclusion, queries, and
  suggestions; competitors with AI/cloud backends generally cannot match locked-note exclusion.
- **Zero-plugin built-ins with CLI parity:** implement deterministic query/link semantics in
  `muninn-core` and expose `--check`/`--list-links` plus additive `--lint --json`, instead of
  requiring Dataview/Templater/JS plugins. Obsidian/Foam show demand; Muninn can win on
  predictability and CI/scriptability.
- **Performance headroom:** graph already handles 2,000 notes bounded with grid/LOD; caches
  (`broken_links`, `tag_index`, `revision`) are ready for an in-memory search/mention index.
- **Local OCR search:** privacy-preserving image text search (SHA-validated cache outside
  vault, locked-aware) can extend to PDF attachments; Capacities Pro offers OCR [W], so
  differentiate on local/private/no-network, not OCR existence.
- **Cross-surface consistency:** shared core/UI across desktop/web/Android means parser/lint/
  search semantics are identical everywhere.

## 7. Recommended fixes & QoL features

Respect invariants: file is source of truth; no side database (in-memory keyed by revision or
existing XDG state-home caches only); atomic writes; preserve unknown bytes; locked content
never leaks; deterministic graph; no frontmatter rewrite through flat reader.

**Correctness**
- **KM-1 Table-escaped alias parsing (S).** Understand `\|` as literal alias separator; record
  escape style so preview and `rewrite_inbound_links` preserve it. *Accept:* `[[Note\|Alias]]`
  resolves/backlinks, rename → `[[New\|Alias]]`, `--list-links` clean, tests in wikilink/
  preview/vault/links.
- **KM-2 Nested heading fragments (S).** Resolve `[[Note#H1#H2]]` against heading hierarchy
  case-insensitively outside fences, disambiguating duplicate text; update `jump_offset`.
  *Accept:* Write caret/Read scroll lands deepest heading; fenced/frontmatter ignored; tests.
- **KM-3 Built-in lint cache (M).** Rebuild in `reindex`: missing links/fragments, duplicates,
  orphans, unused attachments. New additive `--lint [--json]` + dashboard tabs; do not change
  `--check`/`--list-links` contract (`docs/compatibility.md:143-164`). *Accept:* fragment rows
  with referrer+line; deterministic JSON; companion Blood stays compatible.
- **KM-4 Board note-link retargeting (M).** On note rename/move, rewrite `muninn://note/<old>`
  in `.excalidraw` via `Board` atomic save/conflict rules; optional read-only "Linked from
  boards" rail section (not graph nodes). *Accept:* rename/move updates elements, conflict
  prompt honored, failure reported, tests.
- **KM-5 Pin frontmatter-link contract (S).** Document/test whole-source link indexing (property
  links in backlinks/graph/rename) and quote-preserving rewrite. *Accept:* `related: "[[T]]"`
  appears in backlinks, rename keeps quoting/YAML bytes, `--list-links` matches lint fixture.
- **KM-20 Link diagnostics/ambiguity repair (S/M).** Surface ambiguous duplicate-title target
  and suggest path-qualified fixes (Foam-style), plus missing-fragment suggestions in completion
  popup. *Accept:* cached diagnostics list, one-click rewrite reuses rewrite engine, tests.

**Search/linking**
- **KM-6 Search operators (M).** Core grammar: phrases, `-term`, `tag:`, `path:`, `file:`,
  `in:body|title`, `has:link`, `is:orphan`, `prop:key`; shared sidebar/palette; hint popover.
  *Accept:* operator tests, deterministic ordering, locked rules preserved, no side DB.
- **KM-7 Snippets/highlighting (S).** Query-aware excerpt + match range in sidebar/palette.
  *Accept:* Unicode-safe snippet tests (case-fold length changes), no extra full scan/frame.
- **KM-8 In-memory search/mention cache (M).** Lowercased/tokenized text on revision, memory
  budget, no disk. *Accept:* p95 keystroke <~16 ms at 2k notes; cached equals uncached results.
- **KM-9 Saved searches (S/M).** Named queries in `settings.json` (document sync caveat) or
  marked vault Markdown; save from sidebar/palette, list/remove. *Accept:* round-trip, corrupt
  entries ignored like settings, keyboard accessible.
- **KM-10 Completion upgrades (S/M).** Complete `#heading`/`^block`, add "Create note …" row,
  optionally prefer linked/backlinked notes. *Accept:* Write + Kanban card keyboard/pointer
  tests; code fences ignored; valid inserted syntax; lock rules unchanged.
- **KM-11 Unlinked mentions (M).** Scan other readable notes for title/stem outside code/
  existing links/frontmatter; context rows + "Link" (wrap occurrence) / "Ignore"; cached per
  revision; locked/Unicode aware. *Accept:* one-click links refresh index with atomic save;
  no code false positives; duplicate/locked tests.

**Graph/tags/metadata/PKM**
- **KM-12 Graph filters/controls (M).** Tag/folder filters, hide tags/orphans, Local depth
  1–3; reuse deterministic layout for visible subset (prefer keeping positions; explicit
  relayout), persist prefs in settings. *Accept:* deterministic snapshots, keyboard/a11y,
  bounded depth, no existing-layout regressions.
- **KM-13 Graph search result list (S).** Ranked notes+tags list navigable Up/Down/Enter with
  match count. *Accept:* keyboard/pointer tests, phone fit, no per-frame scan.
- **KM-14 Hygiene panel (M).** Tabs: Orphans, Duplicates (rename/merge-canonical→rewrite+trash),
  Unused attachments (reveal/trash), Broken fragments, Unlinked mentions; cached lint. *Accept:*
  actions use atomic/trash/rewrite machinery, confirmations, no note loss, tests.
- **KM-15 Tag workspace (M).** Sidebar tag pane with `/` hierarchy/counts; multi-tag
  include/exclude chips; rename/merge with rewrite preview (body + frontmatter tags, preserve
  unsupported YAML or refuse); colors in settings. *Accept:* rename updates graph/sidebar/
  search; locked limits honored; tests.
- **KM-16 Properties editing & filtering (M/L).** Edit Properties panel by line-splice only
  (preserve unknown YAML/comments/order, atomic save, conflict guard); typed display for tags/
  links/dates/numbers/checkboxes; property rename + `prop:` filter; nested YAML remains
  read-only. *Accept:* byte-level round-trip tests; locked handling; compatibility doc migration.
- **KM-17 Daily notes & vault templates (M).** Daily folder/name/date format (English ASCII
  filenames per README localization) + open/create today; templates as vault Markdown files
  with `{{title}}/{{date}}/{{time}}` + property merge, fallback to settings string; date
  properties optionally link to daily notes. *Accept:* atomic creation, host clock/rollover,
  missing template folder tolerated, rename/move rules, variable/merge tests.
- **KM-18 Note transclusion (L).** Read-only `![[Note]]`, `![[Note#Heading]]`,
  `![[Note#^block]]` with depth cap/cycle guard, lock awareness, source affordance; Write raw.
  *Accept:* nested/cycle safe, locked never decrypted, preview snapshots/perf tests.
- **KM-19 Deterministic query blocks/live views (L, P1).** Fenced `muninn-query` or `.base`-style
  YAML view using KM-6 grammar rendered as live read-only table/list/count; no execution
  sandbox or side DB. *Accept:* deterministic order, unknown blocks untouched, tag/link/orphan/
  task/property tests; parity reference Obsidian Bases/Foam Queries.

## 8. Suggested roadmap slices

- **Next release (~v0.23):** KM-1, KM-2, KM-4, KM-5, KM-7, KM-13, KM-20; update architecture/
  compatibility docs and CLI parity tests. Correctness-first, no storage-contract changes.
- **30–90 days:** KM-3 (`--lint`/dashboard), KM-6 operators, KM-8 cache, KM-9 saved searches,
  KM-10 completion, KM-12 graph filters/depth, KM-11 unlinked mentions, KM-14 read-only hygiene,
  KM-15 phase 1 (tag pane/multi-tag); design spike for KM-19 grammar shared with KM-6. Include
  keyboard/a11y and graph snapshot tests.
- **90–180 days:** KM-19 live query views, KM-15 phase 2 (tag rename/merge/colors), KM-16
  property editing/rename/`prop:`, KM-17 daily notes/templates, KM-18 transclusion, KM-14
  duplicate merge/unused cleanup, board-link rail, PDF OCR reuse if model/cache policy allows.
  Experimental pre-1.0 surfaces need migration notes (`docs/compatibility.md:258-267`).

## 9. Risks / tradeoffs and open questions

- **Frontmatter writes:** current contract promises read-only reader/byte preservation
  (`docs/compatibility.md:52-64`). KM-16 must be line-splice with refusal for unsupported
  shapes; update contract with migration notes; locked/sync conflicts interact.
- **CLI contract:** `--check`/`--list-links` flags/output/exit codes stable at 1.0
  (`docs/compatibility.md:143-165`). Add `--lint`/JSON rather than changing exit semantics.
- **Determinism vs graph filters:** re-laying filtered subsets breaks spatial memory/snapshots.
  Prefer visibility filtering over settled positions; explicit relayout option; persist UI prefs.
- **Unlinked mention false positives:** common titles, code, headings, aliases, Unicode case
  fold offsets; need ignore list, careful matching, lock privacy, per-frame caching.
- **Transclusion:** cycles, depth, locks, live edits, performance; keep Read-only + depth cap.
- **Board links:** `.excalidraw` are not notes; retargeting + read-only rail list beats adding
  board elements as graph/note nodes.
- **Templates/daily storage:** settings outside vault/sync; vault template files sync but keep
  English ASCII dates per locale policy (`README.md:228-236`).
- **Live source caveat:** competitor details are vendor-doc validated on 2026-12-30; secondary
  sources marked; re-check before marketing parity claims.
- **Open questions:** index frontmatter links or exclude to match preview? Tag hierarchy
  ancestor semantics? Prompt on duplicate resolution? Graph nodes for attachments/boards?
  Minimal operator set for 80% users (`tag:`, `path:`, `-`, phrase, `is:orphan`)? Saved searches
  in syncable vault Markdown vs host-local settings?

## 10. Evidence / source list

**Muninn [V]:** `README.md:22-25`, `51-54`, `66-69`, `228-236`, `238-261`, `278-308`,
`317-328`; `ARCHITECTURE.md:3-7`, `49-61`, `62-85`, `176-205`, `239-248`, `286-294`,
`320-343`; `docs/compatibility.md:16-24`, `30-64`, `92-110`, `143-165`, `237-267`;
`docs/vault-lint.md:8-20`, `52-83`; `docs/kanban-format.md:164`, `327`;
`CHANGELOG.md:9-13`, `22-28`, `37-38`, `134`, `557-580`, `1110-1112`, `1180-1183`.
`crates/muninn-core/src/wikilink.rs:21-96`, `98-138`, `140-167`, `169-252`, `254-281`,
`323-406`, `427-590`; `vault.rs:9-39`, `60-128`, `444-530`, `540-589`, `591-678`,
`694-834`, `836-879`, `881-1090`, `1455-1545`, `1957-1980`; `search.rs:44-75`, `77-128`,
`171-198`, `200-419`; `tags.rs:1-111`, `113-226`; `frontmatter.rs:1-14`, `25-110`;
`preview.rs:92-146`, `156-310`, `342-394`, `430-450`, `579-655`; `note.rs:22-54`, `107-130`.
`crates/muninn-graph/src/layout.rs:256-306`, `341-392`, `398-507`, `577-663`, `690-850`,
`2061-2135`, `3125-3176`. `crates/muninn-ui/src/graph_view.rs:76-105`, `312-364`, `385-428`,
`640-745`, `910-970`, `1040-1112`, `1180-1390`, `1520-1760`; `state.rs:2990-3013`,
`3412-3428`, `3536-3596`, `3602-3628`, `3787-3962`, `5070-5172`, `7069-7205`, `7540-7740`,
`7820-7935`, `8089-8112`, `8429-8466`, `8486-8510`; `view.rs:400-560`, `662-760`, `853-879`,
`2440-2507`, `4018`, `6472-6590`, `7729-7817`, `8195-8280`, `8840-8950`;
`insert_date.rs:1-10`, `70-95`; `settings.rs:184-196`, `999`, `1097`, `1337-1340`;
`board_note_link.rs:1-16`; `crates/muninn-core/src/board/link.rs:32-64`. Tests:
`crates/muninn-ui/tests/links.rs`, `note_tags.rs`, `note_template.rs`, `read_frontmatter.rs`,
`graph_layout.rs`, `graph_keyboard.rs`, `graph_motion.rs`, `kanban_dates.rs`, board link tests.
Sample `vault/` tutorial notes.

**Competitor baseline (live W, 2026-12-30):** detailed findings, revisions and URLs are in §11.

## 11. Live web validation (2026-12-30)

**Method.** After the initial local-only draft, targeted `websearch`/`webfetch` calls were made
on **2026-12-30** against official vendor docs/READMEs/marketplaces plus labelled
secondary/aggregator results. No account, login, or live app trial was used; no pricing audit.
Points from secondary sources are marked **(secondary)** and not treated as contracts.

**What changed vs the local-only draft (revisions applied above):**
1. **Reflect:** now **Reflect Open** (official site): open-source, local Markdown files in a
   chosen folder, daily notes, backlinks/graph, search, iCloud Drive/Git sync, optional AI via
   own API key, capture/voice memos; Classic maintained. No longer only a hosted closed app.
2. **Obsidian:** **Bases is a core plugin** (`.base` files or embedded base code blocks,
   filters/formulas, table/cards/kanban/list views; Map requires Maps plugin; official docs).
   Search has rich operators, property `[key:value]` queries, regex, phrases/OR/parentheses/
   negation, sort orders, recent searches, context and embeddable `query` blocks. Properties
   are typed/editable/renamable/searchable/template-merged; nested properties and Markdown in
   properties are explicitly unsupported. Canvas is core (JSON Canvas `.canvas`, heading/block
   narrowing, groups/directed labeled connections; text-only cards do not enter backlinks).
   Graph has search-syntax filters, tags/attachments/existing-only/orphans toggles, colored
   groups, arrows, forces and local depth. Daily notes/Templates are core plugins with folder/
   date formats, template files and `{{title}}/{{date}}/{{time}}`. Saved/live queries raised to
   P1; KM-19/KM-20 added/adjusted.
3. **Foam (understated in draft):** official marketplace lists **Foam Queries**
   (`foam-query`/`foam-query-js`), block IDs/`[[note#^blockid]]`, note/section/block embeds,
   escaped-pipe aliases `[[wikilink\|alias]]`, hierarchical tags/Tag Explorer, Orphans and
   Placeholders panels, ambiguous-wikilink diagnostics, templates, daily notes, rename link
   sync, Connections panel with source lines, CLI/JSON/lint (CLI detail secondary). Raises
   query/embed/hygiene bar and directly validates Muninn's P0 escaped-pipe gap. Still VS
   Code-only, MIT/free, no official standalone/mobile.
4. **Logseq:** main app is **DB version in public beta** (SQLite-canonical; official README
   warns data loss possible; sync/RTC/mobile alpha; Sync/RTC/Publish paid/self-hostable). DB
   graphs: unified page/block nodes, `[[...]]`, Linked/Unlinked References, typed properties
   (Text/Number/Date/DateTime/Checkbox/Url/Node), tags as classes with inherited properties/
   supertags/parent hierarchy, journals/daily notes, simple/advanced queries, node embeds,
   editable tables/views, templates, tasks, MCP/CLI. Secondary reports (Dec 2026) put releases
   around 2.0.4, whiteboards temporarily absent in DB graphs, and Markdown Mirror one-way
   (DB→files); OG remains file-based line. Draft "DB transition in public development" revised.
5. **Tana:** official Tana Outliner docs describe it as a separate product from Tana's agentic
   meeting platform; retains Supertags/typed fields/templates/collections/inheritance, daily
   scratchpad/journal, live search nodes/dashboards, AI/voice/MCP; hosted outliner, not files.
6. **Dendron:** official README states maintenance-only, active development ceased; still
   VS Code local Markdown hierarchy/lookup/note refs/embeds/backlinks/graph/schemas/refactor.
   Lower competitive threat; local-file reference only.
7. **Anytype:** 2026 docs Graph has edge arrows, link-vs-property edge toggles, show-unlinked/
   orphans, filter by Types, search highlight/cycle; data model encrypted object DB with Types/
   Properties/Queries/Collections/templates, not Markdown; terminology evolving
   (Channels/Spaces).
8. **Capacities:** official product page confirms object types/properties/templates/multiple
   views, bidirectional links/backlinks/graph/system tags, daily notes/quick capture/timeline,
   whiteboards, AI assistant/connectors and Pro OCR of screenshots/whiteboards/handwriting and
   PDFs; cloud-hosted EU with TLS/encryption and full Markdown/CSV/media export (offline listed
   in app metadata). Local OCR is privacy differentiator, not OCR moat.
9. **TriliumNext:** official docs list SQLite storage, note tree, labels/relations attributes,
   Relation Map/Note Map, **Saved Search** note type, templates, Collections (Table/Calendar/
   Kanban/etc.), revisions, protected notes, OCR, AI/MCP. Its graph is relation/note maps, not
   an Obsidian-style global link graph; revised.
10. **SiYuan:** official README confirms block refs/two-way links, custom attributes, SQL query
    embed, `siyuan://`, database table views with relations/rollups, flashcards, AI, PDF
    annotation, OCR, templates, plugins, sync via paid cloud/own S3/WebDAV; stores own
    block-tree `.sy` format, not plain `.md`.
11. **RemNote/AppFlowy/Roam:** RemNote official pages confirm Portals (live transclusion),
    search portals, backlinks, AI flashcards from PDF/PPT/Word/YouTube; AppFlowy positions as
    self-hosted AI workspace/Notion alternative with database views/relations/rollups/formulas/
    wikis, not plain Markdown; Roam official site still networked-thought outliner with daily
    notes, block refs/embeds, backlinks/graph/queries (2026 query tweaks in social/secondary).
    No foundational table change.

**Confirmed priorities:** heading/block links, transclusion, typed properties, daily notes,
templates, queries/live views and graph filters are table stakes among leaders; Foam's escaped
pipe/block IDs and Obsidian Canvas heading/block narrowing strengthen P0/P1 parser/completion
findings; Obsidian Graph/Anytype Graph confirm graph controls are P1 while Muninn's deterministic
layout/tag-node model remains distinctive; Bases core + Foam Queries make KM-19 P1; Obsidian
Canvas and Muninn board links confirm retargeting/read-only board references matter, while
Canvas text-cards not entering backlinks shows careful scoping is normal. Muninn's sharpest
position remains **plain `.md` files + deterministic graph + encrypted locked notes excluded
from index/search/OCR + no plugin/JS runtime + local OCR**; **Reflect Open** is the closest new
local-Markdown peer to watch.

**Sources accessed 2026-12-30:**
- Obsidian: https://obsidian.md/help/bases , https://obsidian.md/help/bases/views ,
  https://raw.githubusercontent.com/obsidianmd/obsidian-help/master/en/Bases/Introduction%20to%20Bases.md ,
  https://raw.githubusercontent.com/obsidianmd/obsidian-help/master/en/Plugins/Search.md ,
  https://raw.githubusercontent.com/obsidianmd/obsidian-help/master/en/Plugins/Graph%20view.md ,
  https://raw.githubusercontent.com/obsidianmd/obsidian-help/master/en/Editing%20and%20formatting/Properties.md ,
  https://raw.githubusercontent.com/obsidianmd/obsidian-help/master/en/Plugins/Canvas.md ,
  https://raw.githubusercontent.com/obsidianmd/obsidian-help/master/en/Plugins/Daily%20notes.md ,
  https://raw.githubusercontent.com/obsidianmd/obsidian-help/master/en/Plugins/Templates.md .
  Secondary Bases timeline: https://notionist.app/obsidian-bases , https://vaultorial.com/obsidian-bases .
- Logseq: https://raw.githubusercontent.com/logseq/logseq/master/README.md ,
  https://raw.githubusercontent.com/logseq/docs/master/db-version.md ,
  https://github.com/logseq/logseq ; secondary: https://logseq.org/guide/logseq-db ,
  https://listlis.com/blog/logseq-og-vs-database ,
  https://logseq.io/page/e87c7359-51f7-44fe-87b3-4a0cd9f2dee3/695feeec-88be-4c5b-8bf2-572513c2f730 ,
  https://gitclear.com/open_repos/logseq/logseq/release/2.0.4 .
- Anytype: https://doc.anytype.io/anytype-docs/advanced/feature-list-by-platform/graph.md ,
  https://doc.anytype.io/anytype/features/graph.md , https://anytype.app ,
  https://anytype.app/llms.txt ; secondary terminology: https://ivgraph.com/journal/anytype-vs-notion .
- Reflect: https://reflect.app , https://github.com/team-reflect/reflect-open ,
  https://reflect.academy/how-to-use-reflect .
- Capacities: https://capacities.io/product , https://capacities.io/daily-notes ,
  https://capacities.io/about/facts , https://docs.capacities.io/reference/backlinks .
- Heptabase: https://heptabase.com/en/learn/basics ,
  https://heptabase.com/en/learn/basics/links-and-backlinks , https://heptabase.com/roadmap ,
  https://support.heptabase.com/en/articles/17060792-heptabase-mcp-tool-reference ,
  https://support.heptabase.com/en/articles/14715462 .
- Tana: https://outliner.tana.inc/help/getting-started ,
  https://outliner.tana.inc/learn/features/supertags .
- Foam: https://marketplace.visualstudio.com/items?itemName=foam.foam-vscode ,
  https://docs.foam.md/getting-started/get-started-with-vscode ,
  https://mintlify.wiki/foambubble/foam/features/daily-notes ,
  https://github.com/foambubble/foam/blob/main/docs/user/index.md ; secondary CLI:
  https://16idc.com/en-us/provider-detail/foam .
- TriliumNext: https://docs.triliumnotes.org/user-guide/feature-highlights ,
  https://github.com/TriliumNext/Trilium/wiki/attributes ,
  https://github.com/TriliumNext/Trilium/wiki/note-map ,
  https://github.com/TriliumNext/Trilium/releases/tag/v0.109.0 .
- SiYuan: https://github.com/siyuan-note/siyuan/blob/master/README.md ,
  https://opensourcesoftware.ai/projects/siyuan ; secondary: https://everydev.ai/tools/siyuan ,
  https://pyshine.com/siyuan .
- Roam: https://roamresearch.com/ ,
  https://16idc.com/en-us/provider-detail/roam-research ; secondary/social:
  https://x.com/RoamResearch , https://thesunrisedigest.com/focus/roam-research-review-2026/ .
- RemNote: https://www.remnote.com/feature/portals ,
  https://help.remnote.com/en/articles/6030776-backlinks ,
  https://help.remnote.com/en/articles/6030742-portals ,
  https://help.remnote.com/en/articles/7231624-search-portals ; secondary:
  https://note.com/aquaforest/n/n921db342677c?hl=en .
- AppFlowy: https://appflowy.com/ ,
  https://appflowy.com/blog/best-self-hosted-notion-alternatives ,
  https://github.com/AppFlowy-IO/AppFlowy/releases/tag/0.16.0 .
- Dendron: https://raw.githubusercontent.com/dendronhq/dendron/master/README.md ,
  https://wiki.dendron.so/ , https://www.dendron.so/ .

*Method note:* competitor statements are public-feature characterizations validated by these
URLs as of 2026-12-30, not a live-verified 2026 feature or pricing audit.

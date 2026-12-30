# Competitive landscape, positioning, and strategic roadmap

**Report:** 08 — Competitive landscape, user segments, positioning, and "next level" roadmap
**Repo state:** Muninn `0.22.1` on `main` (`Cargo.toml` workspace version)
**Audience:** product, design, and engineering leadership

---

## 1. Scope & method

This report maps the Markdown/note/PKM market around Muninn and turns it into positioning and roadmap recommendations.

- **Method.** The first version was local-only (prior knowledge, no web). A targeted **live web validation pass on 2026-12-30** then checked major 2025–2026 changes, late-2026 pricing roughs, and community pain points; results and source URLs are in **§11 Live web validation (2026-12-30)** and are folded into the tables and recommendations below. Pricing remains a volatile rough; confirm before external publication.
- **Muninn claims cite this repository:** `README.md`, `ARCHITECTURE.md`, `docs/compatibility.md`, `CHANGELOG.md`, `PRIVACY.md`, `docs/store-listing.md`, `docs/android.md`, `docs/web.md`, `docs/research/android/*`, `docs/rich-markdown-findings.md`, and source modules.
- Competitor notes cover stable shape (what the app is, who it serves, architecture, characteristic trade-offs). Fast-moving details (AI features, tiers, recent releases) are dated to the validation pass.
- The goal is not parity with everyone; it is finding where Muninn can win, what must be fixed for credibility, and what would be harmful to copy.

---

## 2. Executive summary — top 10 strategic findings

1. **Muninn's defensible core is "a complete notebook over a folder."** Plain `.md` files as the only database, wikilinks + graph, in-place Excalidraw boards, Markdown Kanban, optional sync, and selective per-note encryption in one native app with no account (`README.md:22-25`, `README.md:46-73`, `ARCHITECTURE.md:3-7`).
2. **The market splits between cloud workspaces and local-first file tools; the middle is under-served — and 2026 widened the opening.** Notion/Craft/Capacities/Tana win databases, collaboration, and AI but require cloud trust and subscriptions. Obsidian/Logseq/Joplin win ownership/extensibility but ask users to assemble a system from plugins. Crucially, in 2026 **Logseq split**: the file-based app (Logseq OG) is now maintenance-only while the flagship 2.0 DB beta moved to a SQLite canonical store; **Reflect rebuilt as Reflect Open** (free/open-source local Markdown on Mac, BYOK AI); **Tana split** into an outliner and an agentic meeting platform. Muninn should own **"local-first, complete out of the box, safe by design, no assembly required."**
3. **The biggest gap is the daily-use loop, not a marquee feature — and Obsidian's Bases raised the bar.** No tabs or split panes (history-only is explicit, `ARCHITECTURE.md:136-142`), no documented daily-note/quick-capture workflow, simple title/body substring search with no operators/snippets (`crates/muninn-core/src/search.rs:46-74`), no PDF/HTML export or print path in README/CHANGELOG, no tag/outline navigation, and read-only frontmatter (`docs/compatibility.md:52-64`, `CHANGELOG.md:11-16`). Obsidian shipped **Bases** (database-like views/formulas over Markdown properties, 2025) and CSV/Notion importers in 2026; Markdown-native structured views are now table stakes for file-based PKM. Switchers judge these before graphs or boards.
4. **Sync is the mainstream trust gate and still feels "bring your own plumbing."** Sync is manual "Sync Now" across GitHub, Google Drive (hidden app-data folder), or Tailscale (`README.md:263-276`, `PRIVACY.md:39-59`). Android is Drive-only with no background service; Android folder vaults refuse sync (`docs/android.md:401-404`, `docs/android.md:650-656`). Rivals keep raising the bar: Obsidian Sync has conflict-resolution settings, version history, and a 2026 Headless Sync client; **Bear Web launched Nov 24, 2026** (requires Bear Pro, uses iCloud, excludes Advanced Data Protection); Joplin's 3.7 improved sync conflict handling. Own-storage sync is principled, but must become painless before non-technical users commit a vault.
5. **Security is a wedge, not a checkbox.** Per-note Argon2id + AES-256-GCM envelopes leave only title/folder/size/mtime visible while the rest of the vault stays open and syncable (`README.md:312-328`, `PRIVACY.md:27-31`). Most rivals have no E2EE, whole-vault encryption, or cloud-account encryption (live check: Notion and Capacities are not E2EE; Bear Web breaks under iCloud ADP; Reflect Open relies on iCloud/Git encryption; Anytype/Standard Notes/Joplin offer E2EE at whole-space/profile level). "Private notes inside an open vault" is sharp and defensible — if no-reset and v1 limits (locked Kanban closed, link-rewrite limits) are unmistakable.
6. **Import and format coverage is quietly strong.** Local import of Word/PowerPoint/Excel/OpenDocument/RTF/EPUB/CSV/PDF, local OCR into search, paste-as-Markdown, Mermaid, LaTeX, properties display, optional lint CLI (`README.md:60-69`, `README.md:253-261`, `CHANGELOG.md:36-38`, `CHANGELOG.md:156-158`). This supports "get everything in, keep everything readable, never locked in."
7. **Boards and Kanban genuinely differentiate — if kept focused.** In-file `.excalidraw` editing and Kanban-in-Markdown with Board/List/Table views, dates, tags, filters, and undo go beyond typical Markdown editors without plugins (`README.md:55-59`, `ARCHITECTURE.md:239-244`). Depth is bounded (Excalidraw subset, specific Kanban dialect); do not drift into project management.
8. **Mobile is credible on paper but not yet claimable as parity — and the mobile bar is rising.** Native Android and the PWA ship with touch-first editing, vault export/import, SAF folder vaults, and multi-vault support (`CHANGELOG.md:52`, `CHANGELOG.md:91-94`). Yet the project's parity table lists open device gates: rotation can blank the window on Pixel 10/Android 17 (C7), no TalkBack speech pass (C9), pending 200% on-device and landscape, unmeasured performance (C12), unverified force-stop/resume (C14) (`docs/research/android/06-parity-status.md:30-45`). There is no iOS app (`docs/research/android/05-mobile-plan.md:18`). Live check: even Obsidian users' top frustrations include mobile and editor/Markdown, Apple Notes gained Markdown import/export and Siri AI note control, and Bear now has a web client — so a merely working mobile app is not enough.
9. **AI is a trap as cloud "AI features," but opt-in local AI/MCP is now the local-first frontier.** Cloud AI contradicts "no account, notes never leave your device" (`PRIVACY.md:9-13`, `PRIVACY.md:65-67`). Yet 2026 competitors moved: Joplin 3.7 added AI (including local Ollama/LM Studio), semantic search and an MCP server; Anytype, Craft, Heptabase and Notion ship MCP/agents; Tana pivoted to an agentic meeting platform; Obsidian's 2026 survey shows two in five users point external agents at their Markdown (most preferring local models). Muninn's opportunity is **agent-accessible plain files** (documented CLI/MCP, off-by-default write permissions) plus later local semantic search — not a cloud assistant.
10. **The next level is won by reliability and "calm completeness," not breadth.** Priorities: daily notes/quick capture, tabs/panes, search depth, export/print, editable properties, Markdown-native views, painless sync, mobile gate closure, and agent/automation access without a cloud. Avoid Notion-style relational DBs, real-time multiplayer, a plugin marketplace, cloud AI, and an early second UI stack for iOS.

---

## 3. Competitor snapshots

> **Competitor entries started as prior knowledge; rows marked † were live-checked on 2026-12-30.** Others remain prior knowledge. Pricing is late-2026 rough and changes often (promos, regional billing); see §11 for URLs.

### 3.1 Landscape table

| App | Positioning | Target user | Standout strengths | Known weaknesses / pain | Rough model (late 2026) |
|---|---|---|---|---|---|
| **Obsidian** † | Local Markdown vault + plugin ecosystem + graph + Bases | PKM power users, devs, researchers | Plain `.md`, huge plugins/themes (8k+), Canvas, graph, backlinks, daily notes; **Bases** core DB views/formulas over YAML since Aug 2025; CLI + Headless Sync (2026); Notion/CSV/Airtable import | Assembly/maintenance tax, plugin conflicts, Electron/sync conflicts, mobile and editor/Markdown are top user frustrations; no official web app; AI only via external tools/plugins | Free; Sync $4–$8/user/mo, Publish $8/site/mo (annual); Catalyst $25 one-time; Commercial $50/user/yr |
| **Logseq** † | Outliner split in 2026 into file-based **OG** and **2.0 DB** beta | Outliner thinkers, researchers, Roam refugees | Journal-first, block refs, queries, plugins; DB adds typed properties/new tags, SQLite canonical graph, CLI, RTC alpha, SQLite backups | **April 2026 split:** OG (files) maintenance-only; DB beta still warns data loss is possible, no one-file-per-page truth, Markdown export/mirror lossy (no clean round-trip), whiteboards removed temporarily, imports of large graphs problematic | Free OSS; Sync via OpenCollective backer/sync plan |
| **Bear** † | Polished Markdown notes, now Apple + web | Apple-centric writers, personal notes | Fast beautiful editor, tags, clean preview, iCloud sync, OCR search, encryption; **Bear Web launched Nov 24 2026** for Windows/Linux/borrowed Macs | Still Apple/iCloud-anchored; Web requires Apple ID + new Bear Pro tier, **doesn't work with iCloud Advanced Data Protection**, can't open encrypted notes, no export on web, limited features | Free core; Bear Pro $3.99/mo or $39.99/yr (new, includes Web); legacy $2.99/$29.99 keep no-Web price |
| **Notion** † | Connected workspace: docs, databases, wikis, projects | Teams, startups, ops, students | Flexible DBs/views, templates, collaboration, integrations, Notion Agent/Custom Agents, Mail/Calendar, AI Meeting Notes | Cloud/account lock-in, no E2EE/local files; offline only for downloaded pages; full AI only on Business ($20/yr-billed) with credit meters; price creep and performance complaints | Free personal; Plus $10/mo annual ($12 monthly); Business $20/$24 with AI credits; Enterprise custom |
| **Craft** † | Polished docs + lightweight databases + AI | Design-conscious individual/team writers | Typography/blocks, daily notes, tasks, whiteboards, collaboration, publish/share, offline mode (Feb 2026), API/MCP (Mar 2026), AI models + Craft Agents | Cloud/proprietary store, no E2EE (server-side encryption only); pricing volatile; Android support still weak/contested; limited Markdown portability | Free Starter (1,500 blocks, 1GB); Plus ~$8/mo list (promos $4.80–$6); Team $5/member/mo min 3; Family; Enterprise |
| **Capacities** † | Object-based PKM "studio" with AI budget | Knowledge workers building a second brain | Typed objects, daily notes, backlinks, graph, whiteboards, tasks/calendar, AI assistant, AI chat connectors/MCP | Closed-source cloud-first, **no E2EE**; offline cache in managed store, RAM spikes on large vaults reported; AI metered or paused; no real-time collab | Basic free; Pro ~$9.99/mo annual ($11.99 monthly); Believer ~$12.49/$14.99; Plus AI add-on ~$8.33–$10/mo |
| **Tana** † | **Pivoted 2026:** "Tana" is an agentic AI meeting platform; **Tana Outliner** sold separately | Meeting-heavy teams + separate outliner power users | Meeting capture (Zoom/Teams/Meet, botless desktop listening), external agents (Claude/ChatGPT), MCP, AI credits; Outliner keeps supertags/outliner heritage | Notes product split into a separate, separately priced product; meeting-centric roadmap; cloud-only, AI-credit cost; outliner users face migration/choice | Free (meetings capped/30-day history); Pro $15/member/mo annual ($19 monthly); Business from $30; Outliner separately priced |
| **Heptabase** † | Visual whiteboard for thinking/research; now AI-credit metered | Researchers, students, visual thinkers | Card/canvas, linked notes, PDF reading/highlights, journaling, AI Agent/Tutor, MCP/CLI; offline; Mac/Win/Linux/iOS/Android | Paid-only since Oct 2026 (no free tier); tiers mostly buy AI credits; cloud sync, not E2EE, not a Markdown folder; mixed mobile/tablet reviews | Pro ~$8.99–$11.99/mo (annual ~$107.88/yr); Premium ~$17.99–$23.99; Premium+ ~$53.99; 7-day trial |
| **Anytype** † | Local-first, encrypted, P2P object workspace + AI/MCP | Privacy-focused PKM users | Zero-knowledge E2EE, local SQLite store, objects/relations, tabs/advanced filters (2026), global P2P/direct sync, AI apps/MCP, self-host/local-only modes; open clients | Complex mental model, not a Markdown folder, local SQLite corrupts if put in third-party cloud sync; backend/AI policy varies; paid storage limits (Free 100MB) | Free 100MB; Plus $4/mo, Pro $8, Ultra $16 (annual, ~20% off); Business ~€20/editor/mo; self-host free |
| **AppFlowy** | Open-source local-first Notion alternative | Individuals/teams wanting self-hosted Notion | Boards, databases, docs, local storage, self-hosting, plugins | Clone-scope complexity; polish/performance variable; collaboration setup; younger ecosystem | Free OSS + paid cloud |
| **Reflect** † | **Rebuilt July 2026 as Reflect Open:** local Markdown daily notes; Classic cloud E2EE remains | Founders, Mac-based knowledge workers | Daily notes, backlinks, calendar, fast UI; Open is free/open-source Mac app, BYOK AI, iCloud/Git sync, private notes excluded from AI; Classic is E2EE cloud | Open is Mac-first (Windows/Linux experimental, no Android; iPhone/iPad paid), adds no own E2EE, relies on iCloud/Git, **sync bugs lost notes in 2026**; Classic in maintenance; BYOK means no bundled AI | Open Mac free; Reflect Pro iOS $9.99/mo or $99/yr; Classic ~$10/mo annual (no free tier) |
| **RemNote** | Notes + spaced repetition / flashcards | Students, exam prep | Notes linked to flashcards, SRS, PDFs, outliner | Niche study focus, cloud/proprietary, subscription, editor quirks | Free tier + subscription |
| **Joplin** † | Open-source E2EE Markdown notebook + clipper, now AI/MCP/whiteboards | Privacy-conscious cross-platform users | Free OSS, Markdown, E2EE sync to own storage, web clipper, plugins, mobile; **3.7 (Aug 2026):** AI chat/semantic search (cloud or local Ollama/LM Studio), MCP server, desktop whiteboards, table editor, Obsidian vault import, notebook publishing, faster sync/conflict handling | UI/DB feel, sync/conflicts still fiddly, task/plugin breadth behind rivals; AI/MCP increase security surface; no per-note lock parity with Muninn's selective envelope model | Free OSS; paid Joplin Cloud (incl. Cloud AI) |
| **SiYuan** | Local-first block Markdown PKM with DB views | PKM power users | Block refs/transclusion, Markdown storage, backlinks, databases, PDF annotation, plugins, E2EE sync option | Dense UI, block syntax diverges from plain Markdown, complex sync/setup | Free OSS + paid sync |
| **Trilium** | Hierarchical personal KB, self-hosted | Tinkerers, self-hosters | Note tree, scripting/ETAPI, extensions, sharing, cheap sync server | Proprietary SQLite store (not Markdown), self-hosting friction, rough mobile | Free OSS |
| **Zettlr** | Markdown editor for academics/writers | Academics, researchers, LaTeX writers | Pandoc export, citations/Zotero, Zettelkasten links, writing stats, local files | Not a PKM workspace (no graph/Kanban/canvas), plain UI, external-tool workflow | Free OSS |
| **Foam** | Markdown knowledge graph inside VS Code | Developers in VS Code | Files in repo, wikilinks/backlinks, graph, daily notes, templates | Requires VS Code, setup/conventions, no mobile-first use, weaker WYSIWYG | Free OSS |
| **Dendron** | Hierarchical Markdown PKM in VS Code | Structured note-takers/devs | Hierarchical schemas, refs, graph, git-friendly | Steep curve, VS Code-bound, recent activity/reliability concerns | Free OSS |
| **Marktext** | Clean Markdown source/WYSIWYG editor | Simple Markdown writers | Distraction-free, live preview, tables/math, local files | Editor not PKM (no graph/sync/mobile), modest maintenance | Free OSS |
| **Typora** | Minimal WYSIWYG Markdown editor + file tree | Writers wanting clean Markdown | Great writing feel, live preview, export (PDF/HTML), local files, themes | Paid, not a knowledge workspace, limited organization, DIY sync | One-time paid license |
| **iA Writer** | Focused Markdown writing app | Writers, minimalists | Typography, focus mode, syntax highlight, content blocks/links, publish to static | Deliberately minimal (no graph/canvas), not PKM | Subscription / mixed one-time |
| **Ulysses** | Subscription writing studio for long-form authors | Novelists, bloggers, long-form writers | Clean sheet model, organization, publishing targets, sync, goals | Proprietary library (not plain files), subscription, Apple-only | Subscription |
| **Notesnook** | E2EE note app, privacy-first Evernote alternative | Privacy-oriented consumers | Zero-knowledge E2EE, cross-platform, tags/notebooks, reminders, clipper, self-hostable sync | Not file-based Markdown, smaller ecosystem, mobile quality variable, fewer PKM features | Free tier + subscription |
| **Standard Notes** | Encrypted minimal notes with extensions | Privacy-first note-takers | E2EE, cross-platform, long-lived, extensions, self-host option | Fragmented editor extensions, limited rich media/collab, paid advanced features | Free tier + subscription |
| **Apple Notes** † | Built-in Apple quick notes/capture, now AI/Siri-capable | Everyone on iPhone/Mac/iPad | Ubiquitous, instant, mobile/Pencil/scanning, share sheet, iCloud, tags; **iOS/macOS 26:** Markdown import/export + adaptive toolbar; audio transcription + Apple Intelligence summaries; **iOS 27.3:** Siri AI can create/edit/tag/lock notes; ADP gives E2EE | Apple-only, proprietary NoteStore (Markdown import/export is conversion, not native files), no public API, 5GB free iCloud shared, table/indexing quirks at scale, AI device/region limited | Free with Apple devices |
| **OneNote** | Free-form notebook + collaboration | Microsoft users, students, teams | Free-form canvas, ink, Office integration, notebooks, free tier, collaboration | Sync reliability complaints, messy organization, proprietary, weak Markdown, mobile inconsistent | Free + Microsoft 365 |
| **Google Keep** | Lightweight capture: notes, lists, photos, reminders | Casual Google users | Ultra-fast capture, widgets, OCR, voice, reminders, sharing, free | Very limited structure/PKM, Google-bound, no Markdown | Free with Google account |

### 3.2 What the key players teach us

- **Obsidian (live-checked)** proves people pay for local Markdown and shows the ceiling of plugin assembly. Its 2026 survey: 97% of engaged respondents satisfied; 9 in 10 value local files/offline most; 94% use community plugins; top frustrations are editor/Markdown, mobile, and core features; 2 in 5 use AI (mostly external agents pointed at files, most preferring local models). **Bases** (2025) made property-driven views core, and collaborators/CLI/Headless Sync are coming. Borrow ownership, graph, palette, daily notes, and Bases-like views — not the plugin tax.
- **Logseq (live-checked)** owns journals but split in April 2026: file-based OG is maintenance-only; the 2.0 DB beta is SQLite-canonical, still warns of data-loss risk, and has no lossless round-trip to file graphs. **This is the clearest opening for Muninn:** offer a safe home for people who want Logseq-style daily capture *and* durable plain files.
- **Bear/Craft (live-checked)** are closing platform gaps: Bear Web (Nov 2026) reaches Windows/Linux via iCloud but breaks with ADP and lacks export/encrypted-note support; Craft has offline mode, API/MCP, AI Agents, and moving prices. Muninn's edge remains cross-platform local files, per-note encryption, and no subscription.
- **Notion / Capacities / Heptabase / Tana (live-checked)** monetize AI via credits and bundle databases/meetings; Notion Cloud is not E2EE and offline is partial; Capacities is closed/cloud with no E2EE and reported RAM spikes; Tana pivoted toward agentic meetings and split off its outliner. Do not chase relational DBs or cloud AI.
- **Reflect Open + Joplin 3.7 + Anytype (live-checked)** define the new local-first bar: plain Markdown + free/open app + BYOK or on-device AI + sync via iCloud/Git or self-host + MCP/agent access. Reflect Open validates Muninn's direction but has already had sync data-loss reports; Joplin added semantic search, MCP, whiteboards, and Obsidian import in one release. Muninn must not fall behind on **local AI/MCP and file import** while defending reliability.
- **Apple Notes (live-checked)** got Markdown import/export (iOS/macOS 26) and Siri AI note control (iOS 27.3), raising baseline convenience. Muninn still wins on native cross-platform files, linking/graph, and open formats, not iPhone ubiquity.
- **RemNote** (study), **Zettlr/Typora/Marktext** (writers) are adjacent, not launch priorities. **OneNote / Google Keep** remain default-convenience incumbents.

---

## 4. Market map, segments, trends

### 4.1 Axes

| Axis | Cloud pole | Local/file pole | Muninn today |
|---|---|---|---|
| **Storage/trust** | Notion, Craft, Tana, Capacities, Reflect, Apple Notes, Keep, OneNote | Obsidian, Logseq, Joplin, SiYuan, Trilium, Anytype | **Strong local:** `.md` folder, no account/server (`README.md:22-25`, `PRIVACY.md:7-13`); sync is DIY-ish/manual |
| **Data model** | Proprietary block/object DBs | Markdown + wikilinks (some proprietary index) | **Plain Markdown + `.excalidraw` + frontmatter**, no side DB (`ARCHITECTURE.md:3-7`) |
| **PKM depth** | High (DBs/objects/AI) | High only with plugins/outliners | **Medium:** links, graph, tags, Kanban, boards; shallow search, no query/DB layer |
| **Writing polish** | Craft/Notion good; AI tools busy | Bear/iA/Typora/Ulysses strongest | **Good, not table stakes yet:** focus, math, Mermaid; gaps in tables, embeds, export, properties editing |
| **Collaboration** | Strong (Notion, Craft, OneNote) | Weak/DIY (Git, shared folders) | **Individual-first**, no real-time collab — correct for now |
| **Mobile** | Strong | Variable | **Android + PWA; device gates open; no iOS** (`06-parity-status.md:30-45`, `05-mobile-plan.md:18`) |
| **Extensibility** | Marketplaces/APIs | Obsidian/Logseq/SiYuan/Foam plugins | **Minimal:** headless CLI + lint companion (`README.md:238-261`); no plugin/theme API |
| **Privacy/security** | Some E2EE; many none | Mixed | **Selective per-note encryption + local OCR** (`README.md:312-328`, `CHANGELOG.md:36-38`) |
| **AI / agents** | Metered AI in Notion/Capacities/Heptabase/Tana; Joplin/Anytype/Craft add AI + MCP/API | BYOK/on-device AI, local semantic search, MCP/CLI emerge in 2026 (Reflect Open, Joplin, Anytype, indie apps) | **None by design**; plain files already agent-readable, but no packaged MCP/CLI or local AI — see §11 |
| **Performance** | Cloud latency, local caches | Varies | **Chunked deterministic scan/scalable graph** (`ARCHITECTURE.md:49-85`); no public benchmark |

### 4.2 Segments

1. **Privacy-conscious professionals/researchers (primary beachhead).** Confidential + ordinary notes across OSes; value plain files, per-note locks, local OCR/import; tolerate BYO sync if reliable.
2. **Technical PKM users leaving plugin complexity (second beachhead).** Obsidian/Logseq power users wanting graph + links + daily notes + Kanban/whiteboard without plugin maintenance. They notice missing tabs and daily notes immediately.
3. **Writers/students (secondary).** Need calm Markdown, Mermaid/math, import, export/print, mobile capture; compare to Bear/Typora/iA/Zettlr. Export/tables matter more than graph.
4. **Small teams/shared-folder workflows (later, pull-driven).** Shared GitHub/Drive vaults possible, but real-time collab/comments/permissions are out of scope and should not drive the roadmap.
5. **Casual note-takers (not a target yet).** Apple Notes/Keep/OneNote own zero-friction capture and ubiquity; chasing them now would distort the product.

### 4.3 Trends (updated with live validation, §11)

- **Local-first is resurgent, with a 2026 twist toward agent access:** Anytype, Logseq, AppFlowy, SiYuan, Notesnook self-hosting, Reflect Open, and a wave of new local-Markdown apps (Kuku, Moldavite, ivyNote, Noted) combine plain files with optional BYOK/on-device AI, local semantic search, and MCP/CLI access. **Evidence:** Anytype 0.58 added AI apps + MCP (Dec 2026); Joplin 3.7 added local-model AI, semantic search, and MCP (Aug 2026); Craft added API/MCP (Mar 2026); Obsidian users point Claude Code/Codex/Cursor at vault files. File ownership plus agent interoperability is the emerging expectation.
- **AI is table stakes in cloud PKM — and increasingly metered** (Notion AI credits on Business, Capacities AI budgets, Heptabase AI-credit tiers, Tana AI credits, Craft/Heptabase BYOK). For privacy-first users, cloud AI is a trust liability; "off by default + local/BYOK + explicit permissions" is the credible local answer. E2EE remains inconsistent (Notion/Capacities/Heptabase do not offer it).
- **Journal/daily notes + migration are the current battleground:** Obsidian shipped CSV/Notion/Airtable importers and daily/mobile capture improvements; Logseq's file/DB split and Reflect's rebuild create switcher cohorts; **lossy export and sync data-loss reports are the main churn triggers**. Mobile quality remains the most common deal-breaker for local-first tools.

---

## 5. Where Muninn stands today

### Strengths

- **Pure file-over-app architecture + explicit contract.** `.md` files are the whole database; no side DB/migrations; only `.md` are notes; atomic temp+fsync+rename writes; bounded trash; recovery outside the vault (`README.md:22-25`, `ARCHITECTURE.md:3-7`, `ARCHITECTURE.md:187-199`, `ARCHITECTURE.md:315-319`). Formats and deprecation are promised in `docs/compatibility.md:14-26,237-267`.
- **Breadth beyond a Markdown editor:** Write/Read + backlinks, wikilink completion, graph (global/local/tags), focus mode, command palette, Excalidraw boards with note links, Kanban with three views, paste-as-Markdown, date/time insert, vault index (`README.md:51-88`, `CHANGELOG.md:126-130,1122-1356`).
- **Selective per-note encryption inside the plain-folder model.** Argon2id + AES-256-GCM envelope, key in memory 15 idle minutes, locked body excluded from search/graph/tags/sync except ciphertext; no account/escrow (`README.md:312-328`, `docs/compatibility.md:66-90`). Plaintext in older backups is disclosed (`README.md:313-315`).
- **Safety engineering + ingestion:** guarded autosave, conflict bar, recovery, watcher, per-note undo, board/Kanban save guards (`ARCHITECTURE.md:111-149,219-314`); local document import, OCR off by default with user-downloaded models and derived text outside the vault, scanned PDF import, Mermaid, LaTeX (`README.md:60-69`, `CHANGELOG.md:36-38,156-158`).
- **Distribution, privacy, localization:** Linux x86_64/aarch64, macOS arm64, Windows zip + Store MSIX, Android APK/AAB, installable PWA, signed self-update, five UI languages, a11y checklist (`README.md:132-188,228-236`, `docs/compatibility.md:202-225`, `docs/store-listing.md:11`); no account/note telemetry (`PRIVACY.md:7-13,65-77`).

### Weaknesses

- **Minimal navigation:** history-only, no tabs or split panes (`ARCHITECTURE.md:136-142`); calm, but switchers expect persistent tabs/side-by-side notes.
- **Basic search:** title/body substring, alphabetical title-first ranking; no snippets/operators/saved searches/relevance (`crates/muninn-core/src/search.rs:46-74`). OCR image search helps; text search trails rivals.
- **No documented daily-note/quick-capture workflow.** A default new-note template and Kanban date-to-daily-note links exist (`crates/muninn-ui/src/kanban_links.rs:130-140`, `crates/muninn-core/src/kanban/dates.rs:40`), but README/CHANGELOG show no Daily Notes command, calendar, or capture inbox — the biggest switcher gap.
- **No surfaced PDF/HTML export or print** — only import, paste-in, and Android/web vault `.zip` transfer (`README.md:60-69`, `docs/android.md:166-208`).
- **Frontmatter is read-only by contract** (`docs/compatibility.md:52-64`, `CHANGELOG.md:11-16`): properties display shipped 0.22.1, editing absent.
- **Sync is manual and uneven:** desktop GitHub/Drive/Tailscale; web GitHub/Drive; Android Drive-only, access-token renewal, no background service; Android folder vaults cannot sync (`README.md:263-276`, `docs/android.md:401-404,650-656`).
- **Open mobile gates:** C2 on-device scanner, C3 hover-only graph/Kanban states, C4 full keyboard sweep, C6 200% on-device, C7 rotation failure, C8 gesture insets, C9 TalkBack, C12 performance, C13 airplane mode, C14 force-stop, C16 CJK/IME (`docs/research/android/06-parity-status.md:30-45`). No iOS (`docs/research/android/05-mobile-plan.md:18`); web/WASM is experimental (`docs/compatibility.md:271-281`).
- **No extension/automation/agent surface** beyond headless `--check`/`--list-links` and lint CLI (`README.md:238-261`): no MCP server, CLI write path, query blocks, or documented agent access. In 2026 Joplin, Anytype, Craft, Heptabase, and Notion ship MCP/API/agents, and Obsidian users point coding agents directly at Markdown files. Plain files make Muninn naturally agent-friendly, but that value is undocumented/unpackaged.
- **No property-driven views (Bases-like).** Obsidian Bases turns frontmatter into tables/cards/lists/formulas/maps backed by Markdown; Muninn reads flat frontmatter only and shows a read-only Properties section (`CHANGELOG.md:11-16`, `docs/compatibility.md:52-64`). This is now a visible switcher gap.
- **Graph is visual, not analytical:** LOD/local scope/tag nodes/effects (`ARCHITECTURE.md:62-85`, `CHANGELOG.md:22-28`), but no documented filters or saved views.
- **Paper cuts + messaging:** fixed 1180×780 window, geometry blocked by Rune (`ARCHITECTURE.md:160-174`); Linux Vulkan (`docs/compatibility.md:216-219`); inline sup/sub/mark and Typst absent (`docs/rich-markdown-findings.md:3-25,36-55`); Store copy is feature-listy rather than promise-led (`docs/store-listing.md:27-66`).

---

## 6. Gap analysis by competitor category

| Category / benchmark | What users expect | Muninn today | Severity | Response |
|---|---|---|---|---|
| **Obsidian / Foam** (file PKM) | Tabs/panes, daily notes, templates, editable properties/aliases, **Bases property views/formulas**, graph filters, plugins/themes/CSS, Web Clipper, CLI/Headless Sync; official importers from Notion/CSV/Airtable | Plain files, wikilinks, graph, palette, focus; no tabs/daily surface, read-only frontmatter, no property views, little extensibility, no web clipper | **High** | Match daily-use 20% plus Markdown-native query/table views (Bases-like, read-only first), properties editing, daily notes/templates, search/filter, themes; selective Obsidian vault import; skip plugin runtime |
| **Local-first + AI/MCP wave** (Reflect Open, Joplin 3.7, Anytype, new indie Markdown apps) | Daily notes, BYOK/on-device AI, local semantic search, MCP/CLI agent access, E2EE/self-host sync, iCloud/Git sync | Plain files, per-note encryption, local OCR, deterministic import; **no MCP/API, no semantic search, no BYOK/on-device AI, basic export** | **High (rising fast)** | Ship documented CLI/JSON + opt-in MCP (read-only default, write behind explicit switch), local semantic search, BYOK or local model AI later; market "agents can read your folder, nothing leaves your machine" |
| **Logseq (DB pivot) / SiYuan / RemNote** (outliner/study) | Journal capture, block refs/transclusion, typed properties, queries, flashcards, PDF annotation | Document-first Markdown, heading links, checklists; no outliner, block refs, SRS | **Medium** | Logseq's file/DB split is an opening: target "plain files + daily notes" switchers; skip outliner and flashcards; consider read-only query blocks later |
| **Bear / Craft / iA / Typora** (writing) | Typography, tables, footnotes, callouts, export/print/share, inline images | Themes/focus/math/Mermaid/inline images; no export/print, limited table editing | **High** | Export/PDF/HTML print, table editing, callouts/footnotes, basic image sizing, better paste retention |
| **Notion / Tana / Capacities** (structured + AI) | DBs, relations, views, AI, collaboration, templates | Kanban/List/Table, frontmatter display; no relational DB/AI/collab | **Low (deliberate)** | Do not chase; make Markdown metadata + Kanban "good enough" and say Muninn is not a workspace DB |
| **Heptabase / Canvas** (visual) | Rich whiteboard with images/PDFs, presentation | Excalidraw-compatible boards, shapes/text/freehand/links, touch editing; no image authoring, subset parity | **Medium** | Preserve compatibility/note links; add image basics + board templates; not a Miro clone |
| **Joplin / Notesnook / Standard Notes / Anytype** (privacy) | E2EE, clipper, sync, mobile, self-host; Joplin/Anytype now add AI, semantic search, MCP; Joplin 3.7 adds whiteboards + Obsidian import | Plain files, per-note encryption, local OCR, BYO sync; no background sync, clipper, or iOS | **High** | Seamless sync (auto/interval, better conflicts), web clipper/share target, opt-in MCP/agent access + local semantic search; market selective lock + folder ownership + no cloud |
| **Apple Notes / OneNote / Keep** (defaults) | Instant mobile capture/share sheet/OCR/reminders; Apple Notes now Markdown import/export + Siri AI note control (iOS 26/27.3); native iCloud E2EE via ADP | Android + PWA, OCR, import, desktop global shortcut; no share-sheet capture, reminders, iOS, Siri-like voice control | **Medium** | Android share-target/quick-add; desktop quick capture; don't chase reminders/voice; win on cross-platform files + links |
| **RemNote** (students) | SRS, PDF study, exam workflows | PDF import, OCR, math/Mermaid; no flashcards/PDF annotation | **Low** | Ignore; keep PDF import/OCR |
| **Zettlr / Dendron** (academic/structured) | Citations, Pandoc export, schemas | Document import, lint CLI, wikilinks; no citation manager/export | **Low/Medium** | Optional companion export later; leave citations to Zettlr |

**Cross-category table stakes missing:** tabs/split panes; export/print; daily notes + capture; richer search/filters/snippets; editable properties; reliable auto/background sync; mobile capture/onboarding; theme/customization extensibility beyond accents/density; public performance story on 10k+ notes.

---

## 7. Differentiation and positioning — "the wedge"

### 7.1 The wedge

**Category:** local-first Markdown notebook / private knowledge workspace.
**Positioning:** *Muninn is the calm, complete notebook that lives in a folder you own. Every note is Markdown; links become a graph; boards and Kanban live in the same vault; sensitive notes lock individually with real encryption; sync is optional and goes to storage you already trust. No account, no database, no ecosystem to babysit.*

**Proof pillars:**

1. **Ownership without assembly.** Plain files + graph + whiteboard + Kanban + import/OCR/Mermaid/math out of the box (`README.md:44-73`). Contrast: Obsidian's plugin curation, Bear/Craft's app store, Notion's cloud account.
2. **Safety as a feature.** Atomic saves, conflict bars, recovery, trash/undo, per-note encryption, no telemetry/account (`README.md:70-73`, `README.md:310-328`, `PRIVACY.md:65-77`). Cloud tools cannot promise "your vault works offline forever with or without us"; few can lock one note inside an open vault.
3. **Calm, fast native craft.** One shared Rust/Rune UI across desktop/web/Android; focus mode; density/theme/accent control; keyboard-first palette; accessibility and i18n commitments (`README.md:74-88`, `README.md:228-236`, `ARCHITECTURE.md:345-356`).

### 7.2 Ideal user (ordered)

1. **Privacy-conscious knowledge worker/researcher** with mixed confidential and ordinary notes on Linux/macOS/Windows, willing to bring Drive/GitHub/Tailscale sync, wanting local OCR/import and selective locks.
2. **Technical writer/developer PKM refugee** leaving Obsidian plugin sprawl or Logseq sync/performance friction, valuing Markdown, graph, keyboard speed, whiteboard, and Kanban in one app.
3. **Solo writer/student** needing calm Markdown, import, diagrams/math, and export/PDF — once writing/export gaps close.

**Non-targets for now:** enterprise teams needing real-time docs/permissions; Notion-style DB builders; casual mobile-first users expecting Apple Notes/Keep ubiquity.

### 7.3 Messaging

- **Lead:** "Your notes are a folder. Not a platform."
- **Subhead:** "A local-first Markdown notebook with wikilinks, graph, whiteboard, Kanban, and per-note encryption. No account. No database. No lock-in."
- **Proof:** plain `.md`/`.excalidraw`/Markdown Kanban; offline; optional sync to Google Drive, GitHub, or Tailscale; individual notes locked with Argon2id + AES-256-GCM; import Word/PDF/EPUB/… with local OCR; MIT; desktop + web + Android. Add for 2026: **"works with any editor — and any agent you choose"** (plain files, read-only-by-default local agent access, no cloud AI required).
- **Avoid:** "Obsidian alternative" as headline (invites plugin comparison), "AI-powered" (contradicts trust), "all-in-one workspace" (invites Notion comparison).
- **Switcher message:** "Bring your vault from Obsidian/Markdown. Your files stay files."

### 7.4 What not to build

- **No cloud account, hosted notes service, or cloud AI dependency** — violates the core promise (`PRIVACY.md:9-13`).
- **No general Notion-style relational database/formula engine** — high complexity, wrong user, dilutes Markdown purity. Lightweight **Bases-like views/query blocks over frontmatter** are in scope; arbitrary linked-database apps are not.
- **No real-time multiplayer/comments/permissions in the next 4 quarters** — needs server trust incompatible with BYO sync. (Obsidian plans collaboration in 2027; watch, don't copy yet.)
- **No cloud AI assistant, no mandatory AI, no data-for-AI trade** — 2026 rivals monetize AI credits/meetings; Muninn's trust brand depends on offline-by-default and explicit local/BYOK opt-in.
- **No plugin marketplace/runtime early** — expensive cross-platform security/support burden; prefer templates, CSS/themes, CLI hooks, documented formats. A narrow **read-only-by-default MCP/CLI** surface is preferable to a plugin VM.
- **No outliner/block-ref rewrite or spaced repetition** — Logseq/RemNote own it; would fork the data model.
- **No native iOS before Android gates are green**; PWA covers iPhone experimentally; a second host too early splits maintenance.
- **No full PDF annotation/study suite, email client, or spreadsheet.**
- **No Typst/full typesetting engine or rich inline Markdown forks without upstream Rune support** (`docs/rich-markdown-findings.md:27-55`).

---

## 8. "Next level" feature portfolio

### 8.1 Must-have (credibility as a primary notebook)

| Feature | Why it matters | Effort / risk |
|---|---|---|
| **Daily notes + templates + quick capture** (configurable folder/date format, "Open today", per-folder templates, global-shortcut and Android share entry) | Biggest Logseq/Obsidian/Reflect blocker; turns notes into a daily habit and mobile into a capture tool. Reuses existing template and Kanban date-link bits. | M / M |
| **Tabs and split panes** (session tabs, at least 2-pane split) | Table stakes for switchers/research; now history-only by choice (`ARCHITECTURE.md:136-142`). Must preserve one dirty-buffer/conflict model. | L / High |
| **Search v2** (snippets, operators `tag:`/`path:`/`title:`, filters, recent/saved searches, ranking) | Primary navigation in a large vault; current substring search is below market (`crates/muninn-core/src/search.rs:46-74`). | M / M |
| **Export & print** (note → PDF/HTML/Markdown/plain text; selected notes/vault → HTML or archive; print preview) | Users must share and leave; lack blocks writers/students and undermines "no lock-in." | M / M |
| **Editable properties/frontmatter + simple property table view** (flat scalars/lists, tag completion, preserve unknown YAML; sortable/filterable table over notes, read-only view first) | Lightweight database of Markdown PKM; currently read-only (`CHANGELOG.md:11-16`, `docs/compatibility.md:52-64`). Obsidian Bases made this table stakes in the file-based segment in 2025. | M–L / High (byte-preserving writes, contract change; view can precede editing) |
| **Sync reliability/automation** (scheduled/on-change desktop sync, clear conflict UX, Android GitHub, folder-vault sync if feasible) | Mainstream users won't press Sync Now; setup/conflict is the adoption gate (`README.md:263-276`). | L / High |
| **Mobile gate closure + onboarding** (rotation #514, TalkBack, 200% on-device, force-stop/resume, share target, switcher import) | App is already shipped; open device gates turn first runs into one-star reviews (`06-parity-status.md:30-45`). | M / M |

### 8.2 Should-have (retention/depth)

| Feature | Why it matters | Effort / risk |
|---|---|---|
| **Note embeds/transclusion + better embeds** (`![[Note]]`, heading embeds, image sizing/alt) | Core to Logseq/Obsidian/SiYuan and daily-note dashboards; current docs treat note embeds as links/placeholders (`ARCHITECTURE.md:200-205`, `crates/muninn-ui/src/kanban_links.rs:8-11`). | L / M |
| **Tag pane + outline + backlink context** | Navigate large vaults without leaning on graph; tags already parsed (`ARCHITECTURE.md:62-65`). | M / Low |
| **Graph filters/saved views** (tag/folder/orphan/date, path highlight) | Turns graph from visual delight into an analysis tool. | M / Low-M |
| **Editor polish** (table editing, callouts, footnotes, link hover preview, paste tables, word count) | Writer satisfaction and lower churn; respects Rune parser limits (`docs/rich-markdown-findings.md:3-25`). | M–L / M |
| **Themes / CSS snippets + official theme pack** | Cheap customization/community identity Obsidian switchers expect. | M / M |
| **Switcher importers** (Obsidian vault incl. Bases/frontmatter, Notion zip, Logseq OG files, Reflect Open folder, Bear/Apple Notes, ENEX) | Concrete switching demo; 2026's Logseq file/DB split and Obsidian importers raised expectations. | M / M |
| **Board depth** (images, frames/sections, more Excalidraw parity, templates) | Keeps whiteboard credible vs Heptabase/Canvas; Joplin 3.7 also added whiteboards. | M–L / M |
| **Web clipper / Android share target / desktop quick note** | Capture decides mobile/casual adoption; tray/global shortcut exist (`README.md:87-88`), Obsidian/Notion/Reflect/Joplin all clip. | M / M |
| **Opt-in local semantic search + MCP/agent access** (read-only CLI/MCP default, writes behind explicit switch, no telemetry) | 2026 local-first frontier: Joplin 3.7, Anytype 0.58, Craft, Heptabase ship MCP/agents; Reflect Open uses BYOK AI. Plain files are already agent-readable, but packaging/consent is the product. | M / M–High (local embeddings; security review) |
| **Bases-like property views** (table/list/card views over frontmatter, filters/sort, no formulas v1) | Direct answer to Obsidian Bases; keeps Markdown data source and avoids a DB. | L / M |
| **Static HTML publish/export** | Share a subset without Obsidian Publish/Joplin Cloud; reuses export pipeline. | M / M |

### 8.3 Wow (later, only with clear pull)

- **Selective encrypted sharing/export** with a documented threat model (no key escrow).
- **Read-only query blocks** over properties/tags/links (Dataview-like, deterministic, no plugin runtime); preserve bytes and degrade gracefully.
- **Local-first AI assistant with explicit model download, or BYOK** (summarize/ask over selected notes, never default; private notes excluded). Only after local semantic search and read-only MCP; Joplin/Reflect/Joplin Cloud show both models are viable.
- **Git-backed vault history UI** (browse commits/diffs/restore from GitHub sync).
- **Multi-vault workspace / saved layouts** — not before tabs.
- **Cross-vault link-health dashboard** built on `--check`/lint (`README.md:238-261`). Cheap and on-brand.

---

## 9. Three-horizon roadmap

### Horizon 0 — 0–1 release (≈ now → v0.23/v1.0 readiness, 6–10 weeks)
**Theme: "Trust and daily readiness."**

- Close Android trust gates: rotation (#514) with Rune upstream; record TalkBack, 200%, force-stop, airplane-mode, keyboard/IME sweeps (`06-parity-status.md:30-45`).
- Ship daily notes + templates + quick capture (Open Today, configurable date/folder, Android share intent, desktop capture).
- Search v2 (snippets, operators/filters, saved/recent searches, OCR hits) and export/print v1 (PDF/HTML/Markdown, print CSS, vault HTML/zip).
- Sync automation (scheduled/optional, better conflict copy, Android GitHub if feasible) with folder-vault refusal kept honest.
- Editable properties v1 behind format tests if the contract extends safely; else tag pane/outline first.
- Onboarding + switcher import (welcome vault, Obsidian/Markdown import incl. frontmatter, plain-language vault explainer) and a promise-led README/Store/site refresh. Target Logseq-OG/Reflect-Open switchers with "your files stay files" content.

**Metrics:** time-to-first-note <2 min; week-1 import/daily-note creation; 4-week retention for vaults >10 notes; sync success/conflict rate; crash-free sessions; Android ANR/crash-free; search-to-open rate; zero lost-data complaints.

### Horizon 1 — 1–2 quarters (v0.24–v0.30)
**Theme: "Make the workspace feel spacious and complete."**

- Tabs + split panes with safe multi-buffer semantics; embeds/transclusion, callouts, table editing, footnotes; theme/CSS snippets + offline theme pack.
- Graph filters/saved views, backlink context, tag/outline panes; **Bases-like property table/list views**; Board/Kanban depth (images/templates, filters, card links) without general project management.
- **Opt-in MCP/CLI + docs for coding agents, then local semantic search** (read-only default, explicit write switch, private/locked notes excluded); evaluated against Joplin 3.7/Anytype.
- Export/publish v2 (static site subset, PDF/diagram polish); switcher importers (Obsidian/Bases, Notion zip, Logseq OG, Reflect Open, Bear/Apple Notes, ENEX).
- Android polish: share target, widgets/quick add, Drive reliability, folder-vault sync evaluation, 1k–10k performance benchmarks.
- Sync v2: background/interval desktop sync, resumable retries, Git history viewer; self-hosted relay only if demand is strong (never required).

**Metrics:** D30 retention; 2+ device sync adoption; median sync time/success; % notes opened via search/links; daily notes per active user; export usage; drop in "missing feature" support; published 10k-note benchmark.

### Horizon 2 — 2–4 quarters
**Theme: "Ecosystem without lock-in."**

- Automation/extension seam: stable CLI/JSON for checks/export/writes, template hooks, read-only query blocks, optional custom CSS, documented `muninn://` note/heading links, MCP write tools behind per-tool consent and audit log (approximate Joplin plugin API / Logseq CLI / Obsidian CLI, but safer).
- Opt-in local intelligence: on-device semantic search; optional local model download or BYOK AI; off by default, no telemetry, private/locked notes excluded (Reflect Open's `private: true` pattern is a good model).
- Selective encrypted sharing/export with documented threat model.
- Static publish workflow for a note subset, built locally.
- iOS evaluation only after two green Android-parity releases; prefer PWA/share-target first.
- Platform maturity: Store polish, packaging, auto-update, RTL (`CHANGELOG.md:109`), translation and accessibility completion.

**Metrics:** weekly active vaults; multi-device sync adoption; CLI/extension usage; publish/export count; local AI opt-in/satisfaction; community themes/templates/importers; mobile rating; support burden per user; funding/sponsor growth.

---

## 10. Risks, assumptions, open questions

**Risks/assumptions**

1. **Knowledge velocity + pricing volatility:** key facts were live-checked 2026-12-30 (§11), but rivals ship monthly and prices/promos move (Craft, Heptabase, Tana, Notion credits changed repeatedly in 2026); re-verify before public claims. **Rune coupling:** rotation (#514), accessibility, IME, rich Markdown, window geometry, and print/PDF depend on Rune (`ARCHITECTURE.md:160-174`, `docs/rich-markdown-findings.md:3-25`).
2. **Capacity vs scope:** small team; sync/mobile/canvas/AI compound test/support cost. Stay narrow; "calm completeness" is the brand.
3. **Sync is the hardest promise:** BYO providers with POSIX-atomic assumptions cannot fully cover Android SAF (`docs/android.md:369-404`). **Encryption UX:** no password reset plus v1 limits (locked Kanban, link rewrite, old plaintext backups) must be unmistakable.
4. **Perceived data loss** damages a local-first brand disproportionately. **Monetization is unstated:** MIT app with sponsors/Store distribution (`README.md:27-42`); avoid paid-cloud assumptions. **"Complete out of the box"** must be validated with real switchers.

**Open questions**

- Primary persona: privacy-sensitive technical professional, Obsidian refugee, or writer? Messaging/order differ.
- Tabs vs panes vs multi-window minimum? Is history-only acceptable if daily notes/search are excellent?
- Should frontmatter become writable? Changes a 1.0 contract (`docs/compatibility.md:52-64`); define preservation/migration rules first.
- Is iOS required for the beachhead, or is PWA enough?
- Is an optional hosted/relay sync acceptable, given `PRIVACY.md:9-13` promises no Muninn-hosted notes?
- Extension strategy: templates + CLI + query blocks vs full plugin API — how much ecosystem retains power users without Obsidian's maintenance burden?
- Explicit "no AI" vs "opt-in local AI" — communicate early.
- Which competitor leads marketing? Recommend leading with category ("local-first Markdown notebook"), using Obsidian for switcher content, Bear/Craft for polish comparisons.

---

## 11. Live web validation (2026-12-30)

**Method:** targeted web searches on 2026-12-30 (local-only tools otherwise); official vendor pages/pricing/changelogs preferred, secondary reviews used only for pricing snapshots/community pain and labelled as such. Prices below are the figures seen in search results on 2026-12-30, mostly annual-billing equivalents in USD; promos and regional pricing vary.

### 11.1 Major changes 2025–2026 that alter the landscape

- **Obsidian — Bases is the big one; "web" is still not an official web app.** Bases shipped in core 1.9 (Aug 18, 2025): database-like views over Markdown/frontmatter with filters, formulas, `.base` files; follow-ups added map/list views, grouping, summaries, search and Bases API (1.10+). 2026 added Obsidian CLI, Headless Sync (beta), Notion/CSV/Airtable import, iOS Share Sheet/Quick Capture widgets, mobile UI refresh, image resize (1.13). **There is still no official Obsidian web app**; "Web" in 2026 means Web Clipper (2024), in-app Web viewer, Publish, and community browser shims (Ignis/obsidian-web/Browsidian) that vendors don't support. **State of Obsidian 2026** (3,785 engaged respondents): 97% satisfied; 9/10 cite local files/offline as top value; 94% use community plugins; top frustrations are editor/Markdown, mobile, and core features incl. Bases; 2/5 use AI with their vault (mostly external coding agents; most prefer local models); half want collaboration, planned for 2027. Pricing: Free, Sync Standard $4/user/mo annual ($5 monthly) 1GB/1 vault, Sync Plus $8 10GB/10 vaults, Publish $8/site/mo annual, Catalyst $25 one-time, Commercial $50/user/yr.
- **Logseq — split into two versions (April 2026).** File-based app is now **Logseq OG** (0.10.15, Dec 2025; in maintenance mode); the flagship **Logseq 2.0 DB beta** (2.0.1 Jul 13, 2026; 2.0.4 Dec 4, 2026) uses a local SQLite database as source of truth (`db.sqlite`), typed properties/tags, CLI, worker sync, RTC alpha, new mobile app in TestFlight/APK. README warns data loss is possible; Markdown is an export/one-way desktop mirror, not one editable file per page; whiteboards temporarily removed; imports of large graphs had problems; no clean DB→file-graph round-trip. **Implication:** a major local-first rival moved away from Markdown files — Muninn can court file-first Logseq refugees while "plain files" becomes a sharper differentiator.
- **Bear — Bear Web launched Nov 24, 2026.** Browser access to Bear notes via the user's private iCloud/Apple ID, aimed at Windows/Linux/borrowed Macs. Requires the new **Bear Pro $3.99/mo or $39.99/yr** (7-day trial); legacy subscribers keep $2.99/$29.99 but don't get Web unless they upgrade. Limitations: **does not work with iCloud Advanced Data Protection**, can't open encrypted notes, no export on web, no PDF/link previews, missing customizations. Bear's free tier remains strong for local use; Apple-only native apps persist.
- **Anytype — more local-first + AI/MCP.** 2026 releases added tabs (0.54, Feb), advanced AND/OR filters, toggled headings, templates, block reminders; 0.58 (Dec 17) added AI apps & MCP (Claude/Codex/Cursor connect with per-app keys), global P2P device-to-device sync, local API, chats/typing indicators. Pricing: Free 100MB, Plus $4/mo, Pro $8/mo, Ultra $16/mo (annual, ~20% off); Business ~€20/editor/mo and planned self-hosted €300/mo; self-hosting/local-only free. Anytype explicitly warns its local SQLite store must not sit in third-party cloud-synced folders — a reminder that Muninn's `.md`-in-any-folder model is unusually portable.
- **Capacities — object PKM plus metered AI.** Free Basic remains full-featured; Pro ~$11.99/mo monthly or ~$9.99/mo annual; Believer ~$14.99/$12.49; Plus AI power-up ~$10/mo monthly or ~$8.33/mo annual. AI is budget-metered and pauses when exhausted; AI chat connectors/MCP; closed-source cloud-first, **no E2EE**, managed offline cache, reported ~2GB RAM spikes on large vaults; no real-time collaboration. Mobile App 2.0 across iOS/Android.
- **Tana — split and pivoted (2026).** The notes/outliner product became **Tana Outliner** (separate site/pricing); the "Tana" name now describes an **agentic AI meeting platform** (native calls, botless capture for Zoom/Teams/Meet, bring Claude/ChatGPT, MCP). Free tier (5 meetings?/30-day history per pages), Pro $15/member/mo annual ($19 monthly; lowered from $20), Business from $30/member/mo; separate AI credits. **Implication:** Tana is no longer the automatic PKM benchmark; its outliner base is fragmented and up for grabs.
- **Notion — AI bundled into Business with credit meters.** Free (7-day history, 5MB files, limited AI trial), Plus $10/member/mo annual ($12 monthly), Business $20/$24 includes Notion Agent/AI Meeting Notes/Enterprise Search beta with 1,500 Standard + 500 Select credits (existing workspaces moved Nov 2, 2026), Enterprise custom; extra AI credits $10/1,000. 2026: Custom Agents (Feb), Mail/Calendar, credit pricing. Cloud-only; **no E2EE/local files**; offline works only in desktop/mobile for marked/downloaded pages; complaints about price/credit creep, slow large DBs, cramped mobile.
- **Craft — offline, API/MCP, AI agents; pricing moving.** Free Starter 1,500 blocks/1GB/~20 lifetime AI sessions; Plus has listed around $8/mo (promos $4.80–$6; recent tracking showed $6 after sale), Family ~$11.20 (was $9), Team $5/member/mo min 3, Enterprise custom; students free. Added offline (Feb 2026), API + MCP on all plans (Mar 2026), Craft Agents (Feb 2026), AI models including optional local/BYOK. Still cloud-proprietary store, server-side encryption only, pricing changes frequently; Android support weak/contested (reports conflict; treat as not a first-class platform).
- **Heptabase — paid-only, AI-credit tiers.** As of Oct 23, 2026 no free tier (7-day trial); Pro ~$8.99/mo annual (early bird) or $11.99 monthly, Premium ~$17.99–$23.99 (1,800 credits), Premium+ ~$53.99 (8,100 credits), annual discounts ~25%; AI credits cover Agent/Tutor, BYOK allowed, MCP/CLI with 65+ tools, offline apps on all platforms. Tiers mostly meter AI, not core features. Cloud, not E2EE, not Markdown-folder.
- **Reflect — rebuilt as Reflect Open (July 14, 2026).** Open-source local-first Mac app (v0.21 by Dec 2026) storing plain Markdown in a chosen folder with rebuildable SQLite index; daily notes, backlinks, BYOK AI (Cmd+J), `private: true` excludes notes from AI, iCloud Drive or Git sync, browser clipper; free on Mac, iPhone/iPad paid **$9.99/mo or $99/yr**. No own E2EE for Open; Classic cloud E2EE app remains maintained at ~$10/mo annual; Windows/Linux experimental, no Android. **Reported sync bugs lost notes in 2026** — proof that local-first + sync reliability is the hard part Muninn can win on.
- **Joplin 3.7 (Aug 31, 2026) — privacy rival adds AI/MCP/whiteboards.** AI chat (Joplin Cloud AI, OpenAI, Anthropic, or local Ollama/LM Studio; AI off by default per privacy post), semantic search with background embedding index, MCP server for external agents, desktop whiteboards, real Markdown table editor, faster/safer sync, Obsidian vault import, notebook publishing. 3.8 pre-release (Nov 2026) adds more sync/conflict/lock hardening. Pricing remains free OSS + paid Joplin Cloud. **Implication:** Joplin now overlaps Muninn's open/whiteboard/privacy story and adds AI/MCP; Muninn needs per-note lock clarity, import, and agent access to keep differentiation.
- **Apple Notes — Markdown and Siri AI.** iOS/iPadOS 26 + macOS Tahoe 26 (2025): Markdown import and export (converts to/from rich text, not raw Markdown editing), adaptive toolbar; existing audio recording/transcription + Apple Intelligence summaries; ADP enables E2EE for iCloud Notes. iOS 27.3 (Dec 2026): Siri AI can create/edit/delete notes, folders, tags, lock/unlock, scan documents, start/stop recordings; daily limits apply. No public API, Apple-only, proprietary NoteStore, 5GB free iCloud; Markdown round-trip is not lossless.
- **Local-first + AI/MCP indie wave.** New 2026 local-Markdown apps such as Kuku, Moldavite (built-in MCP, local semantic search, note lock, iCloud), ivyNote, Noted (Ollama/LM Studio), and anarlog (local-first AI meeting notes, BYOK/local models) crowd the "plain Markdown + agent access" niche. The differentiator is shifting from "we have AI" to **"local by default, explicit consent, no telemetry, works with agents."**

### 11.2 Market pain points from reviews/community (late 2026)

- **Obsidian:** plugin conflicts, setup/customization rabbit hole, editor/Markdown frustrations, slow/stuttery mobile especially large vaults, sync conflicts/resurrected files and cost of official Sync; users rely on external AI agents rather than built-in AI.
- **Logseq:** DB beta data-loss warnings/backups, migration/import pain, no clean DB→file-graph round-trip, missing PDF/whiteboards in DB version, split confusion; OG users fear abandonment.
- **Notion:** AI locked to Business + credits, price creep, partial offline, slow big databases, no E2EE/local ownership; Trustpilot/Capterra complaints about charges/support/mobile.
- **Reflect Open:** sync reliability bugs reportedly lost notes (iPhone→Mac, silent drops); no mobile Android; BYOK AI adds separate provider cost.
- **Capacities:** closed/cloud, no E2EE, RAM/performance on large vaults, AI budget pauses, no real-time collab.
- **Bear:** Bear Web tied to Apple ID/iCloud and breaks with ADP; no web export/encrypted notes; subscription split (legacy vs Web tier).
- **Craft:** no native Android certainty, repeated pricing changes/promos, cloud proprietary store.
- **Tana:** outliner users displaced by meeting-platform pivot; separate products/pricing; credit top-ups.
- **General:** users are tired of subscription + AI-credit stacking and cloud lock-in; demand is rising for plain files, offline, local/BYOK AI, MCP/agent access, and trustworthy sync/export.

### 11.3 What live validation changed in this report

1. **Raised structured Markdown views (Bases) to table stakes** and added "editable properties + simple property view" to must-have; added a should-have "Bases-like property views" row and gap-analysis row.
2. **Strengthened the plain-files wedge:** Logseq's DB pivot and Reflect's rebuild validate the file-first direction (Reflect adopts it; Logseq leaves it), while Logseq OG refugees are a new target cohort.
3. **Added local AI/MCP to the near-term roadmap** (Horizon 1 should-have: read-only MCP/CLI + local semantic search; Horizon 2: BYOK/local AI), replacing the earlier assumption that AI could wait indefinitely while rivals (Joplin, Anytype, Craft, Heptabase) shipped it.
4. **Updated pricing and platform rows** for Obsidian, Logseq, Bear, Notion, Craft, Capacities, Tana, Heptabase, Anytype, Reflect, Joplin, Apple Notes; noted **Obsidian still has no official web app** (only Clipper/Publish/community shims) and **Bear Web's ADP limitation**.
5. **Added 2026 pain points** (Obsidian mobile/editor/plugins, Notion AI credit/price/offline, Reflect Open data-loss reports, Logseq DB migration risk) as evidence for Muninn's reliability-and-ownership positioning.
6. **Reframed collaboration:** Obsidian plans collaboration in 2027 and Tana/Notion push meetings/agents, but Muninn should still not build real-time multiplayer now.

### 11.4 Source URLs (checked 2026-12-30)

- Obsidian pricing: https://obsidian.md/pricing · Bases 1.9.10 changelog: https://obsidian.md/changelog/2025-08-18-desktop-v1.9.10/ · roadmap (CLI/headless/collab): https://obsidian.md/roadmap · State of Obsidian 2026: https://obsidian.md/2026 · no official web app discussion/roundup: https://sumibako.com/blog/is-there-a-web-version-of-obsidian · community browser shim example: https://github.com/gchongo/obsidian-web
- Logseq DB guide: https://logseq.org/guide/logseq-db · downloads: https://logseq.org/guide/logseq-download · community DB notes: https://discuss.logseq.com/t/whats-new-with-logseq-db-april-26-2026/34977
- Bear Web FAQ: https://bear.app/faq/bear-web-requirements-and-limitations/ · launch announcement: https://community.bear.app/t/bear-web-is-now-live/20278 · Bear Pro pricing: https://bear.app/faq/features-and-price-of-bear-pro/
- Anytype pricing: https://anytype.io/pricing/ · FAQ: https://anytype.io/faq/ · sync/backup docs: https://doc.anytype.io/anytype/data/sync-and-backup · 0.58 release: https://github.com/anyproto/anytype-ts/releases · Feb 2026 update: https://blog.anytype.io/february-community-update-2026/
- Capacities pricing: https://capacities.io/pricing · review/pricing snapshot: https://techpresso.co/reviews/capacities-review
- Tana pricing: https://tana.inc/pricing · pivot/split coverage: https://aitrendtool.com/tools/tana · https://dexi.net/compare/tana-vs-reflect
- Notion pricing/features: https://www.notion.com/pricing · review snapshot: https://teczpert.com/notion-review-2026
- Craft pricing: https://craft.do/pricing · support plans: https://support.craft.do/en/account-and-subscription/subscription-plans · review snapshot: https://saascritique.com/reviews/craft
- Heptabase pricing: https://heptabase.com/pricing · plans/credits help: https://support.heptabase.com/en/articles/12990121-plans-and-pricing · review snapshot: https://academy.techpresso.co/reviews/is-heptabase-worth-it
- Reflect Open: https://reflect.app (homepage) · App Store: https://apps.apple.com/us/app/reflect-open/id6787385615 · review incl. sync-loss reports: https://theproofdesk.com/reflect-app-review-2026-reflect-open · https://toolgpa.com/tools/reflect
- Joplin 3.7 release notes: https://github.com/laurent22/joplin/tree/dev/readme/news/20260831-release-3-7.md · news index: https://joplinapp.org/news · changelogs: https://joplinapp.org/help/about/changelog/android
- Apple Notes iOS 26 Markdown: https://sekin.in/heres-everything-new-for-apple-notes-in-ios-26 · iOS 27.3 Siri AI: https://9to5mac.com/2026/12/15/apple-notes-adds-a-powerful-new-advantage-in-ios-27-3
- Obsidian mobile/community pain threads: https://reddit.com/r/ObsidianMD/comments/1qap5ra/how_do_you_feel_about_the_obsidian_mobile_app · complaints aggregation: https://tryorbye.com/products/obsidian/problems
- Local-first/AI indie examples: https://github.com/mauropereiira/Moldavite · https://producthunt.com/products/kuku · https://macmyths.com/noted-ai-a-local-first-privacy-preserving-ai-note-assistant

---

## Evidence / source list

- `README.md:22-25,44-88,228-236,238-261,263-276,310-328,27-42` (vault, features, languages, CLI/lint, sync, note lock/limits, sponsors).
- `ARCHITECTURE.md:3-7,49-85,111-149,160-174,187-199,200-205,219-314,315-319,345-356` (file truth, scan/graph, save/conflict/recovery/history/undo, window geometry, no side DB/trash, attachments, Kanban/Board safety, atomic writes, shared UI).
- `docs/compatibility.md:14-26,30-64,66-90,112-125,129-136,184-198,202-225,237-267,271-292` (contracts, formats/read-only frontmatter, encryption, SAF, sync schema, installer, platform/Vulkan, versioning, experimental web/WASM).
- `CHANGELOG.md` cited ranges: `7-16` (properties), `36-38` (OCR), `42-46` (Android scale/backgrounding), `52` (touch boards), `91-94` (Android transfer/SAF/multi-vault), `109` (RTL seam), `126-130`, `156-158` (Mermaid/LaTeX), `181-182`, `237`, `260-264`, `289-295`, `383-400`, `1122-1356` (Kanban history).
- `PRIVACY.md:7-13,27-31,33-37,39-59,65-77`; `docs/store-listing.md:11,27-66`; `docs/android.md:9-57,166-208,369-404,650-656`.
- `docs/research/android/05-mobile-plan.md:7,18`; `docs/research/android/06-parity-status.md:30-45`; `docs/rich-markdown-findings.md:3-25,36-55`; `docs/web.md`.
- `crates/muninn-core/src/search.rs:46-74`; `crates/muninn-ui/src/kanban_links.rs:8-11,130-140`; `crates/muninn-core/src/kanban/dates.rs:40`; `crates/muninn-ui/src/kanban_dates.rs:1056-1105`; `Cargo.toml` (0.22.1).
- **Competitor knowledge:** initial prior-knowledge baseline, updated by the dated live validation in §11 with source URLs (accessed 2026-12-30). Pricing/features are volatile; re-verify before external publication.

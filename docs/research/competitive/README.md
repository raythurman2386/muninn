# Muninn competitive research — 2026-12-30

Local research collection produced by an 8-agent DeepSeek V4.1 Flash swarm. Each agent audited one slice of the Muninn repository and validated competitor/market claims with targeted live web research on **2026-12-30** (official vendor pages, changelogs, docs, pricing; reviews/community only where labelled secondary).

**Research baseline (2026-12-30).** The reports below are the pre-implementation audit; the implementation and verification record is tracked in [IMPLEMENTATION_STATUS.md](IMPLEMENTATION_STATUS.md).

## Start here

1. **[00-MASTER-REPORT.md](00-MASTER-REPORT.md)** — executive verdict, strengths, market changes, gaps, positioning, roadmap, top 12 actions, risks/decisions.
2. **[09-prioritized-backlog.md](09-prioritized-backlog.md)** — deduplicated fix/feature backlog with priority, effort, wave, and report links.
3. Read the component reports below for file:line evidence, acceptance criteria, and live-source URLs.

## Component reports

| # | Report | Scope |
|---|---|---|
| 01 | [01-editor-markdown.md](01-editor-markdown.md) | Write/Read, Markdown fidelity, export/print, properties, templates, images, find, spellcheck, writing QoL |
| 02 | [02-knowledge-graph-linking.md](02-knowledge-graph-linking.md) | Wikilinks, backlinks, graph, search, tags, daily notes/templates, embeds, queries, hygiene |
| 03 | [03-sync-security-platforms.md](03-sync-security-platforms.md) | Sync, version history/backup/trash, encryption, credentials, sharing, provider/platform trust |
| 04 | [04-ux-navigation-qol.md](04-ux-navigation-qol.md) | Shell/IA, tabs/recents/favorites, search/palette, onboarding, settings, mobile touch, QoL |
| 05 | [05-platform-parity-quality.md](05-platform-parity-quality.md) | Desktop/Android/web parity, performance, a11y, i18n/RTL, distribution, CI/release gates |
| 06 | [06-extensibility-ecosystem.md](06-extensibility-ecosystem.md) | CLI/local API/MCP, import/export, capture, interop, templates/themes, plugin stance |
| 07 | [07-bugs-correctness-audit.md](07-bugs-correctness-audit.md) | Issue register, data-integrity/data-loss risks, technical debt, doc drift, regression tests |
| 08 | [08-competitor-landscape-positioning.md](08-competitor-landscape-positioning.md) | Market map, competitor snapshots/pricing, pain points, wedge/messaging, portfolio, 3-horizon roadmap |

## Method and caveats

- **Muninn evidence:** companion reports cite repository `file:line`; bugs in report 07 are labelled Verified vs Inference with confidence.
- **Competitor evidence:** reports 01–06 and 08 include dated live-validation sections with source URLs. Pricing/features are volatile; re-check before external publication.
- **Prior-knowledge baseline:** initial competitor baselines were written from model knowledge before web validation; where live research corrected a claim, the report's live-validation section records the correction.
- **Repository baseline:** `main` at `02e82ff`, workspace version `0.22.1` (`Cargo.toml`).
- **Local outputs only:** markdown reports under `docs/research/competitive/`; no app changes, no commits/pushes.

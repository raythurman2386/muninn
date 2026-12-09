# Rich Markdown findings: inline extensions and Typst

Scope: research only for superscript/subscript/mark and Typst. Nothing in this section was implemented in Muninn; shipped features are Mermaid and Rune's math (display fences + inline `$…$`).

## 1. Superscript, subscript, `==mark==`, inline math

### What pulldown-cmark 0.13.6 actually offers

Muninn's lock resolves a single `pulldown-cmark 0.13.6`. Its `Options` bitflags include:

- `ENABLE_SUPERSCRIPT` (`1 << 13`) -> `Tag::Superscript` from `^sup^` (`lib.rs:732`, `lib.rs:253-258`).
- `ENABLE_SUBSCRIPT` (`1 << 14`) -> `Tag::Subscript` from `~sub~` (`lib.rs:733`, `lib.rs:259-263`).
- `ENABLE_MATH` (`1 << 10`) -> `Event::InlineMath` / `Event::DisplayMath` from `$…$` / `$$…$$` (`lib.rs:718`, `lib.rs:544-559`).

Rune's pinned `rune-kit` hardcodes `Options::ENABLE_STRIKETHROUGH | ENABLE_TABLES | ENABLE_TASKLISTS` in both parsers (`crates/rune-kit/src/markdown/parser.rs:117`, `render/source_copy.rs:45-46`). There is no builder option, theme token or config path to change that from an app: `MarkdownStyle` is colours/sizes only and `Options` is imported privately.

Even if the bits were flipped, rune-kit would not render the results. `Style` has no `Superscript`, `Subscript` or `Mark` variant (`markdown.rs:127-140`); the event walk drops unknown tags (`parser.rs:337-347`, `403`, `498`), so sup/sub would render as plain text and `InlineMath`/`DisplayMath` events would be **deleted**. Adding `ENABLE_MATH` at the pulldown layer is therefore actively harmful: it loses note text. Do not do it.

There is no custom inline-syntax hook in pulldown-cmark. `BrokenLinkCallback` only fires for unresolved reference links; `==mark==` parses as literal `Event::Text`.

### What ships without a Rune PR

- **Inline and display math: yes.** Rune's own optional `math` feature already implements `$…$`, `\(…\)`, `$$…$$`, `\[…\]` and closed ` ```latex ` / ` ```math ` fences, with deliberately conservative delimiters (`crates/rune-kit/src/parser/math.rs:749-784`): prices (`$5 and $6`), `$HOME` and `$0.60 to $12.50` stay text. It renders into `Style::Math` spans and lazily rasterises on a background worker. This is why inline math is included in this change at no extra Rune cost.
- **`==mark==`: only an approximation.** Muninn's `preview_note` pipeline (`crates/muninn-core/src/preview.rs:109-140`) already rewrites source before rendering; `==x==` could be stripped and re-emitted as byte ranges painted with `Markdown::highlights()` + `Highlight::bg`. That is a visual highlight, not a semantic mark, must skip code spans/fences, and changes copied source. Rewriting to raw `<mark>` HTML does not work: rune-kit drops inline HTML events and a line starting with `<mark>` becomes an HTML block whose payload is also dropped, losing content.
- **Sup/sub: only a lossy approximation** (Unicode superscript substitution in the same rewrite pass), which breaks copy/search/matching and has partial glyph coverage. Not recommended.

### Conflicts that matter if we ever do upstream these

- With `ENABLE_SUBSCRIPT`, single-tilde `~old~` changes from strikethrough to subscript; `~~old~~` stays strikethrough. Existing notes silently change meaning.
- Both extensions reuse emphasis flanking rules, so the common chemistry/math forms do **not** parse: `H~2~O`, `2^10^`, `x^2^`, `e^x^` remain literal text. Only forms with valid flanking (e.g. `^note^`, `~a b~`) work. Matched carets in prose (`I ^love^ it`) would silently become `<sup>`.

### Recommendation

Do not add `ENABLE_SUPERSCRIPT` / `ENABLE_SUBSCRIPT` / `ENABLE_MATH` to Rune. If sup/sub or real `==mark==` is wanted later, send a PR to `anomalyco/rune` that adds the parser pre-pass plus renderer styles (`Style::Superscript`, `Style::Subscript`, `Style::Mark`), plain-text/memo/bidi/autolink handling and a theme colour; then bump the Muninn pin. For mark specifically, the cheapest upstream change is to scan `==…==` into the existing `highlights` paint, avoiding a new `Style`. Keep inline math on Rune's existing `math` feature, not pulldown's `ENABLE_MATH`.

## 2. Typst feasibility (research only, not implemented)

### Verdict

Technically feasible, wrong weight class for notes. Typst is a full typesetting engine (~210 KLOC with plugins, bibliography and syntax highlighting always compiled; no feature gates), not a math/diagram renderer. Do not add it as a core dependency.

### Evidence

- Current crates.io line is 0.15.1, Apache-2.0, MSRV 1.92. `typst` (compile), `typst-library`, `typst-html` (experimental, standalone documents, no fragment/CSS story), `typst-svg` (the useful export), `typst-pdf`, `typst-render`, `typst-assets` (6.36 MB compressed fonts/data), `typst-kit` (CLI helpers; avoid on wasm because of system fonts/filesystem).
- wasm32 is supported in principle: typst.ts 0.7.0 ships a 27 MB raw / 7.62 MB gzip compiler wasm, `typst-wasm` 1.0.0 ships ESM bindings, and wrappers such as `typst-bake` (0.3.1) explicitly CI-test `wasm32-unknown-unknown` with a `js-clock` feature. The core dependency tree is pure Rust. You must implement `typst::World` in memory; do not link `typst-kit`'s font scan.
- wasm traps: `std::time::Instant` / `SystemTime::now()` panic on `wasm32-unknown-unknown`, no threads (`rayon` degrades, `spawn` panics). `typst-bake`'s `js-clock` feature is the known fix.
- Size: math-only stripped builds are still ~8.3 MB raw / ~3.1 MB brotli wasm; full compiler ~7.62 MB gz. Native `typst-cli` static binary ~17 MB. By comparison Rune's Mermaid adds about 1.2 MiB to Muninn's desktop binary and 0.66 MB to the wasm; Rune's math adds wasmi plus ~566 KB of embedded assets.
- Licensing: Typst Apache-2.0; `usvg`/`resvg` MPL-2.0 and `tiny-skia` BSD-3-Clause are already allowed by `deny.toml`. `typst-assets` would duplicate bundled fonts.
- Server-side rendering is not appropriate: it breaks Muninn's offline/local-first and note privacy. `typst.ts` is npm-only and needs COOP/COEP for its worker backend.

### Recommendation if `.typ` documents are ever wanted

Gate it behind a non-default optional crate (e.g. `muninn-typst` / feature `typst`), implement an in-memory `World` with embedded fonts and a wasm-safe clock, add ` ```typst ` fences in Rune (a `Fence::Typst` beside `Fence::Mermaid` in `parser.rs`), compile to SVG, cache by content hash + width + theme, and put the compiler in its own wasm worker so `app_bg.wasm` does not double. Do not use `typst-html` for embedding. For math alone, prefer Rune's existing math feature (already shipped).

No Typst code, dependency or fence was added in this change.

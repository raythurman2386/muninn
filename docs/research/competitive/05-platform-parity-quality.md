# 05 — Platform parity, performance/scalability, accessibility, i18n and release quality

> Research snapshot of `/mnt/development/muninn` at `0.22.1` (CHANGELOG.md:9).
> **Update 2026-12-30:** the original audit was local-only; a targeted live web
> validation pass was then run and is recorded in **§11 Live web validation
> (2026-12-30)**. Competitor claims in §4 that changed are marked **[L]** (live-
> verified 2026-12-30) or revised inline; any remaining unmarked competitor
> statements are still **[C] known public feature set (not live-verified)**. No
> 2026 pricing claims are relied on.

## 1. Scope and method

This report audits Muninn's platform parity (Linux, macOS, Windows, Android, web/PWA),
startup and large-vault performance, graph performance, memory/battery behaviour, file
watching, crash recovery, distribution and updates, accessibility, i18n/RTL readiness,
high-DPI/text scaling, and release quality.

Method: read `README.md`, `ARCHITECTURE.md`, `docs/compatibility.md`, `CHANGELOG.md`,
`docs/android.md`, `docs/research/android/06-parity-status.md`, `docs/web.md`,
`docs/a11y-checklist.md`, `docs/i18n.md`, `docs/windows-distribution.md`,
`docs/release-admin.md`, `web/README.md`, the named source files, and CI workflows;
then cross-checked every claim against source or a guard test. On 2026-12-30 a
targeted live validation pass (websearch/webfetch, sources in §11) checked current
competitor platform availability, 2025–2026 release changes, accessibility and
performance claims.

Labels used below:

- **[V] Verified** — stated in a repository file or source at the cited line.
- **[I] Inference** — my judgement from verified facts; not directly measured here.
- **[C] Competitor** — known public feature set (not live-verified).
- **[L] Live-validated competitor fact** — checked on 2026-12-30 against the
  vendor/community source listed in §11; still subject to change after that date.

No app code, tests or other docs were modified. Only this report was created and
then updated in place.

## 2. Executive summary — top 8 platform/quality gaps and fixes

1. **Android rotation is a hard functional blocker.** On Pixel 10/Android 17, rotating
   fails in the pinned Rune surface reconfigure (`Surface::configure` GPU-idle wait,
   #514) and leaves a blank window; this blocks landscape Board, landscape + IME, and
   landscape 200% text gates (`docs/research/android/06-parity-status.md:35-36,164-168`).
   Fix: upstream Rune surface-lifecycle fix, then an on-device rotation gate covering
   text, caret, board camera and Kanban state.
2. **No native iOS host; the PWA is the only iOS door and is explicitly experimental.**
   The mobile plan chose Android only (`docs/research/android/05-mobile-plan.md:7,18`),
   and the compatibility contract still calls the web target experimental
   (`docs/compatibility.md:273-281`). Safari 15.2–16.3 can read/sync but cannot save a
   page edit (`docs/web.md:411-420`). Fix: publish an explicit iOS stance and either
   harden the PWA (save-path fallback, tested browser matrix) or start a Rune iOS host.
3. **Direct-download trust and update coverage are uneven.** macOS and Windows zip
   builds are unsigned, so Gatekeeper/SmartScreen may warn (`README.md:175-179`); macOS
   autostart is unsupported (`crates/muninn-ui/src/autostart.rs:3-11,28-30`); Windows
   self-update returns `Unsupported` (`crates/muninn-ui/src/self_update.rs:39-40`);
   winget was dropped (`docs/windows-distribution.md:203-205`); there is no Intel macOS
   or ARM64 Windows build (`docs/compatibility.md:221-222`). Fix: signing/notarization
   decision, explicit Store-managed update truth, and the pending clean-VM matrix.
4. **Accessibility verification stops at the accessibility tree.** A 2026-11-15 AT-SPI
   tree pass fixed five unnamed fields, but no spoken Orca session has been run
   (`docs/a11y-checklist.md:8-16,85-88`); Android TalkBack and Accessibility Scanner
   were not run (`docs/research/android/06-parity-status.md:38,167-168`). Bare-URL link
   names need an upstream Rune API (`docs/a11y-checklist.md:79-84`), and per-shape Board
   objects are only "as far as Rune allows" (`docs/a11y-checklist.md:89`). Fix: spoken
   passes on Orca/VoiceOver/Narrator/TalkBack, plus the upstream link-label request.
5. **i18n is five LTR locales, with RTL still unwired and no CJK pack.** `Lang::SHIPPED`
   is English, Spanish, French, German and Brazilian Portuguese
   (`docs/i18n.md:20-28`; `README.md:226-236`); `El::dir`/mirroring is not wired in any
   view (`docs/i18n.md:832-836`); no RTL locale ships (`docs/a11y-checklist.md:101-106`).
   System-locale detection falls back to English on a Dock-launched macOS app and a
   typical Windows process (`docs/i18n.md:634-643`), and translated UI-smoke
   expectations are still missing (`docs/i18n.md:884-895`). Fix: wire RTL layout before
   claiming it, add an RTL pack, verify OS locale on macOS/Windows, add CJK packs.
6. **Performance is well engineered but not end-to-end gated.** Startup chunks reads to
   an ~8 ms budget and the graph has a 2,000-note step budget
   (`CHANGELOG.md:588-599`; `crates/muninn-graph/tests/perf.rs:1-47`), yet there is no
   CI-enforced cold-start, frame-time or RSS budget across platforms, Android smoothness
   (C12) is unmeasured (`docs/research/android/06-parity-status.md:41`), a 2,000-note
   graph settles only around frame ~2,600 (`ARCHITECTURE.md:82-84`), and the watcher
   performs ~2,000 metadata stats every 1.5 s on the UI thread
   (`crates/muninn-ui/src/watch.rs:1-12`). Fix: a cross-platform perf harness with
   budgets and trend gates.
7. **Storage and durability guarantees differ by host.** Android SAF folder vaults have
   no atomic replace, no reliable mtime/change notification, no POSIX rename, no
   cross-app lock and no sync (`docs/android.md:369-413`); the browser OPFS store has a
   mirror-to-OPFS flush window (`docs/web.md:276-288`); Android has no background sync
   and no biometrics yet (`docs/android.md:946-961`). Fix: surface provider capability
   honestly, add explicit refresh/observer support, and keep the recovery copy visible.
8. **Release governance still has manual gaps.** The secret canary is defined but not a
   required check (`docs/release-admin.md:38-50`); the Windows clean-VM/Store-update
   matrix is pending (`docs/windows-distribution.md:263`); Android's upload key is a
   manual first-use lock-in (`docs/research/android/06-parity-status.md:122-127`); and
   there is no crash reporting, only a local session log
   (`crates/muninn-ui/src/state.rs:1096,2299-2408`). Fix: required-check administration,
   an opt-in local diagnostics export, and a recorded device/VM release matrix.

## 3. Current parity and evidence

### 3.1 Platform matrix

| Surface | Linux | macOS | Windows | Android | Web/PWA |
| --- | --- | --- | --- | --- | --- |
| Packaging / channels | tarball, AppImage, `.deb`, AUR (`README.md:132-137`; `docs/compatibility.md:166-198`) | aarch64 tarball only (`README.md:138`; `docs/compatibility.md:205-214`) | x86_64 zip + Store MSIX; no ARM64 (`README.md:139-141`; `docs/compatibility.md:212-214`) | arm64-v8a + x86_64 APK/AAB (`scripts/android-build.sh:90,95-97`) | self-hosted nginx image + public demo (`web/README.md:1-12`) |
| Platform floor | glibc 2.35, Vulkan loader + driver required (`docs/compatibility.md:216-235`) | Apple Silicon only; unsigned (`docs/compatibility.md:221`; `README.md:175-179`) | static CRT, no VC++ redist; target x64 (`docs/windows-distribution.md:24-28`) | minSdk 26, targetSdk 36, 16 KB aligned (`crates/muninn-android/AndroidManifest.xml:14-16`; `scripts/android-build.sh:131-152`) | modern browser; Safari 15.2–16.3 read-only (`docs/web.md:411-420`) |
| Core notes/graph/board/kanban | Yes | Yes | Yes | Yes, shared `muninn-ui` (`docs/android.md:1-7`) | Yes, shared `muninn-ui` (`docs/web.md:45-66`) |
| Sync | GitHub, Drive, Tailscale (`README.md:72-73,265-276`) | same | same | Drive only; manual; no background sync (`docs/research/android/06-parity-status.md:47-62`; `docs/android.md:946-961`) | GitHub PAT + Drive GIS; Tailscale open/desktop-only (`docs/web.md:290-368,428-442`) |
| Crash recovery | XDG state recovery copies (`ARCHITECTURE.md:118-127`) | same | same | app-private flush + recovery (`docs/research/android/06-parity-status.md:43`) | OPFS state home, flush window (`docs/web.md:276-288`; `CHANGELOG.md:486-493`) |
| External-change watch | 1.5 s metadata snapshot (`ARCHITECTURE.md:128-135`; `watch.rs:1-27`) | same | same | app-private: yes; SAF folder: empty snapshot + Refresh (`docs/android.md:384-390`) | OPFS mirror reloads; no OS watcher |
| Self-update | tarball + AppImage only (`self_update.rs:9-32,289-299`) | tarball only | Unsupported (`self_update.rs:39-40`) | Store-managed | service-worker shell update (`web/README.md:36-50`) |
| Tray / autostart / global shortcut | tray opt-in; XDG autostart; Ctrl+Alt+M (`autostart.rs:3-7`; `global_shortcut.rs:1-17`) | shortcut only; autostart unsupported (`autostart.rs:28-30`; `CHANGELOG.md:1620`) | zip: Run key; MSIX: Windows startup task (`autostart.rs:9-11`; `docs/windows-distribution.md:165-169`) | n/a | n/a |
| Window geometry | Blocked: fixed 1180×780, min 840×560 (`ARCHITECTURE.md:160-174`; `crates/muninn-app/src/main.rs:156-164`) | same | same | n/a | n/a |
| Verification claim | CI matrix + release checks | CI builds; no signed/notarized artifact | CI builds + Store listing; clean-VM matrix pending (`docs/windows-distribution.md:263`) | device smoke 2026-12-07/20; rotation/TalkBack pending (`06-parity-status.md:68-103,147-168`) | CI image + HTTP smoke; browser support caveats (`docs/web.md:411-426`) |

### 3.2 Shared quality systems that do exist

- **Crash safety:** atomic temp+fsync+rename writes, guarded saves with conflict
  resolution, XDG recovery copies, a bounded trash (500 files / 100 MiB), and Board /
  Kanban recovery (`ARCHITECTURE.md:111-135,192-196,315-319`).
- **File watching:** no `notify` dependency; a metadata-only snapshot every 1.5 s with
  directory mtimes; stores that cannot report reliable mtimes get an empty snapshot
  (`watch.rs:1-27`).
- **Graph performance:** uniform spatial grid above 200 notes, deterministic layout,
  dormancy when heat is zero, a 2,000-note release budget of 50 ms p95 (about 4.8 ms
  measured), and tag nodes covered by the same budget
  (`crates/muninn-graph/tests/perf.rs:1-47,61-103`; `ARCHITECTURE.md:62-85`).
- **Startup:** vaults ≤100 files load synchronously; above that, chunked reads with an
  ~8 ms per-poll budget, progress bar and Escape cancel; a 10,000-note vault went from
  ~4.9 s/200 polls to ~1.0 s/7 polls (`ARCHITECTURE.md:49-56`; `CHANGELOG.md:588-599`).
- **Accessibility infrastructure:** AccessKit roles/names, contrast tests pinned in
  `crates/muninn-ui/tests/contrast.rs`, reduced-motion tests, keyboard-complete graph,
  modal focus return in palette/Kanban, and 48 dp touch targets
  (`docs/a11y-checklist.md:18-50`; `crates/muninn-ui/tests/graph_keyboard.rs:52-125`).
- **Text scaling and density:** `Cx::system_text_scale()` clamped to 1.0–2.0, with an
  Android host override because pinned Rune does not sample `Configuration.fontScale`
  (`crates/muninn-ui/src/system_text_scale.rs:1-12`; `crates/muninn-ui/src/view.rs:190-208`).
- **i18n seam:** typed compile-checked catalog, five packs, plural categories, date
  tables, a Pseudo locale, an i18n lint and an overflow geometry harness at 840×640 and
  1180×780 in five languages (`docs/i18n.md:386-431,595-619,743-774`).
- **Release discipline:** release preflight requires tag/version/CI agreement, tags are
  immutable, assets carry checksums, Sigstore bundles and GitHub attestations, glibc
  floor checks, no-VC++-redist checks, and 16 KB Android alignment
  (`docs/release-admin.md:10-30`; `docs/compatibility.md:166-198`;
  `.github/workflows/release.yml:121-127,261-280,323-327`).

## 4. Competitive baseline

Entries marked **[L]** were live-validated on **2026-12-30** (sources in §11); all
other competitor statements remain **[C] known public feature set (not live-verified)**.

| Capability | Leaders (examples) | Muninn status | Severity | Notes |
| --- | --- | --- | --- | --- |
| Platform breadth | Obsidian, Joplin, Notion, Craft, Anytype, AppFlowy, Notesnook, OneNote, iA Writer ship desktop + iOS + Android; Logseq ships desktop + iOS/Android file graphs plus a 2.0 DB beta with new mobile apps [L]; Apple Notes and Ulysses are Apple-only [L]; Bear is native macOS/iOS/iPadOS plus **Bear Web** (beta, Pro-only, "not intended as a standalone" app) and still has no native Windows/Android [L]; Zettlr is desktop-only [L] | Linux, macOS aarch64, Windows x64, Android, web PWA; **no iOS** (`README.md:132-141`; `05-mobile-plan.md:7,18`) | **P0** | iOS is still the largest missing market; PWA is a stopgap. Competitors that lack native Windows/Android (Bear) now offer a web complement, so "web door" is table stakes |
| Local-first plain files | Obsidian, Joplin, SiYuan, Zettlr, iA Writer; Logseq file graphs remain Markdown/Org, but Logseq 2.0 DB graphs use local SQLite (beta, data-loss warning) [L]; Notion/OneNote/Apple Notes are cloud-first (Notion added offline mode for downloaded pages in Aug 2025 [L]) | Strong: vault is a folder of `.md`; `.excalidraw` boards; Markdown Kanban (`README.md:22-25,46-71`; `ARCHITECTURE.md:3-7`) | Strength | Best-in-class transparency; a real differentiator against cloud-first apps and against Logseq's DB direction |
| Sync breadth + E2EE | Joplin (many providers + E2EE), Obsidian Sync, Anytype (encrypted P2P, global P2P Dec 2026 [L]), Notesnook (E2EE), SiYuan (S3/WebDAV, E2EE sync [L]), AppFlowy (cloud/self-host [L]), Notion offline sync [L], iCloud/Dropbox/OneDrive integrations | GitHub, Google Drive, Tailscale on desktop; GitHub/Drive on web; Drive on Android; **manual Sync Now, no background sync, no E2EE sync** (per-note lock only) (`README.md:263-276`; `06-parity-status.md:61-62`) | **P1** | Narrow provider list and no background sync; Tailscale is desktop-only (`docs/web.md:428-442`) |
| Updates and signing | Store apps auto-update; Obsidian/Joplin ship signed in-app updaters; Bear/Ulysses via App Store; Logseq self-updates on Windows [L] | Linux tarball/AppImage self-update with checksum + Sigstore + rollback; Windows Store-managed MSIX; Windows zip self-update unsupported; macOS unsigned; no notarization (`self_update.rs:9-40`; `README.md:175-179`) | **P1** | Update engine is unusually rigorous; channel coverage and trust warnings are the gap |
| Accessibility | Apple Notes/VoiceOver, OneNote/Narrator/Immersive Reader; Joplin shipped accessibility refinements, reduce-motion support and accessible PDF export in 2025–26 [L]; Notion added high-contrast mode (Jul 2026) [L]; Bear Web made accessibility progress in 2026 [L]; Obsidian screen-reader and VoiceOver gaps are still reported in 2025–26 [L] | Strong automated tree/contrast/reduced-motion/48 dp work; **no spoken screen-reader pass**, bare-URL names blocked upstream, board per-shape objects limited (`docs/a11y-checklist.md:8-16,77-93`) | **P1** | Verification gap, not an absence of engineering; competitors are actively closing theirs |
| i18n / RTL | Notion, OneNote, Apple Notes, Craft, Joplin, SiYuan support many locales including RTL; Obsidian 1.16 added region date formats and digit sets including Arabic, Bengali, Persian, Khmer, Nepali and Tamil [L]; Notesnook reached 11 languages on mobile (Oct 2026) [L]; Craft added localization (Oct 2026) [L] | 5 LTR locales; RTL seam only; no RTL pack; no CJK; one/other plurals; no number grouping (`docs/i18n.md:20-28,884-895`) | **P1/P2** | Architecture is clean; breadth is thin, and Obsidian now ships digit shaping Muninn lacks |
| Large-vault performance | Obsidian 1.16 reports faster startup, indexing and large-table editing [L]; SiYuan 3.9 improved startup and sync performance [L]; Notion rewrote its iOS app in SwiftUI with a claimed 2× faster launch (Oct 2026) [L]; AppFlowy fixed window-bounds restore on secondary monitors (Apr 2026) [L] | Chunked startup, 2,000-note graph budget, bounded undo/trash/recovery; no end-to-end CI perf budget; graph settle ~frame 2,600 at 2,000 notes (`ARCHITECTURE.md:82-84`; `CHANGELOG.md:588-599`) | **P1** | Good local engineering; missing cross-platform measurement, while competitors advertise measurable wins |
| Mobile native UX | Obsidian 1.16 added a native mobile interface, widgets, Quick Capture and Voice Capture (2026) [L]; AppFlowy added iOS/Android Share-to-AppFlowy and Android widgets (0.10, Sep 2025) [L]; Notion offline on mobile (2025) [L]; Anytype mobile boards/tabs (2026) [L] | Android native shell + SAF vaults + Drive sync; no background sync/biometrics; SAF durability weaker; rotation blocked (`docs/android.md:369-413,946-961`) | **P1** | Strong for a first mobile release; 2026 competitor mobile polish raises the bar |
| Crash recovery / history | File recovery/version history in Obsidian, Joplin, Notion, Apple Notes; Notesnook added per-note version history (2026) [L]; AppFlowy shipped page-history UI (Mar 2026) [L]; Ulysses keeps hourly/daily/weekly/monthly backups [L] | Recovery copies for dirty buffers, trash undo, conflict resolution; **no per-note revision history** (`ARCHITECTURE.md:118-127,192-196`) | **P2** | Recovery is good; user-visible history is absent |
| Window/session model | Tabs and split panes in Obsidian/Notion/Craft/Logseq/OneNote; Anytype added tabs (Feb 2026) [L]; Notion desktop unified tabs (Dec 2026) [L]; AppFlowy restores window bounds [L] | One editor, back/forward history capped at 100, no tabs/splits, fixed window size (`ARCHITECTURE.md:136-142,160-174`) | **P2** | Tabs are table stakes in 2026; deliberate simplicity will read as a limitation to power users |
| Extensibility | Obsidian plugins/themes, Joplin plugins, Logseq plugins, SiYuan kernel plugin system/CLI (2026) [L], Anytype API/MCP (2026) [L], Notion MCP/agents [L], Zettlr/Pandoc ecosystem | No plugin system found in repo; CLI headless checks (`README.md:238-261`; `ARCHITECTURE.md:349-355`) | **P2** | Tradeoff: stability and security vs ecosystem |
| Publish/share/export | Obsidian Publish, Notion web publish, Craft share, Ulysses publishing to WordPress/Ghost/Micro.blog/Substack [L], Anytype publish-to-web [L], Notesnook monographs [L], Pandoc in Zettlr | Export/import zip, Markdown folder; no hosted publish (`docs/web.md`; `README.md:62-66`) | **P2** | Out of local-first scope; could be a plugin later |
| Web version | Notion web, Craft web, Logseq web, Bear Web (beta, Pro) [L], Notesnook web, AppFlowy Web (Lite) [L]; Obsidian has no first-party web editor (Publish instead) [L]; Anytype has no full web editor (publish/clipper) [L] | Installable PWA over OPFS, full shared UI, GitHub/Drive sync, experimental contract (`docs/web.md`; `docs/compatibility.md:273-281`) | Strength / P1 | Muninn's PWA is broader than Bear Web and Anytype web, but is still labelled experimental and Safari 15.2–16.3 cannot save edits |
| Rich capture | Apple Notes handwriting/scan/OCR plus iOS 27 divider lines, section links and Markdown paste/copy [L]; OneNote ink plus 2026 Copilot refresh [L]; Obsidian 1.16 built-in scanning and drawing, Quick/Voice Capture [L]; Notion AI; Bear typography | Local OCR (opt-in, battery-gated on Android), document import, paste-as-Markdown, whiteboard, Kanban (`README.md:55-69`; `CHANGELOG.md:36-40`) | Strength | Local OCR is a differentiator against cloud-only OCR, but competitors now ship voice capture and system widgets |
| AI / agents / automation | Notion Agents, Custom Agents and MCP (2026) [L]; Anytype AI apps/MCP and global P2P (Dec 2026) [L]; AppFlowy local-AI Vault workspace (Jul 2025) and AI meeting notes [L]; OneNote Copilot refresh (2026) [L]; Obsidian has no built-in AI, relies on plugins [L] | No AI/agent features found; local OCR only; privacy-first, manual sync | **P2** | Deliberate privacy stance; could differentiate with local-only AI, but the market baseline is moving |
| Graph | Obsidian graph, Logseq, SiYuan, Anytype | Tags as nodes, local scope, keyboard-complete, deterministic, reduced motion (`ARCHITECTURE.md:62-85`; `CHANGELOG.md:1909-1913`) | Strength | Competitive; needs large-vault UX measurement |

## 5. Where Muninn falls short

### 5.1 Hard blockers (P0)

1. **Android rotation/resize (#514).** Verified failure on Pixel 10/Android 17: Rune
   refuses the new surface size and leaves a blank window; portrait cold relaunch
   recovers. This blocks C7, short-landscape Board, landscape + IME, and landscape 200%
   text (`docs/research/android/06-parity-status.md:35-36,164-168`). Headless resize
   tests pass, so the blocker is in the Rune host surface lifecycle, not the shared UI.
2. **No iOS host.** Decision 6 records Android-only with no iOS host work
   (`docs/research/android/05-mobile-plan.md:7,18`). The web/PWA is the only iOS
   experience, and it is experimental by contract (`docs/compatibility.md:273-281`);
   Safari 15.2–16.3 is read-only for page edits (`docs/web.md:411-420`). Live check:
   Bear, an Apple-native app, now offers **Bear Web** (beta, Pro-only, explicitly not a
   standalone app) [L], while Obsidian shipped a native mobile interface in 1.16
   (Dec 2026) [L]; a web complement is acceptable for light access but not for a
   first-class iOS experience.
3. **Window geometry is blocked by Rune.** The app cannot read live window size/position,
   so `settings.json` has no window field and the window is fixed at 1180×780 with an
   840×560 floor (`ARCHITECTURE.md:160-174`; `crates/muninn-app/src/main.rs:156-164`).
   This is a usability gap on multi-monitor and small-screen desktops; competitors
   restore window frames (AppFlowy fixed window-bounds restore on secondary monitors in
   Apr 2026 [L]).
4. **Android SAF folder-vault guarantees are weaker than desktop.** No atomic replace
   (in-place rewrite, torn-file risk), no inode identity, no reliable mtime or change
   notify (the 1.5 s watcher takes an empty snapshot; Refresh is manual), no POSIX
   rename, no cloud SAF, no sync and no cross-app locking (`docs/android.md:369-413`).
   The UI/docs are honest, but users expecting desktop semantics can lose trust.

**Live-validation baseline shifts (2026-12-30).** Several competitor gaps narrowed in
2025–2026 and should recalibrate urgency: Obsidian 1.16 added a native mobile
interface, widgets, Quick Capture/Voice Capture, built-in scanning/drawing and
measurable startup/index/table speedups [L]; Notion added offline mode for downloaded
pages (Aug 2025) and high-contrast mode (Jul 2026) [L]; Apple Notes added Markdown
import/export (iOS/macOS 26) and Markdown paste/copy plus section links (iOS 27) [L];
Joplin shipped accessibility refinements, reduce-motion support, accessible PDF export
and a much-improved OneNote importer (3.5–3.6, 2026) [L]; Logseq entered a public 2.0
DB beta (Jul 2026) [L]; Bear Web entered public beta (2025) [L]. Muninn's local-first
differentiators remain strong, but "plain files + graph" alone is no longer enough
against 2026 mobile polish and accessibility investment.

### 5.2 Performance and scalability risks (P1/P2)

- **No end-to-end performance gate.** The graph has `crates/muninn-graph/tests/perf.rs`
  (a 50 ms release p95 budget at 2,000 notes; 500 ms debug net) and startup has a
  measured scan budget, but CI does not gate cold start, first-frame time, graph frame
  time, RSS or web load time on representative hardware. Android C12 (smooth
  interaction) is explicitly "not measured" (`06-parity-status.md:41`).
- **Graph settle cost at scale.** A 2,000-note fixture goes quiet around frame ~2,600,
  with a 3,600-step hard bound (`ARCHITECTURE.md:82-84`). At 60 fps that is tens of
  seconds of visible simulation and continuous redraw work on a phone, even though
  `poll` sleeps once dormant. Consider faster dormancy or reduced-motion-first layout
  on low-power/touch hosts.
- **Watcher cost is O(notes) every 1.5 s on the UI thread.** ~2,000 `fs::metadata`
  calls are documented as ~1–3 ms with a warm Linux dentry cache
  (`watch.rs:1-12`). That is fine on a local SSD, but cold caches, network shares,
  Android app-private storage or large vaults (10k+) could make the UI-thread tick
  noticeable; there is no adaptive interval and no event-based desktop watcher.
- **Web payload.** At slice 5 the bundle was 15.1 MB raw / 5.6 MB gzip
  (`CHANGELOG.md:457-466`); `wasm-opt` and the size report exist, but no budget is
  enforced. On mobile networks this is a slow first load and competes with PWA install
  conversion.
- **Startup sync path.** Vaults of ≤100 files load synchronously in one frame
  (`ARCHITECTURE.md:49-56`). A handful of very large notes under that threshold could
  delay first paint; the chunk path is better measured than the sync path.
- **Memory is bounded but non-trivial.** Per-note undo cache: 24 entries with Rune's
  per-note cap of 128 steps or 1 MiB (`CHANGELOG.md:1927-1929`); Board undo 32 MiB;
  trash 500 files / 100 MiB (`ARCHITECTURE.md:194-196`). On phones these are reasonable
  but should be profiled alongside OCR models and graph state.
- **Competitors advertise measured wins; Muninn does not.** Obsidian 1.16 highlights
  faster startup, indexing and large-table editing [L]; SiYuan 3.9 highlights startup
  and sync improvements [L]; Notion's SwiftUI iOS rewrite claims a 2× faster launch [L].
  Muninn's last published startup figure is the 10,000-note chunk-scan result in
  `CHANGELOG.md:588-599`; there is no current, public, per-platform benchmark table.

### 5.3 Accessibility gaps (P1)

- **No spoken pass.** The AT-SPI tree pass verified roles/names/reachability and fixed
  five unnamed fields, but speech output, announcements on selection/typing and
  focus-trap behaviour are unchecked; every walkthrough box is open
  (`docs/a11y-checklist.md:8-16,52-76,85-88`). VoiceOver and Narrator are listed as
  follow-ups, and Android TalkBack/Accessibility Scanner have not been run
  (`docs/a11y-checklist.md:4-6`; `06-parity-status.md:38,167-168`).
- **Upstream limits.** Bare-URL links are announced as the URL because Rune exposes no
  per-link label API (`docs/a11y-checklist.md:79-84`); Board per-shape accessibility
  objects are "as far as Rune allows" (`docs/a11y-checklist.md:89`); AccessKit
  `TextDirection` reaches the tree but `ElementInfo` does not expose it, so RTL
  accessibility is unverified (`docs/a11y-checklist.md:101-106`).
- **Contrast coverage is a matrix, not a guarantee.** Tests pin resolved palette kits
  and the Board palette; third-party Omarchy palettes and unusual board paper colours
  still need a real pass (`docs/a11y-checklist.md:90-93`).
- **Touch targets are broad but not exhaustive.** 48 dp targets cover the named phone
  controls, but not every remaining page control has an automated assertion and the
  on-device Accessibility Scanner pass is pending (`06-parity-status.md:31`).

### 5.4 i18n gaps (P1/P2)

- **RTL is prepared but not delivered.** `Lang::is_rtl()` and
  `rune::labels::set_locale/set_direction` are wired, but no view sets `El::dir`, so
  layout does not mirror (`docs/i18n.md:826-848`; `CHANGELOG.md` 0.17.3). No RTL locale
  pack ships (`docs/a11y-checklist.md:101-106`). Shipping mirrored chrome without
  physical direction would be worse than not claiming RTL (`docs/i18n.md:382-384`).
- **Locale breadth.** Five locales, no CJK/Arabic/Hebrew; the picker lists every shipped
  language under its own name (`README.md:226-236`). Rune has script font fallback for
  Hebrew/Arabic/Devanagari/Bengali/Thai (`docs/i18n.md:355-363`), so adding packs is
  mostly data plus layout proof.
- **Plural/number depth.** Only one/other plural categories and plain decimal counts;
  no grouping, digit shaping or ordinal localisation (`docs/i18n.md:308-311,728-735,884-895`).
  Live check: Obsidian 1.16 added region date formats and digit sets including Arabic,
  Bengali, Persian, Khmer, Nepali and Tamil [L]; Muninn has none of this, so an Arabic
  or Persian UI would show Western digits and no locale date format.
- **OS locale detection edge cases.** A Dock-launched macOS app and a typical Windows
  process fall back to English because neither `LC_*` nor `Cx::locale` yields a
  supported tag in the documented cases (`docs/i18n.md:634-643`); worth verifying on
  real OS settings.
- **Test coverage gap.** UI-smoke expectations are not translated (`docs/i18n.md:894`);
  the overflow harness covers 840×640 and 1180×780, not phone widths in all locales
  (phone suites cover 200% text and touch, but the documented five-locale geometry
  harness is desktop-sized, `docs/i18n.md:743-774`).

### 5.5 Release and distribution risks (P1)

- **Unsigned direct builds.** Release binaries are unsigned by an Apple Developer ID or
  Windows code-signing certificate; Gatekeeper/SmartScreen warnings are documented
  (`README.md:175-179`). The Store re-signs MSIX, so Store users are fine; direct
  macOS/Windows users are not.
- **Update channel asymmetry.** Self-update is Unix tarball/AppImage only; `.deb`/AUR
  refuse; Windows is unsupported (`self_update.rs:9-40,289-299,314-332`). The update
  check is notify-only, daily, opt-out and sends no vault data (`update.rs:1-39`;
  `README.md:80-86`). That is honest, but Windows zip users must update manually.
- **No ARM64 Windows / Intel macOS, no ARM64 MSIX.** Matrix is fixed
  (`docs/compatibility.md:205-214`; `.github/workflows/release.yml:121-127`).
- **Linux runtime floor.** Vulkan loader + working driver required; a loader without a
  usable ICD cannot open a window (`docs/compatibility.md:216-219`). This narrows Linux
  support on VMs, remote desktops and older hardware.
- **Governance.** `secret canary (#238)` is not a required check
  (`docs/release-admin.md:38-50`); Windows clean-VM install/uninstall and
  Store-managed update verification are pending (`docs/windows-distribution.md:263`);
  Android AAB upload is manual on first use and the Play Console upload is not
  exercised (`06-parity-status.md:122-127`); `v*` tags are immutable but release assets
  are mutable (`docs/compatibility.md:178-182`), which is a winget blocker and a
  supply-chain consideration offset by mandatory checksums and Sigstore.
- **Field diagnostics.** No telemetry/crash reporting (`PRIVACY.md:83` is website-only);
  diagnostics are a local session log and Help copy
  (`crates/muninn-ui/src/state.rs:1096,2299-2408`). Good for privacy, but support
  depends on users copying logs.

## 6. What Muninn can do better / differentiate

- **Parity by construction.** One shared `muninn-ui` across desktop, Android and web
  (`docs/android.md:1-7`; `ARCHITECTURE.md:349-355`) means a fix lands on all doors and
  the PWA is a cheap second mobile target (decision 1,
  `docs/research/android/05-mobile-plan.md:10`). Competitors with separate native
  stacks drift.
- **Plain files as the whole database.** No database, no lock-in, diffable, VCS-friendly;
  `.excalidraw` boards and Markdown Kanban stay byte-preserving (`README.md:22-25`;
  `ARCHITECTURE.md:206-314`). Cloud-first competitors cannot match this.
- **Verified self-update.** Mandatory SHA-256, Sigstore/attestation policy, staged
  binary health check (`--version`), one rollback copy and a pending marker that
  restores the previous binary if the new one never shows a frame
  (`self_update.rs:9-32,1324-1362`). Stronger than typical updaters.
- **Privacy as a feature.** No telemetry, notify-only update check, local OCR off by
  default with charging/20% battery gating on Android, manual sync, OS key-store
  credentials (`README.md:66-69,80-86,275`; `PRIVACY.md:83`).
- **Crash safety and conflict UX.** Atomic writes, `(mtime,length)` guards, typed
  conflict bar, recovery copies for notes/Kanban/boards, bounded trash, quit refusal
  when a dirty board cannot be recovered (`ARCHITECTURE.md:111-135,192-196,295-319`).
- **Graph as a first-class, accessible, deterministic feature.** Tag nodes, local
  scope, keyboard navigation, reduced-motion, spatial-grid budget and exact snapshot
  determinism (`ARCHITECTURE.md:62-85`; `crates/muninn-graph/tests/perf.rs:1-47`).
- **Accessibility engineering culture.** Contrast tests, AT-tree tests, focus-return
  tests, 48 dp touch tests, 200% text-scale tests, pseudo-locale and five-language
  overflow geometry (`docs/a11y-checklist.md:18-50`; `docs/i18n.md:743-774`).
- **Local OCR + document import.** Word/PowerPoint/Excel/OpenDocument/RTF/EPUB/CSV/PDF
  conversion, images kept beside the note, opt-in local OCR with text outside the vault
  (`README.md:62-69`; `CHANGELOG.md:36-40`). Differentiates against cloud OCR.
- **Build rigor.** glibc floor checks, no-VC++-redist check, 16 KB Android page
  alignment, targetSdk 36, release preflight and attestations
  (`docs/compatibility.md:227-235`; `scripts/android-build.sh:131-152`).

## 7. Recommended fixes and QoL features

Sizes: **S** ≤1 week, **M** 2–4 weeks, **L** >1 month (rough, for planning only).

### 7.1 Platform parity

| ID | Fix | Owner | Size | Acceptance |
| --- | --- | --- | --- | --- |
| P1 | Fix Rune Android surface reconfigure on rotation (#514); then bump pin and re-run the Android gate | **Upstream Rune** + app | M | Rotate mid-edit on Pixel 10/Android 17 (portrait↔landscape) keeps text, caret, mode, board camera, Kanban scroll; no blank frame; landscape Board/IME/200% gates pass |
| P2 | Add a rotation/background device test script and record results in `docs/android.md` | App | S | Script in `scripts/` runs type → rotate → force-stop → relaunch and asserts bytes/recovery |
| P3 | Publish an explicit iOS stance and harden the PWA: Safari `createWritable` fallback or documented read-only, offline/eviction copy, tested browser matrix | App | M | `docs/compatibility.md` states iOS/PWA support; airplane-mode write/reload passes in Chrome/Firefox/Safari supported versions |
| P4 | Window geometry persistence once Rune exposes live size/position getters; clamp to visible monitors | **Upstream Rune** (getter) + app (S) | M | Size, position, maximized restore per OS; off-screen windows clamp; `settings.json` round-trips |
| P5 | macOS "Start at login" (SMAppService/login item or launch agent) | App (or upstream Rune) | S/M | Toggle works on macOS 13+; failure shows a reason; no registry/XDG assumptions |
| P6 | Decide Windows update story: keep Store-only, or add signed zip self-update; document it in Settings | App | S | Settings shows Store-managed vs manual zip truth; no misleading Update button |
| P7 | Android SAF durability UX: show "no atomic save / no live reload" when a folder vault is open, add explicit Refresh/Reload, consider `ContentObserver` | App | M | Torn-file simulation recovers from recovery copy; provider capability surfaced; docs updated |
| P8 | Record the Tailscale decision (desktop door vs relay) and mirror it in the web Sync tab | App | S | Decision in `docs/web.md`; web UI does not imply Tailscale works |

### 7.2 Performance and scalability

| ID | Fix | Owner | Size | Acceptance |
| --- | --- | --- | --- | --- |
| F1 | Add a perf harness: cold/warm start and first-frame time for 100 / 1k / 10k-note vaults; graph frame time at 2k; RSS; web first-load bytes | App + CI | M | Numbers recorded per platform in CI or a scheduled job; regression budget (e.g. ±20%) fails |
| F2 | Reduce graph settle time at 2k+ (earlier dormancy, progressive/lazy layout, disable long animation on touch/low-power when Reduce motion is on) | App | M | 2,000-note vault quiet within an agreed frame count; deterministic snapshots preserved or re-recorded with rationale |
| F3 | Make the watcher adaptive: interval by vault size and window focus, pause when hidden/minimized, consider `notify` on desktop behind a feature | App | M | CPU/battery measurement on 10k vault; no UI-thread tick >8 ms p95 |
| F4 | Set a web bundle budget and reduce it (wasm-opt, lazy sync worker, font subsetting) | App | M | Gzip size budget enforced in `scripts/web-build.sh`; first paint measured on throttled mobile |
| F5 | Measure Android C12 (Macrobenchmark/FrameTimeline) on a low-end device and record p50/p95 | App + device | S/M | C12 status moves from "not measured" to recorded numbers |
| F6 | Memory profile: 10k vault + 10 MB board + OCR models; cap or evict caches by available memory | App | S/M | RSS budget documented; no unbounded growth in 30-minute soak |

### 7.3 Accessibility

| ID | Fix | Owner | Size | Acceptance |
| --- | --- | --- | --- | --- |
| A1 | Spoken screen-reader passes: Orca (Linux), VoiceOver (macOS), Narrator (Windows), TalkBack (Android); record findings and check the walkthrough boxes | App + device | M | Each surface in `docs/a11y-checklist.md` checked or a filed issue with repro; speech announcements verified |
| A2 | Upstream Rune: per-link accessible name/label API for bare URLs | **Upstream Rune** | S | A bare URL link is announced with a useful name; Muninn adopts it |
| A3 | Board canvas: named per-shape accessibility objects where Rune allows; announce selection changes | App (depends on Rune) | M | Shapes reachable by AT with type/position/selection; documented limits |
| A4 | Keyboard/focus audit: visible focus on every interactive control, no focus traps, logical order, skip-to-content where useful | App | S/M | Keyboard-only walkthrough passes; automated focus-order test for settings/dialogs |
| A5 | Contrast audit beyond the palette matrix: third-party Omarchy themes, board papers, status inks on all layers | App | S | Report with measured ratios; failing themes fixed or documented |
| A6 | Verify OS reduced-motion on all hosts (not only in-app setting) and keep animations off on Android "Remove animations" | App + device | S | `reduce_motion` test matrix extended to OS preference on each platform |

### 7.4 i18n

| ID | Fix | Owner | Size | Acceptance |
| --- | --- | --- | --- | --- |
| I1 | Wire `El::dir(Rtl)` and logical alignment at the layout root; mirror rows/tables/dialogs; keep file tokens, code, chords, paths and canvases unmirrored | App | M/L | RTL snapshot suite mirrors chrome only; "never flip" list in `docs/i18n.md` respected; AT direction verified |
| I2 | Ship a first RTL locale pack after I1 (data-only per recipe) | App | M | Catalog/plural/date tests; overflow harness in RTL; spoken pass |
| I3 | Verify `System` language detection on Dock-launched macOS and Windows; add a "Language: System (detected X)" hint | App (verify Rune `Cx::locale`) | S | Device/OS checks recorded; fallback explained in UI |
| I4 | Extend plural/number handling: Few/Many categories, digit shaping and grouping for future locales | App | S/M | New locale tests pass; English output byte-identical |
| I5 | Add CJK packs (e.g. zh-Hans, ja, ko) with Rune font fallback and overflow harness at phone widths | App | M/L | Five-surface overflow passes; shaping/IME spot-check |
| I6 | Translate UI-smoke expectations and add pseudo-locale screenshots to CI | App | S | Smoke harness selects by stable key, not English label |

### 7.5 Release and distribution

| ID | Fix | Owner | Size | Acceptance |
| --- | --- | --- | --- | --- |
| R1 | Make the secret canary and Android/web/release checks required status checks; document admin steps | Admin + app | S | Branch protection lists them; merge blocked when red |
| R2 | Signing decision: macOS Developer ID + notarization; Windows direct signing (e.g. Azure Artifact Signing) or explicit "Store only" policy | App/admin | M | Direct macOS/Windows installs carry no warning, or docs state the policy plainly |
| R3 | Complete Windows clean-VM matrix (#349): Store install/uninstall/update, zip, admin vs non-admin, offline | App + VM | S/M | Recorded checklist; Store-managed update verified |
| R4 | Opt-in local diagnostics bundle (session log + environment, no vault content) with one-click copy/save | App | S | Help diagnostics export; no network; privacy doc updated |
| R5 | Release smoke on real devices/browsers: Android rotation/IME/TalkBack; Chrome/Firefox/Safari web; Linux Wayland/X11 | App | S/M | Per-release checklist attached to the tag |
| R6 | Revisit winget or document unsigned-zip SmartScreen steps; publish ARM64 Windows/Intel macOS decisions | App/admin | S | Decision recorded; site cards match the build matrix |

### 7.6 QoL and differentiation features

- **Tabs / split panes / session restore (L, app).** Back/forward history exists
  (`ARCHITECTURE.md:136-142`), but tabs are now table stakes: Anytype added tabs in
  Feb 2026 and Notion unified desktop tabs in Dec 2026 [L]; Obsidian supports splits
  and multiple windows. Session restore (open note, mode, scroll, sidebar) would pair
  well with window geometry. Acceptance: two panes, per-pane note, restored after
  restart.
- **Per-note revision history (M/L, app).** Use the existing trash/recovery patterns to
  keep bounded local snapshots outside the vault (or optional git commits), without
  adding a database. Acceptance: list/restore/diff snapshots; bounded size; opt-in.
- **Android share-sheet import, widgets and quick capture (M, app).** Share
  text/URL/image into Muninn as a note/attachment; home-screen widget, Quick Settings
  tile and launcher shortcuts. Live check: Obsidian 1.16 added widgets, Quick Capture
  and Voice Capture on Android/iOS [L]; AppFlowy added Share-to-AppFlowy and an Android
  Quick Page widget in 0.10 (Sep 2025) [L]. Acceptance: intent handling tested on
  device; widget creates a note; no data loss.
- **Voice capture with on-device transcription (L, app, optional).** Competitors ship
  voice capture (Obsidian 1.16 on Android 13+ and iOS 26, with 22+ transcription
  languages) [L]. A local-only implementation (no cloud) would fit Muninn's privacy
  stance. Acceptance: record → local transcript → note; opt-in; no network by default.
- **Biometric unlock for locked notes on Android (M, app).** Deferred in docs
  (`docs/android.md:958-960`); keep the password envelope as the source of truth and
  wrap the derived key in Keystore. Acceptance: unlock with biometric or password;
  lock-out fallback.
- **Background/periodic sync option (L, app + security review).** Competitors sync
  continuously; Muninn is manual by design. Offer opt-in scheduled sync on desktop and
  Android WorkManager (no foreground service) with clear battery/privacy copy.
- **Export/publish (M, app).** Static HTML/PDF export or a self-hosted publish command
  from the same shared UI; do not require a hosted service. Acceptance: export a vault
  to a browsable static site offline.
- **Plugin/extensibility API (L, app).** Start with a small command/CLI contract around
  `muninn-core` (already headless `--check`/`--list-links`) before a sandboxed UI plugin
  system. Acceptance: documented API, sample plugin, no vault corruption.
- **Command palette / shortcut customisation (S/M, app).** Remap chords and add visible
  actions for every mobile-relevant chord; acceptance: remap persists and conflicts are
  explained.
- **Optional local-only AI assistant (L, app, privacy-gated).** Notion Agents, Anytype
  MCP/AI apps, AppFlowy's local-AI Vault and OneNote Copilot show the market baseline
  [L]; Obsidian has no built-in AI and relies on plugins [L]. If Muninn adds AI, keep it
  opt-in, local-model-first, off by default and never sending vault data. Acceptance:
  local model path; explicit enable; network disabled by default; documented privacy.

## 8. Suggested roadmap slices

**Next release (0.23.x, weeks):**

- Land the Rune rotation/surface fix (#514) and re-run the Android device gate.
- Run spoken Orca and TalkBack passes; file and fix the top findings.
- Documentation truth pass: iOS stance, Tailscale desktop-only, macOS autostart, Windows
  self-update, Store-only update policy, Safari matrix.
- Add the perf baseline harness (F1) and record numbers; make the secret canary a
  required check (R1).
- Add opt-in local diagnostics export (R4).

**30–90 days:**

- Window geometry persistence with Rune getter (P4); macOS autostart (P5).
- RTL layout wiring (I1) and first RTL pack (I2); verify System locale on macOS/Windows
  (I3); phone-width locale overflow harness.
- Android SAF durability UX + refresh/observer (P7); adaptive watcher (F3); graph
  settle tuning (F2).
- Web bundle budget (F4); Android C12 measurement (F5); Windows clean-VM matrix (R3).
- Signing decision and macOS notarization (R2) if budget allows.

**90–180 days:**

- iOS decision: native Rune iOS host or formally PWA-only with hardened Safari path (P3).
- CJK locale packs (I5); plural/number depth (I4); translated smoke tests (I6).
- Tabs/splits/session restore; per-note revision history; Android share-sheet import,
  widgets/Quick Capture and biometric unlock; optional local-only voice capture/AI.
- Optional scheduled background sync with security review; export/publish; extensibility
  API exploration.
- Cross-platform perf budgets enforced in CI and a release device/browser matrix (R5).

## 9. Risks, tradeoffs and open questions

- **Rune pin drift.** Android rotation, RTL, window geometry, per-link a11y labels and
  text scaling depend on upstream Rune. The project explicitly avoids forking for RTL
  (`docs/i18n.md:382-384`); moving the pin risks regressions (the 0.17 Rune upgrade
  fixed three) and the Android host has no stable tag
  (`docs/research/android/05-mobile-plan.md` Stage 0). Mitigation: keep `wasm-check`,
  layers, UI smoke and device gates green before pin moves.
- **RTL half-shipping.** Mirroring chrome without physical direction, or vice versa, is
  worse than waiting (`docs/i18n.md:382-384`). RTL layout can also disturb the
  deterministic graph/board geometry; keep canvases unmirrored.
- **Perf changes vs determinism.** Graph layout is snapshot-tested for exact positions
  (`ARCHITECTURE.md:184-186`); dormancy/layout tuning must re-record snapshots with a
  rationale or add a fast path for large vaults only.
- **Signing cost and policy.** Windows signing routes have real cost and identity
  requirements (`docs/windows-distribution.md:109-122`); macOS notarization needs an
  Apple Developer account. The current decision (Store re-signs MSIX; direct builds
  unsigned) is documented; changing it is a budget/admin decision, not just code.
- **Web constraints.** OPFS can be evicted; Safari lacks the page save method in older
  versions; Tailscale cannot be reached from a browser without a relay and a security
  review (`docs/web.md:411-442`). The web target remains experimental under the
  compatibility contract until promoted.
- **Android SAF semantics.** A document provider is not a filesystem; last-write-wins
  is a real data-loss risk if users edit the same folder in another app. Honest copy,
  recovery copies and Refresh are the current mitigations.
- **Privacy vs diagnostics.** Adding crash reporting would conflict with the local-only
  privacy posture (`PRIVACY.md:83`). Prefer opt-in local bundles and user-shared logs.
- **Open questions.**
  1. Is iOS a 1.0 requirement or explicitly PWA-only? What is the support matrix for
     Safari versions?
  2. Is the web/PWA target meant to leave "experimental" before 1.0, and what is the
     bar (Safari write path, Tailscale decision, bundle budget)?
  3. Is Tailscale a desktop-only door or will a self-hosted relay be built?
  4. Which accessibility conformance is claimed (e.g. WCAG 2.1 AA), who performs the
     spoken passes, and on which OS versions?
  5. Which locales are next (RTL vs CJK), and is translated documentation in scope?
  6. What are the supported minimum OS versions for macOS, Windows, Linux distros and
     Android (minSdk is 26; targetSdk 36)?
  7. Is background/periodic sync a goal, or does manual sync remain the product stance?
  8. Will direct-download builds be signed/notarized, or is the Store the recommended
     channel for macOS/Windows?
  9. Should the app add tabs/splits and revision history, or stay deliberately simple
     (one editor, back/forward history, recovery copies)?
  10. What is the performance budget for cold start and first frame on low-end Android
      and on the web, and where is it enforced?

## 10. Evidence and sources

**Repository docs**

- `README.md:44-89` (features, updates, tray/autostart), `README.md:102-189` (install
  matrix, unsigned warnings, Windows console), `README.md:226-236` (languages),
  `README.md:263-276` (sync), `README.md:330-341` (docs index).
- `ARCHITECTURE.md:47-174` (data flow, startup, graph, save, recovery, watcher, history,
  window geometry), `ARCHITECTURE.md:176-321` (invariants, trash, boards, Kanban,
  atomic writes), `ARCHITECTURE.md:345-357` (scaling, shared UI).
- `docs/compatibility.md:12-26` (contracts), `docs/compatibility.md:166-235`
  (install/update, platform floor, glibc, Vulkan), `docs/compatibility.md:269-292`
  (not stable, experimental web).
- `CHANGELOG.md:9-120` (0.22.1–0.19.0), `CHANGELOG.md:444-500` (web vault/PWA slices),
  `CHANGELOG.md:588-599` (startup scan perf), `CHANGELOG.md:1614-1624`
  (tray/autostart/shortcut), `CHANGELOG.md:1895-1935` (chunked scan, graph budgets,
  keyboard graph, undo memory), `CHANGELOG.md:2019-2023` (window geometry blocked).
- `docs/android.md:1-7` (shared UI), `docs/android.md:369-413` (SAF limitations),
  `docs/android.md:946-967` (not in slice, vault decision).
- `docs/research/android/05-mobile-plan.md:5-18` (Android-only decision, parity
  interpretation), `06-parity-status.md:26-45` (C1–C16 status), `06-parity-status.md:47-62`
  (Drive sync, no background service), `06-parity-status.md:122-127` (AAB/upload key),
  `06-parity-status.md:147-168` (device verification, #514).
- `docs/web.md:8-107` (web capabilities, parity target, native-only boundary),
  `docs/web.md:276-288` (state durability), `docs/web.md:411-426` (browser support,
  PWA), `docs/web.md:428-457` (Tailscale decision, risks).
- `docs/a11y-checklist.md:1-106` (AT pass, covered items, walkthrough, gaps, RTL).
- `docs/i18n.md:20-28` (status), `docs/i18n.md:337-384` (RTL/Rune capabilities),
  `docs/i18n.md:595-643` (locale packs, detection), `docs/i18n.md:728-774`
  (plurals, overflow harness), `docs/i18n.md:826-899` (RTL wiring, remaining work).
- `docs/windows-distribution.md:20-39` (Windows state), `docs/windows-distribution.md:109-122`
  (signing routes), `docs/windows-distribution.md:165-169` (MSIX code fixes),
  `docs/windows-distribution.md:203-205` (winget dropped), `docs/windows-distribution.md:238-263`
  (open questions, current status).
- `docs/release-admin.md:10-50` (preflight, tags/assets, secret canary).
- `web/README.md:36-50` (PWA, eviction notice, no active eviction detector).
- `PRIVACY.md:83` (website analytics only, app does not send notes/usage).

**Source and tests**

- `crates/muninn-app/src/main.rs:150-164` (window spec, min size), `crates/muninn-ui/src/view.rs:190-212`
  (text scale, insets, reduced motion), `crates/muninn-ui/src/state.rs:1096,2299-2408`
  (session log/diagnostics).
- `crates/muninn-ui/src/system_text_scale.rs:1-64` (host text-scale override).
- `crates/muninn-ui/src/self_update.rs:1-40,289-332,1295-1362` (policy, platform matrix,
  apply/rollback).
- `crates/muninn-ui/src/autostart.rs:1-30,138-168` (Linux/Windows/macOS support, MSIX).
- `crates/muninn-ui/src/global_shortcut.rs:1-17` (Rune shortcut backends, one chord).
- `crates/muninn-ui/src/watch.rs:1-27` (polling watcher, cost, store capabilities).
- `crates/muninn-ui/src/update.rs:1-39` (notify-only check, schedule, no data).
- `crates/muninn-ui/src/recovery.rs:1-40` (recovery paths, slots).
- `crates/muninn-ui/tests/scan_progress.rs:1-60` (chunked startup), `tests/perf.rs`
  (graph budget), `tests/graph_keyboard.rs:52-125` (keyboard graph),
  `tests/contrast.rs:1-50` (contrast audit), `tests/reduce_motion.rs:1-40`,
  `tests/a11y_names.rs:1-50` (named fields), `tests/text_geometry.rs` (overflow harness).
- `crates/muninn-graph/tests/perf.rs:1-103` (2,000-note budgets).
- `crates/muninn-i18n/src/lib.rs:150-203` (`SHIPPED`, `Pseudo`, `is_rtl`).
- `crates/muninn-android/AndroidManifest.xml:14-16,31` (min/target SDK, configChanges).
- `scripts/android-build.sh:90-97,131-152` (ABIs, 16 KB alignment), `scripts/web-build.sh`
  (PWA manifest/icons), `web/manifest.webmanifest`, `web/sw.js`.

**CI / workflows**

- `.github/workflows/ci.yml:24-33` (OS matrix), `:332` (Android AAB), `:561` (web
  bundle/image/smoke).
- `.github/workflows/release.yml:100-127` (build matrix), `:165-180` (MSIX),
  `:261-280` (attestations), `:323-327` (cosign).
- `.github/workflows/release.yml:29-75` (release preflight, summarized in
  `docs/release-admin.md:10-30`).

**Competitor baseline note**

Competitor rows in §4 were initially the author's known public feature sets; the rows
marked **[L]** were then checked on 2026-12-30 against the sources in §11. They are
used only to calibrate parity expectations, not to assert current pricing, release
dates or exact feature limits.

## 11. Live web validation (2026-12-30)

**Method.** Targeted `websearch`/`webfetch` queries on 2026-12-30 checked official
changelogs, release notes, help pages and community reports for current platform
availability, 2025–2026 changes, accessibility and performance claims. This was not a
hands-on product test: vendor performance claims are labelled as claims, and
accessibility findings from forums are user reports, not formal audits. No Muninn
files other than this report were changed.

### 11.1 What live validation confirmed

- **Muninn's repo claims are unchanged:** all `[V]` findings from §3/§5 still stand;
  nothing in the live pass contradicts the Android rotation blocker, window-geometry
  block, a11y verification gap, RTL gap, or release-signing gaps.
- **Plain-file local-first is still a real differentiator.** Obsidian, Joplin, SiYuan,
  Zettlr and iA Writer remain file-first; Logseq's file graphs remain Markdown/Org, but
  its 2.0 DB line moves to SQLite; Notion, OneNote and Apple Notes remain cloud-first
  (Notion now has partial offline mode).
- **Competitors are investing in accessibility and i18n.** Joplin 3.5/3.6 accessibility
  refinements and accessible PDF export, Notion high-contrast mode (2026), Obsidian
  1.16 digit/date-region support, Notesnook's 11 mobile languages and Craft
  localization all raise the baseline.
- **Tabs, widgets, quick capture and version history are table stakes in 2026.**
  Anytype tabs (Feb 2026), Notion desktop tabs (Dec 2026), Obsidian widgets/Quick
  Capture/Voice Capture (2026), AppFlowy Share-to-AppFlowy/widgets (Sep 2025), and
  Notesnook/AppFlowy version history all confirm the QoL gaps in §4/§7.6.

### 11.2 Sources and findings by competitor

| Competitor | Live-validated facts (2025–2026) | Source URL |
| --- | --- | --- |
| **Obsidian** | 1.9/1.10 added **Bases** (Aug 2025); 1.11 mobile (Jan 2026) added iOS/Android widgets, Shortcuts/Siri and a mobile UI refresh; 1.16 (Dec 2026) added a **native mobile interface** (iOS + Android 12+), formatting keyboard/Markdown Gamepad, built-in scanning/drawing, Android Quick Capture and Voice Capture, faster startup/indexing/large tables, region date formats and digit sets (Arabic, Bengali, Persian, Khmer, Nepali, Tamil). Screen-reader/VoiceOver complaints remain in 2025–26 forum threads. | [obsidian.md/changelog](https://obsidian.md/changelog/) (2026-12-22 mobile/desktop 1.16.2; 2026-01-12 mobile 1.11.4; 2025-08-18 desktop 1.9.10), [roadmap](https://obsidian.md/roadmap/), [a11y thread](https://forum.obsidian.md/t/accessibility-obsidian-with-screen-readers/19669), [VoiceOver thread](https://forum.obsidian.md/t/several-accessibility-issues-with-voiceover-for-obsidian-on-ios/89681) |
| **Bear** | Native apps remain macOS/iOS/iPadOS only; FAQ (2026) says **no plans for Android or Windows**. **Bear Web** entered public beta (Jul 2025), requires Bear Pro, syncs via iCloud/Apple ID and is explicitly "not intended as a standalone note-taking solution". Bear Web 0.33 (Apr 2026) reports accessibility progress. VoiceOver issues were reported after the redesign (2026 community post). | [Bear FAQ](https://bear.app/faq/what-about-bear-for-web-android-windows), [Bear Web](https://bear.app/faq/bear-web), [Bear Web 0.33](https://community.bear.app/t/bear-web-update-0-33-2026-04-09/19011), [VoiceOver thread](https://community.bear.app/t/voiceover-support-and-feedback/11568) |
| **Notion** | **Offline mode** shipped 19 Aug 2025 (Notion 2.53) for desktop/mobile, per-page opt-in; paid plans later auto-download recent/favourite pages (up to 1,000, Oct 2026); not available in browsers. **High contrast mode** shipped 30 Jul 2026 (desktop/web). Desktop unified tabs Dec 2026; iOS app rewritten in SwiftUI with a claimed 2× faster launch (Oct 2026). 2026 AI Agents/Custom Agents/MCP. | [offline release](https://notion.com/releases/2025-08-19), [offline help](https://www.notion.com/help/use-pages-offline), [high contrast](https://www.notion.com/releases/2026-07-30), [SwiftUI](https://developer.apple.com/news?id=tejokjnx), [agents](https://www.notion.com/releases/2026-10-19) |
| **Craft** | Native macOS/iOS/Windows + web + Android, automatic sync; version history/offline on Apple platforms; 3.5 (Jul 2026) performance and Windows improvements; 3.6 (Sep 2026) CJK typography on Windows/web and localization; 3.7.4 (Dec 2026) richer Tasks, iOS Share Sheet/Quick Entry, Space Guests. | [platforms](https://support.craft.do/en/introduction/platforms), [3.5](https://www.craft.do/blog/craft-update-3-5-0), [3.6](https://www.craft.do/blog/craft-update-3-6-0), [3.7.4](https://www.craft.do/blog/craft-update-3-7-4) |
| **Logseq** | **2.0 DB version** (SQLite graphs, typed properties, tags-as-classes, RTC sync) entered public beta 13 Jul 2026; 0.10.x remains the file-graph line (0.10.15, Dec 2025). New DB mobile app: iOS TestFlight, Android APK in 2.0.2; Android not on Google Play (GitHub/F-Droid for file graphs). Web version exists; DB beta warns data loss is possible. | [download guide](https://logseq.org/guide/logseq-download), [GitHub](https://github.com/logseq/logseq), [DB changelog](https://discuss.logseq.com/t/logseq-db-changelog/30013) |
| **Joplin** | 3.4 (Sep 2025) focused on mobile; 3.5 (Jan 2026) accessibility/readability, reduce-motion support, keyboard navigation, OneNote import, mobile rich-text; 3.6 (May 2026) live Markdown rendering, embedded video/media ranges, improved OneNote import (incl. ink), accessible PDF export and OCR text layer, clearer sync status, per-notebook mobile sorting and attachment management. | [3.4](https://joplinapp.org/news/20250922-release-3-4), [3.5](https://joplinapp.org/news/20260111-release-3-5/), [3.6](https://joplinapp.org/news/20260505-release-3-6/), [screen reader](https://joplinapp.org/help/apps/screen_reader_accessibility) |
| **Anytype** | Local-first, encrypted, P2P sync on Windows/macOS/Linux/iOS/Android; 0.54 (Feb 2026) added **tabs**, advanced filters, toggled headings; 0.58 (Dec 2026) added AI apps/MCP and **global P2P** between devices, chat typing indicators, AI-app permissions. No full web editor (web publishing/clipper only). | [0.58.0](https://github.com/anyproto/anytype-ts/releases/tag/v0.58.0), [0.54.0](https://community.anytype.io/t/anytype-desktop-0-54-0-focus-flow/30076), [FAQ](https://anytype.io/faq), [web guide](https://anytype.app/guide/anytype-web-version) |
| **AppFlowy** | Desktop/mobile/web/self-hosted; 0.9.5 (Jul 2025) local-AI **Vault Workspace**; 0.10.0 (Sep 2025) iOS/Android Share-to-AppFlowy and Android Quick Page widget; 0.11.x (Jan–Mar 2026) database rollup/search, feed/gallery/list/chart views, notifications, AI meeting transcripts; 0.11.8 (Apr 2026) fixed window-bounds restore on secondary monitors and background sync/cache. | [CHANGELOG](https://github.com/AppFlowy-IO/AppFlowy/blob/main/CHANGELOG.md), [0.10.0](https://github.com/AppFlowy-IO/AppFlowy/releases/tag/0.10.0), [0.11.8](https://github.com/AppFlowy-IO/AppFlowy/releases/tag/0.11.8), [intro](https://appflowy-io-appflowy.mintlify.app/introduction) |
| **Notesnook** | Windows/macOS/Linux/iOS/Android/web, E2EE, offline; 3.4.0 (Jun 2026) Inbox API/deep links, importers; 3.4.7 (Jul 2026) per-note version history; 3.4.10 (Aug 2026) system-level motion preferences; 3.4.14 (Oct 2026) 11 languages on mobile + Android pinned-notes widget; 3.4.15/3.4.19 (Dec 2026) stability/security fixes and Windows Smart App Control fix. | [releases](https://notesnook.com/blog/tag/releases), [3.4.0](https://notesnook.com/blog/notesnook-v3.4.0), [downloads](https://notesnook.com/downloads) |
| **Apple Notes** | Apple platforms only; iOS/macOS 26 (2025) added Markdown import/export; iOS 27 (2026) added divider lines, **section links**, Markdown paste and Copy as Markdown, Siri AI integration; search covers typed/handwritten text, image objects and scanned documents; iCloud collaboration. Still not a plain-folder Markdown vault. | [iOS 26 Markdown](https://9to5mac.com/2025/08/28/apple-notes-in-ios-26-works-better-than-ever-with-my-favorite-writing-tool/), [Apple support](https://support.apple.com/en-us/118442), [iOS 27 summary](https://www.macrumors.com/2026/06/17/ios-27-apple-notes-app-new-features), [iOS 27 features](https://pintonotes.com/blog/apple-notes-ios-27) |
| **OneNote** | **OneNote for Windows 10 retired 14 Oct 2025** (read-only after); unified OneNote on Windows/Mac/iOS/Android/web/Teams; Copilot refresh announced Dec 2026 (cross-notebook search, handwriting/ink and embedded-file understanding, optional edit mode; Windows/iPad first, wider rollout planned Jan 2027; Android not in first wave). | [Windows 10 retirement](https://support.microsoft.com/en-us/onenote/what-is-happening-to-onenote-for-windows-10), [migration](https://www.microsoft.com/insidetrack/blog/mapping-our-migration-from-the-windows-10-version-of-onenote-to-the-desktop-app/), [Copilot refresh](https://techcommunity.microsoft.com/blog/microsoft365insiderblog/do-more-in-the-refreshed-onenote/4580408), [rollout](https://mc.merill.net/message/MC1559641) |
| **SiYuan** | Desktop + mobile (iOS/Android); 3.7 (2026) added kernel plugin system, CLI, new UI, mobile shorthands; 3.8.5 added database list views, editable mind map, sync/AI improvements; 3.9.0/3.9.1 (2026) improved startup and sync performance, large-document loading and mobile sync; optional E2EE S3/WebDAV sync. | [releases](https://github.com/siyuan-note/siyuan/releases), [site](https://b3log.org/siyuan/en/) |
| **Zettlr** | Desktop only (macOS/Windows/Linux); 4.0 released Dec 2025 (table editor, PDF/image viewer, new citation parser); 4.11.1 by 2026 (15 releases since 4.0); Pandoc/Zettelkasten/citation focus. | [4.0.0](https://github.com/Zettlr/Zettlr/releases/tag/v4.0.0), [2026 post](https://zettlr.com/post/happy-birthday-2026), [README](https://github.com/Zettlr/Zettlr/blob/develop/README.md) |
| **iA Writer** | Native Mac/Windows/iPhone/iPad plus a new **Android** app ("Return of the Droid"); 8.0 (Jun 2026) Liquid Glass refresh; Windows 3.0.9838.16780 (Dec 2026) Word export improvements; focus-mode Markdown editor with iCloud sync (known public feature set). | [features](https://ia.net/writer/support/basics/features), [download](https://ia.net/writer/download), [Apple version history](https://ia.net/writer/support/help/version-history/apple), [Android post](https://ia.net/topics/return-of-the-droid), [Windows history](https://ia.net/writer/support/help/version-history/windows) |
| **Ulysses** | Apple-only (Mac/iPhone/iPad), subscription with perpetual option; 39 (Nov 2025) Liquid Glass/keyboard navigation, 40 (May 2026) iPad menus/export, 41 (Sep 2026) VoiceOver/navigation accessibility improvements, 42.1 (Nov 2026); requires iOS/iPadOS 26 and macOS 15.4+; publishes to WordPress/Ghost/Micro.blog and copies for Substack/Basecamp; backups. | [release notes](https://www.ulysses.app/release-notes/), [features](https://ulysses.app/releases/), [App Store](https://apps.apple.com/us/app/ulysses-writing-app/id1225570693) |

### 11.3 Claims revised in this report

- **Bear is no longer "Apple-only with no web option"**: Bear Web (beta, Pro-only, not
  standalone) launched in 2025; native Android/Windows still absent. §4 updated.
- **Ulysses is Apple-only**, not a cross-platform desktop+iOS+Android app; the §4
  platform-breadth row was corrected.
- **Craft, Anytype, AppFlowy, Notesnook, iA Writer and OneNote** platform/sync rows were
  tightened with verified 2025–2026 facts (Craft Android/web/Windows; Anytype no full
  web editor; AppFlowy web/Lite and local AI; Notesnook 11 languages and version
  history; iA Writer Android; OneNote Windows 10 retirement and Copilot refresh).
- **Obsidian** is now a stronger mobile/performance/i18n baseline (native mobile
  interface, widgets, Quick/Voice Capture, startup/table speedups, digit sets) but still
  has documented screen-reader gaps. Added to §4 and §5.
- **Notion** now has partial offline mode (Aug 2025), high-contrast mode (Jul 2026) and
  faster SwiftUI iOS launch; this narrows Muninn's "offline" differentiation to *full
  local-first plain files*, not merely "works offline".
- **Joplin** is stronger on accessibility (reduce motion, accessible PDFs, screen-reader
  docs) and OneNote import than the original baseline assumed.
- **Apple Notes** now imports/exports Markdown and (iOS 27) pastes/copies Markdown and
  links sections; "not Markdown at all" was too strong. It remains cloud-first and not
  a plain-folder vault.
- **Logseq** 2.0 DB beta (SQLite, RTC sync) means the file-graph line is no longer the
  only Logseq direction; Muninn's plain-file differentiation should be stated against
  the file-graph line, not all of Logseq.
- **Tabs, widgets/quick capture, version history, local AI and digit shaping** were
  added or strengthened as competitor-baseline rows and QoL recommendations in §4/§7.6.
- No Muninn `[V]` finding changed; no precise pricing is asserted anywhere in this
  report.

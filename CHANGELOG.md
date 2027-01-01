# Changelog

All notable changes to Muninn are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project follows
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.23.1] - 2027-01-01

### Fixed

- **Search v2 snippets:** body snippets are now normalized to single lines, so multi-line matches no longer expand sidebar rows or overlap following results; highlight ranges stay aligned after whitespace collapsing.
- **Dependency security:** updated `zbus` to 5.19.3 for RUSTSEC-2026-0752.

## [0.23.0] - 2026-12-31

### Added

- **Machine-readable vault inspection and CLI workflows:** `--json` for `--check` and `--list-links` prints versioned deterministic JSON with broken heading/block fragments, duplicates, skipped entries and warnings; `--search`, `--new-note` and `--export-zip` run headless without a window. Text output and existing exit codes stay compatible.
- **Search v2:** `Vault::search_v2` and palette/sidebar wiring support quoted phrases, negation, `tag:`, `path:`, `file:`, `in:`, `has:`, `is:` and `prop:` operators, ranked snippets, fuzzy quick-open, diacritic-insensitive matching and locked-note rules.
- **Daily-use workflow:** daily notes (`Daily/YYYY-MM-DD.md`), file-based templates in `Templates/` with `{{title}}`/`{{date}}`/`{{time}}`/`{{cursor}}` and a picker, favorites/pins, persistent per-vault recents, document outline, accurate word count/reading time, and a larger command palette.
- **Per-note export and vault backup:** export the open note as Markdown or an offline single-file HTML document (inline CSS and no scripts or external stylesheets; attachment image paths are vault-root-relative, and HTTP/HTTPS image URLs already in the note are preserved so opening the export may request them remotely), copy note Markdown, and use desktop Settings/palette Export vault / Import vault through the shared archive codec. Default archive exports omit `.muninn-trash` and include read-only import preview helpers.
- **Editable Properties:** Read Properties gains an accessible editor for flat frontmatter keys using byte-preserving YAML line splices; nested/unsupported shapes stay read-only and preserved. Locked notes refuse property edits.
- **Recovery and history:** a real Trash browser lists, restores and confirms emptying trashed files; local version history (outside the vault, keyed per vault) snapshots prior note bytes on overwrite/property edit/conflict resolution and offers a History browser with restore guards; locked notes keep opaque envelopes.
- **Read and writing fidelity:** note transclusion (`![[Note]]`, heading and block slices with lock/cycle/depth/size guards), Obsidian callout fallback, visible raw-HTML fallback in Read, richer HTML paste (tables, images, tasks, code language, nested lists) and task/blockquote continuation plus Shift+Tab outdent.
- **Editor and accessibility polish:** Empty-trash and inline confirmations are keyboard/AT accessible, chord labels follow the platform, Settings › Vaults has backup actions, and phone layouts keep 48 dp targets without overflow.

### Fixed

- **Remote-delete recovery in sync:** applying a remote deletion now moves the local file into `.muninn-trash` instead of deleting it permanently, and restoring that file pushes it back on the next sync run.
- **Exclusive creates and store-backed hosts:** notes, boards, Kanban files, conflict copies and document-import assets now use exclusive `VaultStore::create_new` (including memory, native, browser OPFS and sync-worker stores) so an existing file is never overwritten by a race; document import and board watcher metadata go through the vault store on logical/SAF/web vaults, with containment checks refusing symlink escapes.
- **Data-safety guards:** dirty or conflicted buffers refuse navigation and vault switches instead of being dropped, trash pruning protects the just-deleted and newest slot so Undo survives an over-budget delete, locked saves update rollback marks, and wikilink handling requires unique path suffixes, preserves escaped aliases, indexes nested heading paths and frontmatter properties, and folds non-ASCII headings correctly.
- **Store seam and create races:** exclusive `VaultStore::create_new` overrides (native, memory, OPFS, SAF and sync worker), store-backed conflict copies/discard/import/board watcher metadata, and symlink containment for note/board/Kanban creation and recovery restore.
- **Sync and lock safety:** Board/Kanban dirty state blocks desktop/web/Android sync; autosave, conflict resolution and lock actions are refused while sync runs; locked conflict copies can be rebound with `note_lock::rebind_envelope` (core helper).
- **Read/Find/paste fixes:** Read-mode Find opens Write instead of a dead bar; raw HTML no longer disappears silently from Read; paste converts tables/images/checkboxes/code fences/nested lists; HTML export escapes unsafe content and refuses unsafe URLs.

## [0.22.1] - 2026-12-26

### Added

- **Read mode Properties section:** leading frontmatter now appears above the Markdown body as a collapsible, read-only Properties section in file order, with muted key labels, wrapping values, tag chips and clickable wikilinks. Unsupported YAML shapes fall back to their original text, and Settings › Editor offers a visibility choice (Properties / Hidden / Raw YAML). Note bytes are never modified (#561).

### Fixed

- **Frontmatter in Read mode:** Read no longer renders leading YAML keys, comments or `---` delimiters as Markdown body text or turns the last YAML line into a setext heading. Heading keys and deep links are computed from the same body-only source (#556).
- **Frontmatter empty values and scalars:** a present key with no value (`owner:`) now stays in the flat reader as empty text, matching `owner: ""`, so card metadata shows it as blank rather than the missing marker; double-quoted YAML escapes (`\n`, `\t`, `\uXXXX`, etc.) now decode instead of dropping backslashes, and `|` / `>` block scalars (with chomping/indent indicators) read their indented content as multi-line text. Unsupported YAML shapes keep their raw bytes, and the reader stays read-only (#559, #560).

## [0.22.0] - 2026-12-26

### Fixed

- **Unified page gutters and card rhythm:** Settings, Help, Vault index, Kanban, Board and Graph chrome now share one desktop (28 pt) and compact (12 pt) page gutter with matching top/bottom padding and section gaps; Settings and Help cards share one padding/rhythm recipe, Settings tab root gaps match the page body, and the Kanban/Board strips that hard-coded 28 pt align with their compact bodies (#538).
- **Graph layout orphans:** isolated notes and disconnected islands now settle near the main connected cluster instead of drifting hundreds of points away and shrinking the fitted graph into part of the canvas; connected vaults keep their original deterministic force layout (#542).
- **Graph local scope transitions:** opening Local from the command palette while already on Graph now runs the normal scope transition (reheat, card packing, fit glide and persisted scope), and selecting another note in Local scope reframes the whole one-hop neighbourhood instead of only centring the clicked node (#544).
- **Dense graph labels:** zooming into a dense vault now graduates from dots to overlap-safe cards at 0.85 zoom, prioritising the selection, its neighbours, hubs and tags, while the low-zoom dot field stays fast; node footprints now count tag nodes consistently (#540).
- **Graph edge emphasis:** selecting a node dims unrelated edges to match dimmed nodes while keeping in-neighbourhood edges readable, and hovering a note or tag highlights its neighbourhood consistently (#541).
- **Graph node degree:** card and dot sizing now counts unique neighbours from the links/backlinks union instead of summing both lists, so reciprocal links no longer double-count or inflate hubs (#545).
- **Graph fit and chrome:** fitted graph framing now keeps nodes clear of the top controls, search/stats and bottom info card/hint/sheet, and auto-fit reframes when the canvas resizes or the sidebar toggles; a manually panned or zoomed camera is left alone (#543).
- **Settings text fields:** Sync and Vaults now use the kit's boxed text inputs with consistent fill, padding, focus rings, and the 48 pt touch field height on touch layouts; the Editor's insert date/time fields now draw visible labels above their boxes, and the Vaults path card uses the same input treatment instead of a hand-rolled border (#539).
- **macOS titlebar clearance:** full-size-content windows now reserve the 28 pt titlebar band above the sidebar and main column whenever Rune reports a nonzero titlebar inset, so the macOS traffic lights no longer overlap the Muninn logo/name or the hidden-sidebar topbar; full screen restores the edge-to-edge layout (#536).

## [0.21.0] - 2026-12-22

### Added

- **Local image OCR:** Settings › Editor › Recognize text in images is off by default. Turning it on reads printed text in image attachments on this machine, after you download the models. Recognized text stays in the app state directory, not in the vault. A closed locked note's image is skipped unless a readable note embeds that same path. On Android, background recognition waits until the phone is charging and the battery is at least 20%, unless Recognize now is pressed for that run.
- **Inline images and image search:** Read mode shows image attachments in place, with missing or broken files kept as named placeholders. When OCR is on, search includes recognized image text under **Found in images**, and hits open the note that embeds the picture or the attachment itself.
- **Scanned PDF OCR on import:** When OCR is on and the models are downloaded, importing a scanned PDF writes its recognized page text into the new note; with OCR off, the import reports the pages that need text recognition. Document import stays desktop-only.

### Fixed

- **Android 200% system text scaling:** `RuneActivity` and `MuninnTextScale.kt` now forward sanitized `Configuration.fontScale` through JNI to the shared view's host override at startup and on `onConfigurationChanged` (handled in place via the manifest), with invalid values falling back to 1.0 and the existing 1.0-2.0 clamp kept; poll rebuilds typography and memoized chrome when the scale changes. Headless 200 percent coverage now includes phone and touch-tablet Settings, drawer, Board chrome, Kanban, Graph and palette/lock dialogs, and the command-palette footer omits its count/hint when it cannot fit at that scale; Settings Kanban label/source rows wrap instead of overflowing. On-device verification remains pending (#512).
- **Read headings and line breaks:** Read preview now gives H1–H4 a clear descending size/weight hierarchy above body text with primary ink, and preserves single newlines as compact line breaks while blank lines still separate paragraphs; preview text is also selectable for copying (#516, #517).
- **Focus mode palette on touch:** phone Focus mode keeps a 48 dp command-palette chip beside the exit chip, so touch users can open the palette without a hardware keyboard; dismissing it returns to Focus mode and, on Write pages, hands the keyboard back to the editor (#518).
- **Phone Notes list density:** Compact now draws single-line 12 pt note rows (duplicate titles keep their folder subtitle), Comfortable keeps the two-line 48 pt row, and Spacious grows row height and title type; every row keeps the 48 pt touch floor (#519).
- **Android backgrounding flush:** `onPause`/`onStop` now commit any IME composition and route through a small `MuninnLifecycle` JNI flag that runs the shared `State::flush_before_quit` path from the phone's poll, saving dirty note, board, Kanban and settings before the process can be stopped or killed without `onDestroy` (#513).

## [0.20.0] - 2026-12-20

### Added

- **Touch Board editing on phones and tablets:** phones now mount the same wrapped 48 dp Board toolbar as touch tablets (hand, select, link note, seven shape/freehand/text tools and palette), the palette panel under it with wrapping 48 dp swatches, and 48 dp Undo, Redo, zoom and Fit controls. Selecting an element shows Link note and Delete actions, plus Edit text only when the selection can be edited as text (a text element or an editable shape label). The in-canvas text editor gains a 48 dp Done button that commits and drops the keyboard; touch selection handles are 24 pt and long press selects with finger slop. Edits use the existing record, autosave, recovery and save guards; desktop keyboard/mouse chrome is unchanged. New Undo, Redo, Edit text and Done labels plus the compact Board hint are translated in all five locales (#481).

### Fixed

- **Android SAF folder-vault boards:** switching to or restoring a folder vault registers its store for document reads, so boards list with counts and open instead of reporting `Could not read` (#498).
- **Command palette on Android:** the palette card now sits inside the safe area above the software keyboard and caps its height in short landscape windows, keeping the search row and at least one result row visible while the results list scrolls; the footer is shown when space allows (#500, #503).
- **Touch Board short landscape and multi-line text:** short touch windows keep the canvas usable by hiding the board heading and vault strip, using one horizontally scrollable toolbar row, capping/scrolling the palette, and sharing the bottom row between Done or selection actions and the controls. The touch text editor reserves its measured multi-line height instead of one line; with the software keyboard up the toolbar, heading and vault strip yield so the editor, Done and controls stay inside the canvas; and Edit text is omitted when the selection cannot be edited (#508).
- **Linux installer desktop entry:** `install.sh` now replaces every `Exec=` line in place, so `[Desktop Entry]` and its Write/Graph actions all launch the installed binary instead of losing the main `Exec=` field (#509).

### Changed

- **Compact density:** Compact now uses noticeably tighter density-scaled spacing across pages, with the note editor, Read page and Notes list especially affected, while fixed reading widths, touch targets and shell geometry stay unchanged (#499).

## [0.19.0] - 2026-12-17

### Added

- **Active vault indicator and control:** the open vault is clearly marked in the app-private list, Android SAF folder list and desktop/web recent-vault lists. A persistent active-vault control in the desktop topbar and phone strip opens Settings › Vaults; its label and copy are translated in all five locales (#480, #484, #486, #487).
- **Android touch-tablet chrome:** touch tablets 600 dp and wider and at least 480 dp tall keep the desktop shell and gain a visible 48 dp command-palette entry, 48 dp palette rows reaching Insert date and time and Vault index, and touch-sized topbar, mode switch, Board, Graph, Kanban, vault index and Settings controls. Short touch windows below 480 dp tall still use the compact phone shell (#482, #491).

### Changed

- **Density spacing across pages:** Compact, Comfortable and Spacious now scale content spacing on every page (#485, #486), including Settings, Vaults, Graph, Board, Kanban, the command palette and menus, while target heights stay fixed.
- **CI persistent Android upload-key signing:** the `Android AAB` job reads `MUNINN_UPLOAD_KEYSTORE_BASE64`, `MUNINN_UPLOAD_KEYSTORE_PASS` and optional `MUNINN_UPLOAD_KEYSTORE_ALIAS` only on trusted pushes to `main`; pull request and `merge_group` runs never receive those secrets and always build the ephemeral internal-only artifact. Persistent signing requires strict base64 decoding, a `PrivateKeyEntry` with the documented SHA-1 fingerprint, and complete secret configuration; partial or alias-only configuration fails. Temporary key paths are scoped to the build step and cleaned up, signing notices include commit, ref and a non-tag build marker, and every ephemeral run generates a new random key (#466, #490).

### Fixed

- **Android SAF folder-vault board naming:** `.excalidraw` creation requests `application/octet-stream` so providers keep the exact name, with exact-name verification and rename fallback plus safe cleanup that never deletes existing or root documents. Folder creation validates exact names and falls back to the requested MIME when the provider omits it. Opening a folder best-effort recovers legacy `.excalidraw.json` boards when the target is absent, never overwrites, and leaves the file untouched when rename is unsupported or fails (#488, #489).
- **Touch and keyboard review fixes:** Graph search-box spacing, Settings lane/vault spacing and trimmed active-vault labels stay consistent across densities; completion-list row height stays fixed; memoized Kanban controls rebuild on touch/pointer changes; `hover_none` is no longer treated as touch; keyboard focus and Enter activation work for the active-vault control, vault picker rows, Back/Forward and Board/Kanban controls. Docs and tests cover 600 dp, 200 percent text, all five locales and insets (#482, #485, #486, #491).
- **CI base images:** Docker builds now pull the pinned Node, Rust and nginx official images from AWS ECR Public's Docker Official Images mirror, so anonymous Docker Hub throttling no longer blocks the site and web smoke checks. The image digests are unchanged.
- **Editor date and time insert help:** the format and name-list help lines in Settings › Editor wrap at phone widths and 200 percent text instead of running past the card edge.
- **Density applied project wide:** content spacing now scales without pixel rounding, so small gaps on Editor, Graph, Board, Help and Settings respond to Compact, Comfortable and Spacious. Settings inner cards, Board tablet chrome and the Help column breakpoints follow the same rule; fixed targets, safe areas, reading widths and graph/board geometry stay fixed.
- **Touch target parity:** the locked-note Unlock button, sidebar Kanban/Board rows, completion rows, find controls, status buttons and Settings Editor controls now meet the 48 dp floor on touch tablets and phones.
- **Android bars follow the app theme:** status and navigation bar icons use the saved app darkness instead of the device theme. The web boot shell uses the app's surface colours and font stack, and its copy no longer uses an em dash. Android OS font scaling is still limited by the pinned Rune host; the parity status now says so plainly.

## [0.18.0] - 2026-12-14

### Added

- **Android vault export and import** — the phone's command palette gains **Export vault** and **Import vault**, both through Rune's single-file Storage Access Framework pickers (#468). Export writes the whole app-private vault (notes, boards, attachments, dot files and empty folders) to one stored `.zip` you choose and never reads through a symlink, so bytes outside the vault cannot leave in an archive; import merges an archive back through the ordinary save guard before the vault is re-indexed. The codec is `crates/muninn-transfer`, shared with the browser, so an archive written on either host opens in the other (#472).
- **A folder you own as an Android vault** — Settings › Vaults now offers **Open folder** through Android's `ACTION_OPEN_DOCUMENT_TREE`, with provider badge and live grant state, **Reconnect**, **Refresh** and **Remove**. A picked local folder becomes the open vault with the same notes, boards and attachments; switching re-keys recovery copies and lock state, and the folder reopens after a restart without another picker. Attachments open with `ACTION_VIEW`; Drive sync is honestly refused for folder vaults (#471, #476, #477). Cloud SAF trees, sync for folder vaults and cross-app locking are not supported.
- **Multiple app-private vaults** — the phone's Settings › Vaults lists the default plus named vaults kept inside Muninn, and a chosen vault is restored at boot instead of silently reverting (#469, #474).
- **Store capabilities for logical vaults** — `VaultStore::capabilities()` describes atomic writes, reliable mtimes, change notification and local paths. The watcher now snapshots through the store rather than direct `fs::metadata`, and `switch_vault_with_store` re-keys recovery and lock state. A reusable conformance suite validates future logical stores (#470, #473).

### Changed

- **Android storage documentation** — the mobile plan records the tester-driven decision to add a local folder vault while keeping the app-private default; `docs/android.md` and `PRIVACY.md` state what SAF can and cannot guarantee, what is stored about a picked folder, and that uninstalling removes only app-private vaults (#475, #476, #477).
- **Site privacy verification** — the verifier handles the first bullet list in `PRIVACY.md` without inventing blank lines, while still failing on a changed policy sentence (#476).

### Fixed

- **Android export/import worker race** — two headless test runtimes could drain a shared picker queue into the wrong state; the phone's poll now checks for a busy worker before draining, so a finished archive no longer leaves the status line blank until the next input. Export also skips symlinks so a link inside a vault cannot put bytes from outside it into an archive (#472).

## [0.17.3] - 2026-12-13

### Added

- **RTL direction seam** — `Lang::is_rtl()` plus Rune's `labels::set_locale`/`set_direction` are wired in `State::apply_language`, so native field/spellcheck menus follow the UI language. No view sets `El::dir` yet and no RTL locale pack ships; this is preparation, not RTL support (#453/#454).

### Changed

- **Dependencies** — `getrandom` 0.4.4, `serde_json` 1.0.157 in the fuzz lockfile, and `ab_glyph`/`owned_ttf_parser` moved past the yanked release (#447/#449/#450).
- **Docs** — `docs/i18n.md` records the cleared upstream Rune gate and the remaining app-side RTL work; the Android mobile plan and Store-listing status are current (#446/#452/#453).

### Fixed

- **Language dropdown alignment** — the Settings listbox is anchored under its trigger instead of the full-width card column, so it no longer opens far to the right on phone or desktop (#459).
- **Density picker on phones** — Compact, Comfortable and Spacious are now three full-width 48 pt rows in a vertical list on compact layouts (one equal-width row on wide pages), with a stronger selected state and a check mark; long translated labels no longer wrap or orphan the last choice (#460).
- **Settings appearance consistency** — the header, tab strip and cards share one density-aware gutter, the Language trigger and Theme segments meet the 48 pt phone floor beside the Density rows, and the Appearance page now joins the 200 percent text sweep at phone widths (#461).
- **Android follow-ups** — Settings copy no longer promises an in-app export in any locale; Escape/Back clears the drawer's typed filter; the Kanban Table view fits 320/360/390 dp without clipping the Card column (#384/#386/#448).
- **CI and smoke harness** — the pinned AppImage tool/runtime downloads retry transient failures with fixture coverage, and three harness drifts plus two stale assumptions were corrected (contrast-repaired fill colours, a fixed test palette, conflict-aware Kanban helper, board-picker click, two-Esc palette contract). The full headless UI suite is 46/46 (#348/#451/#455/#456/#457/#458).

## [0.17.2] - 2026-12-11

### Added

- **Interface density:** Settings › Appearance now offers Compact, Comfortable and Spacious spacing. The choice is persisted per install and translated in all five locales.
- **Insert date and time:** Shift+Command+D and Shift+Command+T write today's date or the current time at the caret. Settings › Editor sets each format and optional weekday and month names, with the app language as the fallback. The palette commands work on every platform.
- **Vault index:** the command palette opens a read-only page listing every file in the vault, with each filename clickable and its full folder path beside it. Notes, boards and attachments are included, with Refresh and automatic rebuilds on vault changes. Very large vaults show the first 1000 files with a notice.

### Fixed

- **Reduced-motion graph:** the graph now settles before it is drawn instead of staying on its overlapping seed spiral. Quiet settling is batched by node count so large vaults stay responsive, the window wakes until the layout lands, and a renamed note reheats its node.
- **Phone chrome:** the drawer title is readable in the light theme, and collapsed Kanban lane titles truncate instead of wrapping mid-word.
- **Vault index review:** Refresh reloads by path with chunked scanning for large vaults, file rows are honest on hosts without an external opener, F2 and Delete no longer act on a hidden note, and creating or navigating to a note closes the page.
- **Date insert review:** palette commands require a note mode, web uses the browser clock when no app clock is registered, and browser-global chords are dropped on web.
- **Preview memos:** keyed by note path as well as id, so a vault reload cannot reuse a cached preview with the wrong source.
- **CI:** AppImage tool and runtime downloads retry transient failures, and rich Markdown tests no longer share a memo cache across cases.

## [0.17.1] - 2026-12-10

### Fixed

- **Android safe areas:** the phone notes drawer and Links sheet now respect status-bar, cutout, gesture-nav and keyboard insets. The drawer body no longer overflows below the window, and the Links Close control stays visible in landscape.
- **Kanban on phones:** header actions wrap at 320 to 390 dp so Open markdown and Board settings remain reachable with 48 pt targets. Desktop and tablet headers keep their single row.
- **Lock prompt:** password fields and buttons stay above the keyboard, with 48 pt controls on phones and unchanged desktop targets.
- **Text scale:** titles, editor and copy-heavy screens derive line heights from scaled roles, so text does not clip at 200 percent.
- **Mode bar:** the Kanban chip is icon-only below 1100 pt so the bar fits at every width.
- **Web startup:** a blocked third-party resource no longer replaces the OPFS loading text with an error, and compact controls are keyboard focusable.

## [0.17.0] - 2026-12-09

### Added

- **Mermaid diagrams:** closed ```mermaid fences render flowcharts, sequence diagrams and state diagrams in Read mode, using the renderer already present in the pinned Rune revision.
- **LaTeX math:** closed ```latex and ```math fences, display $$...$$ and inline $...$ are typeset locally. Rune's conservative delimiters keep prices and shell variables as plain text.
- **Sample note:** `Rich Markdown.md` demonstrates every supported syntax in the repository, web and Android starter vaults, and on the features page.

### Changed

- **Marketing captures:** all stills, loops and posters were re-recorded from the release build in light and dark themes, with a new Diagrams and math feature section.
- **Math scheduling:** the math client is wired into desktop, web and Android, and memoised Markdown rows rebuild when a background render finishes. The web CSP now admits the lazy worker.

### Fixed

- **Self-update health checks:** a staged binary's writable handle is closed before execution, and a brief busy-file condition is retried, so AppImage and tarball updates no longer fail intermittently on CI.
- **Dependency noise:** jni stays pinned to 0.21 while its 0.22 FFI rewrite gets its own review, and the site keeps TypeScript 6 for the Astro checker.

## [0.16.2] - 2026-12-09

### Added

- **Release and CI gates** — tags now require a preflight that matches the workspace version, binary version and a green CI run; Android AAB, web bundle/image and site checks are built in CI, third-party actions are pinned, and the full local check matches CI. External admin steps are documented in `docs/release-admin.md`.
- **Rune provenance** — vendored Rune patches have per-file SHA-256 records and a `--check` script.
- **Android App Bundle support** — not new in this stack, but the release path is now covered by CI and a persistent upload key.

### Changed

- **Desktop self-update** now fails closed when an installed verifier cannot validate a release, checks the staged binary before renaming, and can roll back via `muninn.previous`. System installs without write access no longer offer an Update button.
- **Web/PWA** precaches its real shell for offline use, restores pinch-zoom, uses platform-correct icons, and shows an explicit read-only state on browsers without `createWritable`.
- **Phone UI** follows OS locale and text scale, uses 48 pt touch targets, a compact Links sheet, a five-destination bottom bar, and a compact shell in phone landscape.
- **Sync inventory** now reports symlinks and directory case collisions by name, and uses a shared portable-name table for notes, folders and boards.

### Fixed

- **Sync pulls with shared content hashes** write every path instead of failing when two files have identical bytes.
- **Sync artifacts** (`staged/`, `checkpoints/`, `prepared.json`) are cleaned after a successful apply, and no-op syncs no longer read the whole vault.
- **Android** folder creation no longer deletes a valid Keystore key on transient IO errors, status/nav icons follow the app theme, the native library is stored uncompressed for 16 KB alignment, and JNI entry points cannot unwind into the JVM.
- **Vault settings on Android and web** no longer show the desktop folder-path card. Android explains that the vault is app-private, invisible to Files and deleted on uninstall; web explains that the vault is private site storage. Export remains the durable copy (#408).
- **Desktop** no longer silently drops an edited locked note on quit, AppImage autostart uses the real app path, and Linux packages declare the Vulkan loader dependency.
- **Android sign-in errors** show Google's real failure detail, with dedicated cancel/client-mismatch/timeout copy and no token logging.

## [0.16.1] - 2026-12-08

### Added

- **Android App Bundle for Play** — `scripts/android-build.sh --bundle` builds `arm64-v8a` and `x86_64` into one base module and signs it with a persistent upload key via `jarsigner`, using a vendored, SHA-256-pinned bundletool 1.18.3. The output is `target/android/muninn-android/muninn-android-<version>.aab`; the existing APK path and debug signing are unchanged for sideloading and Play internal app sharing. Docs now cover the upload key versus the Play app-signing key, the first-upload key lock-in, and which SHA-1 the registered Android OAuth client uses.

### Fixed

- **Android Drive sign-in errors** — Google sign-in failures now show the real cause and a short raw detail line (for example `UNREGISTERED_ON_API_CONSOLE`) instead of hiding it as an interrupted sign-in. Cancelling a sync still says "Sync cancelled", and stale Testing/test-user setup text was removed (#399).

## [0.16.0] - 2026-12-08

### Added

- **Android Google authorization** — Drive sign-in now uses Google Identity Services' `AuthorizationClient` from Play services. Play services matches the app by package and signing SHA-1, so no client id, redirect URI or secret is passed in code. Rust triggers the Kotlin bridge through JNI (`requestFromNative`), then stores the access token and its conservative expiry in the Keystore-backed credential store with `refresh: None`. Before a run, a missing or nearly expired token is reauthorized (silently when Play services can, with consent when it must); if the engine reaches its refresh path with no refresh token it fails closed with readable copy. The Sync tab says whether Drive is connected, not connected, expired or failed instead of showing a transient toast, and a token Google rejects during a run is dropped so the next sync signs in again rather than reusing it. The build vendors the minimal Play services AARs plus `androidx.collection` and verifies them with SHA-256.

- **Android Drive sync round-trip** — verified on-device: Connect returned a Play services token and Sync now brought the local vault's files into the phone's app-private vault through Drive's hidden app-data folder.

### Changed

- **Privacy policy** now describes the Android app (app-private vault, uninstall, Auto Backup off) and optional Google Drive sync on Android.

### Removed

- **Android browser redirect** — the custom-scheme OAuth module, its `AndroidBrowser` queue, the `android_sign_in` hook, the launch-action trigger and the bundled Android client-id constants are gone. Android no longer has a redirect URI, and the crate no longer depends on `url`.

### Fixed

- **Dependency advisories** — `serde_json` is pinned to 1.0.157 to clear RUSTSEC-2026-0649/0650.

- **Android startup flash** — the system splash screen uses the app's dark surface, the window follows the saved light/dark theme, and the GPU surface is covered until Rune draws. The compact shell now also reads the real viewport on the first frame, so launch no longer flashes the desktop layout with squeezed text before settling into the phone layout (#378).

- **Phone graph chrome** — the scope switch, search, fit/reset/isolate and selected-node card no longer overlap on a phone; stats and the desktop hint strip are hidden, the search gets its own row and the node card becomes a bottom sheet above the navigation (#376).

- **Phone drawer navigation** — opening a note, a search result, Help or Settings from the notes drawer now closes the drawer instead of loading the page behind it (#372).
- **Phone text layout** — Board's empty-state hint and heading, Kanban lanes/cards and Help descriptions now wrap or stack inside a 360 dp viewport instead of overflowing (#373).
- **Android settings persistence** — the app installs an app-private `StateHome` before building `State`, so no-native settings writes are actually stored and restored (#371).
- **Android package version** — `versionName` and `versionCode` are generated from the workspace version at build time; the v0.15.0 APK now reports 0.15.0 (#374).

## [0.15.0] - 2026-12-06

### Added

- **A native Android host** (`crates/muninn-android`) using Rune's Kotlin activity and `android_main!`: the shared phone UI over an app-private vault, with an APK build script (`scripts/android-build.sh`). Sync, SAF vaults and background work are not included yet; see `docs/android.md`.

- The browser build is now an installable PWA: manifest, icons and an app-shell service worker whose cache is stamped from a hash of the whole shell (page and sync worker). The loading screen carries an honest storage-eviction note; notes remain in OPFS, never in the service-worker cache.

### Changed

- Touch devices get a visible overflow button on note and folder rows, opening the same actions a right-click menu offers. Rune's safe-area and software-keyboard insets now pad the phone layout so controls are not hidden behind system bars or the IME.

- **Board is view-only on phone-sized windows.** The editing tools, palette, inline text editor and selection handles are not mounted; one-finger drag pans, pinch zooms and a large Fit button replaces the desktop chrome. No phone gesture writes the `.excalidraw` file.

- **Phone-sized windows get a compact shell.** Below 600 pt the notes sidebar becomes a full-width drawer and the five modes move to a 48 pt bottom bar; the editor, reader, completion list and palette use the available width instead of desktop padding. The desktop shell is unchanged.
- **Rune pin moved to `f3e914e`** (from `68d1f4dc`). This is the first pin with Rune's Android host (activity/JNI bridge, touch and gestures, IME, insets, clipboard and TalkBack); desktop and web behaviour is otherwise unchanged. The eight vendored crate copies were refreshed from the new revision (only the `winit` copy carries a Muninn patch: the X11 `libxkbcommon-x11` fallback notice), and that patch was reapplied. A focus-mode fade regression under the new pin was traced to Muninn's poll calling `tx.instant()` in the same frame as the Focus key: Rune now merges a follow-up poll into that frame, and the snap suppressed the chrome transition. Poll now skips the snap when Focus just changed, so the original "motion animates / reduced motion lands at once" assertion passes again ([anomalyco/rune#3478](https://github.com/anomalyco/rune/issues/3478)).

### Fixed

- The Kanban date picker no longer reopens on the edit after undoing an accepted date. Rune can deliver two edits for one undo; the dismissal marker now lasts until the card text actually changes.
- Accepting a `#tag` completion no longer reopens the tag list over the inserted tag; the accepted position is remembered like an Escape dismissal.
- Palette rows now drop the keyboard focus when they navigate somewhere with no text field, instead of handing it back to the field that opened the palette.

## [0.14.0] - 2026-12-03

### Added

- **Five persisted accent presets** (Blue, Emerald, Amber, Rose, Violet) with WCAG AA repair of
  accent text, icon and focus tokens on every surface; Blue keeps the existing look. An followed
  Omarchy palette keeps its own accent and hides the accent panel. **Geist and Geist Mono are
  self-hosted** across the native app, the wasm build and the marketing site (OpenMono remains a
  silent fallback for box-drawing glyphs).

### Changed

- The Language segmented control is a **dismissible dropdown**; Theme and Accent cards pair on wide
  layouts and stack on narrow ones. The Omarchy theme stop is hidden when no palette file exists.
- The marketing site now presents **Microsoft Store as the Windows path**: the hero Windows tile
  opens the live Store listing and `/download/` carries the official badge inside a "Recommended"
  Windows card. The hero CTA and callouts were re-spaced to remove clutter.
- `sigstore/cosign-installer` 4.1.3 → 4.1.4 (installs Cosign 3.1.5); the release signing command is
  unchanged.

### Fixed

- **The autosave trace flag no longer collides with Rune's tooling.** The app flag is now
  `--trace-autosave`; bare `--trace` is Rune's own `--trace FILE` flag and no longer fails the
  process with `--trace needs a value`.
- The `--theme` session override is applied after Rune parses CLI flags (it used to be consumed
  before the app saw it). The CLI theme test is skipped when no GPU adapter is available instead
  of failing on headless runners.

## [0.13.0] - 2026-11-30

### Added

- **Windows MSIX package for the Microsoft Store.** The release workflow builds an unsigned
  `Muninn-<VERSION>-x64-unsigned-store.msix` (the Store re-signs it) and adds it to the GitHub
  release, `checksums.txt` and attestations. A signed sideload variant is produced when the code
  signing secrets are configured. `packaging/windows/` holds the manifest, generated Store logos
  and a local pack script; the reserved Store name is **Muninn Notes** while Start and the app UI
  remain "Muninn".
- **Packaged-runtime detection and startup-task integration.** A packaged build detects its MSIX
  identity and defers "start at login" to the manifest startup task in Windows Settings instead of
  writing a registry Run key that would be virtualized inside the package.
- **Test and CI coverage for the Windows package,** including Store-identity secrets in
  `release.yml`, a secret-only pack dry run, and a quality gate with ripwire.

### Fixed

- Two Windows-only test failures caused by paths under `USERPROFILE` being displayed as `~/...`:
  the first-run banner test and the pseudo-locale allowlist now use the same path formatter as the UI.
- The external-note-create watcher test now advances the directory mtime with a unique sentinel,
  so it is no longer flaky when the full suite runs in parallel on Windows.

## [0.12.3] - 2026-11-30

### Fixed

- **The Windows title-bar and taskbar icon show the Muninn logo.** The exe icon
  from #332 was embedded but never applied to a window: Windows takes a window's
  icon from `WM_SETICON`, not from the executable's resource (Explorer showed the
  logo, the title bar showed the generic app icon). Muninn now calls Rune's
  `set_app_icon_resource(1)` — the group icon `winresource` writes — before
  `run`, so every window gets the 32 px title-bar icon and 128 px taskbar icon.

- **The Windows zip runs on a clean install.** The MSVC C runtime is now linked
  statically (`+crt-static` for `x86_64-pc-windows-msvc`), so `muninn.exe` no
  longer imports `VCRUNTIME140.dll` / `MSVCP*` / `api-ms-win-crt-*`. Before this,
  launching the zip on a Windows machine without the Visual C++ redistributable
  failed with "The code execution cannot proceed because VCRUNTIME140.dll was not
  found". `scripts/ci/check-pe-imports.py` reads the PE import table and fails CI
  and the release build if one of those imports returns.

### Removed

- The one-time AppImage rename note gate (`scripts/ci/appimage-upgrade-note.sh`
  and its fixture) is gone: the first release with `Muninn-*.AppImage` names
  (v0.12.2) has shipped, so a later `gh api` flake can no longer resurrect the
  note.

## [0.12.2] - 2026-11-30

### Fixed

- Release workflow: the AppImage payload glibc check resolved `dist/<AppImage>`
  after changing into a temporary directory, so the extracted path was empty and
  the step exited 127. **v0.12.1 was tagged but not published.** The check now
  extracts in the workspace, exactly like the CI AppImage job, so this release
  carries the AppImage portability changes (`0.12.1` entry below).

## [0.12.1] - 2026-11-30

### Changed

- **AppImage portability (glibc 2.35, bundled xkb libraries, new file name).** Linux release
  builds and the AppImage CI job now run on Ubuntu 22.04, and the published glibc floor is
  **2.35 on both architectures**, so the AppImage starts on the AppImage catalog's oldest
  supported LTS. The file is now `Muninn-<version>-x86_64.AppImage` (and
  `Muninn-<version>-aarch64.AppImage`); the catalog asks that the name not contain `linux`.
  Published v0.12.0 and earlier assets keep their existing
  `muninn_v<version>_linux_<arch>.AppImage` names. **AppImage users on v0.12.0 or
  earlier must download the new AppImage once by hand**: the in-app updater still
  looks up the old file name and will get HTTP 404. Later updates then work as
  before. The image now bundles `libxkbcommon-x11` plus the matching
  `libxkbcommon` and `libxcb-xkb` from the same build, because `xkbcommon-dl`
  dlopens that module and a NEEDED-only packager would miss it. AppRun prepends
  those bundled libraries only when the host does not already have
  `libxkbcommon-x11`, and spawned children (`xdg-open`, the sign-in browser, help and
  markdown links) get the original `LD_LIBRARY_PATH` (or unset, if it was unset).
  `scripts/ci/check-glibc.sh` also scans every bundled ELF and fails if any of
  them needs a newer glibc than 2.35.

### Fixed

- Opening a window no longer panics with `Library libxkbcommon-x11.so could not be loaded`
  when that library is missing. The X11 backend writes the real error to stderr
  (Muninn has no log backend, so a `log` warning would be silent) and a short
  status-bar notice (`Keyboard input unavailable: libxkbcommon-x11 missing; see
  terminal`), and continues so the window can still appear. The notice is
  driven by that fallback, so a native Wayland session is not flagged. A
  missing XKB extension on the X server still panics, as upstream winit does;
  if the extension is present but `xkb_x11_setup_xkb_extension` fails, the same
  stderr fallback applies without an in-app notice. Install `libxkbcommon-x11`,
  or use the official AppImage, which bundles it.

## [0.12.0] - 2026-11-28

### Added

- **Google Drive sync in the browser (#240 slice 9).** The web build's
  Settings › Sync tab is now a real two-provider surface: GitHub and Google
  Drive, the desktop's segmented control. Drive signs in through **Google
  Identity Services' own popup** with a public **Web application** client id
  — no relay, no redirect page, no Desktop client and no
  `MUNINN_GOOGLE_CLIENT_SECRET`. The access token (and Google's refresh token,
  when the flow grants one) is stored under `muninn/sync/drive` in the
  browser's own OPFS state home, never in `settings.json` or a log; Drive's
  surface never displays a token, only connected/not, and **Disconnect** clears
  the binding and the key. **Sync now** runs the same worker and engine as
  GitHub — the Drive client (immutable blobs, commit manifests, the 200-page
  cap, keep-both head merges) now compiles on wasm32 — and an expiring token is
  refreshed with the public client id against `oauth2.googleapis.com`. The
  browser transport's allowlist widens from `api.github.com` to that host plus
  Google's four Drive hosts. A build with no `MUNINN_GOOGLE_WEB_CLIENT_ID` says
  it needs configuration and Connect sends nothing; `docs/web.md` carries the
  Google Cloud registration checklist. The serving image's CSP admits Google's
  Drive hosts and the GIS loader, and COOP becomes
  `same-origin-allow-popups` so the popup works. Native builds are unchanged.
- **GitHub sync in the browser: PAT entry, run, status and re-index (#240
  slice 8b).** The web build's Settings › Sync tab is now a real GitHub sync
  surface. It shows the repository (owner, repo, branch defaulting to `main`,
  optional path prefix) and a masked **personal access token** field — no
  device flow and no hosted service, because GitHub's OAuth endpoints are not
  CORS-open to page JavaScript. **Connect** validates the fields and saves the
  public config in `settings.json` (the same JSON shape as the desktop) and the
  token under `muninn/sync/github-pat` in the browser's own OPFS state home;
  the token never reaches `settings.json`, a log line or the screen again, and
  **Disconnect** clears both. **Sync now** spawns the sync worker, streams its
  events into the status line, and on the terminal event re-indexes the vault
  from the store mirror (the post-run OPFS re-read has completed first), so
  pulled notes appear in the list and the open note without a manual reload.
  Conflicts keep both versions (the engine's default), and the status names the
  copies. One run at a time: a second Sync now is refused, and Disconnect asks
  for Cancel first. GitHub is the browser's only provider in this slice; Drive
  follows in slice 9 and Tailscale stays a desktop-only door. Native builds are
  unchanged.
- **The browser vault has a serving image (#240 slice 7).** `Dockerfile.web`
  builds `muninn-web` from source in a Rust stage and serves the static
  bundle from plain nginx on port 80, so the browser vault can be self-hosted
  with `docker build -f Dockerfile.web -t muninn-web .` and
  `docker run -p 8080:80 muninn-web`. The runtime image carries no Rust or
  source: just the page, `app.js`, `app_bg.wasm`, the Inter faces and
  `snippets/`. nginx declares `application/wasm`, sends a per-build CSP that
  hashes the inline boot script, turns on `crossOriginIsolated` with
  COOP/COEP/CORP, revalidates the files that change per build, and ships the
  wasm pre-compressed. No hosted service is created; hosting remains a
  separate decision.
- **The browser vault exports and imports (#240 slice 6e).** Two new command
  palette actions on the web build: **Export vault…** downloads every note,
  board, attachment and folder in the OPFS vault as a stored (uncompressed)
  zip archive through `showSaveFilePicker` where available and a Blob download
  everywhere else; **Import vault…** picks a `.zip` (or a single `.md`),
  writes every member through the vault's store, and re-indexes. The archive is
  lossless: members keep their exact bytes and folder structure, empty folders
  included, and the CRC-32 of every file is checked on import. A read-only tab
  can still export; import refuses there with the existing lock message, and
  refuses while the open note, board or kanban has unsaved edits (the ordinary
  save guard runs first), so an import never silently clobbers work. Native
  builds are unchanged: they already have the whole filesystem, and the palette
  rows appear only where a browser host registered its picker.
- **The browser vault is real and keeps edits across reloads (#240 slice 6b).**
  `muninn-web` now boots an OPFS-backed vault instead of the read-only sample:
  an in-memory mirror serves every synchronous `VaultStore` call, a dirty
  journal drains to OPFS from the app's poll loop, and a reload walks OPFS back
  into the mirror. On first run the 18 committed sample files seed the vault.
  A Web Lock (`muninn-vault-<root>`) makes the first tab the writer; a second
  tab loads the same bytes read-only and says so. `navigator.storage.persist()`
  is requested before the first write, with an honest notice when the browser
  declines. `doc_sync::read_text` now resolves a document path through its
  vault's store, so boards, kanban reloads and attachment text read on web
  (native still resolves to the same `fs::read_to_string`). Between flushes
  OPFS lags the mirror; crash recovery, settings persistence and `LockRevs`
  land in slice 6d, below.
- **Muninn runs in the browser: a read-only sample-vault demo (#240 slice 5).**
  `muninn-web` is a thin wasm entry over the shared `muninn-ui` built with
  `default-features = false`: it embeds the committed `vault/` sample with
  `include_bytes!`, indexes it through `Vault::from_sources` under a virtual
  root, and boots the same `AppSpec` + `rune::run` shape as the desktop binary
  onto a full-viewport canvas. WebGPU is used where available and WebGL2 where
  not. There is no storage yet, so edits stay in the tab and every save fails
  through the existing honest error paths. `scripts/web-build.sh` (adapted
  from Rune's own) packages the crate into a static folder with
  `wasm-bindgen`, copies the full Inter faces, and reports the bundle size
  (15.1 MB raw, 5.6 MB gzip at slice 5). `xtask wasm-check` now also
  `check`/`clippy`-checks `muninn-web` for `wasm32-unknown-unknown`.

### Fixed

- **The Windows exe now carries the app icon and version metadata (#332).**
  The `muninn.exe` in the Windows zip had no resource section at all, so
  Explorer showed the generic executable icon and the open window had no
  Muninn icon in the title bar or taskbar. A Windows-only build script now
  embeds a committed multi-resolution `assets/muninn.ico` (256/128/64/48/32/16)
  along with the product name, description, file version and MIT licence that
  Windows shows in the file's properties. A Windows-only test parses the PE
  resource directory of the built exe so the icon cannot silently disappear
  again; other platforms are unchanged.
- **A resumed sync now takes the vault lease (#240 slice 8).** Resume-from-
  journal previously applied without the lease, so it could race a concurrent
  run's writes. A contended resume now reports the lease as busy instead of
  writing; an uncontended one is unchanged.
- **Crash recovery, settings and the lock high-water mark persist in the
  browser (#240 slice 6d).** A new OPFS-backed state home (`muninn-state/`,
  beside the vault) loads at boot through the same mirror-and-dirty-journal
  pattern as the vault, and the poll loop drains it. A recovery copy saved in a
  tab is offered again after a reload, settings — theme, language, autosave
  delay — are read back before the first frame, and `LockRevs`
  keeps its recorded envelope revisions, so a rolled-back note still refuses to
  unlock. A browser where OPFS cannot be mounted keeps the honest refusals:
  recovery reports the store as unavailable instead of claiming the copy is
  gone. Native keeps its XDG paths byte for byte.
- **Board edits now persist in the browser (#240 slice 6c).** Saving a board
  writes through the vault's store instead of the native filesystem, so the
  drawing on the seeded `Muninn board.excalidraw` — and on every other board —
  survives a reload of the OPFS-backed web vault. Native saves are the same
  atomic temp-file write as before. The conflict bar's Keep mine and Save copy
  writes, and the Kanban page's, take the same store path; the read a save
  compares against and the read that flags an external change both come from
  the store too.

### Changed

- **A symbolic link in the vault no longer aborts the whole sync (#240 slice
  8).** The strict local walk used to refuse the entire vault when it met a
  link or a device node. The store-based walk now skips such an entry — it is
  never synced, never treated as content, and never becomes a deletion — and
  syncs the rest of the vault. A link a store does list is still refused
  outright, and the hard-link refusal is unchanged.

## [0.11.5] - 2026-11-25

### Changed

- **The graph keeps settling while it is still improving instead of stopping at
  a fixed 1.4 seconds (#303).** `heat` used to be a plain timer (84 steps,
  about 1.4 s at 60 fps) that scaled no force, so a 256-node vault stopped
  while nodes still moved about 5 pt per step and its natural stall was roughly
  1,500 steps away. Heat now cools slowly while the mean node motion is at
  least 0.25 pt/step and at the old rate once it is not, capped at 250 steps —
  about four seconds at 60 fps, and a frame budget so a 120 Hz display gets the
  same trajectory sooner rather than a longer one. On the shaped 256-node
  fixture that is 251 steps to dormant instead of 85, with edge p90 428 pt (was
  479) and 2,298 edge crossings (was 3,646). A soft world envelope holds the
  longer-running blob inside the same 0.55–0.75 fill band and off the hard wall
  clamp, and the 3,600-step stall guard stays as the backstop. Vaults below the
  density-scaled link regime keep the original 84-step timer exactly, and
  reduced motion and reheat-on-scope keep their behaviour.
- **Rune pin moved to `68d1f4dc`** (from `1ab171df`), the first revision with
  the full upstream RTL set: `El::dir`, logical `Align::{Start,End}`,
  mirrored containers and AccessKit text direction (Rune #1059), plus
  `Cx::locale`/`Cx::system_languages`/`Runtime::set_languages` and the web
  `dir`/`lang` mirror (Rune #2053). Eight Rune vendor patches are applied from
  `vendor/` (refreshed with `scripts/vendor-rune.sh`; `naga` and
  `accesskit_atspi_common` are new). No Muninn API changes; nothing in the app
  uses the new surface yet.

### Fixed

- **Drawn graph cards no longer overlap above the card/dot boundary (#303).**
  Past 111 nodes the settled layout only guarantees the 45 pt marker spacing,
  while Local drew 160 pt cards for the whole visible set and Global kept the
  selection and its neighbours as cards even in dots mode. On the reported
  256-node vault a hub's drawn set had 90 overlapping card pairs. The view now
  packs the drawn card set to card spacing once per change, from the positions
  the layout already settled on and moving only the drawn nodes: on entering
  Local, when a selection, focus or Isolate change rewrites the set, and after
  a sync or a drag release. The pack is deterministic and instant, so Reduce
  motion applies it too, and a click on a node no longer reheats the settled
  layout (which used to delay the pack behind a full re-settle).

## [0.11.4] - 2026-11-24

### Added

- **Drag a note row onto a folder to move it (#293).** Pressing a row in the
  vault sidebar and releasing it over a folder header — vault root included —
  moves the note through the same path as the Move menu, so the locked-note
  refusal, the link-impact confirm and the "already exists" clash refusal are
  identical and the hovered header is the only new feedback. The note is
  followed by its file across mid-drag vault reloads, so the drop always
  moves the pressed note. Releasing anywhere else cancels; Move remains the
  keyboard path.
- **`#tags` became clickable and linkable across the app (#294).** Body
  tags are now `tag:` links in Read (code and frontmatter stay untouched)
  that filter the sidebar to exactly the notes carrying the tag; the summary
  row's Clear restores the full list, and a tag click clears a typed search.
  Write completes `#tags` from the vault index, and the knowledge graph draws
  one node per tag with edges to its notes — a tag node obeys the same zoom
  and isolate rules as a note, its click filters instead of opening, and the
  readout counts notes, tags and edges.

### Fixed

- **A case-only rename (`leaves` → `Leaves`) was refused on case-insensitive disks (#292).** Notes, folders and boards all read the target's existence as a collision when only its case differed, and even a plain `rename(2)` is a no-op when both spellings resolve to the same file, so the case never flipped. All three surfaces now compare file identity and rename through a hidden temporary name in two hops, rolling back if the second hop fails, while a genuinely different file is still refused. Windows (NTFS) and macOS (APFS) defaults are affected too, not just unusual Linux mounts.

## [0.11.3] - 2026-11-23

### Fixed

- **A large vault launched with nobody holding the keyboard (#287).** The
  synchronous path focused the editor once its first note opened, but a vault
  over the 100-note limit installed its chunked scan without focusing, so
  typing went nowhere until a click. The chunked path now hands the editor the
  keyboard in Write, leaving the other modes' focus alone.
- **Startup scan time measured app boot, not scanning (#286).** On the chunked
  path `load_ms` ran from the scan's first line to the last chunk's poll, so a
  201-note vault's status bar and `session.log` reported 1.3–2.7 s of
  window/GPU/font boot and frame pacing for about 8 ms of scanning (opening the
  same vault later logged 9 ms). `load_ms` now sums the walk, reads and reindex;
  the log keeps the old span beside it as `wall_ms`.
- **Large-vault startup scanned one 50-note chunk per frame.** A 10,000-note
  vault took 200 polls and about 4.9 s of wall time to read 137 ms of notes.
  Each poll now reads to an ~8 ms budget: seven polls and about 1.0 s, with a
  frame bounded by the budget plus one granule.
- **Diagnostics reported the wrong Rune revision.** `RUNE_REV` said `b39c24f`
  while 0.11.2 shipped the `1ab171df` pin; the Help diagnostics line and the
  startup log now name the revision actually built.

## [0.11.2] - 2026-11-23

### Changed

- **Rune pin moved to `1ab171df`** (from `b39c24f7`). The six Rune vendor
  patches it needs are applied from `vendor/` (refresh with
  `scripts/vendor-rune.sh`), and mode switches now release Rune focus
  explicitly so Rune's new focus rescue cannot hand Enter/Space to a sidebar
  control. No Muninn API changes.

### Fixed

- **Wayland wheel scrolling snapped back to the caret (#281).** On Wayland,
  an empty IME preedit after clicking into a note set the caret-follow flag,
  so the next frame pulled the viewport back to the caret. Rune `1ab171df`
  (Rune #1503) no longer treats an empty preedit as a caret reveal, so
  scrolling away from the caret stays put while typing still reveals it.

## [0.11.1] - 2026-11-22

### Fixed

- **AppImage self-update used the wrong asset name.** The architecture was
  derived by splitting the release platform at the last underscore, so
  `linux_x86_64` became `64` and the update requested
  `muninn_v<version>_linux_64.AppImage` (404). It now strips the `linux_`
  prefix, so the AppImage update downloads the real asset. Found by a live
  update from an installed 0.10.0; tarball updates were unaffected.

## [0.11.0] - 2026-11-22

### Added

- **Verified self-update for tarball and AppImage installs (#254).** The
  release banner now offers an explicit **Update** action that downloads the
  matching release asset from GitHub, verifies its SHA-256 against
  `checksums.txt` (and its signature with `cosign` or `gh` when installed),
  and atomically replaces the installed binary while keeping one previous copy
  for rollback. Phases are shown in the banner and the installed version is
  reported with a restart notice; failures keep the banner. `.deb` and AUR
  installs are not updated by Muninn and stay with their package manager, and
  nothing installs automatically or restarts the process.

### Security

- `url` 2.5.9 clears RUSTSEC-2026-0592 (a stack overflow in `Url::origin` on
  nested `blob:` URLs); `form_urlencoded` moves to 1.2.3 with it.

## [0.10.0] - 2026-11-21

### Added

- **Notify-only update check.** Once a day (plus a small jitter, with a bounded
  backoff after a failure) Muninn asks GitHub's public releases API whether a
  newer stable release exists. When there is one, a passive banner names the
  version and the matching manual upgrade path (AppImage, AUR, `.deb`, tarball
  or release page), with **Release notes** and **Dismiss**; it never downloads
  or installs anything. The check sends only `User-Agent: muninn/<version>`,
  `Accept`, `X-GitHub-Api-Version` and an ETag — no token, vault path, note
  text, settings or usage data — and failures stay silent. It is on by default
  and can be turned off under **Settings › Appearance › Updates**; turning it
  off makes no request. Privacy details are in `PRIVACY.md`.

## [0.9.3] - 2026-11-21

### Fixed

- **Linux x86_64 runs on Ubuntu 24.04 again.** Release builds are pinned to
  Ubuntu 24.04 / glibc 2.39 instead of the drifting `ubuntu-latest` image,
  which had raised the x86_64 floor to glibc 2.43. The x86_64 tarball, `.deb`
  and AppImage now run on Ubuntu 24.04 LTS and any distribution with glibc
  2.39 or newer; aarch64 was already at 2.39. CI measures the binary's maximum
  `GLIBC_*` requirement and fails on runner-image drift.

### Security

- CI now gates RustSec advisories, licences and dependency sources with
  `cargo-deny`, with no advisory ignores. `anydoc` 0.2.5 moves `zip` to 9.8.1,
  clearing eight zip advisories inherited by the import path.
- A scheduled fuzz harness covers the note-lock envelope, sync journal/commit
  JSON and wikilink parsers.

## [0.9.2] - 2026-11-21

### Added

- **Linux AppImage (#258).** `muninn_v<version>_linux_x86_64.AppImage` and
  `muninn_v<version>_linux_aarch64.AppImage` run Muninn from a single file with
  no install and no receipt: download, `chmod +x`, run. The image carries the
  binary, desktop entry, 512×512 icon, license and an `AppRun`; it is included
  in `checksums.txt` and the GitHub attestations like the other assets. Builds
  use pinned appimagetool 1.9.1 and type-2 runtime 20251108 (both SHA-256
  verified), and a CI job packages and smokes it without FUSE. If FUSE is
  unavailable, run it with `--appimage-extract-and-run`.
- **AppImage release assets** are part of the next release: 11 assets instead
  of 9.

### Changed

- **Dependency updates:** `wgpu` 30.0.2 (texture-ID leak on surface acquire,
  mapped-buffer use-after-free on device loss, Metal wide-gamut/sRGB fixes),
  `zeroize` 1.9.2, and `uuid` 1.29.3.

## [0.9.1] - 2026-11-20

### Added

- **Install script (#231).** `install.sh` is now a release asset for Linux
  x86_64/aarch64 and macOS aarch64. It picks the tarball for the platform,
  verifies its SHA-256 against the release `checksums.txt`, and verifies the
  Sigstore signature with `cosign` or a GitHub attestation when either is
  installed (`--require-signature` makes that mandatory). It installs into
  `$HOME/.local` by default, adds the desktop file and icons on Linux, writes
  an install receipt, and `--uninstall` removes exactly those files while
  leaving `~/.config/muninn`, sync state and the vault untouched. It never
  runs `sudo`; an unwritable prefix prints the command to run instead.
- **Arch package (#233).** A `muninn-bin` PKGBUILD and generated `.SRCINFO`
  live under `packaging/aur/` for the Linux x86_64 tarball, with the license,
  desktop file and icons. Publishing to the AUR remains a manual owner step.

### Changed

- **Release workflow (#235).** The build matrix runs with `fail-fast: false`,
  and apt package installs retry with bounded backoff, so one flaky mirror
  cannot cancel the other platform builds or skip publication. Re-running a
  tag is safe: an existing release is refreshed with the full asset set via
  `gh release upload --clobber` instead of failing on an existing release.
- `install.sh` is included in `checksums.txt` and the published assets.

### Fixed

- **Windows console (#232).** Release Windows builds are GUI-subsystem, so
  double-clicking `muninn.exe` from Explorer opens only the app window. From
  a terminal, `--version`, `--help`, `--check` and `--list-links` still print
  and return their documented exit codes (0 clean, 1 broken links/duplicates,
  2 unreadable vault); the binary attaches to the parent console only when
  stdout/stderr are not already redirected. Debug builds keep the console.

## [0.9.0] - 2026-11-19

### Added

- **Sponsors.** The README and the site's sponsor page now display the
  project's sponsors, starting with Synteq ([synteq.com](https://synteq.com)).
- **Lock notes (#134).** Any note can be locked from its context menu or the
  command palette (`Lock note…`). The password prompt asks for the password
  twice, states that there is no password reset, recovery key or Muninn
  account, and warns that earlier backups and sync history may still contain
  the plaintext. A locked note shows a lock page and a lock glyph in the
  sidebar until it is opened again with `Unlock note…`; its body, tags, links
  and Kanban stay out of search and the index while it is locked, and its
  envelope is never put in the editor or handed to an external app. Crash
  recovery is off for a locked note (unsaved edits rely on autosave), and a
  save with no unlock session is refused with a status line rather than
  writing plaintext. Renaming or moving a locked note re-encrypts it while it
  is unlocked, under its new name, and carries the session and the rollback
  high-water mark with it; doing either to a note that is still locked is
  refused, as is renaming a folder that holds a locked note. A sync conflict
  on a locked note can keep this device's buffer or load the disk version
  (which re-locks the note), but not save a plaintext copy. The Help page adds
  a Locked notes block, and `SECURITY.md`, `PRIVACY.md` and
  `docs/per-note-encryption.md` document the v2 envelope, what stays visible,
  what sync uploads, and the v1 limitations (no recovery key, links inside an
  unlocked locked note are not rewritten, a conflict copy must be renamed
  back).

### Fixed

- **Locked Kanban affordances.** A locked note that is also a Kanban is no
  longer offered in the Kanban sidebar, the command palette or the topbar's
  Open as Kanban; Kanban remains closed for locked notes in v1.

## [0.8.7] - 2026-11-18

### Added

- **Interface language setting (#192).** Settings › Appearance › Language lists
  **System** (the default) and every shipped language by its own name. System
  follows the OS locale (`LC_ALL`, `LC_MESSAGES`, then `LANG` on Linux; English
  when the platform exposes none), and an explicit pick is saved in
  `settings.json` and restored at startup. Switching re-renders the window and
  rebuilds the tray menu immediately, without a restart, and sets Rune's text
  shaping language. All four wave-1 packs ship: Spanish, French, German and
  Brazilian Portuguese. At window widths below
  1000 points the Kanban header's action buttons drop their visible words
  (keeping the icon, tooltip and accessible name) so the header fits at the
  840-point minimum in English and in longer translations. Rune's own
  field/spellcheck menu labels stay English because the pinned Rune revision
  has no `labels::set_locale`.
- **Spanish (es-ES) interface pack (#193).** The first wave-1 language: the
  language picker now lists **Español**, a Spanish desktop resolves to it under
  **System**, and an explicit pick persists as `"es-ES"`. Every static key and
  every parameterised sentence is translated (chrome, menus, Settings, Help,
  palette, Kanban, Board, Graph, status/recovery/sync errors and the tray), with
  one/other plurals (`1 nota`, `2 notas`), Monday-first calendars and Spanish
  month and weekday names. Dates written into files stay English/ASCII. Any
  `es-*` OS locale uses this pack; Catalan (`ca`) is a separate language and is
  not covered. The catalog was checked by the offline heuristic and a bilingual
  semantic pass; native review remains welcome, and the PR records the
  terminology choices.
- **French (fr-FR) interface pack (#194).** The second wave-1 language: the
  picker now lists **Français**, a French desktop resolves to it under
  **System**, and an explicit pick persists as `"fr-FR"` (any `fr-*` OS locale,
  including `fr_CA.UTF-8`, uses this pack). Every static key and parameterised
  sentence is translated, with French typography (U+2019 elisions, a no-break
  space before `:` `;` `!` `?` and inside « »), CLDR French plurals where 0 and
  1 are singular (`0 note`, `1 note`, `2 notes`), Monday-first calendars and
  French month and weekday names. Dates written into files stay English/ASCII.
  The catalog was checked by the offline heuristic and a bilingual semantic
  pass; native review remains welcome.
- **German (de-DE) interface pack (#195).** The third wave-1 language: the
  picker now lists **Deutsch**, a German desktop resolves to it under
  **System**, and an explicit pick persists as `"de-DE"` (any `de-*` OS
  locale uses this pack). Every static key and parameterised sentence is
  translated, with one/other plurals (`0 Notizen`, `1 Notiz`, `2 Notizen`),
  Monday-first calendars and German month and weekday names. Dates written
  into files stay English/ASCII. German is the overflow stress case: its
  longer compounds are rendered at 840×640 and 1180×780 and fit without an
  allowlist or a layout change. The catalog was checked by the offline heuristic
  and a bilingual semantic pass; native review remains welcome, and the PR
  records the terminology choices.
- **Brazilian Portuguese (pt-BR) interface pack (#196).** The fourth wave-1
  language: the picker lists **Português (Brasil)**, bare `pt` and `pt-BR`
  desktops resolve to it under **System**, and an explicit pick persists as
  `"pt-BR"`. Every static key and parameterised sentence is translated with
  pt-BR vocabulary (tela, arquivo, usuário, configurações, salvar, excluir,
  senha), one/other plurals (`1 nota`, `2 notas`) and Sunday-first calendars
  with Portuguese month and weekday names. `arquivo` means "file"; the Kanban
  archive is `arquivar`/`arquivados`. `pt-PT` stays a separate future catalog.
  The catalog was checked by the offline heuristic and a bilingual semantic
  pass; native review remains welcome, and the PR records the terminology
  choices.
- **Import documents as notes (#189).** The sidebar's new import icon, `⌘I` / `Ctrl+I`, the
  command palette's **Import document…** action, and a drop of a Word, PowerPoint, Excel,
  OpenDocument, RTF, EPUB, CSV or text PDF file all convert the document into a new Markdown
  note in the current folder. The conversion runs locally on a worker thread, so a large file
  cannot freeze a frame and a parser panic costs one import rather than the window. The note
  is titled from its first `# ` heading (else the file stem), with the existing ` 2` dedupe and
  no note template. Embedded images are written beside it as `<stem>-image-<n>.<ext>`, the
  original document is copied alongside, and the body ends with one `![[name]]` embed per
  written file. A dropped PDF is now a note rather than an attachment; images still import as
  attachments. Unsupported, encrypted, malformed, over-limit and scanned-PDF (with page
  numbers) failures use their own catalogue copy and leave the vault untouched. On a Linux
  desktop without an XDG file-chooser portal the dialog error points at drag-and-drop.

- **Board header picker (#188).** The 240-point board rail is gone; the
  header's board menu switches boards and the canvas gains 256 points
  (868 → 1124).
- **Graph scale (#190).** Density-scaled footprints, packing at every vault
  size, density-aware LOD and scaled links keep zero overlaps through 2,000
  notes; a 2,000-note vault settles in 0.76 s. The 405-note stride fixture
  keeps a documented edge-p90 exception; edge routing is out of scope.

### Changed

- **Focus control (#186).** The Focus glyph is centred and the button is
  hidden where focus mode cannot act.
- **Board drawing (#187).** One camera pose per stroke and selection drag; the
  canvas no longer drifts under the pointer.
- **Documentation.** The README and tutorial vault are current, with
  Write/Graph/Local, Board and Kanban stills and the new light social card.

### Fixed

- **One Close control (#185).** Pages and panels use one text Close control
  instead of duplicate glyphs.

## [0.8.6] - 2026-11-15

### Added

- **Double-click a shape on a Board to write its label.** A rectangle, diamond,
  ellipse or arrow with no label opens the in-place text editor, empty and
  centred in the shape; committing text creates one text element bound to it
  (`containerId` on the text, the text's id in the shape's `boundElements`),
  centred in the shape, as one undo step. An empty commit adds nothing, a
  locked shape gets no label, and moves and deletes carry the new label like
  any other bound one.
- **Link a board element to a note (#73).** With elements selected on Board,
  **Link note** in the toolbar or `⌘L` / `Ctrl+L` opens a small prompt: type a
  note name or vault-relative path and Enter links every selected element to
  that note as one undo step (an empty value clears the link, and an unknown
  note keeps the prompt open with the reason). The link is written in
  Excalidraw's own `link` element field as
  `muninn://note/<percent-encoded path>`, so an ordinary Excalidraw scene
  round-trips it and an external URL is left untouched. `⌘Enter` /
  `Ctrl+Enter` opens the selected element's linked note, `⌘click` / `Ctrl+click`
  opens the one clicked, and a plain click still only selects. Linked elements
  carry a small accent dot on the canvas, and the hint above the canvas names
  the note while a linked element is selected. The shortcut map and README
  list the new chords.

### Changed

- **Accessibility polish (#72).** The sidebar search, graph node search, note
  editor, vault-path field and every Sync field now have accessible names;
  selected-surface and hover-overlay contrast was audited on every resolved
  theme, and Board palette swatches gained a neutral ring that stays visible on
  either paper. English text is unchanged.
- **User-facing copy now comes from a typed catalogue.** Every sentence the app
  draws is a `Key` in the new `muninn-i18n` crate, with the English pinned by
  compilation, a source lint (`xtask i18n-lint`) and a pseudo-locale render
  check. This release shows the same English as 0.8.5; it is groundwork for a
  future locale pack, not a translation.

## [0.8.5] - 2026-11-15

### Added

- **Adjustable graph effect intensity (#137).** Settings › Graph now has an
  **Effect intensity** picker beside **Graph effects**: **Subtle**, **Balanced**
  (the default, and the look every earlier build drew) and **Intense**. The
  level scales the arc's amplitude, glow, forks and strand count, and the
  delete burn, so Electric can read as a faint shimmer or a bright storm while
  staying the same treatment; Classic and Off still draw no effect layers, and
  Reduce motion still freezes whatever is chosen. The choice persists as
  `graph_effect_intensity` in `settings.json`; a file without the key loads as
  Balanced, so upgrading never changes the picture.
- **The delete burn plays in the sidebar too (#135).** Deleting a note no longer
  burns only in Graph mode: in Write, Read and every other page the note's
  sidebar row fades out under the same short, low ember fire, at the row it left
  rather than at its graph node. The row's own drawn rect places the overlay, so
  it lands where the list drew it at any scroll position or sidebar width; the
  ghost takes no input, so a click through it still reaches the list. The rule is
  unchanged: Classic and Electric play it, Off and Reduce motion do not. Board
  elements, Kanban cards and folders are not note rows and do not burn.

### Fixed

- **Large dense vaults can no longer keep the graph animating forever (#144).**
  From about 405 notes the settle pack has no footprint it can promise, and some
  densities sat in a limit cycle instead of slowing to the dormancy gate (seen on
  macOS arm64: more than 12,000 steps without 30 quiet ones). A stall probe now
  freezes a dense layout that ends a 300-step window where it began, with a
  3,600-step hard bound as the backstop, so the window always reaches rest.
  Layouts at or below the pack limit are unchanged.
- **Dense vaults no longer settle with overlapping nodes (#136).** At high
  density the two separation passes lose a tug-of-war with the forces, so the
  settled graph kept two or three cards on top of each other. A vault dense
  enough for the packing is now packed once when it cools — each overlapping
  pair pushed out along its own centre-to-centre line to the drawn footprint
  (cards while they fit, markers above) — and then frozen. A 90-note fixture
  that drew 61 overlapping card pairs now draws none; the small-vault layout is
  unchanged.
- Deleting a note from the notes sidebar while in Write or Read used to remove
  the row with no feedback at all, although the graph had a burn for the same
  action. It now plays the same burn at the row (#135).

## [0.8.4] - 2026-11-14

### Added

- **Graph effects presets, and a burn for deleted notes.** Settings › Graph has a
  new **Graph effects** picker: **Classic** (the default, today's solid lines and
  accent card), **Electric** (lightning arcs on the selection's edges with an
  electric border on the selection and a calmer charged border on its direct
  neighbours), and **Off** (plain lines with no effect layers). Each preset uses
  one effect family for both the node border and the edge line, so the graph
  reads as a single treatment; Reduce motion draws the chosen preset frozen
  instead of animated. Deleting a note now leaves its graph node burning out for
  a moment with a short, low ember fire instead of vanishing between frames; the
  burn is skipped by Off and by Reduce motion. An existing `settings.json`
  without the key loads as Classic, so upgrading never changes the picture.
  Glow is deliberately not offered: `rune-fx` glow can bloom a rounded node but
  cannot follow an arbitrary diagonal edge, so pairing it would mean faking one
  half of the treatment.

- **Per-note lock: design and core encryption prototype (#113).** A note can
  now be sealed into a versioned ASCII envelope with its own password: the
  body, tags and content-derived links become AES-256-GCM ciphertext under an
  Argon2id key, while the filename stays a valid `.md` note so the vault walk
  still lists it. `docs/per-note-encryption.md` records the threat model,
  format and integration plan. This is not user-visible yet: the editor,
  search, sync and UI are not wired to it, and there is no password reset.

- **Paste rich text as Markdown, and wrap a selection in a link (#111).**
  Pasting from a browser or another document now keeps its structure: headings,
  ordered and unordered lists, links, emphasis, blockquotes and line breaks
  arrive as Markdown instead of a flat run of text. Pasting a single
  `http`/`https` URL over a selected phrase replaces the selection with
  `[selection](url)`; with nothing selected it stays plain text. Plain text —
  already-Markdown text included — pastes exactly as before, and every paste is
  one undo step saved by the normal autosave/`⌘S` path.

- **Focus mode (#112).** One command (`⌘⇧F` / `Ctrl+Shift+F`, the button beside
  the sidebar toggle, or the palette's **Toggle focus mode**) hides everything
  but the note: the notes sidebar, the note title bar with its history buttons,
  the Write/Read/Graph/Board/Kanban switcher and the links rail. In Write the
  paragraphs that do not hold the caret are dimmed to a fainter ink while the
  caret's keeps full contrast, and the caret's line stays centred in the editor
  as you type or move (stopping where the note's first and last lines do).
  Leaving Focus — the same chord, the faint exit chip at the top right, or the
  palette — brings the chrome back exactly as it was, sidebar included; `⌘\`
  keeps its own meaning. Focus is session-only, never applies to Graph, Board or
  Kanban, and its chrome change lands at once under Reduce motion.

## [0.8.3] - 2026-11-14

### Changed

- **Settings page reads as a page, not a dialog.** The Settings page now uses
  the app's card and header language: a proper page header with a quiet icon
  close, a raised segmented tab lane, and a surface card for each group
  (Vaults, Editor, Appearance, Graph, Sync, Kanban) instead of a flat,
  dialog-like layout.

### Fixed

- **Board, reloaded-looking bump when the file is rewritten.** A save of the
  open board was already recognised by its bytes and skipped. A writer that
  rewrote the same drawing with different bytes (a sync client, Excalidraw
  saving it as it was, anything that reformats the JSON) was not: the board was
  re-read, its scene rebuilt, its undo history dropped, its selection cleared
  and its camera rebased, so the whiteboard looked for a moment like it had
  just been loaded again. The watcher now compares the board the file holds
  with the one in memory and, when they are the same, takes the new bytes as
  the ones Muninn last read and leaves the drawing, the history, the selection
  and the view alone.

- **Sync, a Drive/GitHub/Tailscale connection was forgotten after a restart or
  a vault switch.** The Settings › Sync tab and the tray's status row were
  built from a fresh form (GitHub selected, "Not connected") and never read the
  vault's saved binding, so a working connection looked unset until Connect was
  picked again. The form now rehydrates from the current vault's persisted
  binding on startup and on every vault change.

## [0.8.2] - 2026-11-13

### Added

- **arm64 Linux builds.** CI now builds and tests natively on `ubuntu-24.04-arm`
  (aarch64), and the release matrix publishes a `linux/aarch64` archive and a
  `.deb` for Raspberry Pi 4/5 and other 64-bit ARM Linux devices.

## [0.8.1] - 2026-11-13

### Added

- **Board colours.** The Board toolbar's colour button opens a small palette:
  stroke colours in Excalidraw's primaries (black, grey, red, orange, yellow,
  green, blue, purple) and fills in Excalidraw's pastel shades, plus
  transparent. The picked colours ink every new shape, line, arrow, freehand
  stroke and text, and picking one with a selection recolours the selected
  elements as one undo step. Existing boards keep the colours already in the
  file.

### Changed

- **Kanban accessibility leftovers (#72).** A time picker opened from a card
  menu is now a real modal: Tab and the pointer stay inside it, its hour and
  minute fields still take typing, and Escape returns the keyboard to the
  card. Card markdown links show a tooltip naming where they go, and a link
  with no text of its own is named from its target instead of reaching AT as
  an unnamed link. Checklist rows are a named list of positioned checkboxes
  (`1 of 3`), so a reader announces the task structure rather than loose text.

- **Reduced motion on Board and Kanban (#72).** Board camera zooms, pans and
  fits use the graph camera's short spring, and a reduced-motion choice (or
  `MUNINN_REDUCED_MOTION`) lands them in one frame: no glide is started, and a
  glide in flight lands at once when the setting turns on, so the window stops
  waking for it. A Kanban card or lane drop and Board Find's match outline
  already landed in the frame; tests now pin that under both motion modes.

- **Board accessibility (#72).** The Board toolbar is a named `toolbar` whose
  hand, select and drawing-tool buttons are named, focusable toggle buttons
  with help naming their keys, a focus ring and a 30 pt target; Tab reaches
  them, Space picks a tool and the press still returns the keyboard to the
  canvas. The canvas is a named `canvas` reporting its element count, tool and
  selection, and Help gains a Board group matching the README's keys.

- **Settings is a full page.** `⌘,` / `Ctrl+,`, the sidebar gear and **Open
  Settings** in the command palette now replace the main column with a
  Settings page instead of opening a 540 pt dialog on a scrim. The sidebar
  stays, the six tabs and their controls are unchanged, and the body scrolls
  in the space left after it, so the Kanban tab shows every row without a
  dialog-height cap. The tab bar wraps in a narrow window, Close and Escape
  still return typing focus to the field that opened Settings, and the same
  chord toggles it.

### Fixed

- **Committed dark ink on a dark board (#88).** A board whose
  `viewBackgroundColor` is dark still stored `#1e1e1e` strokes and fills from
  before the contrast audit, and painted them at 1.12:1 — invisible. The
  canvas now paints a stored stroke, fill or text ink that falls below its WCAG
  floor (3:1 for shapes, 4.5:1 for text) with a hue-preserving legible
  substitute, moving lightness only. The substitution is display-only: the
  element and the `.excalidraw` file keep the exact colour they were saved
  with, every edit and save writes it back, and a colour that already clears
  its floor (a palette pick, or Excalidraw's ink on its own white paper) is
  painted unchanged.
- **Text and icon contrast (#72).** The palette's secondary inks now clear
  WCAG 2.1 AA wherever they paint: `text_faint` was 3.78:1 on a light card and
  3.93:1 on a dark one and is now at least 4.5:1 on the page and both raised
  layers, while muted text and icons keep their own 4.5:1 / 3:1 floors. The
  repair moves lightness only, so hue and the light/dark split survive, and it
  also covers an Omarchy palette. Kanban's "Over limit" warning (2.35:1) and
  the done lane's "Complete" (4.18:1) now clear 4.5:1 on the lane in both
  themes. A new Board element drawn on a dark `viewBackgroundColor` is written
  in Excalidraw's dark-theme ink instead of `#1e1e1e` (1.12:1 on `#121212`),
  and the empty-board placeholder is inked for the paper it sits on (3.95:1 on
  white); colours already in the file are drawn and saved unchanged.
- **Long unbroken card text on the Kanban board.** A card whose visible text
  is one run of letters, digits, `=`, `.`, `/` or `_` (an env var or a URL)
  now stays inside the card in Board, List and Table views instead of
  painting over the next lane. Board and List wrap it, URLs stay one
  clickable link to the exact address, a single long `#tag` chip shrinks and
  wraps, and the stored card text and the editor keep the original bytes.
- The sidebar's broken-link chip no longer counts an existing board or
  attachment embed (`![[Plan.excalidraw]]`, `![[pic.png]]`) as a broken link.
  A target that resolves to a file on disk is now skipped by the link checker;
  a genuinely missing note or file is still reported.
- **Recovery banner.** When a crash leaves both Kanban and Write recovery
  copies of one note, each row keeps its `— Kanban edits` / `— Write edits`
  suffix visible even when the note's path is long: the path gives up the
  width and truncates first, while its full text stays available as the row's
  hover help.

## [0.8.0] - 2026-11-13

### Added

- **Kanban mode.** A fifth mode (`⌘5` / `Ctrl+5`, a Kanban mode
  button, **Toggle Kanban** in the command palette) shows a kanban note as a
  board: lanes in file order with their card counts, `n/N` and an over-limit
  flag against a lane limit, Complete on a done lane, and each card's done
  mark and markdown. It shows the selected note when that is a kanban note,
  else the last kanban shown (restored after a restart), else an empty state.
  A note whose settings footer can't be read offers **Open as markdown**.
  Viewing never writes the file.
- **Finding, opening and making kanbans.** A **Kanbans** section in the
  sidebar lists every kanban note and opens it in Kanban mode, and kanban
  notes carry a checklist glyph in the notes list. The command palette has
  each kanban by name, **New Kanban** (writes `Untitled Kanban.md`, then
  `Untitled Kanban 2.md`…, in the selected note's folder, never over an
  existing file) and, on an empty note, **Convert empty note to Kanban**. A
  kanban note picked from the sidebar search (`⌘K` / `Ctrl+K`) opens in
  Kanban mode from any mode. A kanban note opened any other way (the notes
  list, a link, a backlink) opens as a note with an **Open as kanban**
  button, and the Kanban page's **Open as markdown** returns to Write on that
  note. On the Kanban page, picking another kanban note keeps the page.
- **Editing cards.** On the Kanban page, **+ Add card** at a lane's foot, and
  each card's menu (its `⋯`, or a right-click): Edit, Insert card before,
  Insert card after, Duplicate, Split card and Delete. A double click edits
  a card in place (`Enter` commits, `Shift+Enter` breaks the line, `Esc`
  cancels), and its checkbox toggles the done mark. In a done lane new,
  duplicated and split cards are done, and the lane menu's **Mark all cards
  done** marks the rest. Undo and redo (`⌘Z`, `⇧⌘Z` / `Ctrl+Y`) restore the
  exact text. Nothing is written until `⌘S`, and each action changes only
  its own lines of the file. Unsaved edits stay when you leave the page;
  picking another kanban, switching vaults or quitting saves them first, and
  a file that changed on disk is not written over. Text the file format
  can't hold stays in the open editor, and the page says why.
- **Card dates and times.** A card reads `@{…}` and the link form `@[[…]]` as
  a date, and `@@{…}` as a time, outside fences and inline code. A card's menu
  has **Add/Change date…** (a month grid with Today, Clear, Cancel and Add) and
  **Add/Change time…** (hour and minute fields); accepting writes the card's
  one token of that kind, replacing an existing one in place, as one undo step
  that changes only the card's line. Typing `@` or `@@` at a word
  boundary in the card editor opens the same picker at the caret, and Escape
  leaves the typed trigger. The card's foot shows the formatted date and time,
  optionally relative (`today`, `in 3 days`, counted from the local calendar
  day) and linked to the daily note. Board footer keys `date-trigger`,
  `time-trigger`, `date-format`, `time-format`, `date-display-format`,
  `show-relative-date`, `hide-date-in-title` and `link-date-to-daily-note`,
  with app-wide `kanban_defaults` in `settings.json`; the footer wins, then the
  app default, then the built-in. Sorting by date uses the parsed day and time,
  and cards with no date sort last. Display settings never rewrite the board.
- **Card tags.** A card's `#tag` tokens are read outside fences and inline
  code, with frontmatter `tags:`/`tag:` (scalar or list) and ordinary note
  bodies in the same vault-wide, case-insensitive tag index. The footer's
  `hide-tags-in-title` keeps tags out of the card's main text and
  `show-tags-at-bottom` draws chips at the card's foot; a chip click sets the
  board's tag filter. In the card editor, `#` at a word boundary offers the
  vault's tags and inserts one at the caret, while Escape leaves the typed
  `#`. `tag-colors` is kept as written for a later editor. Display settings
  never rewrite the board. App-wide defaults live under `kanban_defaults` in
  `settings.json`.
- **Card metadata from linked notes.** A card's first wikilink selects a note,
  and the board's `linked-page-metadata` keys draw that note's frontmatter and
  inline fields (`[key:: value]` or `key:: value`) at the card's foot, after
  dates and tags. `containsMarkdown` renders a value through the reader: its
  links work, a note embed becomes a link and an attachment embed keeps the
  reader's filename placeholder; `show-missing-metadata` draws `key: —` for an absent
  key or note. Keys match case-insensitively and the first occurrence wins.
  App-wide defaults live under `kanban_defaults`; the footer wins, then the
  app default, then the built-in. A missing note or key draws nothing by
  default, and display never writes the board or the linked note.
- **Archiving cards.** A card's menu has **Archive**, and `Cmd`/`Ctrl`-clicking
  its checkbox archives it (a plain click still toggles the done mark). The
  card's lines move whole into the note's archive, after a `***` line and
  `## Archive`, which the first archive creates with the English word; a file
  that already has an archive keeps its own word (German `Archiv`, Japanese
  `アーカイブ` and the other marker words). The header's **Archive** page lists
  the archived cards from the same note, with the count, **Restore** (to the
  first lane, or **Restore to…** for a lane picked by name) and **Delete**.
  `archive-with-date`, `archive-date-format`, `archive-date-position`,
  `archive-date-separator` and `max-archive-cards` (absent or `0` is no limit;
  the oldest archive cards go, never a lane card) read from the board footer,
  then `kanban_defaults` in `settings.json`, then the built-in value. The
  archive date is ordinary card text written with the date tokens, not a
  `@{…}`. Every action is one undo step saved by `⌘S` (or autosave), and
  viewing the archive writes nothing.
- **Finding and filtering the board.** On the Kanban page `⌘F` / `Ctrl+F`
  opens the board's own Find bar: it searches the parsed cards
  case-insensitively, outlines the current match's card, steps with `Enter` /
  `↓` and `Shift+Enter` / `↑`, and `Esc` closes it and restores the previous
  selection. The header's **Filter** panel hides cards by text, tag, date
  (`today`, `overdue`, or a `YYYY-MM-DD` range) and open/done state; conditions
  compose with AND, the header shows what is active with a Clear control, and
  a tag chip's click sets the tag filter. Finding and filtering never change
  the board, its file or its undo history, and filters are not saved.
- **Card checklists.** Nested task-list items inside a card are drawn as an
  interactive checklist at the card's foot with a `done/total` count. Clicking
  one toggles exactly that character through the card edit path: the card's
  own checkbox and every other line stay as they are, and one undo puts it
  back. Fenced lines and the card's first line are not checklist items.
- **Board settings and app-wide defaults.** **Settings › Kanban** edits the
  app-wide `kanban_defaults` in `settings.json` (and the top-level
  `kanban_autosave`), and the Kanban page's **Board settings** panel edits the
  shown board's footer. Both are generated from one schema, so every key has
  one label, help text, type and built-in value. Each control says whether it
  is a **Board override**, an **App default** or the built-in **Default** — a
  value that is present but the wrong JSON type is named **Board value
  ignored** / **App value ignored** instead — and can reset one key: **Reset
  board** removes the footer key, **Reset app default** removes it from
  `settings.json`. A board change writes only that key through the normal
  edit/undo/save path; a typed text value is one undo step, and an app text
  default is written once typing rests, not once per character. Opening,
  closing or switching a board writes nothing and unknown footer keys stay byte
  for byte; the panel closes when another board is shown, the archive opens or
  the Settings modal opens, so one board's text can never be typed into
  another. A `linked-page-metadata`
  edit changes only the row's own entry, keeping extra fields, a wrong-typed
  flag and malformed entries. Alongside slices 9–13's keys, a board can set
  `lane-width` (272, drawn between 120 and 720), `new-line-trigger` (`enter` or
  `shift+enter` in the card editor), `new-card-insertion-method` (`prepend` or
  `append` for **+ Add card**), `show-checkboxes`, the header's
  `show-filter-button`, `show-archive-button` and `show-open-markdown-button`,
  and `new-note-folder` / `new-note-template` for **New note from card**.
  Lane width, the new-line trigger and hidden header buttons take effect at
  once, and a card's menu still offers **Mark done** / **Mark open** when its
  checkbox is hidden.

- **List and table views.** A board whose frontmatter says
  `kanban-plugin: list` opens as one scrollable list of lane sections, and
  `kanban-plugin: table` opens as a table with Lane, Card, Date, Tags and
  checklist-progress columns, grouped by lane in file order. `basic` and
  unknown values open as the board, and every value stays byte for byte in the
  file. The header's **Board / List / Table** switcher shows any of the three;
  its choice is ephemeral: it is not saved and never rewrites the frontmatter.
  List and table rows keep the board's card actions (checkbox toggles done,
  `Cmd`/`Ctrl`-click archives, card menu, links, tag chips; the table's Tags
  column draws the same chips), a collapsed lane hides its cards, and an empty
  lane or board says so. Finding marks every matching card in all three views.
  The table flattens a multi-line card to one safe line, renders dates in
  their column, and scrolls sideways when the window is narrow. A card or lane
  menu item that opens an editor or picker (Edit, Insert card before / after,
  Add a date or time, Add card, Insert/Rename lane, Card limit) switches to the
  board first, where that field is drawn. Switching or reading a view, and
  filtering in it, never writes the board.
- **Keyboard and accessibility on the Kanban page.** Every header, lane,
  card, menu, picker and conflict-bar control is a Tab stop with a role,
  name, help text and focus ring; a focused button activates on Space or
  Enter. A lane's cards are a list whose Up/Down keys move the selection and
  focus together, and Space/Enter toggles the focused/selected card; a card
  row is a nested group, so Tab reaches its checkbox and arrows rove its
  checkbox, menu and checklist rows. Menus (and Delete lane's confirmation
  and Move to list…) take the keyboard when they open, close on Escape, an
  action or a press outside them, and give focus back to the control that
  opened them in the Board, List and Table views. The date picker is a real
  modal overlay whose first control is a button: Enter alone never writes a
  date, a day click or Add date does; its day grid is reachable by Tab and by
  arrows. The conflict bar is an alert dialog: Escape puts it away and gives
  the keyboard to Resolve conflict. Icon and picker targets are at least
  24 × 24 points.
- **Lanes, moving and sorting.** **+ Add lane** after the last lane, and each
  lane's menu: Insert lane before / after, Rename lane, Card limit… (written
  as `## Title (N)`; blank clears it), Mark as done lane / not done lane,
  Sort by text, date or tags, and Delete lane (a lane with cards asks first;
  note text in the lane that the board doesn't show stays in the file, or the
  confirmation says how much goes).
  A card's menu moves it up, down, to the top or bottom of its lane, to the
  previous or next lane, or to a lane picked by name; a click selects a card
  and `Alt+↑/↓`, `Alt+Shift+↑/↓` and `Alt+←/→` move it. A card moved into a
  done lane becomes done. A lane's `‹` collapses it to a narrow strip with
  its title and count, kept in the note's settings. All of it is undoable and
  saved by `⌘S`.
- **Dragging cards and lanes.** On the Kanban page a card drags within its
  lane or into another, with a bar showing exactly where it will land; a
  collapsed lane takes it at its end and a done lane marks it done. A lane
  drags by its header (a collapsed lane by its strip) and its collapse state
  moves with it. `Esc` cancels a drag and a drop in place changes nothing;
  a key that changes the board mid-drag (an undo, a keyboard move) ends it.
  Each drop is one undo step, saved by `⌘S`. Without a mouse, a lane's menu
  has **Move lane left / right**, and `Alt+Shift+←/→` moves the selected
  card's lane.
- **Kanban autosave, sync and recovery.** Kanban edits now save on their own
  once they rest, with Board's delay (`"kanban_autosave": false` in
  `settings.json` keeps saving to `⌘S`). The page follows its file: a change
  made by another app (an atomic save included) is reloaded when there are
  no unsaved edits, keeping the selected card; with unsaved edits the header
  shows **Keep mine**, **Save copy** (a new `Name (conflict …).md` beside it)
  and **Load theirs**, or **Discard** when the file was removed; a rename is
  followed. Unsaved edits are kept in a recovery copy and offered on the next
  launch after a crash. Quitting saves them, else keeps that copy, and only
  refuses (with Save copy offered) when neither works. **Open as markdown**
  saves first, and text typed in Write that could not be saved comes back to
  the Kanban page as unsaved edits. Board and Kanban share one disk rule.
- **Links and rename.** Clicking a `[[link]]` in a card opens that note.
  Typing `[[` in the card editor offers notes. **Copy link to card** writes
  a block id (`^card-N`) once, when the card has none, and copies
  `[[Note#^id]]`; a later copy keeps that id. **New note from card** creates
  a note from the card text, in the folder New note uses and with the note
  template, then replaces the card with a link to it. Opening `[[Note#^id]]`
  jumps to that block, in a kanban card or in an ordinary note. Renaming a
  linked note, or a folder a card links into, updates a clean kanban and
  reloads it; a kanban with unsaved edits is not rewritten, and the page
  names it. Renaming the kanban itself
  updates the path remembered in settings.

### Fixed

- A card moved into an empty lane whose heading is followed by plain text now
  goes after that text instead of above it.
- Kanban saves now compare the note's text, not only its modified time and
  length: another app's same-size change, even with the old timestamp kept, is
  flagged instead of written over. **Save copy** keeps the copy selected and on
  the page through a later vault reload, a successful save clears the recovery
  copy even when the kanban is not the selected note, and a restored copy over
  a removed file is no longer mistaken for a rename onto an unrelated empty
  note. A lane limit the model refuses no longer stops the recovery copy of
  edits already made, and a vault refresh no longer replaces the board under a
  held drag.
- **Kanban menus name what they act on.** A card or lane menu, its **Move to
  list…** picker, and **Delete lane**'s confirmation close when a keyboard
  move, an undo or redo, or another kanban's re-read replaces or shifts the
  board. A still-open menu can no longer delete the neighbouring card or lane
  at that place. The selected card is followed by its content instead (or
  cleared when it is gone), and a menu is not carried from one kanban to the
  next.
- A crash while Write still has unsaved text for a kanban note no longer
  loses the Kanban page's card edit. The page keeps its own recovery file, so
  Write's recovery autosave (including while a conflict refuses the save)
  cannot replace it, and the next launch offers both the card edit and
  Write's text. Restoring Write's copy, even when that text is still a
  kanban, does not replace the card-edit file; **Restore all** brings the
  card edit back first, and the two rows are labelled Kanban edits and
  Write edits.
- **Esc on the Kanban page cancels a field that lost its focus.** After
  clicking away from an open card editor or lane field, `Esc` now closes the
  field and stays on the page (as the docs say) instead of leaving the page
  and committing the text by doing so; `⌘Z` / `Ctrl+Z` there undoes the
  field's typing rather than committing it first.
- **List and table menus act where their field is drawn.** Edit, Insert card
  before / after, Add a date or time, Add card, and a lane's Insert, Rename
  and Card limit from the List or Table view now switch to the Board before
  opening the editor or picker, so the field is visible and the keyboard is
  not left in a hidden editor. The switch commits an open editor and writes
  nothing. The table's Tags column draws real tag chips (a click sets the tag
  filter), Find outlines every matching card in both views, two empty lanes
  no longer share an element key, and each lane's rows are rebuilt only when
  what they draw changes instead of every frame.

### Known limitations

- The date picker's day grid is a `grid`: Tab reaches it, arrows move among
  days without writing, and a day click or Add date is the write. A
  menu-opened time picker keeps its hour/minute fields, so it stays an inline
  group that Tab can leave; Escape returns to the card.
- A Kanban menu floats under its lane header (clamped to stay inside a short
  window) and is a modal overlay: it closes on Escape, an action or a press
  outside it.
- The table has a fixed 1080 pt width and scrolls sideways in narrow windows.
- Metadata note embeds render as links; attachment embeds keep the reader's
  filename placeholder.
- `settings.json` is re-serialized (object order may change); kanban footer
  bytes are untouched.
- The list, table, archive and settings panels have headless coverage but no
  X11 screenshot step yet; slice 16's release smoke is the full harness.
- Checklist rows render as plain text, and a non-task sub-bullet under an item
  can render at the card's top level.
- A Cmd/Ctrl-click whose modifier is released in the same frame can toggle
  instead of archive (one-frame window; the menu path has no window).

## [0.7.1] - 2026-11-11

### Fixed

- **Duplicate tray icons / a second Muninn running (#42).** Opening Muninn
  while it is already running (for example from the app launcher while it
  sits in the tray with Close to tray on) now raises the existing window
  instead of starting a second app with a second "M" tray icon. A launch with
  `--vault PATH` hands that vault to the running app, which switches to it.
  The first windowed launch takes a lock
  (`$XDG_RUNTIME_DIR/muninn/instance.lock`, released when the app exits or is
  killed); a later launch passes on its activation token and `--vault` and
  exits 0, or says why and exits 1 when the running app does not answer.
  The channel is a Unix socket on Linux and macOS, and a loopback port with a
  random secret on Windows. Headless runs (`--snap`, `--tree`, `--check`,
  `--list-links`) never take the lock. `--new-instance` starts a separate
  app anyway.
- **Note when updating:** quit a running 0.7.0 once after updating. It
  predates the hand-off and cannot accept it, so until it quits a new launch
  runs beside it as before.
- UI smoke steps each get their own `XDG_RUNTIME_DIR` and no session bus, so a
  test launch can never reach a Muninn or tray on the desktop. A new
  `x11_single_instance` step checks for exactly one tray item (a
  StatusNotifierItem on a private bus) across a second launch, the Show tray
  icon switch, a tray-host restart, a vault switch and a kill -9 relaunch.

## [0.7.0] - 2026-11-11

### Added

- **Board tab.** A fourth mode (`⌘4` / `Ctrl+4`) for drawing, on a canvas
  drawn natively by Muninn. Boards are ordinary `.excalidraw` files in the
  vault, read and written in Excalidraw's own format, so Excalidraw can open
  them, and elements Muninn does not draw are kept as they are. In short:
  drawing tools (rectangle, diamond, ellipse, arrow, line, freehand, text)
  with Excalidraw's keys; select, move, delete, undo and redo; text and shape
  labels; autosave with conflict and changed-on-disk protection; crash
  recovery; a Boards section in the sidebar and `![[Name.excalidraw]]` embeds
  in notes; a collapsible sidebar; and New board and rename. The entries below
  give the details.
- Board mode: a fourth mode button, `⌘4` / `Ctrl+4`, and **Toggle
  Board** in the command palette open a Board page that lists the vault's
  `.excalidraw` boards with their element counts.
- Board canvas: picking a board draws its rectangles,
  ellipses, diamonds, lines, arrows, freehand strokes and text on the board's
  own paper colour, fitted to the canvas. Drag or Shift+wheel pans, the wheel
  zooms at the pointer (as in Graph), `+`/`-` zoom, arrows pan, `0`/`F` or a
  double-click refits, and corner buttons zoom and fit. Each board keeps its
  view while Muninn runs, and the last board and its view come back on launch.
  This holds in large vaults too (the chunked startup scan keeps the restored
  board, also when Muninn relaunches in another mode and the board is not
  drawn until Board opens), and a newly picked board is only remembered once a
  frame has drawn it, so a board that cannot be drawn is not reopened on every
  launch. Text sizes are clamped
  (1–2048, and at most 1024 pt on screen at any zoom), so a huge `fontSize`
  cannot crash the app.
  Viewing alone never writes the board file.
  Esc leaves Board for the last note mode, and the last mode (now including
  Board) is restored on launch; older `settings.json` files load unchanged.
- Board drawing tools: a toolbar and Excalidraw's keys (`R`,
  `D`, `O`, `A`, `L`, `P`/`X`, `V`/`Esc` for no tool) draw rectangles,
  diamonds, ellipses, arrows, lines and freehand strokes as new Excalidraw
  elements (fresh ids, seeds, versions and fractional indexes). The heading
  shows Unsaved; `⌘S` / `Ctrl+S` saves the board atomically, and Muninn also
  saves it before opening another board, switching vault, rescanning the
  vault or quitting; if that save fails, the board switch, vault switch or
  rescan is refused and the drawing stays. Every element already in the file
  is kept, and a board that changed on disk, was removed, or belongs to
  another vault is never written without asking.
- Board editing: with no tool picked, click selects an element
  (its outermost group; Shift+click adds or removes), a drag on empty canvas
  draws a marquee, a drag on the selection moves it, arrows nudge it (Shift
  for 5), `Delete`/`Backspace` deletes it, `⌘A` selects all, and `⌘Z` /
  `⌘⇧Z` (`Ctrl+Y`) undo and redo drawing, moves and deletes (last 100 per
  board). `Esc` clears the selection, then drops the tool, then leaves Board.
  Panning moves to the hand tool (`H`), Shift+wheel, a trackpad or the
  arrows with nothing selected. Each edit bumps the touched elements'
  `version`, `versionNonce` and `updated` as Excalidraw does; a deleted
  element stays in the file as an `isDeleted` tombstone. Locked elements and
  the elements Muninn keeps as-is (frames, images) are never picked; resize
  handles are shown but resizing is not supported yet (a press on a
  handle does nothing). A text label bound to a shape moves, deletes, undoes
  and redoes with it, and clicking the label selects the shape, so no label
  is left behind or orphaned in the file. Saving is still
  the explicit `⌘S` with all its guards.
- Board autosave and watcher: an open board's drawing is saved
  once it rests (the autosave delay, at least 1 s, or every 10 s while it keeps
  changing), through the same guarded atomic save as `⌘S`, so a file another
  app changed is never written over (the conflict bar decides). It never saves
  mid-drag or with a text editor open; `"board_autosave": false` in
  `settings.json` leaves saving to `⌘S`. While Board shows, boards changed by
  another app are noticed within about 1.5 s: a clean open board is re-read in
  place, a board with unsaved drawing is flagged and kept, and the list's
  counts follow. The sidebar has a Boards section, a note's
  `![[Name.excalidraw]]` embed shows a board placeholder with an Open board
  button, and Board with nothing picked reads "No board selected".
- Board memory and writes: undo history is bounded by size (32 MiB) as well as
  by count, so editing a 10 MB board no longer grows memory towards gigabytes;
  the board recovery copy and `settings.json` are written once a stream of
  changes (a held arrow key, a pan, typing) rests, not once per change; an
  old-layout recovery record shadowed by a newer copy is removed instead of
  being offered again on every launch.
- Board text: the text tool (`T`/`8` or the toolbar) places a
  text element where you click and opens an editor there; `Enter` breaks
  the line, and `Esc`, a click outside, leaving Board or saving commits.
  Double-clicking a text element edits it in place. New text is written
  with Excalidraw's fields (`text`, `originalText`, `fontSize` 20,
  `fontFamily`, `textAlign`, `verticalAlign`, `lineHeight`, measured
  `width`/`height`, `containerId` null, `autoResize`); committing empty text
  adds nothing, and emptying existing text deletes it as a tombstone. Each
  commit is one undoable edit that bumps `version`, `versionNonce` and
  `updated`. While typing, Board and Graph keys stay in the editor and `⌘Z`
  undoes typing. Double-clicking a shape with a label inside it (or the
  label) edits that label in place; it stays bound (`containerId`,
  `boundElements`) and is re-centred in the shape on commit. A label inside
  a locked shape is locked with it. Adding a label to a shape without one is
  not supported yet. Text typed but not yet committed counts as
  unsaved: the recovery copy is written on a timer, once typing rests for
  about 0.5 s and at least every 2 s while it goes on, so a crash keeps
  everything up to the last copy but can lose the last moments of typing
  (up to about 2 s). Quitting or saving mid-edit commits it.
- Unsaved board drawing is never lost: if the board's file is removed,
  renamed or changed by another app, the board stays open and, once Muninn
  notices (when the boards are re-listed — entering Board, a vault reload or
  rescan — when a save reads the file first, or within about 1.5 s
  while Board shows), is flagged in the heading and offers **Keep mine** (write it back to its own path), **Save
  copy** (a new `Title (conflict …).excalidraw` beside it) and **Load
  theirs** / **Discard**. A dirty board also keeps a crash-recovery copy, like
  a note, that the launch banner can restore onto Board (flagged, and
  never written over a changed file without Keep mine); quitting with a board
  that cannot be saved keeps that copy, or refuses to quit if even the copy
  cannot be written. Recovery copies are kept per vault, so two vaults with
  a same-named board or note never overwrite or clear each other's copy
  (older copies are picked up by their own vault), and a recovery record is
  never restored or written outside its vault (no `..`, absolute paths or
  symlinks out).
- New board: a **New board** button in the Boards panel header, and in the
  empty state when a vault has no boards yet ("No boards in this vault yet"),
  creates an empty `Untitled board.excalidraw` (numbered if taken), opens it
  and lists it.
- Collapsible sidebar: the title-bar toggle or `⌘\` / `Ctrl+\` hides and
  shows the notes sidebar (not while a text field has the keyboard). Entering
  Board collapses it to give the canvas room and leaving Board restores it;
  reopening it on Board lasts for the session. A hidden sidebar never keeps
  the keyboard: hiding it unfocuses search and cancels its inline prompts,
  and `⌘K` or a new-note prompt shows it first.
- Board rename: `F2` on Board (with no text field focused), **Rename** in a
  board row's right-click menu (Boards panel or the sidebar's Boards
  section), or a double-click on the board's title opens an inline name
  field (`F2` uses the title when the board has no row in the Boards panel,
  for example one in a hidden folder). Names in any script work, accents
  and emoji included; `Enter` renames and `Esc` cancels, and `.excalidraw` is added for
  you. A taken or invalid name is refused with the reason and the field
  stays open. The open board is saved first and stays open under its new
  name with its view and recovery copy, the file watcher
  does not report the rename, and notes that embed or link the board
  (`![[Old.excalidraw]]`) are updated to the new name, keeping folder,
  heading and alias.
- `muninn --version` (or `-V`) prints `muninn 0.7.0` and exits without
  opening a window.
- Typing in the sidebar search on Board or Graph no longer triggers the
  canvas's keys (tool letters, zoom, fit, arrows).

### Known limitations

- Board parsing and saving run on the UI thread, so opening or saving a very
  large board can pause the window briefly.
- Long text labels overflow their shape; they are not wrapped to its width.
- An IME composition in progress (for example CJK input) is dropped when the
  text is committed, and CJK line breaking is approximate. The measured text
  width uses Muninn's font, which can differ slightly from Excalidraw's.
- Not yet supported on Board: resize and rotate, arrows that follow the
  shapes they are bound to, copy/paste and duplicate, text styling, adding a
  label to a shape that has none, and deleting or moving a board to another
  folder from inside Muninn (use the file manager).
- After restoring a board from crash recovery, it can be flagged as changed
  on disk by another app even when it was not; choose **Keep mine** to save.
  Until then the board cannot be renamed either, and the rename field says
  only "Save the board first: it could not be saved".
- A crash-recovery copy is written as two files (the content, then a small
  record of where it belongs and when), each atomically but not as a pair.
  A crash between the two writes can leave a first copy without its record,
  which is then not offered on the next launch, or a newer copy with the
  previous copy's time.
- New board checks that its name is free and then writes the file, so a
  file another app creates under that exact name in the same instant is
  replaced. A broken symlink with the next free name (`Untitled board
  2.excalidraw` pointing at nothing) is replaced by the new board; nothing
  outside the vault is written.
- Board rename has the same check-then-rename window: a file another app
  creates under the new name in that instant is replaced.
- Rename updates the notes that embed or link the board from the copy
  Muninn holds, without checking whether another app changed those notes a
  moment before (the same as note rename), and it does not roll back: if
  one note cannot be written, the board is still renamed, the other notes
  are updated, and the error names the note that was not.
- Embeds written with a `../` path (`![[../Ideas/Plan.excalidraw]]`) are
  not followed by Muninn and are not updated by a rename.
- A rename that only changes letter case (`plan` to `Plan`) is tested on
  Linux (ext4); on the case-insensitive disks of macOS and Windows it is
  expected to work but has not been tried by hand.
- Opening Settings › Vaults › Open vault while on Board also opens the notes
  sidebar on Board for the rest of the session, as do `⌘K` and `⌘N` there.
  Opening a note from the list or a new-note prompt switches to Write
  without going through the usual mode switch; nothing is lost, as no
  sidebar field is open at that point.
- Saving a board resets its file permissions to the default (0644), and the
  first save of an Excalidraw file reorders its keys and fills in defaults.
- The sidebar's hidden or shown state on Board is not remembered across
  restarts.

## [0.6.0] - 2026-11-09

### Added

- Marketing landing page in `site/` (static HTML, CSS and JS using
  Muninn's Dark and Light themes), and `Dockerfile.marketing`, a static
  nginx image that serves it on port 80. The site is live at
  https://muninn.ravenwoodsoftware.dev, deployed with GoForge. Its
  download buttons link to the latest GitHub Release (Linux x86_64
  `.deb` and tarball, macOS Apple Silicon only, Windows x86_64 zip).

- Privacy policy in `PRIVACY.md` (optional sync, credentials, and website analytics).

- Tray slice two, on Settings › Appearance, each off by default and saved in
  `settings.json` (older files load as off):
  - **Close to tray** (`close_to_tray`): closing the window hides it while a
    tray icon is up; Show Muninn or a click on the icon brings it back, and
    Quit Muninn saves and quits. With the tray off, failed or unsupported,
    closing quits and saves as before. Muninn cannot tell whether a tray host
    shows the icon (stock GNOME has none), so this stays opt-in.
  - **Start Muninn at login** (`auto_start`): an XDG autostart entry on Linux,
    a `HKCU\…\Run` value on Windows (through `reg.exe`). Re-pointed at the
    running executable on startup while on. Disabled on macOS.
  - **Show Muninn with Ctrl+Alt+M** (`show_shortcut`, ⌃⌥M on macOS): a
    system-wide shortcut through Rune's global shortcuts (X11, the Wayland
    portal, Windows, macOS) that shows and focuses the window. A refused
    chord shows why under the switch and is not retried until it changes.
  - The tray menu gains **Sync now**, the Sync tab's Sync Now. It is greyed
    while no provider is connected for this vault, sync is disabled, or a
    sync or sign-in is running. The menu stays flat: Rune's tray has no
    submenus or checkmarks yet.
- Optional tray icon: Settings › Appearance › **Show tray icon**, off by
  default and saved as `tray_icon` in `settings.json` (older files load as
  off). On Linux (StatusNotifierItem) and Windows the icon offers Show Muninn,
  New note, the current sync status as a disabled row, and Quit Muninn, which
  saves the open note first. Clicking the icon shows and focuses the window.
  If the icon cannot be added, the reason shows under the switch and it is not
  retried until the switch changes. Not available on macOS yet:
  the switch is shown disabled. Headless runs (`--snap`) never add an icon.
- Manual vault sync for GitHub and Google Drive from Settings. Sync Now,
  Cancel, status, last success, and Disconnect are explicit. There is no
  background sync. Drive stores an app-managed commit history in Muninn's
  private Drive app data; it is not an editable Markdown mirror. GitHub publishes Git objects
  and updates the selected branch with `force` false. Tokens stay in the OS
  credential store. Disconnect does not delete notes.
- Tailscale as a third sync provider. One device hosts an immutable commit
  store on `127.0.0.1`, published to the tailnet with `tailscale serve`; other
  devices join by MagicDNS name. A shared key in the OS credential store is
  required, and an optional `Tailscale-User-Login` allow-list can narrow it. The
  host only accepts fast-forward commits, so conflicts go through the same
  planner as the other providers.
- Connect signs in for real: GitHub device flow, and Google OAuth with PKCE
  and a `127.0.0.1` loopback redirect, both in the system browser. Tokens go
  straight to the OS credential store and are refreshed before they expire
  and once after a 401.
- Tailscale host: the shared key is masked in Settings, with Copy key (secret
  clipboard, cleared after 60 seconds), Show key and Rotate key. The join
  field is masked.
- Bundled public client ids: the official Muninn Sync GitHub App (device
  flow, Contents read/write) and the official Google Desktop OAuth client
  (PKCE, `drive.appdata` only). Builds can replace them with
  `MUNINN_GITHUB_CLIENT_ID` / `MUNINN_GOOGLE_CLIENT_ID`; the Settings client id
  fields are optional overrides, and an empty id fails closed. No private
  key ships; the Google Desktop client secret comes from the build (see
  Fixed). The official Google app is published, with
  the privacy policy in `PRIVACY.md`.
- **Reduce motion** setting on the Settings › Graph tab: System (default; follows
  the OS reduce-motion preference), On or Off, stored as `reduce_motion` in
  `settings.json`. Older files without the key load as System. `MUNINN_REDUCED_MOTION`
  still forces reduced motion on over any choice. When reduced motion is on, the graph
  layout freezes, camera glides snap, graph highlights land at once and Rune's hover,
  selection and indicator transitions don't travel. The OS preference now also freezes
  the graph layout under System; before, it only affected Rune's transitions. One
  resolved value, `State::reduced_motion()`, feeds all of these.
  When the resolved value turns off mid-session (Settings toggle, or the OS
  preference clearing under System), the graph layout reheats once, so vaults over
  200 notes resume settling instead of staying on their seed positions.

### Changed

- `PRIVACY.md` now says the marketing site uses first-party Umami
  (hosted at https://umami-app.ravenwoodsoftware.dev) to count visits. That
  is separate from the desktop app, which still does not send notes or
  usage data to us.
- Google Drive sync keeps its store in the app's hidden `appDataFolder` with
  the `drive.appdata` scope, named by a store name, instead of a pasted folder
  id that `drive.file` could not reach.
- Each vault binding has its own sync state directory
  (`sync/bindings/<binding id>`, 0700 on Unix).
- GitHub reads one recursive tree per sync and caches blobs by sha.
- Settings is split into tabs — Vaults, Editor, Appearance, Graph and Sync — so the
  modal shows one group at a time. The selected tab is session-only (not written to
  `settings.json`) and resets to Vaults whenever Settings opens; switching away from
  Vaults drops focus from the path field. The Sync tab holds the sync
  provider, fields, status and buttons. The tab bar slides its indicator like the theme picker. The dialog is 540 pt wide and
  the theme picker sizes its segments to their labels, so "Omarchy" and "System" no
  longer truncate. `scripts/settings-tab-snapshots.sh` renders one screenshot per tab
  against a throwaway vault and isolated home (it builds with `--locked` before
  isolating HOME and removes its temp dir on exit).

### Fixed

- Google Drive Connect finishes. Google refuses a Desktop client's token
  request without its client secret, even with PKCE, so sign-in stopped with
  "Authentication needed: [redacted]" and stored nothing. Official builds now
  compile in the Desktop client secret from `MUNINN_GOOGLE_CLIENT_SECRET`
  (never committed) and send it with the code exchange and refresh. A build
  without it, or a custom Google client id in Settings, fails closed before
  the browser opens and sends nothing. The browser tab says "signed in" only
  after the token is in the OS credential store, and shows a failure page
  otherwise. Provider reasons such as "client_secret is missing." are no
  longer hidden, while token and secret values stay redacted. Sync Now keeps
  a failed sign-in's reason in the status instead of a generic hint.

- GitHub and Drive could lose another device's change when both synced at
  once: a rejected GitHub ref update was re-parented onto the new tip with the
  old tree, and Drive re-listed heads at publish time without planning against
  them. Publish now names exactly the state the plan read and the run replans.
- Drive heads that edit the same path no longer yield an empty snapshot.
- Token expiry was stored as a duration; it is now an absolute time.
- A note edited on two devices between syncs stopped sync for that vault on
  every provider, with no way to resolve it in the app. Every such conflict now
  resolves "keep both": this device's text keeps the path, the remote's is
  written as `<stem> (remote)<ext>`, the status names the copies, and other
  changes in the same run still apply. The planner also no longer reads an
  edited path as a rename source, which could drop an edit when a copy held
  the old bytes.
- Renaming a note on one device to a name another device had just used for a
  new note overwrote one of the two notes on the next sync, reported as a
  success. The rename is now declined in that case and both notes are kept,
  the other device's as `<stem> (remote)<ext>`.
- The same note renamed to two different names on two devices, where one of
  those names already held a different note, made every Sync Now fail with
  "differs but was not in the conflict list" until that note was moved. Both
  renames are now declined in that case and every note is kept.
- Drive heads that edited the same path wedged the store with a conflict no
  screen could resolve. They now merge "keep both" with a
  `(conflict <id>)` copy and one merge commit, which also unsticks stores left
  that way. The "no new commits" check moved from before the blob uploads to
  just before the manifest.
- A request to the sign-in loopback with the wrong `state` ended the Google
  sign-in; it now gets 400 and the listener keeps waiting.
- Connect replaced and saved the vault's binding before sign-in, so a failed
  or cancelled sign-in lost a working connection. The swap now happens after
  the new credential is stored, and the old credential is deleted (Tailscale
  too).

## [0.5.2] - 2026-11-09

### Changed

- Removed the write-only `State::vault_prompt` flag (`begin_vault_prompt` /
  `cancel_vault_prompt` now just mark focus on the Vaults path field).

- Overlaid UI state machine is one module now: `overlay.rs` (command palette, Settings modal, Help, and the `Layer` Escape stack) and `mode.rs` (Mode/Scope enums and their transitions) moved out of `state.rs`; lib re-exports keep old import paths stable. `keys.rs`'s thirteen-field `typing` short-circuit is now one call, `State::is_typing()`. (Escape order pinned by `state_layers.rs`; a typing-ownership test added.)
- Dismissal layers are now an explicit enum: `Layer`, `State::topmost_layer`
  and `State::dismiss_layer` name the Escape stack (command palette, Settings
  modal, Help, completion, find, broken-links dashboard, three
  rename/move confirmations, the context menu, the four inline sidebar
  prompts, delete-confirm and the move picker) so one Escape press peels
  exactly one layer. Behaviour is unchanged; the order is pinned by
  `crates/muninn-ui/tests/state_layers.rs`. The full machine inventory now
  lives in `docs/state-machines.md`.

## [0.5.1] - 2026-11-08

### Added

- Default note template: Settings now has a wrapped multi-line **Default note
  template** field. Non-empty text is inserted verbatim at the top of every new
  note (a missing trailing newline is added), which makes YAML frontmatter easy
  to start with. An empty template keeps the original `# Title` body. The value
  is stored as `note_template` in `settings.json`, clamped to 4096 characters.

### Changed

- The sidebar vault chip row is gone; the sidebar is now just the top bar, search,
  New note and the note list. Vault management lives entirely in the Settings modal
  (`Cmd/Ctrl+,` or the gear): the **Vaults** section gained the typed-path field with
  **Open vault**, **New vault** and **Cancel** buttons, which close Settings on a
  successful switch, and the recent-vault list. The separate chip menu (RECENT section,
  recent rows and Cancel) and its `vault_menu` state were removed.

## [0.5.0] - 2026-11-08

### Added

- Settings modal (v0.5): `Cmd/Ctrl+,` or the new sidebar gear opens an in-window
  dialog with a segmented theme control (Omarchy / System / Dark / Light), an
  autosave-delay stepper clamped to 0.05–10 s, and the recent-vault list. Changes
  write through `settings.json` immediately; `Esc` closes the modal and returns
  typing focus to the editor or search field that opened it. While Omarchy is
  followed the dialog says so instead of offering a fixed theme, matching the
  hidden sidebar theme toggle. The shortcut is listed in the README and the Help
  overlay.
- Animated graph focus (v0.5): selecting a node glides the camera to it on a
  short spring instead of snapping, and neighbour dimming eases in on the same
  frame. **Enter** on the already-open focused note glides it back to the
  centre. Switching Global/Local eases the camera into the new fit and fades
  the nodes that enter or leave. Arrow focus and **Find node** keep the same
  glide when they bring an off-screen note into view.
  `MUNINN_REDUCED_MOTION=1` keeps the camera instant and starts no glide, so it
  never wakes the window for one.
- Command palette (`⌘⇧P` / `Ctrl+Shift+P`): one input searches notes
  (title-first, using the same ranking as the sidebar search) and actions
  together. Actions: Open local graph, Switch vault, Open settings, New note,
  Toggle Write / Read and Toggle Graph. With an empty input it lists the
  actions and recently opened notes only. Up/Down wrap the highlight, Enter
  opens or runs the highlighted row, and Esc closes the palette and restores
  the focus that had it.
- The first-run welcome banner previews the link graph with a
  `[[a note]] → graph` pill: clicking it opens the graph for the new vault
  without leaving the banner.

### Changed

- The save-status indicator now makes a clean save and a failure visually
  distinct: a green dot with muted "Saved" stays calm, while a failed save
  or a pending conflict shows a danger/warning dot and matching words, and a
  failed save surfaces Retry beside the message.

## [0.4.1] - 2026-11-08

### Fixed

- The vault-open prompt text no longer overflows the sidebar card: the
  "Paste a folder path…" hint and vault errors (including a long path in the
  OS reason) now wrap inside the card, and the Open / New vault / Cancel
  buttons wrap instead of running past the card edge in a narrow window.

## [0.4.0] - 2026-11-08

### Added

- Omarchy theming: the window follows the shared Omarchy system theme
  (`$XDG_STATE_HOME/omarchy/current/theme/colors.toml`, i.e.
  `~/.local/state/omarchy/current/theme/colors.toml`) by default, deriving
  the full `rune-kit` palette from its background/foreground/accent, layer,
  selection and status colours while fonts and radii stay with the OpenCode
  theme. A theme switch is picked up live (no restart). Off Omarchy the
  palette file is absent and Muninn falls back to the system appearance, so
  non-Omarchy systems see no change. While following Omarchy the sidebar
  theme toggle is hidden: Omarchy is the system theme, not a switcher stop.
  For diverged sessions it cycles System → Dark → Light, and
  `--theme omarchy|system|dark|light` overrides the choice for one session.
  `MUNINN_OMARCHY_COLORS` points at an alternate palette file (or `""` to
  disable).
- Linux `.deb` package (`muninn_0.4.0-1_amd64.deb`, installable with
  `sudo apt install ./muninn_*.deb`) and signed releases: every tarball,
  zip and `.deb` now carries a SLSA build-provenance attestation
  (`gh attestation verify`), and `checksums.txt` is signed with cosign
  (Sigstore keyless, `checksums.txt.sigstore.json`).

### Changed

- Keyboard shortcuts help lays its sections out in a grid: two columns on a normal
  desktop, four when the window is wide enough for a card per section, and one
  column when a second card would be too narrow. Keys render as keycaps (with
  `⌘` and Ctrl chords kept readable), and autosave, diagnostics and trash each
  sit in their own block. Diagnostics lines wrap, and the log scrolls once it
  outgrows its block.

## [0.3.0] - 2026-11-07

### Added

- Session restore and settings (LIF-01): theme, collapsed folders, the last vault and note,
  Write/Read/Graph mode, Global/Local scope and the recent-vault MRU persist in
  `$XDG_CONFIG_HOME/muninn/settings.json` (fallback `~/.config/muninn/`). Writes are immediate
  and atomic; a corrupt or missing file starts from defaults instead of failing.
- Vault switching (LIF-01): the sidebar vault chip opens an in-window menu with **Open vault…**
  (typed path, `~` expansion), **New vault…** (creates a missing folder) and the five most
  recent vaults, newest first. A successful open resets the graph, history and recovery store.
- Help overlay (DES-01): `Cmd/Ctrl+?`, the sidebar `?` button, or plain `?` outside a text field
  opens a grouped shortcut map with autosave timing, the version and a GitHub issue link.
  `Esc` closes it; there is no native menu bar on Linux.
- Session log and diagnostics (X-01): `$XDG_STATE_HOME/muninn/session.log` records startup
  build/vault/counts, vault opens with scan time, save failures, conflicts, trash/restore and
  watcher reloads as timestamped key-only lines (never note bodies). `--trace` logs every
  autosave tick, and Help shows the last five lines with a **Copy diagnostics** button.
- Headless vault checks (X-03): `muninn --check <vault>` prints broken links, duplicate titles,
  skipped files and a depth warning with exit codes 0/1/2; `--list-links` prints sorted
  `referrer -> target` lines. Both run before Rune starts a window.
- Attachments and Unicode (X-02/DES-02): `![[image.png]]` renders as a filename placeholder
  instead of a faint missing note (Rune has no image pipeline and refuses `file:` URLs), and
  CJK/accented/RTL titles have regression tests for search, resolve and duplicate labels.
- Attachment open and reveal (DES-02): the reader shows each embed as filename + size in an
  attachment strip with an **Open** action, and a note's context menu gained **Open
  externally** and **Reveal in file manager**. Both spawn the platform handler
  (`xdg-open` / `open` / `start`) on a canonical path, since `Tx::open_url` still refuses
  `file:`; a failure lands in the status bar rather than panicking.
- Drag-drop import (DES-02): dropping `.md` or png/jpg/jpeg/gif/webp/pdf files anywhere in the
  window copies them into the current folder through the atomic temp+rename path and reloads;
  Markdown opens in the editor, non-Markdown files stay attachments. An existing filename is
  refused with its name and never overwritten. Works on macOS, Windows and X11; Wayland
  exposes no file drags in winit 0.30.
- Reduced motion and labels (DES-03): `MUNINN_REDUCED_MOTION=1` (`true`, `yes`, `on`) freezes
  the force layout at its deterministic seed positions without waking the window, and the
  icon-only theme, help and folder `+` buttons now carry accessible labels and tooltips.
- First-run welcome and scan timing (LIF-01): a vault folder created at launch shows
  "New vault created at … — make your first note" instead of an empty editor, and the status
  bar reports the startup scan time.
- Chunked vault scan with progress and cancel (M3): a vault above 100 `.md` files reads 50
  note bodies per poll tick and shows "Scanning N/M notes — Esc to cancel" with a progress
  bar, so startup stays responsive at 2,000 notes; `Esc` (or **Cancel**) abandons the scan and
  leaves the Retry page without ever installing a partial index. Vaults at or below 100 files
  still load synchronously in one frame, and every completed chunked scan produces exactly the
  same notes, folders, links and backlinks as `Vault::load`.
- Large-vault settle and dormancy (GRP-01): dense layouts now seed inside the world instead of
  wedging against its walls, damp and cap velocity more tightly, and derive velocity from the
  separation correction so the wall/spring/repulsion tail loses energy. Once heat is zero and
  no node moves faster than 0.4 pt/step the simulation goes dormant and `poll` sleeps; the
  2,000-note fixture is quiet by frame ~2,600 with a final-frame residual of 0.39 pt. Vaults up
  to 200 notes keep the exhaustive path bit-for-bit, including the sample layout.
- Large-vault graph performance (GRP-01): repulsion and card separation now use a
  uniform spatial grid above 200 notes, with a density-tapered cutoff and force
  normalisation. A 2000-note star+chain fixture steps at 4.8 ms p95 in release
  (19.9 ms in an unoptimised test build); the 186 visible notes in the reference
  vault settle in 61 ms of layout work. Small vaults keep the exhaustive pass, so
  their settled positions and snapshots are unchanged.
- Keyboard-complete graph (GRP-02): arrows move a visible focus ring distinct from
  the selection, `Enter` opens the focused note, `+`/`-` zoom, `0`/`F` fit, and
  `Esc` still leaves the graph. The arrow move is nearest-in-direction with a
  deterministic sorted-order wrap.
- Graph discovery controls (GRP-03): degree-scaled node cards and dots, a
  search-to-node field that selects and centres a title/path match, an Isolate
  toggle that dims non-neighbours, and Local label thinning to dots at far zoom.
- Per-note undo history (EDT-02): switching away from a note and back restores its
  text, caret and Rune undo/redo stack, so `Cmd/Ctrl+Z` still reverts edits made on the
  first visit. Snapshot memory follows Rune's per-note cap (128 steps or 1 MiB) and the
  cache is bounded to 24 notes; an external reload or conflict resolution starts a
  fresh stack instead of resurrecting history for text that is gone.
- Markdown comfort in the editor (EDT-05): `Enter` continues `- `, `* `, `+ ` and
  `1. ` items with the same indentation (numbered items advance), removes the marker on
  an empty item to end the list, and closes an unclosed `[[` with the caret inside when
  the wikilink completion is not showing. `Tab` indents four spaces instead of moving
  focus out of the note.
- Note and folder CRUD in the sidebar: name-first note creation (no silent `Untitled`),
  inline rename, delete with confirmation, move-to-folder, new/rename/delete folders, and
  a right-click context menu on notes and folders. `F2` renames the selected note and
  `Delete` asks to delete it. Renaming and moving now offer to rewrite inbound
  `[[wikilinks]]` (SAF-06, below); choosing to leave them keeps the old documented
  resolution rule.
- Wikilink completion (EDT-03): typing an unclosed `[[` opens a list of up to eight
  matching notes ranked by title/stem prefix, with duplicate titles disambiguated by
  folder. Up/Down move the highlight, Enter/Tab insert the full `[[stem]]`, Escape
  dismisses, and a pointer click accepts. Completion ignores inline code and fenced
  blocks. `Cmd/Ctrl+P` opens the same insert-link picker without typing brackets — it
  inserts links, not feed search; `Cmd/Ctrl+K` is still the search field.
- Heading deep links (EDT-04): `[[Note#Heading]]` and `note:stem#Heading` resolve the
  note and then place the caret on the heading line in Write or scroll the reader to it
  in Read. Matching is case-insensitive and heading decoration is not shown; a missing
  heading opens the note at the top instead of erroring.
- Broken-links dashboard (NAV-02): a sidebar chip shows the number of unresolved targets
  and opens a panel listing each target with its referrers. Clicking a target creates it
  in the right folder; clicking a referrer opens that note. The list is cached and
  rebuilt by `Vault::reindex`, and the empty state says "All links resolve".
- Keyboard access to links (A11Y-01): the links rail's outgoing and backlink rows, the
  sidebar note list and the broken-links chip and dashboard rows are focusable. `Esc`
  releases the editor, `Tab` reaches the rail (its rows are the first stops, since the
  editor keeps `Tab` for indentation), `↑`/`↓` move through a list, and `Enter` or
  `Space` opens the focused note, link, target or referrer.
- Rename/move link impact (SAF-06): renaming or moving a note with inbound links asks
  first, showing the referrer count and a **Rewrite links to new name** toggle (on by
  default). Rewriting replaces each inbound target while preserving `|alias` and
  `#heading`, uses the existing atomic note write per file, and only rewrites a bare
  duplicate title when it resolved to this note before the change. Per-file failures are
  reported without rolling back the rename or move.
- Folder rename link impact (SAF-06): renaming a folder that has links into it offers the
  same **Rewrite links** / **Leave links dangling** choice. Rewriting replays pre-rename
  resolution, so path-qualified, `#heading` and `|alias` links are pointed at the new stems;
  a bare title that resolved under the old folder becomes path-qualified, while an unrelated
  duplicate title stays put. Per-file failures are reported without rolling back the
  directory rename.
- Atomic note writes: saves and note creation write a hidden, uniquely named temp file in
  the note's folder, flush and fsync it, then rename it into place, followed by a
  best-effort directory fsync on Unix. A failed or interrupted save leaves the previous
  note intact instead of truncated. `Vault::disk_state` exposes a note's on-disk mtime and
  length as the prerequisite for conflict detection (SAF-02).
- Vault-local trash (SAF-04): deleting a note moves its file to
  `.muninn-trash/<unix timestamp>/<original vault-relative path>` with one atomic rename
  (dot-directories are never scanned). The status bar offers **Undo** to rename the file
  back without overwriting an existing note; the toast expires on the next note action.
  Folder deletes stay permanent and empty-only. The trash is capped at 500 files or 100 MB:
  each successful delete prunes the oldest timestamp folder first (best-effort, never
  failing the delete), and the Help overlay shows the current size with an **Empty trash**
  button that permanently clears it without touching live notes.
- Startup scan failures are visible (SAF-07): a root that exists but is not a readable
  folder shows its OS error with **Retry** instead of an empty "No notes yet" screen, and
  unreadable or invalid-UTF-8 `.md` files are counted in the status bar as "N files
  skipped" while the rest of the vault loads.
- Crash recovery (SAF-05): only dirty editor buffers are copied to
  `$XDG_STATE_HOME/muninn/recovery/`, atomically and after a short idle, so a `kill -9`
  before autosave still recovers the typed text. The next launch shows a banner with
  per-note **Restore**, **Restore all** and **Dismiss**; a clean save removes the copy.
  Recovery state never lives inside the vault.
- External changes are watched without a new dependency (SAF-03): `poll` compares a
  metadata-only vault snapshot every 1.5 s and reports new, deleted, renamed or edited
  notes within about two seconds. A clean vault reloads in place (selection, mode, scope
  and collapsed folders preserved); an external edit to the dirty open note raises the
  existing conflict bar and never clobbers the buffer.
- Find in the open note (EDT-01): `Cmd/Ctrl+F` opens a bar with a live match count
  (`3/12`). Enter and Shift+Enter step forward and backward with wrapping, the match is
  selected in the editor, and Escape closes the bar and returns typing to the note.
  Matching is case-insensitive on Unicode without changing the note's text.
- Keyboard search results (NAV-01): Up/Down move a highlighted row through the ranked
  results with wrapping, and Enter opens the highlighted note instead of always the
  first. Changing the query clears the highlight; title-first ranking is unchanged.
- Back/Forward note history (NAV-03): the topbar chips and `Cmd/Ctrl+[` / `Cmd/Ctrl+]`
  revisit notes by path, keep the caret per entry, drop the abandoned forward branch on
  a new open, and cap the list at 100 entries. M2 deliberately chose history-only over
  tabs so there is still one editor, one dirty buffer and one focus owner.

### Fixed

- Escape in the editor now clears its focus flag in the same key event (EDT-06), so `F2`
  and `Delete` work immediately afterwards instead of staying disabled until the next
  frame. Switching modes also clears stale field focus.

### Changed

- Window geometry persistence is documented as **blocked** rather than deferred: Rune
  exposes size and position setters (`AppSpec::size`, `Tx::resize_window`,
  `AppHandle::set_position`) but no live-window getter, and its only persistence helper
  (`rune_mac::remember_frame`) is macOS-only, so `settings.json` gains no unreadable window
  field (README and ARCHITECTURE carry the `file:line` evidence). The README screenshots
  were regenerated from the current binary.
- Saves are conflict-safe (SAF-02): autosave compares the note's on-disk `(mtime, length)`
  with the identity captured at load/save and refuses to overwrite an external change or
  deletion. The editor keeps the dirty buffer and the status bar offers **Keep mine**,
  **Load theirs** and **Save copy** (`Title (conflict YYYYMMDD-HHMMSS).md` in the same
  folder). Autosave pauses while a conflict is pending; IO failures stay visible with a
  **Retry** button instead of looping silently (TRU-01).

## [0.2.0] - 2026-11-07

### Added

- Workspace layout: `muninn-core`, `muninn-graph`, `muninn-ui`, `muninn-app` and `xtask`.
- `cargo run -p xtask -- check`, `layers`, `bundle` and `snapshots` tasks.
- GitHub CI, release workflow, issue templates and Dependabot configuration.
- `scripts/use-local-rune.sh` for development against a local Rune checkout.
- Folder-aware sidebar: notes grouped by folder with collapsing sections; duplicates show their
  vault-relative path, and new notes can target the current or a chosen folder.
- Documented wikilink resolution preferring path-qualified targets, then unambiguous titles,
  then a deterministic smallest-path choice for duplicates.
- App logo (`assets/logo.svg`): README header, sidebar brand mark, desktop entry and release
  assets.

### Changed

- Renamed the proof-of-concept app from `notes-graph` / “Rune Notes” to Muninn.
- Pinned Rune to an exact git revision instead of a sibling path dependency.
- Default vault is now `$MUNINN_VAULT`, `--vault`, or `~/Muninn`; the sample vault is opt-in.
- Split the vault parser, layout engine and UI into layered crates.
- Graph wheel: plain scroll zooms at the pointer and `Shift+scroll` pans, matching the hint.
- `poll` reports a view change only when a save completed, a node moved or the camera fit
  moved the view, ending spurious “returned true but nothing changed” warnings.
- Global graph now shows dot markers below zoom `0.6` (labels kept for the selection and its
  neighbours) and culls off-screen nodes and edges; layout skips repulsion beyond 800 units.
  Local graph behaviour is unchanged.

## [0.1.0] - 2026-11-07

### Added

- Write, Read and Graph modes; autosave; searchable note list; backlinks rail.
- Global and local graph views with deterministic force layout, pan, zoom and node dragging.
- Wikilinks with aliases and headings, ignoring code spans and fenced blocks.
- Click-to-create for unresolved links.

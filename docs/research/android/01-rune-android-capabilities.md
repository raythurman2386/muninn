# Rune Android capabilities — research (pinned rev 68d1f4dc)

**Status:** research-only, no code changed. Compiled 2026-12-03 from the locally pinned Rune checkout (`68d1f4dc45d3d5f08612e2a463a43c9e9b76432e`, commit dated 2026-11-24 17:19 -0600) plus upstream `anomalyco/rune` `dev` state and issue/PR history via GitHub.
**Scope:** the Rune framework itself. Muninn-specific recommendations are out of scope.

**Citation shorthand:** `$R` = `/home/ret/.cargo/git/checkouts/rune-c9b805e9ed8a3730/68d1f4d` (the pinned checkout, the source of truth for what Muninn gets today). Upstream-only material is cited by URL and labelled as such. "Fact" = directly read from code/docs at that rev; "Inference" = deduction explicitly marked. Claims that could not be verified are called out in "Open questions".

---

## Executive summary

**Bottom line: the pinned Rune has no Android shell and is not an Android-capable framework out of the box.** Android is the last item on Rune's own roadmap (`PLAN.md` line 602: "**M7 — Android.**", after M6 iOS; platform order at line 34 is "macOS + Windows + Linux … → web … → iOS → Android"). The pinned rev ships iOS embedding support (`changelog/unreleased/2026-10-30-ios-embed.md`) but the first real Android work landed upstream on **2026-11-27/28**, i.e. **after** the pinned rev.

What the pinned code *does* contain:

- **Vendored winit 0.30.13 has a complete Android backend** (`$R/vendor/winit/src/platform/android.rs`, `platform_impl/android/mod.rs`), using `android-activity` 0.6 / `ndk` 0.9. It maps Android `MotionEvent` to multi-pointer winit `Touch` events with pressure, and can show/hide the soft keyboard. This is winit's capability, not Rune's — Rune never enables or configures it.
- **Rune's own `App::run` path never wires that backend.** Rune's winit features include `x11`/`wayland` but **no** `android-native-activity`/`android-game-activity` (`$R/crates/rune/Cargo.toml:112`); its event-loop builder calls plain `EventLoop::with_user_event()` and never `EventLoopBuilderExtAndroid::with_android_app` (`$R/crates/rune/src/window/event_loop.rs:132`; zero `with_android_app` matches in `$R/crates`). Upstream **PR #2662** (2026-11-27) explicitly fixed both the missing winit feature and Android type-check failures — proof these gaps existed at the pinned rev.
- **Single-finger touch is implemented generically** (`$R/crates/rune/src/runtime/input/touch.rs`), fed by winit `WindowEvent::Touch` (`$R/crates/rune/src/window/host/events.rs:559`, `window/host/app.rs:157`). It follows a browser-like model: tap = click, drag on draggable = drag, other drag = pan with fling, 0.5 s hold = secondary press/context menu. **Further fingers are ignored** (`touch.rs:1-7`), so no pinch/rotate/two-finger pan at this rev.
- **Generic UI infrastructure is platform-agnostic** and would work once a host exists: Taffy layout, springs, text shaping, theming/dark mode, AccessKit *tree* (no Android adapter), `Runtime` offscreen/headless rendering, and IME event APIs an embedding host could call manually.
- **Everything phone-specific is absent or stubbed at this rev**: no safe-area/inset source on native (`Cx::safe_area()` returns `[0.0; 4]` off wasm), no `Cx::keyboard_inset()`, no Android clipboard, no system fonts, no Android a11y adapter, no Android docs/examples/CI, no `android_main!` macro, no `LayerHost::from_native_window`.

**Practical verdict (fact + inference):** with the pinned revision a normal Rune app cannot be built or launched on Android. A determined embedder would have to supply the entire host themselves (Android `Activity`/`SurfaceView`, JNI bridge, `ANativeWindow`→wgpu surface, input/IME/clipboard/insets/Back plumbing) and patch Rune's winit features and event-loop construction. Upstream has since done exactly that work, but none of it is in the pinned commit.

**Upgrade follow-up (2026-12-03):** a newer Rune *does* have real Android support. The minimal genuinely usable upstream commit is `bda992e93e047228c970c35867d1e68c247aef77` (2026-11-28T04:20:32Z), about 13 hours after the pin; for Muninn the practical floor is `99811fa653d3` (2026-11-28T06:17:31Z, PR #2728) because of the workspace's `forbid(unsafe_code)`. Full assessment, compatibility inventory, risks and verification steps are in the next section.

---

## Upgrade assessment: 68d1f4dc → an Android-capable Rune

**Status/date:** research only, no build run and no files changed beyond this document; evidence collected 2026-12-03 (GitHub API/repo state read 2026-12-03/04). Inference is labelled explicitly.

### 1. What exactly to upgrade to

**Local checkouts are exhausted (fact).** Every local Rune checkout predates the pin, so none contains the Android work:

| Local checkout | HEAD (commit / date) |
|---|---|
| `~/.cargo/git/checkouts/rune-b39-cd18f4d93bea3a72/245eeb5` | `245eeb5` 2026-11-23 08:54 -0600 |
| `rune-c9b805e9ed8a3730/1ab171d` | `1ab171df` 2026-11-22 23:50 -0600 |
| `rune-c9b805e9ed8a3730/424e0f5` | `424e0f59` 2026-11-10 15:09 -0800 |
| `rune-c9b805e9ed8a3730/26769da` | `26769da0` 2026-11-09 10:05 -0800 |
| `rune-c9b805e9ed8a3730/3ff3cc6` | `3ff3cc61` 2026-11-08 13:58 -0800 |
| `rune-c9b805e9ed8a3730/b39c24f` | `b39c24f7` 2026-11-06 21:59 -0600 |
| `rune-c9b805e9ed8a3730/68d1f4d` (pin) | `68d1f4dc` 2026-11-24 17:19 -0600 |

Evidence: `git -C <path> log --all -1 --format='%h %ci %s'` on each directory listed above; all report branch `master` only and no newer commits. No local rev contains a `crates/rune/src/platform/android/` directory (verified in the pin; the newer commits are remote only). An earlier statement in this document that the other checkouts are "2026-11-06…11-22" should be read with `245eeb5` (2026-11-23) included.

**Upstream shape (fact).** GitHub repo API (https://api.github.com/repos/anomalyco/rune, read 2026-12-03) reports `default_branch: dev`, `pushed_at: 2026-12-04T01:32:02Z`. `/tags` and `/releases` both returned empty arrays on 2026-12-03 — there is **no stable tagged release to upgrade to**; a rev must be pinned by SHA. All PRs cited below target `dev`.

**The Android sequence (fact; hashes/dates from https://api.github.com/repos/anomalyco/rune/commits?since=2026-11-25 and PR endpoints, read 2026-12-03/04):**

| Commit (dev) | UTC | Change | URL |
|---|---|---|---|
| `fc3eab833ecf` | 2026-11-25 10:06 | two-finger pinch → `El::on_magnify` (#2248) | https://github.com/anomalyco/rune/pull/2248 |
| `ecbe830bd0e7` | 2026-11-25 10:47 | two-finger pan via `WheelEvent::touch`, rotate → `El::on_rotate` (#2261) | https://github.com/anomalyco/rune/pull/2261 |
| `e662f242861f` | 2026-11-27 22:19 | enable `winit/android-native-activity`, Android type-check + `android.yml` (#2662) | https://github.com/anomalyco/rune/pull/2662 |
| `2f15e4a90648` | 2026-11-28 00:40 | S1 native host: `RuneView`, `LayerHost`, insets, Back (#2689) | https://github.com/anomalyco/rune/commit/2f15e4a906489e6d6c84498fd1c01d819132466e |
| `048ee573be55` | 2026-11-28 02:20 | no-op `android_main` symbol so the `.so` loads (#2705, issue #2700) | https://github.com/anomalyco/rune/pull/2705 |
| `50e40045d661` | 2026-11-28 02:23 | `Tx::haptic` via `View.performHapticFeedback` (#2706) | https://api.github.com/repos/anomalyco/rune/commits?since=2026-11-28T02:20:00Z |
| `3f986d2ad3f3` | 2026-11-28 02:29 | Back decided from `Key::Escape` consumption (#2708) | same commits endpoint |
| `7c99c4ff857c` | 2026-11-28 02:30 | Android clipboard, image provider, link opening (#2710) | https://github.com/anomalyco/rune/commit/7c99c4ff857c7a4009f8559a39cfb5672c64044c |
| `86189625ba00` | 2026-11-28 02:34 | touch forwarding, system long-press delay, LayerHost popup fallback (#2709, issue #2649) | same commits endpoint |
| `cb1c791132f7` | 2026-11-28 02:39 | SAF document picker over `FileHandle` (#2711) | https://github.com/anomalyco/rune/commit/cb1c791132f7fb9045aa79c9cfe17d7e8032a881 |
| `68c236fbd03a` | 2026-11-28 02:47 | `InputConnection`, IME sync, key mapping (#2712, issue #2691) | https://github.com/anomalyco/rune/pull/2712 |
| `adb52ae84285` | 2026-11-28 02:53 | TalkBack via `accesskit_android` (#2713, issue #2697) | https://github.com/anomalyco/rune/pull/2713 |
| `c206c92c68e9` | 2026-11-28 03:14 | passwords, `EditorInfo`/`InputMode`, re-tap keyboard (#2716, issue #2694) | https://github.com/anomalyco/rune/pull/2716 |
| `0982cdde7aed` | 2026-11-28 03:22 | native selection handles, ActionMode, Magnifier (#2718, issue #2696) | same commits endpoint |
| `dd15d6a7f5dc` | 2026-11-28 03:28 | `InputConnection` text queries, recomposition (#2719, issue #2693) | https://github.com/anomalyco/rune/pull/2719 |
| **`bda992e93e04`** | **2026-11-28 04:20** | Back/action-bar/safe-area fixes (#2720) — **minimal candidate** | https://github.com/anomalyco/rune/commit/bda992e93e047228c970c35867d1e68c247aef77 |
| `ab359eec0430` | 2026-11-28 04:27 | i18n/RTL key names and Kit labels (#2722) | same commits endpoint |
| `99811fa653d3` | 2026-11-28 06:17 | `rune::android_main!` works under `forbid(unsafe_code)` (#2728) | https://github.com/anomalyco/rune/pull/2728 |
| `aa6d3c4968b8` | 2026-12-01 04:57 | translucent `RuneView` surfaces / `WindowOptions::transparent` (#3044) | https://github.com/anomalyco/rune/commit/aa6d3c4968b8bf094054b74c624f5af5d7d85f40 |
| `b7c08e2aef47` → `f3e914e863b5` | 2026-12-02 05:04 → 05:07 | #3247 introduced Android-only compile errors; #3249 fixed them | https://github.com/anomalyco/rune/pull/3249 |

**Candidate choice (fact + inference).** All five pillars named in the request are present by `bda992e93e04`: Kotlin/JNI host (#2689), touch and multi-touch gestures (#2248/#2261/#2709), IME/InputConnection (#2712/#2719), insets (#2689/#2720), clipboard (#2710), plus wgpu surface via `LayerHost::from_native_window` (#2689, ANDROID.md). **Inference:** an app like Muninn can first be genuinely usable at `bda992e9`. **But** Muninn's workspace lints set `unsafe_code = "forbid"` (`/home/ret/Development/muninn/Cargo.toml:94-95`) and `muninn-web/src/lib.rs:36` has `#![forbid(unsafe_code)]`; the `android_main!` macro only became compatible with that at `99811fa653d3` (#2728). **Recommendation (inference):** if upgrading, pin at least `99811fa653d3`; if transparent surfaces or the post-#3247 Android compile fix matter, pin at or after `aa6d3c4968b8` / `f3e914e863b5`. Avoid any SHA between `b7c08e2aef47` and `f3e914e863b5` (known Android compile break).

### 2. What changes between the pin and that rev that affect Muninn

**Muninn's Rune surface actually used (fact; all paths under `/home/ret/Development/muninn/`):**
- Four git deps at one rev: `Cargo.toml:56-61` (`rune`, `rune-kit` with `markdown`, `rune-theme-opencode`, `rune-fx`).
- App entry: `AppSpec::<State> { fonts, families, min_size, scenes, poll, on_key, ..AppSpec::new(...) }` and `rune::App::new(spec).on_close(...)` in `crates/muninn-app/src/main.rs:153-163`; web uses `rune::run(spec)` in `crates/muninn-web/src/lib.rs:222-229`; `AppHandle` in `main.rs:250,275,313,332,348,365`.
- View/handlers: `use rune::{… Cx, El, Tx, Key, KeyEvent, TextEdit, ScrollSpec, …}` throughout `crates/muninn-ui/src/*`; `.on_key` e.g. `kanban_view.rs:819,887,1270,1428,1487,1536,1639`, `.on_press`/`.on_press_tx` widely in `view.rs` (e.g. `:310,373,638,799,1083`), `.on_secondary_press` `view.rs:545,705`, `.on_drag` `view.rs:710`.
- Kit/theme: `use rune_kit::{Kit, Markdown, MarkdownStyle, TextArea}` (`kanban_view.rs:85-86`, `view.rs:9`, `kanban_views.rs:43`), `MarkdownStyle::from_kit(k).link(...)` (`kanban_metadata.rs:70`, `view.rs:5492`, `kanban_views.rs:374`, `kanban_view.rs:1684`), `rune_theme_opencode::kit(dark).clone()` (`board_palette.rs:355`), `icons as ic` (`kanban_view.rs:86`).
- FX compositor: `use rune::compose::{Compositor, Frame}`, `rune::render::{EffectPhase, EffectSite, KIND_EFFECT}`, `rune_fx::{ElectricParams, ElectricStyle, FireParams, FireStyle, Fx, FxFrame, FxLayer, FxOptions, FxRenderer, FxSlot, Rgb, Shape}` (`crates/muninn-app/src/fx.rs:29-31`); builder chains `Fx::electric(..).on(shape).at(t).over()` / `Fx::fire(..).at(..).opacity(..).over()` (`fx.rs:105-211`), `layer.seed(seed)`, `layer.reduced_motion = reduced` (`fx.rs:213-216`).
- Test-only: `PhysicalInput::Modifiers(Mods { .. })` (`crates/muninn-ui/tests/board_edit.rs:13,94`, `board_note_link.rs:14,90`, `kanban_archive.rs:13,105,114`); `Ime::Commit` (`kanban_sync.rs:252`); `ClipboardContent`, `text_input`, `Key::Command`, `color::hex`.
- Vendored patches: `[patch.crates-io]` maps 8 crates to `vendor/*` (`Cargo.toml:72-92`: `parley_engine`, `winit`, `sctk-adwaita`, `wgpu-hal`, `naga`, `accesskit_windows`, `accesskit_atspi_common`, `accesskit_macos`).

**Confirmed breaking / needs code review (fact about upstream; inference about impact):**
1. `PhysicalInput` is no longer `Copy`, and the `Key` variant gains `text: Option<String>` and `consumed_mods: Mods`. Pin: `.../68d1f4d/crates/rune/src/input/physical_input.rs:5-7` (`enum PhysicalInput { Key { key, mods, pressed, repeat }, Modifiers(Mods) }`); candidate at `bda992e9`: `crates/rune/src/input/physical_input.rs:8-32`; changelog fragment `2026-11-25-physical-key-text.md` (fetched from `https://raw.githubusercontent.com/anomalyco/rune/bda992e93e047228c970c35867d1e68c247aef77/changelog/unreleased/2026-11-25-physical-key-text.md`). Muninn only constructs `PhysicalInput::Modifiers(...)` (test lines above), so **inference:** likely unaffected, but any copy/`Key{..}` literal must be found by a compile check.
2. `rune-fx`: `Fx` and `FxLayer` changed from `#[derive(Clone, Copy, Debug…)]` to `#[derive(Clone, Debug…)]` (pin `crates/rune-fx/src/lib.rs:278,310` vs candidate `:283,315`; fragment `2026-11-25-fx-motion-samples-boxed.md`, fetched as above). Muninn's `fx.rs` uses builders and `let mut layer = layer.seed(seed)` (`fx.rs:213-216`); **inference:** no obvious copy reliance, but `FxLayer` values reused by value would now move — compile check required.
3. Five of the eight vendored patches changed between pin and candidate (compared via `diff -u` of `vendor/<name>.patch` at the two revs): `winit.patch` ~347 changed lines, `accesskit_macos.patch` ~133, `wgpu-hal.patch` ~112, `accesskit_atspi_common.patch` ~54, `sctk-adwaita.patch` ~36; `naga.patch`, `parley_engine.patch`, `accesskit_windows.patch`, `tiny-skia-path.patch` unchanged. These patches feed Muninn's own `vendor/` copies via `Cargo.toml:75-92` — **inference:** re-vendoring is mandatory and must preserve Muninn's local fixes documented at `Cargo.toml:73-91`.
4. `rune::android_main!` under `#![forbid(unsafe_code)]` is broken until #2728 / `99811fa653d3` (PR #2728 body: "Fixes #2724", generated `JNI_OnLoad` item); Muninn's workspace lint `Cargo.toml:94-95` makes this a **confirmed** obstacle for the minimal candidate.

**Probably source-compatible (fact: same signatures at both revs; inference: no compile break expected for these call sites):** `AppSpec` struct and fields (`crates/rune/src/tooling.rs:17` at both revs; `pub fn new` pin `:46` / candidate `:53`; `on_key` `pin:40/cand:47`, `fonts` `30/30`, `families` `31/31`, `min_size` `21/21`, `scenes` `25/25`, `poll` `36/37`), `App::new` (`app.rs:147/197`) and `App::on_close` (`app.rs:96/121`, same `Option<fn(&mut S, &mut Tx)>`), `App::gpu_backend` (`app.rs:580/841`); `El::on_key` / `on_key_any` / `on_key_preview` (`el/focus.rs:121,146,174` pin / `132,157,185` candidate, identical `Fn(&mut S, &KeyEvent, &mut Tx) -> bool` signatures); `Markdown::new` (`rune-kit/src/markdown.rs:303/319`), `.style(..)` (`:357/376`), `MarkdownStyle::from_kit(&Kit) -> MarkdownStyle` (`markdown/style.rs:183/190`), `.link(Color)` (`:308/321`), `TextArea` re-export (`rune-kit/src/lib.rs:77/83`), `rune_theme_opencode::kit(dark: bool) -> &'static Kit` (`themes/opencode/src/lib.rs:86/90`) and `pub mod icons` (`:14/18`); `Compositor::render(&mut self, &mut Frame<'_, S>)` (`rune/src/compose.rs:50/58`), `EffectSite` (`render.rs:216/235`), `EffectPhase` (`:266/285`), `KIND_EFFECT` (`:118/135`). `Frame::instance()/adapter()/restore_device_callbacks()` are additive (fragment `2026-11-25-compositor-frame-instance-adapter.md`). **Method/limit:** 392 changelog fragments are candidate-only (compared by listing `changelog/unreleased/` at both revs via the GitHub tree API); no exhaustive API diff or build was performed, so this list is not proof of full compatibility.

**New APIs that could help an Android host (fact, additive):** `Cx::safe_area()` / `Cx::keyboard_inset()` on Android (ANDROID.md URL below), `Cx::system_text_scale() -> f32` (`2026-11-27-system-text-scale.md`), Android system-font discovery via `/system/etc/font*.xml` (`2026-11-28-android-system-fonts.md`), `FileHandle` + `Tx::pick_*` (`2026-11-28-file-handle.md`), `Tx::hovered/is_hovered` (`2026-11-28-tx-hover-queries.md`), `KeyboardDispatch` (`2026-11-27-immediate-keyboard-dispatch.md`).

**Unknown / needs a compile check (inference):** method-level compatibility of the wider `rune-kit` surface (`Kit` builders, menus, sidebar/split/tab-strip) — see candidate-only fragments `2026-11-26-kit-closure-builders.md`, `2026-11-25-menu-submenu-keys-and-popup-list-reuse.md`, `2026-11-25-tab-strip-breaks.md`; and behaviour changes in input routing (`2026-11-25-touch-pan-rotate.md`, `2026-11-27-touch-focus-on-tap-up.md`, `2026-11-25-secondary-drag-and-on-button.md`, `2026-11-25-on-key-preview.md`) that may alter desktop/web UX without a compile error. Fragments cited here are at `https://raw.githubusercontent.com/anomalyco/rune/bda992e93e047228c970c35867d1e68c247aef77/changelog/unreleased/<name>`.

### 3. What still doesn't work even in the newest rev

- **Issue #3229 (open, Backlog, updated 2026-12-02T05:08:46Z):** on Android `RuneView`, the documented `.pin(0,0,0,0).center().child(col(..))` modal scrim does not lay out its child column; workaround is absolute positioning plus a normal-flow centring wrapper. https://github.com/anomalyco/rune/issues/3229. **Fact:** still open as of 2026-12-03.
- **Issue #3015 (open, Backlog, 2026-12-01T03:04:32Z):** missing glyphs in card text on Android Chrome where Rune uses WebGL2; device scale ~3. This is the *web* path, not the native Kotlin host, but relevant if the app is also served to Android browsers. https://github.com/anomalyco/rune/issues/3015.
- **Issue #110 (open, updated 2026-11-25):** WCAG 2.1 A/AA on iOS/Android; requires native text input/autofill, text scaling at 200%, focus order and accessible names with no Rune-caused failure. https://github.com/anomalyco/rune/issues/110.
- **Coverage gaps stated by upstream itself:** autofill not mapped (`El::autofill` / `onProvideAutofillVirtualStructure` left out in #2694/#2716); Samsung Keyboard, CJK and voice input not checked (#2691/#2693); pinch and fling parity against `RecyclerView` not checked (#2649); TalkBack PR #2713 explicitly "not run locally on a physical Android device or TalkBack emulator"; many Android PRs verified by host tests/cross-compilation/APK build rather than hardware.
- **No releases/tags** (repo API, 2026-12-03): `dev` can break Android again without warning — demonstrated by #3247 → #3249 on 2026-12-02.
- Candidate `bda992e9` predates translucent surfaces (#3044, 2026-12-01) and #3249; choose a later SHA if those matter.
- **Not a Rune gap but an app gap:** a Rune app still needs an Android packaging/host integration (Activity, manifest, cdylib, SDK/NDK) — upstream documents it in `ANDROID.md`, but no Muninn-specific work exists (out of scope here).

### 4. Upgrade cost / risk

**Files that would have to move with the pin (fact; paths in `/home/ret/Development/muninn/`):**
- `Cargo.toml:56-61` — four `rev = "68d1f4dc…"` entries must move together (Rune crates share one rev).
- `Cargo.toml:72-92` and `vendor/` — eight `[patch.crates-io]` entries and their local copies; five upstream patch files changed (see §2.3).
- `scripts/use-local-rune.sh:11,28-40` — generates the `[patch."https://github.com/anomalyco/rune.git"]` override; local dev checkouts must be at the new rev.
- Pin documentation: `scripts/web-build.sh:5`, `CONTRIBUTING.md:72-74`, `CHANGELOG.md:261,1769`, `docs/i18n.md:7-8,687,910`, `docs/windows-distribution.md:36`, `docs/research/android/03-android-platform-integration.md:3`, and this document.
- Potential source edits identified in §2: `crates/muninn-app/src/fx.rs` (Fx copy change), any `PhysicalInput::Key` literals/copies in `crates/muninn-ui/tests/*`, and an Android host crate that uses `rune::android_main!` under `forbid(unsafe_code)` (covered only after #2728).

**Risk ownership (inference):** Rune upstream owns the Android host, IME/clipboard/a11y correctness and the open issues (#3229/#3015/#110) plus device coverage; Muninn owns re-vendoring the five changed patches, adapting to the two confirmed source breaks, re-running desktop/web behaviour tests after input/routing changes, and the entire app-side Android integration. The largest schedule risk is not the API bump but the lack of a stable tag and the rate of change on `dev`.

**Partial/feature-gated path (fact + inference):** Rune has no Android *feature flag* — support is target/OS-gated and consists of a Kotlin host plus `android_main!`; the four Cargo deps share one git rev (`Cargo.toml:56-61`). The only reversible trial mechanism in Muninn is the existing `[patch."https://github.com/anomalyco/rune.git"]` override generated by `scripts/use-local-rune.sh:28-40`, i.e. point a local checkout at the candidate without editing `Cargo.toml`. **Inference:** there is no supported way to mix the old pin for desktop/web and the new rev for Android from the same crate names in one build; that would require a separate build/workspace decision (not recommended here).

### 5. Verdict (confidence stated)

- **Confidence: High** that the pin cannot support Android; **Medium-High** that `bda992e9` is the first usable upstream rev; **Medium** that Muninn's source needs only the small fixes in §2 (no compile check was run, as instructed).
- **Verdict (inference): upgrade rather than keep the pin, but do not stop at the minimal candidate.** For Android, pin at least `99811fa653d3` (#2728) to satisfy `forbid(unsafe_code)`; preferably a rev at/after `f3e914e863b5` (2026-12-02, #3249) that also includes #3044 translucent surfaces and the later Android compile fix. Pin by SHA — there are no tags/releases.
- **Do not oversell:** even on current `dev`, TalkBack/perf and IME are only partially device-verified, #3229/#3015/#110 remain open, and Android requires app-side host work. If the Android effort is not funded now, keeping the pin and trialling the candidate through `scripts/use-local-rune.sh` is the lower-risk intermediate step — but it does not deliver Android by itself.

**Verification steps for a future implementer (described only — NOT executed in this research):**
1. Re-sync the five changed `vendor/*.patch` files and their `vendor/` copies, then run `cargo check` for all Muninn crates on the desktop target to catch `PhysicalInput`/`Fx` Copy changes and any `rune-kit` method drift.
2. Cross-check `cargo check --target x86_64-linux-android` (and `aarch64-linux-android`) on `rune`/`rune-kit`/`rune-fx` at the candidate, mirroring the upstream `android.yml` matrix from PR #2662; also verify no desktop-only crates leak in.
3. Build a minimal `android-hello`-style smoke app on an x86_64 emulator with `scripts/android-run.sh --abi x86_64` (ANDROID.md URL below); check the `.so` with `scripts/check_android_so.py` for exported `JNI_OnLoad` and no unresolved `android_main` (issue #2700).
4. Exercise touch/IME on the device: tap vs long-press against Android's Touch & hold delay, scroll/fling, two-finger pinch/pan/rotate, Gboard typing with suggestions/preedit/secure field, Back consumption, keyboard inset and rotation/surface destruction (issue #2649, PRs #2712/#2719/#2716).
5. Check TalkBack explore-by-touch and the known modal-scrim bug #3229; check dark mode/insets and, if web-to-Android matters, the WebGL2 glyph issue #3015. Re-run Muninn's desktop/web test suite because the same rev changes touch routing, key dispatch and field focus behaviour.

**Sources added for this section:** local `git log --all -1` on every checkout listed in §1; https://api.github.com/repos/anomalyco/rune (default branch/tags/releases) and `/commits?since=2026-11-25`, `/commits?since=2026-11-28T02:20:00Z&until=2026-11-28T04:30:00Z`, `/pulls/{2248,2261,2662,2689,2705,2712,2713,2716,2719,2720,2728,3247,3249}`; https://api.github.com/repos/anomalyco/rune/git/trees/bda992e93e047228c970c35867d1e68c247aef77?recursive=1 (changelog fragment inventory and `vendor/*.patch` list); raw files at `https://raw.githubusercontent.com/anomalyco/rune/bda992e93e047228c970c35867d1e68c247aef77/<path>` for `tooling.rs`, `el/focus.rs`, `app.rs`, `lib.rs`, `input/physical_input.rs`, `compose.rs`, `render.rs`, `clipboard.rs`, `rune-kit/src/{lib.rs,markdown.rs,markdown/style.rs}`, `themes/opencode/src/lib.rs`, `rune-fx/src/lib.rs`, and the named changelog fragments; `diff -u` of the eight `vendor/*.patch` files between the pin and that rev; `/home/ret/Development/muninn/Cargo.toml`, `scripts/use-local-rune.sh`, `scripts/web-build.sh`, `CONTRIBUTING.md`, `CHANGELOG.md`, `docs/i18n.md`, `docs/windows-distribution.md`, `docs/research/android/03-android-platform-integration.md`, and the Muninn source/test lines cited above.

---

## Evidence table

| Capability | Status in pinned rev | Evidence (file:line / URL) | Notes |
|---|---|---|---|
| Android build target / type-check | **Broken / unverified** — no Android CI; upstream had to fix type-check after this rev | `$R/crates/rune/Cargo.toml:132,136,171` (Android excluded from desktop deps); `$R/.github/workflows/` contains only `file-size.yml`, `macos-tests.yml`, `site.yml`, `www.yml`; upstream PR #2662 (https://github.com/anomalyco/rune/pull/2662) | Inference: likely fails to cross-compile; no local cross-check was run. PR #2662 says it "make[s] rune and rune-kit type-check for Android targets" on 2026-11-27. |
| `App`/`EventLoop` construction on Android | **Not wired** | `$R/crates/rune/src/window/event_loop.rs:132`; zero `with_android_app`/`EventLoopBuilderExtAndroid` matches in `$R/crates`; `$R/vendor/winit/src/event_loop.rs:101` (Android must be configured with `AndroidApp` from `android_main()`) | winit's own glue requirement is documented; Rune does not satisfy it. |
| winit vendored Android backend | **Available** (in winit only) | `$R/vendor/winit/src/platform/android.rs:1-70`; `$R/vendor/winit/Cargo.toml:411,414`; `$R/vendor/winit/src/platform_impl/android/mod.rs:381-418` | `android-activity` 0.6, `ndk` 0.9; requires `cdylib` named `main`, `android_main`, one activity feature. Not enabled by Rune. |
| Multi-touch / gestures (pinch, rotate, two-finger pan) | **Absent** | `$R/crates/rune/src/runtime/input/touch.rs:1-7` ("Further fingers are ignored while one is down"); no `touch_machine.rs` in `$R/crates/rune/src/runtime/input/`; `$R/crates/rune/README.md:519-520` (on_magnify from trackpad/Ctrl+wheel) | Upstream PRs #2248/#2261 (2026-11-25) added two-finger pinch/pan/rotate *after* pinned rev. |
| Single-finger touch, tap, drag, pan/fling, long-press | **Available** (generic runtime path) | `$R/crates/rune/src/runtime/input/touch.rs:19,115,128,299`; `$R/crates/rune/src/window.rs:709-736`; `$R/crates/rune/src/window/host/events.rs:559` | Long press hardcoded 0.5 s (`touch.rs:19`); Android system hold can be 400 ms–1.5 s. |
| Stylus / pressure | **Not surfaced** | winit sends `Force::Normalized(pointer.pressure())` (`$R/vendor/winit/src/platform_impl/android/mod.rs:418`); `$R/crates/rune/src/window.rs:720-728` ignores `touch.force` and forwards only id/phase/x/y/time | Inference: pressure data is dropped before reaching Rune's runtime. No tilt API found. |
| Soft keyboard show/hide | **Available in winit, unreachable via Rune** | `$R/vendor/winit/src/platform_impl/android/mod.rs:918-926` (`set_ime_allowed` → `show_soft_input`/`hide_soft_input`); Rune's IME sync not wired to a host | `set_ime_cursor_area`/`set_ime_purpose` are no-ops in winit Android (`mod.rs:916,926`). |
| IME preedit/commit events from Android | **Absent** | No `Ime::` / `WindowEvent::Ime` handling in `$R/vendor/winit/src/platform_impl/android/mod.rs`; Rune's API exists: `$R/crates/rune/src/runtime/input/api.rs:183,185`, `$R/crates/rune/README.md:1730-1737` | Rune can *receive* `Ime` events if a host injects them; no Android host does so at this rev. |
| `Key::to_text` | **No such Rune API** | Rune's `Key` enum: `$R/crates/rune-edit/src/keys.rs:116`; typed text comes from winit's `logical_key.to_text()` via `KeyEvent::text` (`$R/crates/rune/src/window/keys.rs:90`); modifier supplement is desktop-only (`keys.rs:93-99`) | On non-desktop targets `text_with_all_modifiers()` is not used (`keys.rs:97-98`). |
| Text selection / editing on touch | **Generic runtime only, no native UI** | `$R/crates/rune/src/runtime/input/api.rs:438-453` (`text_selection`, `selected_text`, `selection`); `$R/crates/rune/README.md:1690,1711,1929-1930` | No Android selection handles/loupe/edit menu at this rev. |
| Clipboard (native, text/image) | **Stubbed on Android** | `$R/crates/rune/src/clipboard/native.rs:52,60,76`; `$R/crates/rune/src/clipboard.rs:246`; `$R/crates/rune/README.md:1831` | `worker()` spawns with `None::<Board>` on Android/iOS; programmatic `Runtime::paste(text)` still works (`api.rs:187`). |
| Rendering (wgpu backend on Android) | **Capable in dependencies; unproven in Rune** | `$R/crates/rune-gpu/src/backend.rs:1-10,26-27` (non-Apple uses wgpu); `$R/vendor/wgpu-hal/src/lib.rs:80` (Vulkan on Android); `$R/vendor/wgpu-hal/src/gles/mod.rs:4`, `gles/egl.rs:936-937,1259` (EGL/GLES `AndroidNdk` surface) | No Rune-side Android surface code found; `$R/crates/rune/src/window/surface/native.rs:126` is the fallback stub covering Android. Vulkan/GLES choice is wgpu's, not Rune's. |
| HDR / swapchain specifics | **No Android-specific handling found** | Zero relevant `hdr` matches in `$R/crates/rune/src`, `$R/crates/rune-gpu/src`, `$R/crates/rune-fx/src` | `render/layers.rs:12` mentions linear intermediates preserving HDR colours generically. Inference: no Android HDR path. |
| Redraw policy / battery behaviour | **Generic occlusion/redraw logic** | `$R/crates/rune/src/window.rs:82,570-582,642-652`; `window/host/lifecycle.rs:397,441` | `ControlFlow::Wait`/`WaitUntil`/`Poll` by animation/deadline; occluded windows stop drawing. No Android-specific power policy found. |
| Safe areas / soft-keyboard inset | **Web-only / absent** | `$R/crates/rune/src/runtime/cx.rs:124-127` (`safe_area` = web insets, `[0.0; 4]` otherwise); `$R/crates/rune/src/platform/web.rs:35`; no `keyboard_inset` matches in `$R/crates` | Upstream added native Android insets + `Cx::keyboard_inset()` (ANDROID.md, see below). |
| Orientation / resize | **Generic resize handling only** | `$R/crates/rune/src/overlay/any_host.rs:264-266` (`ScaleFactorChanged` → `rescale`); winit Android `ConfigurationRef`/rotation in `platform_impl/android/mod.rs` | No Android orientation lock/API found in Rune crates. |
| Font scaling / system fonts | **Embedded fonts only; no system fonts** | `$R/crates/rune-text/src/fonts/system_fonts.rs:26-27` ("Android and the web: no system fonts to ask"); `installed.rs:52` (empty slice on Android); `$R/crates/rune/README.md:1575` | `embedded-fonts` default feature supplies Inter; no OS text-size/font-scale API found. |
| Themes / dark mode | **Generic `ColorScheme` support** | `$R/crates/rune/src/app.rs:379-392,1107-1111` (`AppSpec::color_scheme`, `set_color_scheme`); `$R/crates/rune/README.md:1619-1620` | No Android dark-mode *source* (system preference reader) found at pinned rev. |
| Accessibility (AccessKit) | **Tree exists; no Android adapter** | `$R/crates/rune/Cargo.toml:81,85,95` (feature wires `accesskit_windows`, `accesskit_macos`, `accesskit_unix` only); `$R/crates/rune/src/a11y/node.rs:252-255` (generic AccessKit tree); `$R/PLAN.md:550` ("AccessKit's iOS and Android adapters are young") | Upstream PR #2713 added TalkBack via `accesskit_android` after pinned rev. |
| Labels / help | **Available generically** | `$R/crates/rune/README.md:2078-2090` (tooltip API, `.help(..)`, `Runtime::help_regions()`) | No touch-specific help affordance found. |
| Android examples / docs / CI / cargo-ndk scripts | **None** | `$R/examples/` has no `android-*`; `$R/.github/workflows/` has no `android.yml`; no `cargo ndk`/`aarch64-linux-android` matches outside vendored winit `Cargo.toml:62` | Upstream `ANDROID.md` and `scripts/android-run.sh` arrived after pinned rev. |
| Android native host / `android_main!` / `LayerHost::from_native_window` | **Absent** | `$R/crates/rune/src/platform/embed.rs:205,218` (`LayerHost`, `from_core_animation_layer` only); zero `from_native_window`/`android_main!` matches in `$R/crates` | Upstream S1 host (#2689) supplies all of these. |

---

## Detailed findings by area

### 1. Entry path and lifecycle

**Fact — Rune does not construct an Android event loop.** `$R/crates/rune/src/window/event_loop.rs:132` builds `EventLoop::<WakeEvent>::with_user_event()` with only macOS-specific builder customisation (lines 135-159). There is no `use winit::platform::android::EventLoopBuilderExtAndroid` and no `with_android_app(...)` anywhere in `$R/crates` (zero grep matches). Vendored winit states the requirement explicitly at `$R/vendor/winit/src/event_loop.rs:101`: on Android the loop "must be configured with an `AndroidApp` from `android_main()`". So even if Rune compiled for Android, its `App::run` (`$R/crates/rune/src/app.rs:933`) would not receive the `AndroidApp` winit needs.

**Fact — winit features are desktop-only.** `$R/crates/rune/Cargo.toml:112` enables `rwh_06`, `x11`, `wayland`, `wayland-dlopen`, `wayland-csd-adwaita-notitle`. Vendored winit requires exactly one of `android-native-activity` / `android-game-activity` on Android (`$R/vendor/winit/src/platform/android.rs:43-49`; features at `$R/vendor/winit/Cargo.toml:71-72`). Rune does not enable either.

**Fact — winit's Android glue requirements** (`$R/vendor/winit/src/platform/android.rs:1-70`): crate must be a `cdylib` named `main`; define `#[no_mangle] fn android_main(app: AndroidApp)`; pass a clone of `AndroidApp` to the event-loop builder; choose `NativeActivity` or `GameActivity` base class via feature (the latter needs Java/Kotlin + Maven). `android-activity` version must match winit's or entry points clash (lines 9-19). Winit re-exports the glue as `winit::platform::android::activity::*` (lines 31-36) to avoid version conflicts.

**Fact — Rune excludes Android from its desktop platform modules.** `$R/crates/rune/Cargo.toml:132,136,171` gate `arboard`, `raw-window-handle`, Wayland/X11 crates off Android; `overlay/xwayland.rs:9-30`, `overlay/options.rs:27,35`, `overlay/placement.rs:85-104`, `window/surface/native.rs:72,126`, `platform.rs:2-46` all use `not(... target_os = "android")` patterns. The Android branch commonly falls into a no-op stub (e.g. `surface/native.rs:126` defines an empty `Native`).

**Fact — the only Android-adjacent code in Rune's own crates** is defensive: `clipboard/native.rs:60` (no clipboard), `runtime/input/touch.rs:20-30` (web Android long-press policy), `rune-text/.../system_fonts.rs:26-27` (no system fonts), `rune-register` linkme support (`$R/CHANGELOG.md:320`). `$R/crates/rune/src/window.rs:709-736` converts winit `Touch` into `Runtime::touch`, and `window.rs:161,316,425-470` handles winit `resumed` generically — this is the closest Rune has to a lifecycle path, but it is driven by an event loop Rune cannot build on Android.

**Roadmap fact:** `$R/PLAN.md:602` places Android at M7 (after iOS M6); line 34 gives the platform order. The pinned rev's iOS work is in `changelog/unreleased/2026-10-30-ios-embed.md` ("`rune` now builds cleanly for `aarch64-apple-ios` … skipping `arboard` on iOS/Android").

### 2. Input and IME

**Touch (fact).** `$R/crates/rune/src/window/host/events.rs:559` forwards `WindowEvent::Touch`; `window/host/app.rs:157` and `overlay/app.rs:128` call `crate::window::touch_core`. `window.rs:709-736` maps winit `TouchPhase` to Rune phases and calls `rt.touch(id, phase, x/scale, y/scale, time)`. The runtime model is documented at `$R/crates/rune/src/runtime/input/touch.rs:1-7`: browser-style, first finger primary; tap clicks; dragging a draggable drags it; other drags pan the scroll viewport with momentum; a still finger for `LONG_PRESS` (0.5 s, line 19) is a secondary press/context menu; "Further fingers are ignored while one is down." `TouchHoldPolicy::HostContextMenu` (lines 20-30) is for *web Android*, with a 1.7 s fallback behind the browser's `contextmenu` — not native Android.

**Multi-touch / gestures (fact).** Pinch/rotate APIs exist — `Runtime::magnify_event`, `rotate_event`, `smart_magnify` (`$R/crates/rune/src/runtime/input/api.rs:125-129`), `El::on_magnify`/`on_rotate` (`runtime/input/gesture.rs:178-190`), `MagnifyEvent`/`RotateEvent` — but their *sources* are trackpad pinch and Ctrl+wheel (`$R/crates/rune/README.md:519-520`; `gesture.rs:197-212` `pinch_wheel`). There is no `touch_machine.rs` in the pinned `runtime/input/` directory and no `WheelEvent::touch` field. Inference: a two-finger touch gesture cannot reach these handlers at this rev; an embedder would have to recognise gestures natively and call `Runtime::magnify_event`/`rotate_event` themselves, while also cancelling Rune's started touch (`TouchPhase::Cancelled`) — exactly the workaround described in upstream issue #2214.

**Stylus/pressure (fact + inference).** Vendored winit reports `Force::Normalized(pointer.pressure())` per pointer (`$R/vendor/winit/src/platform_impl/android/mod.rs:413-418`), but Rune's `touch_core_at` (`$R/crates/rune/src/window.rs:720-728`) forwards only id/phase/x/y/time — `force` is discarded. No tilt/stylus API found. Inference: no stylus pressure support reaches Rune views.

**IME (fact).** Rune's runtime accepts `Ime` events: `Runtime::ime(Ime)`, `finish_composition()`, key/paste paths (`$R/crates/rune/src/runtime/input/api.rs:176-189`), `App::on_ime` and `.ime_cursor()` (`$R/crates/rune/README.md:1730-1737`), `Ime::Preedit`/`Ime::Commit`/`Enabled`/`Disabled` documented at lines 1732-1735. However, vendored winit's Android implementation emits **no** `WindowEvent::Ime` (zero `Ime::` matches in `platform_impl/android/mod.rs`) and its `set_ime_cursor_area`/`set_ime_purpose` are no-ops (lines 916, 926). `set_ime_allowed` merely calls `show_soft_input`/`hide_soft_input` (lines 918-924). Inference: soft-keyboard text cannot reach a Rune `TextEdit` on Android at this rev without a custom `InputConnection` bridge calling `Runtime::ime(...)`.

**`Key::to_text` (fact).** There is no `Key::to_text` method on Rune's `Key` (`$R/crates/rune-edit/src/keys.rs:116`). `KeyEvent::text` is documented as winit's `logical_key.to_text()` (`$R/crates/rune/src/window/keys.rs:90`), and the layout-aware supplement `text_with_all_modifiers()` is compiled only for macOS/Windows/Linux (`keys.rs:93-99`). Typed text on Android would therefore arrive as `Key::Text` or `Ime::Commit` injected by a host, not via a `to_text` API.

**Text selection (fact).** Selection reading/commands exist generically (`$R/crates/rune/src/runtime/input/api.rs:438-453`; `$R/crates/rune/README.md:1690,1711,1929-1930`), but there is no Android selection UI (handles, loupe, edit menu) in the pinned tree.

**Clipboard (fact).** `$R/crates/rune/src/clipboard/native.rs:52,60` makes the clipboard worker return `None::<Board>` on Android/iOS; `clipboard.rs:246` and README line 1831 document that portable clipboard generation counters are unavailable there. `Runtime::paste(text)` / `paste_content` remain available (`api.rs:187-189`) for app-supplied text.

### 3. Rendering

**Backend (fact).** `$R/crates/rune-gpu/src/backend.rs:1-10,26-27` scopes Rune's `GpuBackend` choice to Apple; elsewhere wgpu picks a backend. Vendored wgpu-hal supports Vulkan on Android (`$R/vendor/wgpu-hal/src/lib.rs:80`) and GLES/EGL with `RawWindowHandle::AndroidNdk` (`$R/vendor/wgpu-hal/src/gles/mod.rs:4`; `gles/egl.rs:936-937,1259,1310`). Inference: Vulkan-first with GLES fallback is available *in the dependency*, but Rune has no code selecting or configuring it for Android.

**Surface (fact).** `$R/crates/rune/src/window/surface/native.rs:126` defines the catch-all `Native` stub for `not(macOS, Windows, unix-not-ios-not-android)` — i.e. Android lands in the stub. No `ANativeWindow`/`RawWindowHandle::AndroidNdk` handling was found in `$R/crates/rune/src/window/surface*`. Upstream's `LayerHost::from_native_window` (ANDROID.md) is absent; pinned `LayerHost` only has `from_core_animation_layer` (`$R/crates/rune/src/platform/embed.rs:205,218`).

**FX compositor (fact).** No `android` references in `$R/crates/rune-fx/src`. Rune's effect slots are renderer-side passes (`$R/crates/rune/README.md:272-282`); inference: platform-independent, would need an Android surface to draw into, no Android-specific blocker found.

**HDR / swapchain (fact).** No HDR or Android swapchain configuration found in `$R/crates/rune/src`, `rune-gpu/src`, or `rune-fx/src`; `render/layers.rs:12` only notes that linear premultiplied intermediates preserve HDR colours generically.

**Redraw/battery (fact).** `$R/crates/rune/src/window.rs:570-582` sets `ControlFlow::Poll` while animating, else `Wait`/`WaitUntil(deadline)`; `window.rs:642-652` documents "covered" windows (occlusion, minimised, drawable refused as occluded) stopping drawing; `window/host/lifecycle.rs:397,441` paces hidden windows by `HIDDEN_REFRESH` and requests redraws only when stale. No Android-specific Doze/foreground policy found.

### 4. UI / layout primitives relevant to phones

**Responsive sizing (fact).** Taffy-based flex/grid/block layout with `.w_full()`/`.h_full()`, `.pin(..)`, `.absolute(..)`, `.anchored*`, `.sticky_*` and anchored-fit clamping to small windows is documented at `$R/crates/rune/README.md:34-46`. These are window-size-relative and would work on a phone-sized surface.

**Safe areas / insets (fact).** `Cx::safe_area()` (`$R/crates/rune/src/runtime/cx.rs:124-127`) returns web insets only on wasm (`platform/web.rs:35` sets them) and `[0.0; 4]` on every native target, including Android. No `Cx::keyboard_inset()` exists in the pinned tree (zero matches). No status-bar/cutout source exists.

**Orientation / resize (fact).** Generic `WindowEvent::Resized` and `ScaleFactorChanged` handling exists (`overlay/any_host.rs:264-266` calls `core.rescale`), but no orientation API or system rotation reader in Rune crates. Vendored winit imports `ConfigurationRef` (`platform_impl/android/mod.rs:7`) but Rune doesn't consume configuration changes.

**Fonts / text scaling (fact).** `rune-text` returns no system fonts on Android (`$R/crates/rune-text/src/fonts/system_fonts.rs:26-27`, `installed.rs:52`); README line 1575 says `installed_families()` "returns `&[]` on web/Android" and app-provided family names should be passed straight to text. The default `embedded-fonts` feature bundles Inter (`$R/crates/rune/Cargo.toml:10-12`). No system font-scale/200% text-size API found.

**Themes / dark mode (fact).** `AppSpec::color_scheme` / `AppHandle::set_color_scheme` exist (`$R/crates/rune/src/app.rs:379-392,1107-1111`), with `Env { system_dark, scale }` used throughout (`app/tests.rs:181`, `memo.rs:229`). On native, the system dark value is read by platform-specific modules (e.g. `platform/portal_appearance.rs:195` on Linux); none for Android at this rev, so an app would have to supply it.

**Accessibility labels/help (fact).** Generic ARIA-like a11y setters live in `$R/crates/rune/src/el/a11y.rs:385-393` (`.orientation`, `.role`, `.label`, etc.), the tree is built into AccessKit nodes (`a11y/node.rs:252-255`), and help/tooltips are available (`README.md:2078-2090`). No Android adapter at this rev.

### 5. Tooling, docs, examples, upstream history

**Pinned rev (fact).** `$R/.github/workflows/` contains only `file-size.yml`, `macos-tests.yml`, `site.yml`, `www.yml` — no `android.yml`. `$R/examples/` has no `android-*` crate. No `cargo-ndk`, `aarch64-linux-android`, `AndroidManifest.xml`, or `android_main` references anywhere in Rune's own (non-vendor) files; the only `aarch64-linux-android` match is vendored winit's docs.rs target list (`$R/vendor/winit/Cargo.toml:62`). `$R/PLAN.md:222` lists Android's `InputConnection` as a *target*, alongside `NSTextInputClient`/`UITextInput`/TSF — not implemented.

**Upstream (fact, post-pinned).** The Android series landed quickly after 2026-11-27:

- **2026-11-27 — PR #2662** (https://github.com/anomalyco/rune/pull/2662): enable `winit/android-native-activity` on Android, gate `libc::getloadavg`, add `.github/workflows/android.yml` cross-check for `aarch64-linux-android`/`x86_64-linux-android`, fixes issue #2647.
- **2026-11-28 — commit `2f15e4a9`**, PR #2689 (https://github.com/anomalyco/rune/commit/2f15e4a906489e6d6c84498fd1c01d819132466e): "add S1 native host (RuneView, LayerHost, insets, back)".
- **2026-11-28 — PR #2705 / issue #2700**: no-op `android_main` symbol so winit's `NativeActivity` glue links; `scripts/check_android_so.py` verifies `.so` symbols.
- **2026-11-28 — PR #2712 / issue #2691**, **#2719 / #2693**, **#2716 / #2694**: `RuneInputConnection`, preedit/commit, text queries/recomposition, password/EditorInfo mapping, keyboard restore.
- **2026-11-28 — PR #2713 / issue #2697**: TalkBack via `accesskit_android` 0.9.1 with 100 ms scroll pacing.
- **2026-11-28 — PR #2710** (clipboard), **#2711** (Storage Access Framework document picker), **#2720** (Back/insets/action bar), **#2728** (`android_main!` under `forbid(unsafe_code)`).
- **2026-12-01 — commit `aa6d3c49`** (https://github.com/anomalyco/rune/commit/aa6d3c4968b8bf094054b74c624f5af5d7d85f40): translucent surfaces via `WindowOptions::transparent`.
- **2026-12-02 — PR #3249**: Android-only `HostRuntime` compile fixes from #3247.

Touch gestures arrived just after the pinned rev too: PR **#2248** (2026-11-25, two-finger pinch → `El::on_magnify`) and **#2261** (2026-11-25, two-finger pan → `El::on_wheel` with `WheelEvent::touch`, rotate → `El::on_rotate`) — both merged after 68d1f4dc. Issue **#2649** (Android S2 touch, 2026-11-28) forwarded `MotionEvent` pointers and historical samples and added `Runtime::set_touch_long_press` + `touch_controls`/`hover_none` on Android; its notes say pinch and fling parity were *not* checked in that slice.

Known upstream bugs relevant to mobile (all post-pinned): issue **#3229** (Android `RuneView`: pinned/centred modal scrim with a child column does not lay out), issue **#3015** (Android Chrome WebGL2 text glyph corruption — web path, not native), issue **#110** (open: WCAG 2.1 A/AA audit on iOS/Android, text input/autofill/font scaling requirements).

---

## Not in pinned rev but available upstream/newer

All of the following are **upstream `dev`, not in 68d1f4dc**, sourced from https://raw.githubusercontent.com/anomalyco/rune/dev/ANDROID.md and the linked PRs/issues above:

- **Native Android host:** Kotlin `dev.rune.RuneActivity` / `RuneView` owning a `SurfaceView` + `Choreographer`, driving `rune::embed::LayerHost` over `ANativeWindow` via JNI — explicitly "without `winit`'s event loop at runtime". Rust side: `crates/rune/src/platform/android/{machine,host,logcat}.rs`, `rune::android_main!(start)` macro, `JNI_OnLoad` registration.
- **Surface lifecycle:** `LayerHost::from_native_window`, `detach_surface`/`attach_native_window` keep `Runtime`, app state and GPU across Home/return; `surfaceDestroyed`/`surfaceCreated` trips and rotation handled in a pure state machine; `wgpu::Limits::downlevel_defaults()` auto-selected for 16 KiB uniform-buffer adapters (Android GLES), supporting Vulkan and GLES.
- **Insets & keyboard:** hardware bars/cutouts → `Cx::safe_area()` (`[top, right, bottom, left]` in dp); soft-keyboard overlap → `Cx::keyboard_inset()` (dp from bottom); recommended pattern `cx.safe_area()[2].max(cx.keyboard_inset())`; focused fields auto-scroll above the keyboard. `SOFT_INPUT_ADJUST_NOTHING` on the Activity.
- **Back navigation:** system Back sends `Key::Escape` through a synchronous zero-dt frame and consults `take_key_consumed()`; consumed keeps the Activity open, unconsumed delegates to Android (task-root activities move to back, preserving state).
- **Input:** `RuneView.onTouchEvent` forwards every pointer and batched historical samples; Android long-press timeout fed via `Runtime::set_touch_long_press`; `touch_controls`/`hover_none` enabled on Android; two-finger pinch/pan/rotate reach `on_magnify`/`on_wheel`/`on_rotate`.
- **IME/text:** `RuneInputConnection` implements `commitText`, `setComposingText`, `finishComposingText`, `deleteSurroundingText`, `sendKeyEvent`, editor action, plus `getTextBeforeCursor`/`getTextAfterCursor`/`getSelectedText`/`getExtractedText`/`setComposingRegion` over a bounded paragraph window with UTF-16/surrogate-safe offsets; Gboard suggestions and recomposition verified on an API 35 emulator and a Xiaomi 14. `InputMode`/`secure`/`single_line` map to `EditorInfo`/`inputType` (password, PIN pad, email, URL, numeric, search).
- **Clipboard/files:** `RuneClipboard`/`RuneClipboardProvider` (plain text, HTML, sensitive secrets, revisions, image paste/copy via unexported provider); `Tx::pick_file(s)`/`pick_save_file` via Storage Access Framework and `FileHandle::from_provider`; path-based dialogs refused on Android.
- **A11y:** TalkBack through `accesskit_android`, touch exploration, per-role `screenReaderFocusable`, 100 ms scroll pacing.
- **Transparency:** `WindowOptions::transparent`, translucent swapchain alpha modes (Vulkan: PreMultiplied/PostMultiplied/Inherit; GLES premultiplied EGL), `setZOrderOnTop`/`setZOrderMediaOverlay`.
- **Tooling/docs/examples:** `ANDROID.md`, `scripts/android-run.sh --build-only --abi x86_64|arm64-v8a` (no Gradle; aapt2/d8/zipalign/apksigner + kotlinc + keytool), `.github/workflows/android.yml`, `examples/android-hello`, `examples/android-gallery`, `scripts/check_android_so.py`.
- **Roadmap language:** `$R/PLAN.md:418` mentions "Android's resampling constants" as a target for late-latched input; not present at pinned rev.

**Caveat (fact from upstream reports):** much of this was verified by host tests, cross-compilation, Kotlin/APK build and some emulator/device runs, but several PRs explicitly state "not run on a physical Android device" for the exact change; the emulator pass in issue #2700 covered insets, rotation, dark mode, Back and Home/return only.

---

## Blockers / upstream dependencies

1. **No Android shell at pinned rev** — `android_main`, JNI bridge, `RuneActivity`/`RuneView`, `LayerHost::from_native_window` all post-date the pin (issue #2689 / ANDROID.md). This is the primary blocker; everything else is downstream of it.
2. **winit feature + `AndroidApp` wiring** — Rune must enable an activity feature (`PR #2662`) and pass `AndroidApp` to the event loop; upstream ultimately bypasses winit's loop entirely for its native host.
3. **Surface creation** — no Rune-side `ANativeWindow` surface path at the pin (`window/surface/native.rs:126` stub); Android GLES/Vulkan capability lives only in vendored wgpu-hal.
4. **Input** — single-finger only; multi-touch gestures (#2248/#2261), Android touch forwarding and system long-press (#2649) landed after the pin. Pressure/stylus never enters Rune (`window.rs:720-728`).
5. **Text input** — no Android `InputConnection` at the pin; IME events and key mapping require upstream #2712/#2719/#2716.
6. **Safe areas / keyboard inset** — `Cx::safe_area()` is web-only and native returns zeros (`runtime/cx.rs:124-127`); no keyboard inset. System dark-mode source absent.
7. **Clipboard / files / Back** — native clipboard is a no-op (`clipboard/native.rs:60`), no document picker, no Back routing at the pin.
8. **A11y** — no Android AccessKit adapter (`crates/rune/Cargo.toml:85`); TalkBack is upstream #2713. Open issue #110 keeps WCAG compliance as an explicit requirement.
9. **Fonts** — no Android system-font discovery (`system_fonts.rs:26-27`); apps must supply fonts (embedded Inter is the default fallback).
10. **Tooling** — no Android CI/examples/docs/scripts at the pin; available upstream only.
11. **Known rough edges upstream** — issue #3229 (pinned modal + child column not drawing on `RuneView`), issue #3015 (WebGL2 text glyph loss on Android Chrome), autofill explicitly deferred in #2716, Samsung Keyboard/CJK/voice input not checked in #2691/#2693.

---

## Open questions

- **Does pinned Rune literally compile for `aarch64-linux-android`?** Inference only: upstream PR #2662 says it fixed Android type-check gaps after this rev, so likely no — but no cross-compilation was run for this research. No definitive statement.
- **What happens at runtime if `App::run` is called on Android with no `with_android_app`?** Not verified; winit's documented requirement (`vendor/winit/src/event_loop.rs:101`) suggests an error/panic or unusable loop.
- **Stylus/pen:** winit's Android backend reports pen pointer types/pressure; Rune drops force. Whether Rune exposes pen-specific hover/tool APIs elsewhere was not exhaustively verified (none found).
- **Font scaling / 200% text:** no `font_scale` API found; whether `Env::scale` is ever fed anything other than `window.scale_factor()` on a phone is unverified.
- **HDR/swapchain:** no Android-specific HDR code found; whether wgpu's Vulkan/GLES defaults produce an HDR-capable surface on modern Android is unverified.
- **Upstream current state:** the `dev` branch moves daily; issue/PR data was read as of 2026-12-03, later changes (e.g. fixes to #3229/#3015) may exist.
- **`rune-fx` compositor on Android:** no Android references found; behaviour/performance with a real `ANativeWindow` surface is unverified.
- **Battery/perf:** no measurements for Android; Rune's generic redraw/occlusion logic exists but no device data.

---

## Sources inspected

All local citations below are from the pinned checkout at `/home/ret/.cargo/git/checkouts/rune-c9b805e9ed8a3730/68d1f4d` (rev `68d1f4dc45d3d5f08612e2a463a43c9e9b76432e`, commit 2026-11-24 17:19 -0600). Other local checkouts (`1ab171d`, `26769da`, `3ff3cc6`, `424e0f5`, `b39c24f`, and `rune-b39-cd18f4d93bea3a72`) were checked: their HEADs are dated 2026-11-06…11-22, i.e. older than the pin, and were not used as newer evidence.

**Pinned Rune — build/entry/platform:**
- `crates/rune/Cargo.toml` (lines 10-12, 81, 85, 95, 112, 132, 136, 171)
- `crates/rune/src/window/event_loop.rs` (132-170)
- `crates/rune/src/app.rs` (121, 184, 379-392, 933, 1107-1111)
- `crates/rune/src/window.rs` (82, 161, 316, 425-470, 570-582, 642-652, 709-736)
- `crates/rune/src/window/host/events.rs` (559); `window/host/app.rs` (157); `window/host/lifecycle.rs` (397, 441)
- `crates/rune/src/window/surface/native.rs` (72, 126); `window/surface/corners.rs`, `window/surface/win.rs`
- `crates/rune/src/overlay/{options,placement,xwayland,any_host,input,lifetime,draw,frame}.rs` (Android `cfg` exclusions)
- `crates/rune/src/platform.rs` (2-46); `platform/web.rs` (27-35)
- `crates/rune/src/platform/embed.rs` (205, 218)
- `crates/rune/README.md` (34-46, 90-114, 316-372, 519-520, 571-573, 640-642, 1575, 1619-1620, 1690-1737, 1831, 1929-1930, 2078-2090)
- `PLAN.md` (34, 222, 418, 550, 602); `CHANGELOG.md` (320); `changelog/unreleased/2026-10-30-ios-embed.md`

**Pinned Rune — input/IME/clipboard:**
- `crates/rune/src/runtime/input/touch.rs` (1-30, 115, 128, 299); `runtime/input/api.rs` (120-190, 438-453); `runtime/input/gesture.rs` (178-212)
- `crates/rune/src/window/keys.rs` (80-105); `crates/rune-edit/src/keys.rs` (116)
- `crates/rune/src/clipboard.rs` (246); `clipboard/native.rs` (52, 60, 76); `clipboard/content.rs` (159)
- `crates/rune/src/runtime/cx.rs` (124-127)

**Pinned Rune — rendering/text/a11y/tooling:**
- `crates/rune-gpu/src/backend.rs` (1-27); `crates/rune/src/render/layers.rs` (12)
- `crates/rune/src/a11y/node.rs` (252-255); `el/a11y.rs` (385-393)
- `crates/rune-text/src/fonts/system_fonts.rs` (17-27); `fonts/system_fonts/installed.rs` (52)
- `crates/rune/src/app.rs` (color scheme), `el/tx.rs` (472-528)
- `$R/.github/workflows/` (directory listing); `$R/examples/` (directory listing); `$R/scripts/` (directory listing)

**Vendored dependencies (pinned):**
- `vendor/winit/src/platform/android.rs` (1-70); `platform_impl/android/mod.rs` (381-418, 916-926); `src/event_loop.rs` (101); `Cargo.toml` (71-72, 411, 414); `build.rs` (10-21); `src/changelog/v0.30.md` (244-245)
- `vendor/wgpu-hal/src/lib.rs` (80); `gles/mod.rs` (4); `gles/egl.rs` (114, 147-149, 936-937, 1259, 1310); `Cargo.toml` (267, 361, 365)

**Upstream (URLs, read 2026-12-03):**
- https://raw.githubusercontent.com/anomalyco/rune/dev/ANDROID.md
- https://api.github.com/repos/anomalyco/rune/commits?path=ANDROID.md (commits `2f15e4a9`, `aa6d3c49`, `bda992e9`, `cb1c7911`, `7c99c4ff`, `3f986d2a`)
- https://github.com/anomalyco/rune/pull/2662, /2713, /2712, /2719, /2716, /2711, /2728, /2720, /2705, /2248, /2261, /3249, /3036
- https://github.com/anomalyco/rune/issues/2649, /2691, /2693, /2694, /2697, /2700, /2647, /110, /2214, /2223, /3229, /3015
- https://github.com/anomalyco/rune/blob/dev/PLAN.md

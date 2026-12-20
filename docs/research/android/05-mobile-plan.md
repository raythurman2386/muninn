# Mobile plan: native Android + PWA — scope and stages

**Status:** the staged work has landed through 0.17.2: the Rune pin, installable PWA, native Android host, Drive sync and AAB release are done. Remaining parity gates are tracked in `06-parity-status.md` and issue #358. Compiled **2026-12-03** from the four research docs in this directory (`01`–`04`) and a ripwire task/seam map of the workspace. This document is kept for decision provenance, not as a current task list.

**Superseded on one point (2026-12-19, #481):** the view-only phone Board exception in this plan was replaced by touch-first Board editing using the shared touch chrome (wrapped toolbar, palette, selection actions, text Done, finger-size handles and long press). The plan below is kept as decision provenance.

**Interpretation of "full parity unless otherwise noted":** all five core surfaces on phone (Board view-only per the explicit exception, superseded by #481: touch-first Board editing shipped), all 16 comfort criteria in `04` as launch gates — including TalkBack and the 360 dp floor — Android only, no iOS. Sync provider priority: Drive required, Tailscale desirable, GitHub optional; Drive-only is the fallback if the other two blow the scope. Correct this reading if it is wrong.

## Decisions applied

| # | Decision | Consequence |
|---|---|---|
| 1 | Native Android **and** PWA if the latter is not much more of a stretch | PWA is the cheap second door: it reuses `muninn-ui`, its vault/sync seams have already landed, and it validates phone UI without an APK. Do it after the shared UI work, before native packaging. |
| 2 | App-private default **plus a user-chosen local SAF tree vault** (revised 2026-12-13) | Tester feedback: desktop-style "open a folder you own" is wanted on Android. Keep the app-private vault and its POSIX guarantees as the default; add export/import first, then a local-only `ACTION_OPEN_DOCUMENT_TREE` vault as an opt-in. Existing Drive sync remains the cloud answer — no cloud SAF vault, no `MANAGE_EXTERNAL_STORAGE` in the Play build. See the umbrella issue for stages and gates. |
| 3 | Board comfortably viewable, read-only | **Superseded 2026-12-19 by #481:** phones and touch tablets now share touch-first Board editing (wrapped toolbar, palette, selection actions, text Done, finger-size handles and long press). The historical decision was pan/zoom, shape/label inspection and note-link opening; no drawing, editing, handles or palette on phone. Kanban stays fully editable. |
| 4 | Drive sync on mobile; Tailscale and GitHub if scope allows | Drive client is already shared `any(native, web)` (`docs/web.md:322-330`); the PWA has Drive sync today through GIS. Native Android needs a credential backend and an auth entry point. Tailscale's host role stays a desktop door (`docs/web.md:400-414`). |
| 5 | Full parity unless noted | TalkBack is a launch gate; 360 dp is the floor; 200%-scale reflow, IME-safe caret, no-loss backgrounding and offline writes are acceptance criteria (`04`, C1–C16). |
| 6 | Android only | No iOS host work; keep Rune changes upstream-compatible so iOS can follow later. |

## Feasibility verdict

**The PWA is not a big stretch — it is the lower-risk half of the plan.** `docs/web.md` records that the shared UI, OPFS vault, Web Locks, Drive GIS sync, GitHub PAT sync and worker sync are already implemented; the remaining work is a manifest + service worker, storage-eviction UX, a mobile IME pass and a Tailscale parity decision. Those are slices 7 and 10 plus verification, not a second UI rewrite.

**The native APK is the expensive half**, but Rune upstream now supplies the framework pieces (`01`, upgrade section): activity/JNI host, touch and gestures, InputConnection/IME, insets, clipboard, TalkBack via `accesskit_android` and SAF document pickers. What remains is Muninn-side: credentials, storage root/lifecycle wiring, auth entry point, packaging/CI and device verification.

The two paths meet in one shared workstream — **make `muninn-ui` touch- and phone-ready** — so doing the PWA first is not a detour: it de-risks the native build by exercising the same UI at phone widths with cheap browser iteration.

## Stages and gates

Each stage ends with a gate. A failed gate stops the next stage; nothing is implicitly accepted.

### Stage 0 — Rune upgrade gate (prerequisite for native; PWA can start in parallel)

**Goal:** move the four pinned Rune crates to an Android-capable SHA without regressing desktop/web.

- Pin floor: `99811fa653d3` (2026-11-28, PR #2728: `android_main!` under `forbid(unsafe_code)`); prefer `f3e914e863b5` (post-#3249 Android compile fix). Never pin between `b7c08e2aef47` and `f3e914e863b5`. No tags exist — pin by SHA (`01`, §1).
- Files: `Cargo.toml:56-61` (four revs together), `Cargo.toml:72-92` + `vendor/` (five changed patches: winit, accesskit_macos, wgpu-hal, accesskit_atspi_common, sctk-adwaita), `scripts/use-local-rune.sh:11,28-40`, pin references in `CONTRIBUTING.md`, `scripts/web-build.sh`, `docs/i18n.md`, `docs/windows-distribution.md`.
- Known source breaks to fix: `PhysicalInput` no longer `Copy` + `Key` gains fields (only `PhysicalInput::Modifiers` literals in `crates/muninn-ui/tests/{board_edit,board_note_link,kanban_archive}.rs` — likely fine, compile-check); `Fx`/`FxLayer` no longer `Copy` (`crates/muninn-app/src/fx.rs:213-216`).
- **Gate:** `cargo check --all-targets` desktop, `cargo xtask wasm-check` (mirrors CI), full desktop/web test suite, re-run `scripts/ui-smoke.sh` and the a11y tree pass. Record any behaviour change from Rune's post-pin input routing fragments (`01`, §2).
- **Risk owner:** Rune upstream for host/IME correctness; Muninn for re-vendoring and regressions. No stable tag means `dev` can break Android again (#3247 → #3249).

### Stage 1 — Shared phone UI (benefits both targets; largest UI workstream)

**Goal:** satisfy C1–C11 and C16 in `muninn-ui`, with Board in view-only mode on phone (superseded by #481: touch Board editing landed).

- Shell: replace the `840×560` floor (`crates/muninn-app/src/main.rs:153-160`, `crates/muninn-ui/src/state.rs:1242-1243`) with a target-aware floor; add a compact breakpoint producing 3–5 bottom-nav destinations, a note list screen, a sheet for links/backlinks and an overflow menu. Existing desktop breakpoint logic lives at `view.rs:32-33,377-385,4911-4995,5121-5198`; extend it, do not fork a second UI (`02`).
- Touch targets and commands: raise Board tool buttons (30pt), palette swatches (24pt), Kanban and graph handles (8–30pt); add visible equivalents for chords and right-click actions (`keys.rs:16-201`, `view.rs:3333-3448`, `board_edit.rs:31-57`). Use Rune's post-upgrade long-press/secondary-press path where available; never make a gesture the only route.
- Input/IME: gate `[[` completion, list continuation and Tab handling around composition (`view.rs:5303-5331`, `state.rs:3002-3110`); consume `Cx::safe_area()` / `Cx::keyboard_inset()` on Android and keep caret + completion + toolbar visible (`01`, §new APIs). Board text commits via a Done button, not an in-canvas field (`board_text.rs:363-402`).
- Board read-only: hide editing tools and palette on phone; keep pan/zoom (reuse `on_magnify` at `board_view.rs:1485-1497`), tap-to-inspect, and note-link opening. Preserve file bytes: a phone session must never write `.excalidraw`. **(Superseded by #481: phone Board edits through the shared touch controls and writes through the existing save/recovery guards.)**
- TalkBack: named controls for every interactive element; custom actions for drag-only flows (C9); verify with the existing a11y checklist harness extended by a speech column (`docs/a11y-checklist.md`, `04` C9).
- Seams to test explicitly (ripwire reports these cross-directory edges as untested): `muninn-ui` ↔ `muninn-core` (288 untested edges), `muninn-ui` ↔ `i18n` (354), `muninn-ui` ↔ `sync` (172). New mobile seams must land with tests at the boundary, especially around `State::new`/`with_settings` (`state.rs:1017,1058`) where native sync and paths are configured.
- **Gate:** geometry harness at 360/390/430 px in both orientations (`crates/muninn-ui/tests/text_geometry.rs:1-10,36`), smoke harness extended with touch/sheet/tree assertions (`scripts/ui-smoke/harness.py`), TalkBack walkthrough, 200% text-scale pass, and desktop regression suite. C1–C11 + C16 all pass.
- **Risk owner:** Muninn-UI, with Rune upstream only if a missing primitive blocks a criterion.

### Stage 2 — PWA completion (small incremental cost)

**Goal:** installable, offline-capable mobile web app with Drive sync and eviction honesty.

- Add manifest + service worker to the slice-7 static image (`docs/web.md:191-200`, `web/nginx/`); keep COOP/CORP and Google popup CSP from slice 9.
- Storage-eviction UX (`navigator.storage.persist()` already present in slice 6): surface an export prompt before eviction; document origin-private credential storage (already in `web_sync.rs` module docs).
- Run the stage-1 mobile UI through the PWA at phone widths; this is the cheap verification bed for IME, insets and TalkBack before hardware.
- Tailscale: document "desktop-only door" explicitly in the web Sync tab rather than leaving it an open question (`docs/web.md:400-414`).
- **Gate:** installable PWA on a phone browser, airplane-mode write round-trip survives reload, Drive connect/sync works, two-tab lock assertion, IME test (C4/C16), lighthouse-ish startup/frame check (C12).
- **Risk owner:** Muninn web slices; no Rune pin needed beyond stage 0's compatible rev.

### Stage 3 — Native Android host

**Goal:** an APK/AAB that opens an app-private vault and uses Muninn's existing engine.

- New Android host crate (e.g. `crates/muninn-android`) using Rune's `android_main!` with the stage-0 pin; Kotlin `Activity`/`RuneView` glue from Rune's upstream `ANDROID.md`; route `onPause`/`onStop` to the same flush used by `on_close` (`crates/muninn-app/src/main.rs:162-191`, `crates/muninn-ui/src/state.rs:4396-4418`) — never rely on `onDestroy`.
- Vault root = app-private POSIX dir; keep `FsStore`, atomic writes, 1.5 s watcher and file lease. Point state/config homes at the app sandbox — today they are XDG env vars (`settings.rs:1110-1152`, `recovery.rs:448-455`). Add visible export/import (zip) so notes are not trapped in the sandbox, and say plainly that uninstall deletes the folder (`03`, §1).
- Credentials: implement `CredentialStore` over `keyring-core` + Android Keystore-backed store (keyring v1 has no Android backend — `03`, §2); init JNI context from the Activity. Biometric *note* unlock is explicitly out of scope (envelope v2 is password-derived).
- Sync: Drive first — shared `drive.rs` client, GIS-style auth via Custom Tab / Android intent with an activity-result callback (the loopback + `xdg-open` path in `auth.rs:20-74,204-255` cannot work as-is), tokens in Keystore, native worker via `muninn-sync`. GitHub PAT entry is a small follow-up if scope allows; no Tailscale host role, no background sync service in v1 (both documented).
- App integration: share/import intents, no tray/autostart/self-update; store-managed updates. Play requirements: target API 36, 16 KB alignment, AAB + upload key, cargo-ndk/NDK r28+, Rust 1.99 (`03`, §build and §5).
- **Gate:** C12–C15 on a low-end device; force-stop/resume data-loss test (C14); Drive sync round-trip; Play/16 KB compliance check.
- **Risk owner:** Android integration; Rune upstream for host/IME correctness and open issues #3229/#3015/#110.

### Stage 4 — Parity close-out

- Verify every C1–C16 criterion on both targets, record evidence in `docs/a11y-checklist.md` and a new mobile checklist.
- Tailscale (relay or documented desktop-only), GitHub provider on native, and any deferred Rune upstream fixes (#3229 scrim, #3015 web glyphs) are explicitly stretch items — not gates.
- Freeze the Rune SHA for release; re-run stage-0 gate on any move.

## Open scope questions (do not block stage 0)

1. "Full parity" interpreted as all 16 criteria as launch gates — confirm TalkBack and 360 dp are indeed launch gates rather than P1.
2. GitHub on native: cheap PAT form, or drop for v1?
3. Is sideload-only acceptable while the AAB/Play signing path is built, or must the first artifact be Play-ready?
4. Export/import format for the app-private vault: zip of the vault folder, or reuse the existing web transfer path?

## Sources

`docs/research/android/01-rune-android-capabilities.md`, `02-muninn-mobile-readiness.md`, `03-android-platform-integration.md`, `04-mobile-ux-requirements.md`; `docs/web.md`, `docs/a11y-checklist.md`, `ARCHITECTURE.md`; ripwire `--pack-task` and `--seams` maps of the workspace (2026-12-03).

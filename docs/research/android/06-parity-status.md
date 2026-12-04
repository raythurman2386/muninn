# Mobile parity status — 2026-12-03

This records what the stacked mobile PRs have actually landed and what still
needs a device or a further slice. It is a status document, not a promise.

## Stack

| PR | Branch | Content |
|---|---|---|
| #359 | `mobile/00-research` | Five research docs and the staged plan |
| #360 | `mobile/01-rune-upgrade` | Rune `f3e914e`, re-vendored patches, three upgrade regressions fixed |
| #361 | `mobile/02-phone-shell` | Compact shell below 600 pt: drawer, bottom bar, responsive padding |
| #362 | `mobile/03-touch-targets` | Phone Board is view-only; large pan/fit controls; no file writes |
| #363 | `mobile/04-visible-actions` | Note/folder overflow buttons; safe-area and keyboard insets |
| #364 | `mobile/05-pwa` | Installable offline PWA; app-shell service worker; eviction notice |
| #365 | `mobile/06-android-host` | Native `cdylib` host, app-private vault, Kotlin host, APK build script |

## Comfort criteria (from `04-mobile-ux-requirements.md`)

| ID | Criterion | Status |
|---|---|---|
| C1 | One-handed reach of destinations | Bottom bar landed; needs thumb-reach review on device |
| C2 | ≥48 dp targets | Bottom bar, drawer controls and overflow landed; Kanban/graph small targets remain desktop-size in compact view |
| C3 | No hover-only actions | Note/folder menus reachable by overflow; graph/kanban hover states still need a tap equivalent |
| C4 | IME never covers focused field | Insets wired into root/main; needs device verification with a real soft keyboard |
| C5 | No horizontal scrolling | Editor/reader padding and completion/palette widths landed; Kanban lanes still scroll horizontally by design |
| C6 | 200 % text scaling | Not verified; Rune's `system_text_scale()` hook is available but unused |
| C7 | Orientation/resize survives | Rune host handles resize; Muninn state restore not device-tested |
| C8 | Safe areas / gesture insets | `Cx::safe_area()` / `keyboard_inset()` wired; gesture-nav conflict not device-tested |
| C9 | TalkBack core flows | Named controls landed; no speech pass yet |
| C10 | Dark mode / system theme | Existing theme system; phone-specific contrast not re-tested |
| C11 | Reduced motion | Existing suite passes on the new Rune pin |
| C12 | Smooth interaction | Not measured; needs Macrobenchmark/FrameTimeline |
| C13 | Offline write path | PWA service worker + OPFS landed; airplane-mode check pending |
| C14 | No data loss on backgrounding | Existing autosave/recovery; Android `onStop` flush not wired |
| C15 | Battery-neutral background | No background service exists; compliant by construction |
| C16 | Accessible text input | Rune InputConnection works upstream; composition/CJK not device-tested |

## Known gap: Android sync

The Android host currently links `muninn-ui` without its `native` feature, so
it has no sync transports, no credential backend and no OAuth entry point.
The shared Sync tab is the web twin (GitHub PAT / Drive) but has no runner on
Android. This is a deliberate slice boundary, not a claim of parity.

To close it:

1. Add an Android `CredentialStore` over the app-private sandbox (Android
   Keystore via JNI is preferred; a mode-0600 file is the minimal fallback).
   `keyring` v1 cannot be used — it returns `Error::Invalid("platform")` on
   Android (`03-android-platform-integration.md`, §2).
2. Wire a Custom Tab / intent OAuth callback through `RuneActivity` into a
   native sync runner that calls `muninn_sync::run_sync_with_parts` with a
   `VaultStore` over the app-private vault.
3. Drive first; GitHub PAT entry is a small follow-up. Tailscale's host role
   stays a desktop door.
4. Add no foreground service in v1: sync runs only while the app is open.

This work cannot be compiled or verified in the research environment: no
Android SDK, NDK or `kotlinc` is installed, and OAuth needs a registered
client id. It is the next slice after device verification of #365.

## Verification commands

```sh
cargo run -p xtask -- check
cargo run -p xtask -- wasm-check
bash scripts/web-build.sh muninn-web --out target/web
python3 web/nginx/csp-hash.py --html target/web/index.html --out /tmp/h --check
ANDROID_HOME=... ANDROID_NDK_LATEST_HOME=... scripts/android-build.sh --abi arm64-v8a
```

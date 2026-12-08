# Mobile parity status — 2026-12-07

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
| #391 | `feat/android-drive-sync-ui` | Native Drive sync stack through stage 7: Android client id, Keystore credentials, custom-scheme OAuth, Drive-only Sync tab and runner |
| (stacked) | `docs/android-drive-e2e` | Stage 8 device smoke, docs and the cold-start credential-order fix |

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

## Android Drive sync (2026-12-07)

The original gap (no credential backend, no OAuth entry point and no native
runner) is closed in code. The native host now has:

- an Android Keystore-backed `CredentialStore` (wrapped 32-byte data key, one
  AES-GCM ciphertext file per account);
- ~~a custom-scheme OAuth redirect through `RuneActivity`/`MuninnOAuth` and a
  public-client, secretless code exchange and refresh;~~ **superseded**: stage
  9a (#394) replaced the Connect path with Play services'
  `AuthorizationClient`, which returns the access token on-device with no
  redirect. The older redirect code remains only for the pre-stage-9a flow;
- a Drive-only Sync tab with Connect / Sync now / Cancel / Disconnect; and
- a manual native runner over the same `muninn_sync::run_sync` engine, with no
  foreground service and no background sync.

Device smoke (Pixel 10, Android 17, arm64 release APK signed with the
registered debug key) on 2026-12-07:

- Cold launch: no crash; the first frame is the saved theme surface, not pure
  black.
- Settings > Sync: the Drive-only card renders Connect, Sync now, Cancel,
  Disconnect and a readable status line.
- Disconnect with no token: "Nothing is connected. Local notes were not
  changed."; notes still open with their text intact.
- Fake custom-scheme redirect, pre-stage-9a (`state=bogus`): delivered to the
  running activity without a crash; the UI stayed disconnected and logcat
  carried no token or redirect URI.
- Real Google consent: not attempted; it needs an account on the consent
  screen's test-user list.

**Cold-start credential ordering (fixed in code).** The first device smoke
found that sync hooks were installed during `RuneView`'s `nativeInit()`, before
`RuneActivity` installed the Keystore data key, so Connect reported
"Credentials unavailable" on a cold start. The host now installs the key
before constructing `RuneView` and resolves the credential store lazily on
each operation; unit tests pin both the Kotlin call order and the fail-closed
path when no key is installed. Re-running Connect on the device is pending a
device unlock.

Remaining manual prerequisites:

- register an Android OAuth client for the release/Play app-signing SHA-1 (the
  debug SHA-1 above does not cover a Play-installed build);
- add test users or publish the consent screen, then wait for the new client
  to activate;
- run the real-account walkthrough: Connect, consent, Sync now, Drive round-trip.

The app-private vault and view-only phone Board are unchanged; this closes the
sync gap only.

## Verification commands

```sh
cargo run -p xtask -- check
cargo run -p xtask -- wasm-check
bash scripts/web-build.sh muninn-web --out target/web
python3 web/nginx/csp-hash.py --html target/web/index.html --out /tmp/h --check
cargo test -p muninn-android -p muninn-ui
ANDROID_HOME=... ANDROID_NDK_LATEST_HOME=... scripts/android-build.sh --release --abi arm64-v8a
adb install -r target/android/muninn-android/arm64-v8a/muninn-android-arm64-v8a.apk
```

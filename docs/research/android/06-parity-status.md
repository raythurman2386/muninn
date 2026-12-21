# Mobile parity status — 2026-12-20

This records what the stacked mobile PRs have actually landed and what still
needs a device or a further slice. It is a status document, not a promise.

## Stack

| PR | Branch | Content |
|---|---|---|
| #359 | `mobile/00-research` | Five research docs and the staged plan |
| #360 | `mobile/01-rune-upgrade` | Rune `f3e914e`, re-vendored patches, three upgrade regressions fixed |
| #361 | `mobile/02-phone-shell` | Compact shell below 600 pt: drawer, bottom bar, responsive padding |
| #362 | `mobile/03-touch-targets` | Phone Board was view-only; large pan/fit controls; no file writes (superseded by #481) |
| #363 | `mobile/04-visible-actions` | Note/folder overflow buttons; safe-area and keyboard insets |
| #364 | `mobile/05-pwa` | Installable offline PWA; app-shell service worker; eviction notice |
| #365 | `mobile/06-android-host` | Native `cdylib` host, app-private vault, Kotlin host, APK build script |
| #391 | `feat/android-drive-sync-ui` | Native Drive sync foundation: Android client registration, Keystore credentials, Drive-only Sync tab and runner |
| #392 | `docs/android-drive-e2e` | Drive sync device E2E, cold-start credential ordering, and the setup checklist |
| #394 | `feat/android-authorization-client` | Stage 9a: Play services `AuthorizationClient` bridge and a zeroizing token holder |
| #395 | `feat/android-drive-access-token` | Stage 9b (stacked on #394): access-token-only Connect and renewal, redirect path removed, authorization states rendered, docs settled |

The research/shell stack merged as #366; the Drive stages merged as #395, with
the sign-in-error and release follow-ups landed as #398 and #399. The PR column
keeps the original branch numbers so the individual slices remain traceable.

## Comfort criteria (from `04-mobile-ux-requirements.md`)

| ID | Criterion | Status |
|---|---|---|
| C1 | One-handed reach of destinations | Bottom bar landed; needs thumb-reach review on device |
| C2 | ≥48 dp targets | 48 dp targets cover the bottom bar, drawer, topbar, mode switch, command-palette entry and rows, active-vault control, vault index, Board (toolbar, palette swatches, bottom controls, selection action bar and text Done), Graph, Kanban and Settings controls on phones and touch tablets (600 dp and wider, at least 480 dp tall), with headless tests for those lists; not every remaining page control has an automated 48 dp assertion and the on-device Accessibility Scanner pass is still pending. Non-touch desktop pointer chrome is unchanged |
| C3 | No hover-only actions | Note/folder menus reachable by overflow; graph/kanban hover states still need a tap equivalent |
| C4 | IME never covers focused field | Insets wired into root/main; on Pixel 10/Android 17 the command palette sits above the keyboard and the touch Board editor/Done/controls stay inside the canvas with the IME up (2026-12-20). A full field-by-field soft-keyboard sweep still needs device verification |
| C5 | No horizontal scrolling | Editor/reader padding and completion/palette widths landed; Kanban lanes still scroll horizontally by design |
| C6 | 200 % text scaling | Code seeded: Android `RuneActivity` and `MuninnTextScale.kt` forward sanitized `Configuration.fontScale` through JNI to the shared view's host override at startup and on `onConfigurationChanged` (manifest handles `fontScale` changes in place), and poll rebuilds the view when it changes; the shared view clamps 1.0-2.0. Headless 200 percent coverage now includes phone and touch-tablet Settings, drawer, Board chrome, Kanban, Graph and palette/lock dialogs alongside the desktop/web suites. On-device 200 percent verification (portrait and landscape) is still pending; landscape is additionally blocked by #514 |
| C7 | Orientation/resize survives | Fails on Pixel 10/Android 17: Rune refuses the new Surface size after rotation (`Surface::configure` GPU-idle wait) and leaves a blank window; tracked in #514. Headless resize/layout tests pass; portrait cold relaunch recovers |
| C8 | Safe areas / gesture insets | `Cx::safe_area()` / `keyboard_inset()` wired; gesture-nav conflict not device-tested |
| C9 | TalkBack core flows | Named controls landed; no speech pass yet |
| C10 | Dark mode / system theme | Existing theme system; phone-specific contrast not re-tested |
| C11 | Reduced motion | Existing suite passes on the new Rune pin |
| C12 | Smooth interaction | Not measured; needs Macrobenchmark/FrameTimeline |
| C13 | Offline write path | PWA service worker + OPFS landed; airplane-mode check pending |
| C14 | No data loss on backgrounding | `onPause`/`onStop` route through `MuninnLifecycle` JNI to the shared `flush_before_quit` path; host tests cover dirty note/board/Kanban flush (existing autosave/recovery remains the crash net). Manual force-stop/resume device test still pending |
| C15 | Battery-neutral background | No background service exists; compliant by construction |
| C16 | Accessible text input | Rune InputConnection works upstream; composition/CJK not device-tested |

## Android Drive sync (2026-12-07)

The original gap (no credential backend, no OAuth entry point and no native
runner) is closed in code. The native host now has:

- an Android Keystore-backed `CredentialStore` (wrapped 32-byte data key, one
  AES-GCM ciphertext file per account);
- Google authorization through Play services' `AuthorizationClient`, triggered
  from Rust through the Kotlin bridge's `requestFromNative()`, with no client
  id, redirect URI or secret in the app;
- access-token-only persistence (`refresh: None`) with renewal before a run
  when the token is missing or expires within five minutes;
- a Drive-only Sync tab that says whether Drive is connected, not connected,
  expired or failed, with Connect / Sync now / Cancel / Disconnect; and
- a manual native runner over the same `muninn_sync::run_sync` engine, with no
  foreground service and no background sync.

The old browser-redirect path (`oauth.rs`, `AndroidBrowser`, the launch-action
trigger, the custom scheme and its client-id constants) is deleted. The
Android `url` dependency went with it.

Device smoke (Pixel 10, Android 17, arm64 release APK signed with the
registered debug key) on 2026-12-07:

- Cold launch: no crash; the first frame is the saved theme surface, not pure
  black.
- Settings > Sync: the Drive-only card renders the authorization state and
  Connect / Sync now / Cancel / Disconnect.
- Disconnect with no token: "Nothing is connected. Local notes were not
  changed."; notes still open with their text intact.
- Connect with the signed-in account already authorized returned silently
  through Play services (no consent screen needed while the grant was valid);
  logcat showed `muninn: Google authorization token installed`, the card said it
  was connected, and no token string appeared in logcat. Disconnect then removed
  the credential, showed not connected with the "notes were not deleted" copy,
  and the open note kept its text.

**Cold-start credential ordering (fixed in code).** The first device smoke
found that sync hooks were installed during `RuneView`'s `nativeInit()`, before
`RuneActivity` installed the Keystore data key, so Connect reported
"Credentials unavailable" on a cold start. The host now installs the key
before constructing `RuneView` and resolves the credential store lazily on
each operation; unit tests pin both the Kotlin call order and the fail-closed
path when no key is installed.

Remaining manual prerequisites:

- keep the debug and Play-app-signing Android clients registered; each client
  holds the single SHA-1 of the certificate that build uses;
- keep the consent screen published (In production); access is not limited to a
  temporary test cohort.

The real-account walkthrough is now verified end to end: Connect returned a
token through Play services and Sync now brought the local vault's files into
the phone's app-private vault through Drive appdata. The app-private vault is
unchanged; this closes the sync gap. (The phone Board's old view-only
restriction was later replaced by #481 below.)

## Android App Bundle (2026-12-08)

Play now requires an AAB for the listing, so `scripts/android-build.sh` has a
`--bundle` mode alongside the existing APK path:

- builds `arm64-v8a` and `x86_64` from one source and assembles a base module
  (`manifest/AndroidManifest.xml`, `resources.pb`, `dex/classes.dex`, `res/`,
  `lib/<abi>/`), validating the layout before packaging;
- calls the vendored `bundletool-all-1.18.3.jar` (SHA-256 pinned in
  `crates/muninn-android/vendor/bundletool/SHA256SUMS`), then signs the AAB with
  `jarsigner` and a persistent upload key at `~/.android/muninn-upload.keystore`
  (password beside it, mode 0600), separate from the debug key;
- prints the upload key SHA-256 and SHA-1 and warns that the first AAB upload
  locks the upload key and that it must be backed up;
- leaves the APK output paths and `apksigner` debug signing unchanged for
  sideloading and Play internal app sharing.

Built locally on 2026-12-08 with `--release --bundle`: the AAB passed
`jarsigner -verify` and `bundletool validate`, and `bundletool build-apks`
generated split APKs with the arm64 native library stored uncompressed and
16 KB aligned (`android:extractNativeLibs="false"`). The Play Console upload
itself is not exercised here; the upload key's first-use lock-in is a manual
step.

## Board touch editing (2026-12-19, #481)

Phone Board is no longer view-only; phones and touch tablets share the wrapped
48 dp toolbar (hand, select, link note, all seven drawing tools, palette
toggle), palette panel under it with 48 dp wrapping swatches, and bottom
controls for Undo, Redo, zoom out, zoom in and Fit. A selection shows Edit text,
Link note and Delete actions, the in-canvas text editor has a 48 dp Done button
above the bottom controls, selection handles grow to 24 pt on touch, and long
press selects with finger slop. Short landscape keeps one scrollable toolbar
row, caps/scrolls the palette and shares the bottom row with Done/selection
actions. The touch text editor measures multi-line content and Edit text is
only offered when it can act. Edits go through the existing record, autosave,
recovery and disk-guard paths. Headless coverage lives in
`crates/muninn-ui/tests/phone_board.rs` and `tablet_touch.rs`; desktop
keyboard/mouse controls are unchanged. IME layout was verified on a Pixel 10
(2026-12-20, #511); TalkBack and landscape verification remain open (rotation
is blocked by #514).

## Device verification (2026-12-20, #511)

Pixel 10, Android 17, 1080×2424 at 420 dpi, release arm64 APK built from the
0.20.0 branch (debug-signed for installation):

- Cold launch: no fatal/UnsatisfiedLinkError/NoClassDefFoundError in logcat.
- Touch Board: toolbar, palette toggle/swatches, controls and hint render
  inside the screen; drawing and autosave work; selecting a shape shows the
  Edit text / Link note / Delete actions.
- Touch text editing with the soft keyboard up: toolbar, heading and vault
  strip yield; a multi-line editor, Done and the controls stay inside the
  canvas without overlap; Done commits and the text survives recovery.
- Command palette opens from the Notes/Write view via the topbar magnifier;
  with the keyboard up the palette stays inside the safe area above the IME.
- SAF folder vault (`Documents/MuninnSmoke`): picked with Open folder +
  Allow, marked current; created a board, drew a rectangle, autosaved to the
  exact `Untitled board.excalidraw` name, and reopened with no `Could not read`.
- Blocked: rotating to landscape fails in the pinned Rune surface reconfigure
  (`Surface::configure` GPU-idle wait, #514), leaving the window blank; this
  blocks the short-landscape Board and landscape+IME palette device gates.
  Hardware `Ctrl+Shift+P` via adb keycombination was inconclusive; TalkBack
  and Accessibility Scanner were not run.

## Verification commands

```sh
cargo run -p xtask -- check
cargo run -p xtask -- wasm-check
bash scripts/web-build.sh muninn-web --out target/web
python3 web/nginx/csp-hash.py --html target/web/index.html --out /tmp/h --check
cargo test -p muninn-android -p muninn-ui
ANDROID_HOME=... ANDROID_NDK_LATEST_HOME=... scripts/android-build.sh --release --abi arm64-v8a
ANDROID_HOME=... ANDROID_NDK_LATEST_HOME=... scripts/android-build.sh --release --bundle
adb install -r target/android/muninn-android/arm64-v8a/muninn-android-arm64-v8a.apk
```

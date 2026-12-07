# Native Android host

`crates/muninn-android` is the native Android front end. It is a `cdylib`
exporting `JNI_OnLoad` through `rune::android_main!`; Rune's pinned revision
supplies the Kotlin `RuneActivity`/`RuneView` host, the JNI bridge, touch/IME,
insets, clipboard and TalkBack. Muninn supplies only `State` and the shared
`muninn-ui` view — the same code the desktop and PWA use.

## What is in this slice

- The shared UI at a 360 dp floor: compact navigation, view-only Board, and
  Rune's safe-area/keyboard insets. No desktop tray, autostart, self-update,
  global shortcut or native file dialogs are linked.
- A **starter vault** is embedded in the binary and copied into the app-private
  folder on first run (notes, links, a sample board and a starter Kanban). Later
  builds never overwrite edits.
- An **app-private vault** under the Android app's home directory
  (`files/Muninn`), with settings, recovery copies and sync state in sibling
  directories. Android Auto Backup is disabled so notes are not uploaded by
  default. Atomic writes, mtime guarded saves, the watcher and the file lease
  keep their POSIX semantics. The vault is deliberately *not* a user-visible
  folder of `.md` files in this slice; export from Settings is the durable copy.
  The path comes from Android's `HOME` for the app; a future slice should ask
  the host for `getFilesDir()` through JNI to cover secondary users/work
  profiles explicitly.
- A signed debug APK build script, `scripts/android-build.sh`, using the NDK,
  Kotlin, `aapt2`, `d8`, `zipalign` and `apksigner` directly (no Gradle).

The Kotlin host under `crates/muninn-android/android/java/dev/rune/` is copied
from Rune `f3e914e863b5` (`crates/rune/android/src/main/java`), with local
startup-theme patches. `MuninnLaunchTheme.kt` reads the saved theme;
`RuneActivity` uses it for the window background and covers the still-black GPU
surface with a `FrameLayout` foreground until `RuneView` reports its first
frame. Do not set a SurfaceView background or lock its canvas instead: the
former draws over the GPU surface and hides the UI, the latter keeps Vulkan
from connecting to the native window. `scripts/check_android_so.py` is from the
same revision. Keep the upstream files in step with the Rune pin; any local
change must be marked as a Muninn patch.

## Building

Prerequisites: Android SDK platform and build-tools, NDK r28+, `kotlinc`, JDK
`keytool`, and the Rust targets `aarch64-linux-android` / `x86_64-linux-android`.

```sh
rustup target add aarch64-linux-android x86_64-linux-android
ANDROID_HOME=/path/to/sdk ANDROID_NDK_LATEST_HOME=/path/to/ndk \
  scripts/android-build.sh --abi arm64-v8a
```

**Use `--release` on devices with PowerVR GPUs** (Pixel 10/11). A debug build
emits SPIR-V debug info that PowerVR's Vulkan compiler aborts on with
`spvcompiler: unexpected source language`; release builds omit it and launch
normally.

The APK lands in `target/android/muninn-android/arm64-v8a/`. The manifest targets
API 36 (Play's current requirement) and uses Rune's `dev.rune.RuneActivity`
with `adjustNothing`, letting the host map the software keyboard to
`Cx::keyboard_inset()` instead of resizing the surface. The committed
`AndroidManifest.xml` is a template: `scripts/android-build.sh` generates a copy
in the build output with `versionName` read from the workspace `Cargo.toml` and a
semver-derived monotonic `versionCode` (`0.15.0` -> `1500`), and links that copy
into the APK.

The debug key is stable at `~/.android/muninn-debug.keystore` (recreated only
if missing); the build prints its SHA-1 after signing. Register that SHA-1 with
package `com.muninn.android` when creating the **Android** OAuth client for
Drive sync.

## Drive OAuth client and signing

The Android OAuth client is public: it has no secret, and Google matches the
package name `com.muninn.android` plus the signing certificate's SHA-1. The
registered debug key's SHA-1 is
`A3:2B:68:6C:3D:C8:7C:9C:84:E6:9F:3E:96:71:6C:26:BF:3F:D4:F3`, and
`crates/muninn-android/src/clients.rs` carries its client id and the
`com.googleusercontent.apps.<client-number>` redirect scheme.

- An APK signed with a different key (another debug keystore, a release upload
  key) must have its own Android OAuth client with that key's SHA-1 registered.
  Google refuses the token exchange otherwise.
- **Play App Signing re-signs the app** with Play's app-signing certificate,
  which is not the upload key. Register a second Android OAuth client for
  Play's app-signing SHA-1; never assume the debug or upload SHA-1 covers a
  Play-installed build.
- `MUNINN_GOOGLE_ANDROID_CLIENT_ID` may replace the bundled id at build time;
  that id's redirect scheme must be registered too. The existing Desktop
  client id and its secret are unchanged.

### Redirect intent and sign-in

A public Android client cannot use the desktop's loopback listener. The
manifest registers a custom-scheme intent filter on `RuneActivity`
(`VIEW`/`DEFAULT`/`BROWSABLE`, scheme `ANDROID_REDIRECT_SCHEME`, path
`/oauth2redirect`) and `launchMode="singleTop"`, so the browser's answer reuses
the running activity. The Kotlin host (`MuninnOAuth`, called from
`RuneActivity`) writes the whole redirect URI atomically to
`files/muninn-oauth/redirect.txt` (directory `0700`, file `0600`), and Rust
(`crates/muninn-android/src/oauth.rs`) polls it, checks the OAuth `state`
through `muninn_sync::parse_oauth_redirect`, consumes the file and ignores a
stale answer from an earlier attempt. Once the exchange and credential store
finish, Rust writes `files/muninn-oauth/result.txt` (`signed-in` or `failed`)
for the host. No URL is ever logged: it carries `state` and the PKCE
challenge.

Sign-in itself is `oauth::android_sign_in`, which uses the public client's
`google_sign_in_public_with` and sends no `client_secret`. The consent URL is
queued by `AndroidBrowser`; the host's poll wrapper takes it with
`take_pending_url()` and opens a Custom Tab. `muninn-ui`'s runtime
`android_sync` hooks connect this path to the Drive-only Sync tab.

If the consent screen answers `DEVELOPER_ERROR` (or Play reports code 10), the
Android client is not active yet or does not match this APK's package and
signing SHA-1. Check the package name (`com.muninn.android`) and the SHA-1 the
build prints, then **wait and retry**: a newly created OAuth client can take
several minutes to become usable. While the Google Auth platform consent screen
is in Testing, only its listed test users can sign in (up to 100), so add each
tester there; publishing the app lifts that limit. Play App Signing re-signs the
APK, so a Play build needs a second Android client registered against Play's
app-signing SHA-1, not the upload or debug key.

## Credentials

The credential store lives in `crates/muninn-android/src/credentials.rs` and
the Kotlin Keystore wrapper in `android/java/dev/rune/MuninnKeystore.kt`.
`RuneActivity` installs the Keystore-unwrapped key once per process, right after
`RuneView` loads the Rust library. `init()` hands an `AndroidCredentialStore`
built from that key to the shared UI's sync hooks; if the key is unavailable,
sync stays disconnected instead of crashing.

- One ciphertext file per account under `files/muninn-state/credentials/`,
  named `<sha256(account)>.cred`. The format is
  `version(1) || nonce(12) || AES-256-GCM ciphertext`; the account string is
  the AEAD associated data and the plaintext is the same token JSON the desktop
  keyring uses. An empty access token is refused, and a corrupt or foreign file
  returns `SyncError::Credentials` without panicking.
- The 32-byte data key is generated once by Android Keystore (alias
  `muninn.credentials.v1`, AES/GCM/NoPadding, non-exportable) and stored wrapped
  at `files/muninn-state/credentials/data.key`, mode `0600`; the directory is
  `0700`. Kotlin unwraps it once per process and hands it to Rust through the
  minimal JNI symbol `Java_dev_rune_MuninnKeystore_nativeInstallDataKey`. The
  plaintext key is never written to disk.
- Android Auto Backup is off (`android:allowBackup="false"` in the manifest),
  so neither the vault nor the key blob is uploaded to Google.
- A Keystore invalidation (device reset, lock-screen change, wiped alias) makes
  the data key unwrappable. Kotlin deletes the blob and alias and reports a
  recoverable sign-out; the user signs in again. Tokens never go to logs,
  settings or the vault, and `Secret`/`TokenSet` Debug output stays redacted.

## Not in this slice

- **Device end-to-end proof.** The redirect intent, public-client sign-in,
  credential backend, Drive runner and the runtime `android_sync` hooks are in
  place. The on-device sign-in/sync walkthrough is the remaining stage; nothing
  here claims it has run on hardware.
- SAF document-tree vaults, biometrics, and background sync are deferred per
  `docs/research/android/05-mobile-plan.md`.
- No APK was built in the research/stack environment: no Android SDK or NDK is
  installed there. The host crate is checked and unit-tested on the developer
  machine; the APK gate runs in CI or on a machine with the SDK.

## Verification on a device

1. Install the debug APK; confirm the note list, five-mode bottom bar and the
   view-only Board (pan, pinch, Fit).
2. Turn the screen; type in the editor with the IME up; confirm the focused
   field and completion list stay visible.
3. Press system Back while a modal or text field is open, then again to leave.
4. Force-stop and relaunch after typing; confirm recovery restored the buffer.
5. Check TalkBack reaches the bottom bar, drawer and note overflow buttons.

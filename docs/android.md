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

## Sync

The phone Sync tab is Google Drive only: one binding, manual **Sync now**, no
background service. It is the shared UI's Android surface
(`crates/muninn-ui/src/android_sync.rs`) over the same `muninn_sync::run_sync`
engine as the desktop, with the app-private vault as the store. GitHub PAT and
the Tailscale host stay desktop/browser doors in this slice.

The tab renders the store name, a status line, and **Connect / Sync now /
Cancel / Disconnect**. Disconnect removes the binding and its credential only;
local notes and the Drive copy are untouched.

### Build signing requirement

The Android OAuth client is public: it has no secret, and Google matches the
package name `com.muninn.android` plus the signing certificate's SHA-1.

- Debug builds sign with `~/.android/muninn-debug.keystore` (created only if
  missing). Its SHA-1 must stay
  `A3:2B:68:6C:3D:C8:7C:9C:84:E6:9F:3E:96:71:6C:26:BF:3F:D4:F3`; a different
  debug keystore needs a new Android OAuth client.
- `scripts/android-build.sh` prints the SHA-1 after signing. Register that
  exact value with package `com.muninn.android`.
- A release/upload key needs its own client too. **Play App Signing re-signs
  the APK with Play's app-signing certificate**, which is not the upload key:
  register a second Android OAuth client for Play's app-signing SHA-1. Never
  assume the debug or upload SHA-1 covers a Play-installed build.

The bundled client is
`39034215624-5eh3qto7g11571gj713u26de8su27nuq.apps.googleusercontent.com`
(`crates/muninn-android/src/clients.rs`). `MUNINN_GOOGLE_ANDROID_CLIENT_ID`
may replace it at build time; the matching redirect scheme must be registered
in the manifest too. The Desktop client id and secret are unchanged.

### Registering a client for a different key or Play App Signing

1. In the Google Cloud project, enable the **Google Drive API**.
2. Configure the OAuth consent screen (External). While it is in **Testing**,
   only listed test users can sign in; Google allows 100 test users while the
   screen is in Testing. Publish it to lift the limit. Keep the privacy-policy
   URL current.
3. Create credentials → OAuth client ID → **Android**. Package name
   `com.muninn.android`; SHA-1 from the signing key that will actually install
   the APK (debug, upload, or Play app-signing).
4. Build with that client id (`MUNINN_GOOGLE_ANDROID_CLIENT_ID=...`) or update
   `clients.rs`; its redirect scheme is
   `com.googleusercontent.apps.<client-number>` and must match the manifest's
   `android:scheme` and `MuninnOAuth.REDIRECT_SCHEME`.
5. Add every tester under Consent screen → Test users, then wait for the new
   client to activate.

### Activation delay and `DEVELOPER_ERROR` / code 10

A newly created Android client can take minutes to hours to become usable.
If sign-in fails with `DEVELOPER_ERROR` (Play may report code 10), the client
is not active yet or package/signing SHA-1 does not match the installed APK:

- confirm the package is `com.muninn.android`;
- compare the SHA-1 printed by the build with the client's registered SHA-1;
- wait and retry; do not create a second client for the same key in a loop.

If the consent screen is in Testing, also confirm the account is a listed test
user. Google's `access_denied` / "unverified app" page is a test-user or
verification problem, not an app crash.

### Redirect scheme

A public Android client cannot use the desktop's loopback listener. The
manifest registers a custom-scheme intent filter on `RuneActivity`
(`VIEW`/`DEFAULT`/`BROWSABLE`, scheme
`com.googleusercontent.apps.39034215624-5eh3qto7g11571gj713u26de8su27nuq`,
path `/oauth2redirect`) and `launchMode="singleTop"`, so the browser's answer
reuses the running activity. `MuninnOAuth` (called from `RuneActivity`) writes
the whole redirect URI atomically to `files/muninn-oauth/redirect.txt`
(directory `0700`, file `0600`), and Rust (`crates/muninn-android/src/oauth.rs`)
polls it, checks the OAuth `state` through
`muninn_sync::parse_oauth_redirect`, consumes the file and ignores a stale
answer from an earlier attempt. Once the exchange and store finish, Rust
writes `files/muninn-oauth/result.txt` (`signed-in` or `failed`). No URL is
ever logged: it carries `state` and the PKCE challenge.

Sign-in is `oauth::android_sign_in`, which uses
`google_sign_in_public_with` and sends no `client_secret`. The consent URL is
queued by `AndroidBrowser`; the host poll wrapper opens it in a Custom Tab.

### Where tokens live

The credential store is `crates/muninn-android/src/credentials.rs`; the Kotlin
Keystore wrapper is `android/java/dev/rune/MuninnKeystore.kt`.

- One ciphertext file per account under
  `files/muninn-state/credentials/<sha256(account)>.cred`:
  `version(1) || nonce(12) || AES-256-GCM ciphertext`, with the account string
  as associated data.
- The 32-byte data key is generated once by Android Keystore (alias
  `muninn.credentials.v1`, AES/GCM/NoPadding, non-exportable) and stored
  wrapped at `files/muninn-state/credentials/data.key` (0600; directory 0700).
  Kotlin unwraps it once per process and hands it to Rust through
  `Java_dev_rune_MuninnKeystore_nativeInstallDataKey`; the plaintext key is
  never written to disk.
- Android Auto Backup is off (`android:allowBackup="false"`), so neither the
  vault nor the key blob is uploaded to Google.
- A Keystore invalidation (device reset, lock-screen change, wiped alias)
  makes the data key unwrappable: Kotlin deletes the blob and alias and reports
  a recoverable sign-out. Tokens never go to logs, settings or the vault.

### Device checklist (adb)

Use the SDK adb (`$ANDROID_HOME/platform-tools/adb`) and the serial from
`adb devices`; a USB serial and a wireless `host:port` serial are
interchangeable.

```sh
# 1. Build and install (release is required on PowerVR GPUs; see Building).
ANDROID_HOME=$HOME/Android/Sdk \
ANDROID_NDK_LATEST_HOME=$HOME/Android/Sdk/ndk/28.2.13676358 \
  scripts/android-build.sh --release --abi arm64-v8a
adb install -r target/android/muninn-android/arm64-v8a/muninn-android-arm64-v8a.apk

# 2. Cold launch: no crash, theme surface at the first frame, notes list opens.
adb logcat -c
adb shell am force-stop com.muninn.android
adb shell am start -W -n com.muninn.android/dev.rune.RuneActivity
adb exec-out screencap -p > /tmp/muninn-cold.png
adb logcat -d | grep -E "FATAL EXCEPTION|AndroidRuntime"

# 3. Settings > Sync: Drive-only card, Connect / Sync now / Cancel / Disconnect
#    and a readable status line. Capture a screenshot.

# 4. Disconnect with no token is safe and never deletes notes.
#    Expect "Nothing is connected. Local notes were not changed.", then open a
#    note and confirm its text is intact.

# 5. Custom-scheme redirect without Google: no crash, bad state is not accepted.
adb logcat -c
adb shell am start -a android.intent.action.VIEW \
  -d 'com.googleusercontent.apps.39034215624-5eh3qto7g11571gj713u26de8su27nuq:/oauth2redirect?state=bogus&code=fake'
adb logcat -d | grep -E "FATAL EXCEPTION|AndroidRuntime"
# The app must still show "Not connected"/"Nothing is connected"; it must not
# sign in. A real attempt exercises the waiting state check, which unit tests
# also cover. Capture logcat.

# 6. Keystore first run: clear app data to force it, relaunch, confirm the note
#    UI still starts and Connect reports the credential state (not a crash).
adb shell pm clear com.muninn.android   # destructive: resets to the starter vault
adb shell am start -W -n com.muninn.android/dev.rune.RuneActivity

# 7. No secrets in logcat.
adb logcat -d | grep -iE "ya29\.|1//0|access_token|refresh_token|client_secret"
# Expect no app lines. adb's own command echo is not app output.
```

If `/tmp` is full, point `TMPDIR` and `CARGO_TARGET_DIR` at a roomy cache.
The build script still looks for its APK below `target/<abi>/`; when
`CARGO_TARGET_DIR` points elsewhere, make `target` a symlink to it
(`ln -sfn "$CARGO_TARGET_DIR" target`) so the script's output checks resolve.

Real Google consent is a manual step: open **Settings → Sync → Connect**,
finish the Google page with an account listed as a test user, then **Sync
now** and confirm the status and a Drive round-trip. Do not put a real account
or token in a bug report.

### Device status (2026-12-07)

Smoke-tested on a Pixel 10 (Android 17, arm64 release APK signed with the
registered debug key): cold launch, the Drive-only Sync tab, Disconnect with
no token, and the fake redirect intent all behaved as above; no token or
redirect URI appeared in logcat. Real Google consent was not attempted.

**Cold-start ordering (fixed in code).** `init()` installs the sync hooks
before the activity can hand Rust the Keystore data key. The host now installs
that key before the `RuneView` constructor and resolves the store lazily on
each credential operation, so Connect can use the key on the first launch. If
no key can be unwrapped, Connect still fails closed with "sign in again"
instead of crashing. Unit tests pin the Kotlin call order and the fail-closed
path; a follow-up device tap-through of Connect is pending because the test
device was locked.

## Not in this slice

- Real Google consent and Play-signed client registration are manual
  prerequisites; see **Sync** above.
- SAF document-tree vaults, biometrics, and background sync are deferred per
  `docs/research/android/05-mobile-plan.md`.
- The app-private vault and the view-only phone Board are unchanged.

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
- Google sign-in through Play services'
  `Identity.getAuthorizationClient(activity.applicationContext).authorize(...)`:
  Play services
  matches the installed package and signing certificate to its Android OAuth
  client, returns the access token on-device, and the Kotlin bridge hands it to
  a zeroizing Rust holder. No client id, redirect URI or client secret is
  passed by the app.
- A signed debug APK build script, `scripts/android-build.sh`, using the NDK,
  Kotlin, `aapt2`, `d8`, `zipalign` and `apksigner` directly (no Gradle). The
  four Play services AARs the identity API needs are vendored under
  `crates/muninn-android/vendor/aar/` and checked against `SHA256SUMS`.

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
`keytool`, `python3`, `unzip`, and the Rust targets
`aarch64-linux-android` / `x86_64-linux-android`. The Play services AARs and the
`androidx.collection` jar needed on the authorize path are in the repository
(`crates/muninn-android/vendor/`); the build never downloads them.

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

The Android OAuth client is public: it has no secret, and Play services
matches the package name `com.muninn.android` plus the signing certificate's
SHA-1. The app passes neither the client id nor a redirect URI; the identity of
the installed APK selects the client.

Two Android clients are registered for this project:

| Build | Client id | SHA-1 |
| --- | --- | --- |
| debug / sideload | `39034215624-5eh3qto7g11571gj713u26de8su27nuq.apps.googleusercontent.com` | `A3:2B:68:6C:3D:C8:7C:9C:84:E6:9F:3E:96:71:6C:26:BF:3F:D4:F3` |
| Play-installed | `39034215624-furjncah4pkc2d54idfgmuvdi0oqr7sm.apps.googleusercontent.com` | `72:67:65:37:F5:B4:1D:98:C0:69:F6:B8:6C:2B:11:F9:FB:DE:86:A8` |

- Debug builds sign with `~/.android/muninn-debug.keystore` (created only if
  missing). Its SHA-1 must stay the debug value above; a different debug
  keystore needs a new Android OAuth client.
- `scripts/android-build.sh` prints the SHA-1 after signing. It is evidence,
  not an input to app code.
- **Play App Signing re-signs the APK with Play's app-signing certificate**,
  which is not the upload key. That is why the Play-installed client uses the
  Play SHA-1. Never assume the debug or upload SHA-1 covers a Play build, and
  do not hardcode either certificate in the app.

The legacy browser path in `crates/muninn-android/src/clients.rs` still carries
the debug client id and `MUNINN_GOOGLE_ANDROID_CLIENT_ID` until the sync slice
removes it. The `AuthorizationClient` bridge does not read either; the Desktop
client id and secret are unchanged.

### Registering a client for a different key or Play App Signing

1. In the Google Cloud project, enable the **Google Drive API**.
2. Configure the OAuth consent screen (External). While it is in **Testing**,
   only listed test users can sign in; Google allows 100 test users while the
   screen is in Testing. Publish it to lift the limit. Keep the privacy-policy
   URL current. Under Testing, test-user refresh/authorization grants expire
   after 7 days, so re-consent weekly.
3. Create credentials → OAuth client ID → **Android**. Package name
   `com.muninn.android`; SHA-1 from the signing key that will actually install
   the APK (debug, upload, or Play app-signing). No redirect URI exists for an
   Android client.
4. Add every tester under Consent screen → Test users, then wait for the new
   client to activate. New clients can take minutes to hours.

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

### Authorization with Play services

Google no longer accepts a custom-scheme or loopback redirect for an Android
OAuth client, and an HTTPS App Link would require a Web client that Google
policy does not allow native apps to use. Stage 9a therefore removed the
custom-scheme intent filter and uses Google Identity Services'
`AuthorizationClient`:

1. `MuninnAuthorization.authorize(activity)` builds an `AuthorizationRequest`
   with one scope, `https://www.googleapis.com/auth/drive.appdata` (the value
   of the server client's `DriveScopes.DRIVE_APPDATA`; the Android artifacts do
   not ship that class).
2. `Identity.getAuthorizationClient(activity.applicationContext).authorize(request)`
   returns a `Task<AuthorizationResult>`. If Google needs consent, the result
   carries a `PendingIntent`; `RuneActivity` launches it with
   `startIntentSenderForResult` and routes the result back through
   `getAuthorizationResultFromIntent`.
   The **Context** overload is deliberate. The Activity overload registers a
   connectionless lifecycle helper, and Play services then resolves
   `androidx.fragment.app.FragmentActivity`; `RuneActivity` is a plain
   `android.app.Activity` with no AndroidX, so the Activity overload fails with
   `NoClassDefFoundError` before consent. The Context form returns the same
   consent `PendingIntent` while the Activity still launches it and receives
   the result, so there is no behavioural difference for this flow.
3. On success the bridge computes a conservative expiry (55 minutes; the
   result carries no expiry and the token is opaque) and calls
   `MuninnAuthorization.nativeInstallAccessToken`. Rust stores the token in a
   process-wide `Zeroizing<String>` (`crates/muninn-android/src/authorization.rs`),
   which the next sync slice will read. The token never reaches a log, a file,
   settings or the vault.
4. Cancel, no network, missing/outdated Play services and `DEVELOPER_ERROR`
   become a readable status in Rust plus a short toast, and the attempt can be
   retried. The bridge catches its own exceptions; it never crashes the
   activity.

The manifest keeps no `VIEW`/`BROWSABLE` filter and no OAuth scheme. Play
services adds its required manifest entries (`com.google.android.gms.version`
and its activities) at build time from the vendored AARs.

Stage 9a deleted the custom-scheme Kotlin half (`MuninnOAuth.kt`) and leaves
the old browser flow in `crates/muninn-android/src/oauth.rs` compiled but
unreachable from the manifest. The next sync slice removes that Rust module
and wires `Connect` to the new token.

### Exercising the bridge

Until `Connect` is rewired, the activity accepts an explicit launch action:

```sh
adb shell am start -a dev.rune.action.AUTHORIZE_DRIVE \
  -n com.muninn.android/dev.rune.RuneActivity
```

It only opens Google's consent screen; no token is granted without the user.
The action is the stage-9a entry hook and goes away with the UI wiring.

### Where tokens live

The credential store is `crates/muninn-android/src/credentials.rs`; the Kotlin
Keystore wrapper is `android/java/dev/rune/MuninnKeystore.kt`.

- The `AuthorizationClient` token is **memory only** for now:
  `crates/muninn-android/src/authorization.rs` holds it in a process-wide
  `Zeroizing<String>` with its conservative expiry. It is not persisted; a
  process restart means a new authorization attempt. The next slice decides
  whether to reuse the Keystore credential store for the refresh path.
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

# 5. AuthorizationClient: no crash, no missing class, readable failure.
adb logcat -c
adb shell am start -a dev.rune.action.AUTHORIZE_DRIVE \
  -n com.muninn.android/dev.rune.RuneActivity
adb logcat -d | grep -E "FATAL EXCEPTION|AndroidRuntime|NoClassDefFoundError|muninn: Google authorization"
# With a signed-in test user this opens Google's consent screen and, after
# approval, logs exactly "muninn: Google authorization token installed"; the
# token itself must not appear. Cancel or a locked device must log a readable
# "Google authorization failed" status, not a crash. Capture logcat.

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

Real Google consent for **Connect** is still the old browser flow until the
next slice; the new bridge is exercised with the action above. Do not put a
real account or token in a bug report.

### Device status (2026-12-07)

Tested on a Pixel 10 (Android 17, arm64 release APK signed with the registered
debug key, package `com.muninn.android`):

- Cold launch after installing stage 9a: no crash and no
  `NoClassDefFoundError`; the note UI and Sync tab render.
- `dev.rune.action.AUTHORIZE_DRIVE` opened Google Play services'
  `AuthorizationActivity`. The device has `raymondthurman5@gmail.com` (a test
  user) signed in; selecting it returned to Muninn and logcat showed
  `muninn: Google authorization token installed`. The process stayed alive.
- No access-token or refresh-token string (`ya29.`, `1//0`, `access_token`,
  `refresh_token`, `client_secret`) appeared in logcat.
- Failure handling was exercised twice while bringing the bridge up: a missing
  `androidx.collection.ArraySet` and then the Activity overload's missing
  `androidx.fragment.app.FragmentActivity` both produced a readable status
  (`muninn: Google authorization failed: ...`) and a toast instead of a
  process crash. The first is fixed by vendoring `androidx.collection`; the
  second by using the Context overload, documented above.

**Cold-start ordering (fixed in code).** `init()` installs the sync hooks
before the activity can hand Rust the Keystore data key. The host now installs
that key before the `RuneView` constructor and resolves the store lazily on
each credential operation, so Connect can use the key on the first launch. If
no key can be unwrapped, Connect still fails closed with "sign in again"
instead of crashing. Unit tests pin the Kotlin call order and the fail-closed
path; the Connect tap-through still belongs to the slice that rewires it.

## Not in this slice

- Real Google consent and Play-signed client registration are manual
  prerequisites; see **Sync** above.
- SAF document-tree vaults, biometrics, and background sync are deferred per
  `docs/research/android/05-mobile-plan.md`.
- The app-private vault and the view-only phone Board are unchanged.

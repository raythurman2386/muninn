# Native Android host

`crates/muninn-android` is the native Android front end. It is a `cdylib`
exporting `JNI_OnLoad` through `rune::android_main!`; Rune's pinned revision
supplies the Kotlin `RuneActivity`/`RuneView` host, the JNI bridge, touch/IME,
insets, clipboard and TalkBack. Muninn supplies only `State` and the shared
`muninn-ui` view — the same code the desktop and PWA use.

## What is in this slice

- The shared UI at a 360 dp floor: compact navigation, touch-first Board
  editing, and Rune's safe-area/keyboard insets. Touch tablets (600 dp and
  wider and at least 480 dp tall) keep the desktop sidebar and topbar, but take
  48 dp touch chrome: a visible 48 dp command-palette entry in the topbar,
  48 dp palette rows reaching Insert date and time and Vault index, and
  touch-sized topbar, mode switch, Board, Graph, Kanban, vault index and
  Settings controls. Narrow,
  200 percent text and sidebar-open touch layouts wrap instead of clipping,
  and keyboard focus and Enter activation work on the active-vault control,
  vault picker rows, Back/Forward and Board/Kanban controls. Short touch
  windows below 480 dp tall still use the compact phone shell. No desktop
  tray, autostart, self-update or global shortcut is linked. The desktop's
  native file-dialog feature stays off; the phone answers Rune's file dialogs
  with the Storage Access Framework pickers described below.
- A **starter vault** is embedded in the binary and copied into the app-private
  folder on first run (notes, links, a sample board and a starter Kanban). Later
  builds never overwrite edits.
- **App-private vaults** under the Android app's home directory: the seeded
  default at `files/Muninn` and any named vaults at `files/vaults/<name>`,
  with settings, recovery copies and sync state in sibling directories.
  Android Auto Backup is disabled so notes are not uploaded by default.
  Atomic writes, mtime guarded saves, the watcher and the file lease keep
  their POSIX semantics. These app-private vaults are deliberately *not*
  user-visible folders of `.md` files; the command palette's **Export vault**
  and **Import vault** rows are the supported way to keep or restore a copy
  (see **Vault export and import** below), and an opt-in **folder vault** (see
  **Local folder vaults** below) is the way to keep notes in a folder you own.
  Copy your notes to a file before uninstalling; see issue #445.
  The path comes from Android's `HOME` for the app; a future slice should ask
  the host for `getFilesDir()` through JNI to cover secondary users/work
  profiles explicitly. See **Vaults on Android** below for the boot choice and
  the multiple-vault surface.
- Google sign-in through Play services'
  `Identity.getAuthorizationClient(activity.applicationContext).authorize(...)`:
  Play services
  matches the installed package and signing certificate to its Android OAuth
  client, returns the access token on-device, and the Kotlin bridge hands it to
  a zeroizing Rust holder; Connect then stores it in the Keystore-backed
  credential store with no refresh token. No client id, redirect URI or client
  secret is passed by the app.
- A signed APK and Play upload AAB build script, `scripts/android-build.sh`,
  using the NDK, Kotlin, `aapt2`, `d8`, `zipalign`/`apksigner` and the vendored
  `bundletool` directly (no Gradle). The four Play services AARs the identity
  API needs are vendored under `crates/muninn-android/vendor/aar/` and checked
  against `SHA256SUMS`. `--bundle` builds both ABIs into one signed `.aab`;
  the Play listing requires the persistent upload key, while APKs and CI
  bundles signed with an ephemeral key remain internal-only paths.

## Backgrounding and process death (C14)

Android can pause, stop and kill a backgrounded process without ever calling
`onDestroy`, so `RuneActivity` forwards both `onPause` and `onStop` to
`RuneView` and the app never relies on `onDestroy` to save. Before Rune cancels
frames, `RuneView.flushBeforeBackground` commits any open IME composition into
the focused field and runs synchronous host frames: the first applies the
committed text, and after `MuninnLifecycle.requestFlush` sets a Rust
`AtomicBool` through JNI (`Java_dev_rune_MuninnLifecycle_nativeRequestFlush`),
the second drains that flag in `crates/muninn-android/src/lib.rs`'s `poll`.
The poll calls the same `State::flush_before_quit` used by the desktop close
hook and tray Quit, saving the open note, board, Kanban and settings; there is
no duplicated save logic. `onStop` calls the same hook, and is a no-op after
`onPause` has already paused the host because `onPause` always precedes
`onStop`.

A refused flush (for example a dirty locked note, or a board that can neither
be saved nor recovered) leaves its error for the next frame and backgrounding
still proceeds; it never crashes the activity. The autosave and recovery-copy
net remains the safety net for edits made while the app is already in the
background or for a kill between lifecycle callbacks. The host-side tests cover
a dirty note, board and Kanban flushing through the JNI flag and poll; the
manual device C14 force-stop/resume test has not been run in this change, so
on-device verification is still a separate gate.

## Board on phones and touch tablets

The shared Board editor is touch-first at phone and tablet widths without
changing desktop keyboard/mouse controls. On touch chrome:

- The canvas toolbar wraps all eleven 48 dp tools (hand, select, link note, the
  seven shape/freehand/text tools and the palette toggle) across the canvas
  width. The palette opens under it in the same overlay column with 48 dp
  swatches that wrap to the available width.
- Bottom controls offer Undo, Redo, zoom out, zoom in and Fit at 48 dp; the
  compact hint sits above them when nothing is selected. A selection shows an
  action bar with Link note, Delete and — when the selection can be edited as
  text — Edit text, also 48 dp. The action bar replaces the compact hint and
  never overlaps the controls. Edit text accepts one text element or an
  editable shape label; lines, freehand strokes and multi-selections keep the
  bar without a dead button.
- In a short landscape/short-touch canvas the board heading and active-vault
  strip step aside, the toolbar becomes one horizontally scrollable 48 dp row,
  and the palette opens in the remaining space and scrolls inside it. Done or
  the selection actions share the bottom row with the controls.
- Text placement and editing mount the in-canvas editor on phones with a 48 dp
  Done button above the bottom controls (beside them in short landscape) that
  commits the text and drops the keyboard; the editor keeps its existing Escape
  and click-away commits. Its touch height follows the measured multi-line
  content and stays inside the canvas above Done and the controls; while the
  software keyboard is up, the toolbar, heading and vault strip yield that
  space to the editor and Done.
- Selection handles are finger-sized (24 pt on touch, 8 pt on desktop), and a
  long press (Rune's secondary press) selects the element under the finger with
  a generous slop. Touching empty canvas, Escape or another tool clears it.
- Every edit marks the board unsaved through the existing record/history path,
  so recovery copies, autosave, the disk guards and explicit save behave as on
  desktop. Boards that are empty or could not be read still refuse edits.

## Vaults on Android

The phone keeps its own vaults inside the app's private files directory. There
is no folder to type and no path to paste, and Settings › Vaults shows names
rather than the desktop's `~` paths. A folder you picked with Android's folder
dialog is the one exception: it is a persisted URI grant, listed separately and
described under **Local folder vaults** below.

- **The chosen vault survives restarts.** `settings.json` stores `last_vault`.
  On boot the app opens it only when it is one of this build's private vaults
  (the default, or a direct child of `files/vaults`), still exists, and can be
  read. A path from another install, a deleted vault, a file, or a symlink that
  leaves the app-private parent falls back to the default. The fallback is
  created; a rejected stored path never is, so a stale setting cannot seed a
  junk folder. A folder vault is restored separately, after the Kotlin bridge
  installs.
- **The default vault is always the way back.** `files/Muninn` is seeded with
  the starter notes on first run and is listed first in Settings › Vaults even
  while another vault is open. Tapping it switches back.
- **Further vaults are named, not pathed.** Settings › Vaults lists every
  folder below `files/vaults` and offers a name field. The name becomes exactly
  one folder below that parent; slashes, control characters and leading dots
  are refused, and an existing name is never reused. Switching runs the same
  `State::switch_vault` guards as the desktop: the open note, board and kanban
  save first, an unsaved or conflicting buffer refuses the switch, and the
  crash-recovery store, lock high-water marks and unlock sessions are re-keyed
  to the new vault.
- **The open vault is clearly marked.** The app-private list, Android SAF
  folder list and desktop/web recent-vault lists mark the current vault, and a
  persistent active-vault control in the desktop topbar or phone strip opens
  Settings › Vaults.
- **A folder you own is an opt-in third kind.** Settings › Vaults also lists
  folders picked with Android's folder dialog, with their provider and live
  grant state. They are not app-private and not a typed path; see **Local
  folder vaults** below.
- **Stale recents are pruned.** A recent-vault entry that no longer exists, or
  that is outside the app-private layout, is dropped at boot, so Settings never
  offers a vault that cannot open.

**Uninstall and backup.** Android deletes the app's private files when you
uninstall the app, so every app-private vault is removed with it. Android Auto
Backup is disabled. A folder you picked is **not** deleted by uninstalling: it
is your folder, and only the app's permission goes away. To keep an
app-private vault, run **Export vault** in the command palette for the vault
that is open, save the `.zip` somewhere outside the app, and use **Import
vault** after reinstalling to bring it back. Export one vault at a time: switch
vault first, then export.

## Vault export and import

The vault lives in app-private storage, so the app is the only thing that can
read it. The escape hatch is the command palette: **Export vault** writes the
vault to one `.zip` file you choose, and **Import vault** reads that file
back. Both rows appear only on a host that registered them: the Android build and
the desktop app register the archive hooks at startup, so the desktop palette
offers both actions too.

- **Single files only.** Android's Storage Access Framework refuses folder
  dialogs, so export uses `ACTION_CREATE_DOCUMENT` (`Tx::pick_save_file`),
  suggested name `muninn-vault.zip`, and import uses `ACTION_OPEN_DOCUMENT`
  (`Tx::pick_file`) with a `.zip` or `.md` filter. Documents cross as a
  `FileHandle`; no app-private path is handed to another app, and the app does
  not need read access to your whole storage.
- **The archive is a stored zip** (method 0, no compression): notes, boards
  (`.excalidraw`), attachments, other dot files and empty folders all leave
  spelled as they are. The vault-local `.muninn-trash/` folder is excluded by
  default so deleted notes do not leak into a backup or a shared archive; the
  shared codec has an explicit `include_trash` opt-in for other callers, but
  the app does not expose it. The archive is not zip64, and it holds at most
  65,535 members. There is no archive password; a per-note encrypted (locked)
  note stays as its ciphertext envelope, and every other file is plain text,
  exactly as it is in the vault.
- **Import merges; it does not delete.** Members are written through the
  vault's atomic store, so files the archive contains are created or replaced
  and files it omits are left alone. A member whose path escapes the vault
  (`..`, an absolute path, a drive prefix) refuses the whole archive before
  anything is written.
- **The ordinary save guard runs first.** Import refuses while the open note,
  board or kanban still has unsaved edits or a conflict is waiting. Save or
  discard, then import. The same rule the browser's import uses, and the
  status line says which action is needed.
- **Re-indexed after the write.** The vault is scanned again through the same
  install path a reload uses, so the sidebar, graph, boards and the first note
  match the imported bytes.
- **The read runs off the frame thread.** Export walks the store and writes
  the document on a worker thread, and import reads and parses the picked file
  on one too. The parsed members are applied by the app's poll, which has the
  `State` to run the guard, write the files and re-index (the same place the
  browser's import writes). Closing a picker is silent and changes nothing; a
  failed read or a refused guard reports a status line instead of changing the
  vault.

The codec is shared with the browser and the tests: `crates/muninn-transfer`
is pure `muninn_core` store work, so an archive written on the phone opens in
the web build (and in a standard desktop zip tool) and the other way round.

The Kotlin host under `crates/muninn-android/android/java/dev/rune/` is copied
from Rune `f3e914e863b5` (`crates/rune/android/src/main/java`), with local
startup-theme, system-text-scale and lifecycle-flush patches plus the
Muninn-only `MuninnTextScale.kt` and `MuninnLifecycle.kt` bridges.
`MuninnLaunchTheme.kt` reads the saved theme; `RuneActivity` uses it for the
window background and covers the still-black GPU surface with a `FrameLayout`
foreground until `RuneView` reports its first frame.
`RuneActivity.onPause`/`onStop` and `RuneView.flushBeforeBackground` mark their
local changes for #513. Do not set a SurfaceView background or lock its canvas
instead: the former draws over the GPU surface and hides the UI, the latter
keeps Vulkan from connecting to the native window. `scripts/check_android_so.py`
is from the same revision. Keep the upstream files in step with the Rune pin;
any local change must be marked as a Muninn patch.

**System text scaling (#512).** Rune's pinned Android host reports
`Cx::system_text_scale()` as 1.0, so `MuninnTextScale.kt` sends Android's
`Configuration.fontScale` through JNI (`nativeSetHostTextScale`) to
`muninn-ui`'s host override. `RuneActivity` installs it at startup after
`RuneView` loads the native library and updates it from `onConfigurationChanged`;
the manifest lists `fontScale` under `configChanges` so changes arrive in place.
The Kotlin and Rust sides both sanitize invalid values (non-finite, zero or
negative) to 1.0, and the shared view keeps its 1.0-2.0 clamp. A changed value
is reported by the app's poll so Rune rebuilds typography and memoized chrome
on the next frame. Desktop, iOS, web and headless runs never install the
override and keep Rune's own value. Headless 200 percent tests cover phone and
touch-tablet Settings, drawer, Board chrome, Kanban, Graph and palette/lock
dialogs; on-device 200 percent verification is still pending (portrait and
landscape; landscape is blocked by #514). The command-palette footer now omits
its results count and keyboard hint when they cannot fit the card width at the
current scale instead of overflowing.

The launch theme has a `values-night` variant so the splash follows the device
night mode, and `RuneActivity` sets the status/navigation bar icon appearance
from the *app* darkness (`setSystemBarsAppearance` / the pre-30
`SYSTEM_UI_FLAG_LIGHT_*` flags). Without that, dark icons stay on a dark app
surface when the device is in light mode, which is how the bars became
invisible.

## Local folder vaults (SAF tree)

A folder vault is the opt-in answer to "my notes are not a folder I can see":
the person picks a folder with Android's `ACTION_OPEN_DOCUMENT_TREE` dialog and
Muninn reads and writes the Markdown files in place. The app-private vault stays
the default and the way back. Settings › Vaults has an **Open folder** row, the
picked folders with their provider and grant state, and **Reconnect**,
**Refresh** and **Remove** actions. A picked folder is visible in the Files app
and to any app you give access to that folder.

### How it opens, switches and restores

- **The picker** is `ACTION_OPEN_DOCUMENT_TREE` launched by `RuneActivity`
  through `dev.muninn.SafVault.attachTreePicker`/`pickTree`; the result comes
  back in `onActivityResult` and is validated in `SafVault.onTreePickResult`.
  The wrapper calls `takePersistableUriPermission` and then reads
  `getPersistedUriPermissions` back: a provider that kept no persistable read
  grant is reported as "choose the folder again", never as a successful open.
  `EXTRA_LOADING` (DocumentsUI is still materialising the folder) says "try
  again", and a cancelled dialog changes nothing. The answer travels to Rust as
  one queued outcome (`Java_dev_muninn_SafVault_nativeTreePickResult`) that the
  app's poll drains, because the system dialog is another activity and cannot
  answer inside the frame that launched it.
- **The store** is `SafStore` over the provider's document ids (see the storage
  notes below). Opening it with `persist = true` takes the grant; opening it
  again to switch to a listed folder uses `persist = false` and checks the live
  grant first. A stale `grant` in `settings.json` is a diagnostic, never
  permission.
- **Switching** runs `State::switch_vault_with_store`, the same guards as every
  other vault switch: the open note, board and kanban save first, an unsaved or
  conflicting buffer refuses the switch, and the crash-recovery store, lock
  high-water marks and unlock sessions are re-keyed to the tree's synthetic
  root. A board or kanban from the old vault never follows you into the tree.
- **The chosen folder survives restarts.** The tree's synthetic root is written
  to `last_vault`; `saf_vaults` keeps the descriptor (URI, label, provider,
  grant, last-opened). At boot the app opens the app-private default first,
  because the Kotlin bridge is installed by the activity *after* `RuneView`
  calls `init()`. The first poll that sees `bridge_installed()` reopens the
  saved tree from its descriptor, or reports Reconnect if Android dropped the
  grant while Muninn was closed. The synthetic root never enters
  `recent_vaults`: it is an identifier, not a local folder. If the process is
  killed before that first poll, the descriptor stays listed and one tap opens
  the folder; Muninn never guesses which listed folder to reopen.
- **Reconnect** is the picker again. Only Android can restore a tree grant, so
  the row says "Permission lost. Choose the folder again to reconnect." and
  never pretends a stale descriptor still works.
- **Refresh** re-reads every descriptor's live grant and, for the open tree,
  drops the store's cached paths and flags (`SafStore::invalidate`) and re-lists
  every folder. It refuses while the open note has unsaved edits or a conflict
  is waiting: SAF has no atomic replace to make a torn read safe.
- **Remove** switches back to the app-private default first when the tree is
  open (through the ordinary guards), releases the persisted Android grant and
  forgets the descriptor. It never deletes a document. The MRU cap releases the
  grant of every descriptor it evicts, and a settings file that held more than
  eight descriptors has the extra grants released once the bridge is installed.
- **Attachments** open with `ACTION_VIEW` on the provider's document URI with a
  temporary read grant. There is no **Reveal in file manager** row on the phone
  and none on the web build: neither has a local path to reveal.
- **Eight descriptors** (`SAF_VAULTS_MAX`), newest first. The ninth evicts the
  oldest and releases its Android grant.

### What the storage layer is

- **Kotlin `dev.muninn.SafVault`** (`crates/muninn-android/android/java/dev/muninn/SafVault.kt`)
  is the byte-level wrapper over `ContentResolver` and `DocumentsContract`:
  `list`, `read`, `write`, `create`, `rename`, `delete`, `stat`. A directory is
  one minimal-projection query (`COLUMN_DOCUMENT_ID`, `COLUMN_DISPLAY_NAME`,
  `COLUMN_MIME_TYPE`, `COLUMN_FLAGS`, `COLUMN_SIZE`, `COLUMN_LAST_MODIFIED`),
  never a `DocumentFile` walk with one query per child. Columns are looked up by
  name, so a provider that reorders or omits an optional column cannot shift a
  name into size or flags. Tree URIs and document URIs are kept apart with
  `getTreeDocumentId` and `buildDocumentUriUsingTree`. Children marked
  `FLAG_PARTIAL` (the provider is still fetching them) are returned with their
  flag and hidden by the Rust store; a later listing is what clears the bit.
  Create verifies the provider's actual display name against the requested
  name for files and folders, renames once when a provider appends an
  extension, and fails cleanly if the stored name still differs; failure
  cleanup deletes only the created document URI (including a renamed URI) and
  never an existing document. A `.excalidraw` board is created as
  `application/octet-stream` so providers keep the exact extension instead of
  appending `.json`, and a blank MIME column on a created folder falls back to
  the requested folder MIME.
- **Rust `muninn-saf`** implements `VaultStore` over a synthetic root derived
  from the tree URI, with a relative-path to document-id map and one provider
  query per folder level the vault has not seen. A listing is authoritative for
  its folder: it prunes cached paths the provider no longer returns, so an
  external rename cannot leave a stale `exists` answer behind, and it owns the
  `FLAG_PARTIAL` decision (hidden from listings, `WouldBlock` on read). A
  provider row whose document id already names another path (including the tree
  root) is skipped rather than followed. It passes the #470
  `store_conformance` suite against an in-memory backend, so the vault's
  create, write, rename, move, trash and guarded-write flows are the same ones
  the native and memory stores are held to. Creation enforces the exact
  requested name for both files and folders. A rejected created document is
  deleted only when its id is fresh and not the tree root; an id collision
  with a known path or the root is rejected without deleting the existing
  document. Listings best-effort recover legacy 0.18.0 `<name>.excalidraw.json`
  boards created under the old MIME mapping by renaming them to
  `<name>.excalidraw` when the target is absent; an existing target is never
  overwritten, and an entry whose provider lacks rename support, is partial,
  or fails to rename is left untouched.
- **Rust `muninn-android-saf`** is the Android-only JNI crate: the Kotlin
  wrapper is called from whatever worker thread performs the operation, each
  call attaches to the VM, opens and closes its own descriptor, and detaches.
  Directory rows are decoded in small JNI local frames so a large notes folder
  cannot exhaust ART's local-reference table. Listing row count, row length and
  document bytes are capped on both sides of the bridge. It is the workspace's
  one audited `unsafe` exception; `muninn-android` keeps its `deny(unsafe_code)`.
- **`muninn-android`'s `saf_host`** registers the shared UI's folder-vault
  hooks, keeps a weak handle to each open `SafStore` (Refresh and attachment
  viewing need the concrete store) and drains the picker queue plus the deferred
  boot restore from the app's poll. `scripts/android-build.sh` refuses an APK
  whose `.so` does not export both
  `Java_dev_muninn_SafVault_nativeInstall` and
  `Java_dev_muninn_SafVault_nativeTreePickResult`, so a dropped bridge is a
  build failure rather than an `UnsatisfiedLinkError` on a device.
- **Settings descriptor** (`saf_vaults` in `settings.json`): the tree URI, its
  display label, the provider authority, the last observed grant state and the
  last time it was opened. A descriptor is a URI grant, not a path; removing one
  releases the grant and never deletes a file.

Honest limitations, because a document provider is not a filesystem:

- **No atomic replace.** A save rewrites the document in place
  (`openFileDescriptor(uri, "wt")`); SAF has no temp document plus rename. A
  crash can leave a torn file. The vault's recovery copy is the safety net:
  last-write-wins, never atomic. A cross-folder move is a copy followed by a
  delete and is not transactional either.
- **No inode identity.** There is no hard-link count, no symlink, and no
  `same_file` beyond "same document id". A provider may also return the same
  document under a new id after a rename.
- **No reliable mtime or change notify.** Provider stamps can be whole seconds,
  zero, or absent, so the store reports `reliable_mtime == false` and the 1.5 s
  external-change watcher takes an empty snapshot instead of inventing a
  change. There is no `ContentObserver`; a reload is the explicit **Refresh**
  row. A plain folder listing already drops paths the provider no longer
  returns.
- **No POSIX rename.** A move across folders is a copy followed by a delete,
  and replacing an existing name writes the target before removing the source.
  A folder cannot be moved inside itself (that is refused before either side is
  touched). A provider that refuses `FLAG_SUPPORTS_WRITE`,
  `FLAG_SUPPORTS_RENAME`, `FLAG_SUPPORTS_DELETE` or `FLAG_DIR_SUPPORTS_CREATE`
  fails the operation with a permission error instead of silently losing bytes.
- **Legacy board recovery is best effort.** A `.excalidraw.json` board from
  0.18.0 is renamed to `.excalidraw` on listing only when the target name is
  absent and the provider supports rename. If the target exists, the entry is
  partial, or the provider refuses or fails the rename, the original file is
  left unchanged and keeps its `.excalidraw.json` name.
- **No local path.** `Vault::root` is an identifier, not something `std::fs` or
  a shell can open. No "Reveal"; attachments go through `ACTION_VIEW`.
- **No cloud SAF.** Only a folder a document provider exposes as a local tree
  is supported. Google Drive stays the sync path, not a live vault, and
  OneDrive is import/export only.
- **No sync, no cross-app locking.** The sync engine assumes POSIX rename and a
  local path, so the Sync tab refuses a folder vault and says why. Another app
  editing the same folder is not locked out; the recovery copy and mtime
  checks (where the provider has them) are the only protection.
- **Uninstall deletes the app, not your folder.** The app's private vault is
  deleted when you uninstall Muninn; a folder you picked is not. The grant goes
  with the uninstall, so a reinstall asks you to pick the folder again. To keep
  an app-private vault, use **Export vault** as before.
- **No device verification is claimed here.** Every check below that needs a
  phone or a provider is a manual gate for the release; CI runs the host tests,
  the Android cross-compile and `kotlinc`.

### Manual device gates

Run these on a device or emulator before calling the folder feature shipped.
Nothing in this repository claims they passed.

1. Cold launch with the new `SafVault.attachTreePicker` call: no
   `UnsatisfiedLinkError` and no `SafVault` exception in logcat; the Vaults tab
   opens with the app-private list and the Folder vaults section.
2. Settings › Vaults › Open folder › a subfolder of local device storage
   (Documents or Download). The folder appears with its label and "Read and
   write", opens, and a note edit round-trips to the Files app.
3. The same on an SD-card tree: switch back to the default, relaunch, and the
   folder reopens without a picker (persisted grant restored after the bridge
   installs).
4. A read-only provider: the folder opens, and a save reports the catalogued
   permission error instead of a silent loss.
5. Grant loss: revoke the folder in system settings (or delete/move it), open
   Settings › Vaults, Refresh, and confirm the row reads Reconnect; Reconnect
   and pick the folder again, and confirm it opens.
6. Refresh: edit a note in the Files app while Muninn shows the folder, tap
   Refresh, and confirm the new note appears (and an unsaved Muninn buffer
   refuses the refresh).
7. Remove: remove the folder, confirm the app switches to the default, no file
   in the picked folder is deleted, and the system settings app no longer lists
   Muninn's access to that folder.
8. Process kill mid-edit: a recovery copy restores the note after relaunch.
9. Attachment: tapping an image embed in a folder vault opens a viewer, and no
   viewer installed shows the honest "No app on this device" line.
10. Sync tab while a folder vault is open: the refusal card is drawn, Connect is
    absent, and switching back to an app vault restores the Drive controls.
11. Create a board in a folder vault, save, switch away and back, and reopen it.
    The file keeps the exact `.excalidraw` name with no `.json` suffix; on a
    provider that appends an extension, creating the board either lands on the
    exact name after the rename fallback or fails clearly with no orphaned or
    deleted document.
12. Create or open a legacy `<name>.excalidraw.json` board in a folder vault.
    When rename is supported and `<name>.excalidraw` is absent, opening lists
    and renames it to the exact name; when rename is unsupported or the target
    already exists, the legacy file is left untouched and no document is
    overwritten.

## Building

Prerequisites: Android SDK platform and build-tools, NDK r28+, `kotlinc`, JDK
`keytool` and `jarsigner` (a full JDK, not just a JRE), `python3`, `unzip`, and
the Rust targets `aarch64-linux-android` / `x86_64-linux-android`. The Play
services AARs, the `androidx.collection` jar and the pinned bundletool jar are
in the repository (`crates/muninn-android/vendor/`); the build never downloads
them.

The toolchain is not pinned by a lockfile, so the build checks the parts that
affect shipped bytes and fails instead of guessing: NDK r28 or newer (16 KB
page alignment; the last release verified here is 28.2.13676358, r28c) and
build-tools 35 or newer (`zipalign -P`; verified with 36.1.0). The script
ignores preview directories (`36.0.0-rc1`, `android-36-ext`) when it picks the
newest toolchain. Kotlin `kotlinc` 2.4.21 is what this slice was built with. A
different version is allowed, but a release should record the versions it
used.

Builds are reproducible in the archive metadata: `SOURCE_DATE_EPOCH` defaults
to the commit time (override it to reproduce a specific archive), every staged
file's mtime is pinned to it, and `zip -X` omits per-host extra fields. The
native library is stored uncompressed in the APK so `zipalign -P 16` can align
it; `scripts/check_android_so.py` also asserts every `PT_LOAD` segment is
aligned to at least 16 KB.

```sh
rustup target add aarch64-linux-android x86_64-linux-android
ANDROID_HOME=/path/to/sdk ANDROID_NDK_LATEST_HOME=/path/to/ndk \
  scripts/android-build.sh --abi arm64-v8a
```

`--release` is required for a Play upload and recommended on devices with
PowerVR GPUs (Pixel 10/11). A debug build emits SPIR-V debug info that
PowerVR's Vulkan compiler aborts on with
`spvcompiler: unexpected source language`; release builds omit it and launch
normally.

The APK lands in `target/android/muninn-android/<abi>/`. The manifest targets
API 36 (Play's current requirement) and uses Rune's `dev.rune.RuneActivity`
with `adjustNothing`, letting the host map the software keyboard to
`Cx::keyboard_inset()` instead of resizing the surface. The committed
`AndroidManifest.xml` is a template with neutral `versionCode="0"` /
`versionName="0.0.0"` placeholders: `scripts/android-build.sh` generates a copy
in the build output with `versionName` read from the workspace `Cargo.toml` (or
`MUNINN_ANDROID_VERSION` for a build from a tag) and a semver-derived monotonic
`versionCode` (`0.15.0` -> `1500`), then links that copy into the APK or AAB.
`--bundle` refuses a prerelease version such as `0.16.1-rc1`: it maps to the
same `versionCode` as `0.16.1` (both `1601`), which Play rejects as a duplicate.
A sideload APK may still carry the prerelease name.

The debug APK is generated with `android:debuggable="true"` (release APKs and
the Play bundle are not), so `adb`, `run-as` and a debugger can attach. It is
not a smaller or "safe" build of the release binary otherwise; the Rust profile
(`--release`) is what changes performance, so "debug" here means the local
sideload build, not a guaranteed unoptimized one.

The debug key is **generated locally on first build** at
`~/.android/muninn-debug.keystore` (mode 0600, password `android`) and reused
from then on; the build prints its SHA-1 after signing. **Back it up.** The
sideloaded app's Google identity is the package name plus that SHA-1, so losing
the file breaks Google sign-in on every existing sideload install until a new
Android OAuth client is registered for the replacement key, and a rebuilt APK
signed by the new key cannot update the old install in place. Register the
printed SHA-1 with package `com.muninn.android` for the **debug** Android OAuth
client used by sideloaded APKs. A Play upload uses the separate upload key
described below.

## Play distribution

Google Play requires an **Android App Bundle** (`.aab`) for a new app or
release; an APK is not accepted for the Play listing. APKs remain useful for
`adb install`, direct sideloading, and Play **internal app sharing**.

Build the release upload bundle (both supported ABIs in one bundle):

```sh
ANDROID_HOME=/path/to/sdk ANDROID_NDK_LATEST_HOME=/path/to/ndk \
  scripts/android-build.sh --release --bundle
```

The output is `target/android/muninn-android/muninn-android-<version>.aab`.
`--bundle` builds `arm64-v8a` and `x86_64` from the same source, assembles one
base module (`manifest/AndroidManifest.xml`, `resources.pb`, `dex/classes.dex`,
`res/`, `lib/<abi>/libmuninn_android.so`), checks that layout, then runs the
vendored `crates/muninn-android/vendor/bundletool/bundletool-all-1.18.3.jar`
with `build-bundle`. The jar is verified against `SHA256SUMS`
(SHA-256 `a099cfa1543f55593bc2ed16a70a7c67fe54b1747bb7301f37fdfd6d91028e29`),
so there is no build-time network. The `.aab` is signed with `jarsigner`;
`apksigner` cannot sign an app bundle.

For Play enrollment and listing uploads, use only a bundle signed with the
persistent upload key: either built locally as above, or the
`muninn-android-aab` artifact from a trusted push to `main` after an
administrator configures the repository secrets. The CI artifact is a non-tag
main build, not a tagged release; keep its `SIGNING-NOTICE.txt` with the
commit, ref and signing mode, verify the printed upload-key SHA-1 against the
documented fingerprint, and never upload the ephemeral
`muninn-android-aab-internal-only` artifact. Configuring the repository secrets
is an external admin step described in `docs/release-admin.md`.

### Upload key versus Play app-signing key

The bundle is signed with a **separate, persistent upload key**, not the debug
key:

- keystore: `~/.android/muninn-upload.keystore`
  (`MUNINN_UPLOAD_KEYSTORE` overrides it);
- password: `~/.android/muninn-upload.keystore.pass` mode 0600
  (`MUNINN_UPLOAD_STOREPASS` overrides it; the signing step passes it to
  `jarsigner` through `-storepass:env`/`-keypass:env`, so the value never
  appears in the process arguments, and the 0600 file is kept in step with it);
- alias: `muninn-upload` (`MUNINN_UPLOAD_ALIAS`).

`--bundle` prints the upload key's **SHA-256 and SHA-1** after signing; record
them with the release. The first AAB uploaded to Play locks this upload key on that first upload, so
**back up the keystore and the password file** somewhere durable and offline.
Losing them blocks updates until the Play Console's upload-certificate reset
flow completes. Never commit the keystore, the base64 encoding or the password
to git, and never paste them into a log or build output.

### CI builds and the upload key

The `Android AAB` job in `.github/workflows/ci.yml` can sign with the
persistent upload key only on a trusted push to `main` (`github.event_name ==
'push'` and `github.ref == 'refs/heads/main'`). Pull request and merge-queue
(`merge_group`) runs never receive these repository secrets and always use an
ephemeral throwaway key. Configuring the secrets is an external repository
admin step; see `docs/release-admin.md`.

These repository secrets configure persistent signing:

- `MUNINN_UPLOAD_KEYSTORE_BASE64`: base64 of the backed-up
  `~/.android/muninn-upload.keystore`, encoded without line wrapping (for
  example `base64 -w0 ~/.android/muninn-upload.keystore`);
- `MUNINN_UPLOAD_KEYSTORE_PASS`: that keystore's password (the contents of
  `~/.android/muninn-upload.keystore.pass`);
- `MUNINN_UPLOAD_KEYSTORE_ALIAS` (optional): the key alias, default
  `muninn-upload`.

On a trusted push to `main`, the persistent step decodes the keystore strictly
into `$RUNNER_TEMP` with mode 0600, writes the password to a separate 0600
file, and checks `keytool -list -v` for the configured alias. It requires a
`PrivateKeyEntry` whose certificate SHA-1 matches the documented persistent
upload-key fingerprint
`E0:28:8B:3E:7F:94:2B:9D:7E:26:9A:71:9D:5D:5C:04:E4:EA:E1:CF`; malformed or
empty base64, an unknown alias, a non-`PrivateKeyEntry`, or a different
fingerprint fails the job instead of signing. If only one of
`MUNINN_UPLOAD_KEYSTORE_BASE64` or `MUNINN_UPLOAD_KEYSTORE_PASS` is set, or
`MUNINN_UPLOAD_KEYSTORE_ALIAS` is set alone, the job also fails rather than
falling back to an ephemeral key. Temporary key paths are passed only to the
`Build signed AAB` step through step outputs, not `GITHUB_ENV`, and the
keystore and password files are removed in an `if: always()` cleanup step. The
job never echoes the base64, password or keystore bytes.

When persistent signing is selected, the artifact is `muninn-android-aab`,
with a `SIGNING-NOTICE.txt` and step summary recording the commit, ref,
non-tag main build status and a reminder to verify the printed upload-key
SHA-256 and SHA-1 match the backup before uploading to Play. If the persistent
secrets are absent on a trusted push, the job generates a throwaway key and
uploads `muninn-android-aab-internal-only`; its notice and summary record the
commit, ref and non-tag CI build status and say it is for Play internal app
sharing, device testing and review only. Do not enroll or upload an
ephemeral-key bundle to the Play listing: Play App Signing locks the first
upload key, and the throwaway key is not retained. Every ephemeral CI run
generates a new random key, so its SHA-1 changes each run; the historical
SHA-1 `55:BA:81:E4:13:74:21:CD:47:55:4C:91:1E:7C:E1:09:2B:62:48:38` from one
earlier ephemeral artifact is only an example, not a stable CI key. The
persistent upload key known for this project has SHA-1
`E0:28:8B:3E:7F:94:2B:9D:7E:26:9A:71:9D:5D:5C:04:E4:EA:E1:CF`. Play
enrollment and listing uploads use the persistent local or repository-secret
key.

The upload key is **not** the Play app-signing key. Play re-signs the APKs it
serves with its app-signing certificate, so the upload SHA-1 never identifies
the installed app. Each Android OAuth client holds exactly one SHA-1, so the
debug key and Play's app-signing key need two separate clients; the upload key
is never used at runtime. The registered Play **Android OAuth client** matches
the app-signing SHA-1
`F0:E5:69:79:CC:A3:D3:E4:B7:BD:AB:74:0E:6F:01:F5:F9:62:EE:09`, not the upload
key; do not register the upload-key SHA-1 for Drive sync. Play Console also
records that certificate's SHA-256 as
`6E:51:24:94:BB:8A:18:E6:BE:4C:1E:93:63:FB:66:1D:00:12:3E:CF:A2:A1:B1:57:2F:B7:32:19:D9:71:3E:E6`
(recorded from the Play Console, not verified by this repository). A sideloaded
APK from this script still uses the debug key and the debug client
`A3:2B:68:6C:3D:C8:7C:9C:84:E6:9F:3E:96:71:6C:26:BF:3F:D4:F3`.

The build already enforces NDK r28+ for 16 KB page alignment, and bundletool
1.17+ defaults generated APKs to 16 KB. A local `bundletool build-apks` check
of this AAB confirmed the arm64 split stores
`lib/arm64-v8a/libmuninn_android.so` uncompressed, 16 KB aligned, with
`android:extractNativeLibs="false"`.

The consent screen is published (In production), so access is not limited to a
temporary test cohort. Play internal app sharing is for quick device checks;
only the `.aab` goes to the Play listing.

## Sync

The phone Sync tab is Google Drive only: one binding, manual **Sync now**, no
background service. It is the shared UI's Android surface
(`crates/muninn-ui/src/android_sync.rs`) over the same `muninn_sync::run_sync`
engine as the desktop, with the app-private vault as the store. GitHub PAT and
the Tailscale host stay desktop/browser doors in this slice.

The tab renders the store name, an authorization state line, a status line,
and **Connect / Sync now / Cancel / Disconnect**. The state line tells the
person whether Drive is connected, not connected, expired or failed; a failure
carries readable copy instead of a transient toast. Disconnect removes the
binding and its credential only; local notes and the Drive copy are untouched.

### Authorization with Play services

Google does not accept a redirect URI for an Android OAuth client in 2026, and
an HTTPS App Link would need a Web client plus a verified domain. Muninn
therefore uses Google Identity Services' `AuthorizationClient` from Play
services and passes **no client id, no redirect URI and no secret**:

1. `MuninnAuthorization.authorize(activity)` builds an `AuthorizationRequest`
   with one scope, `https://www.googleapis.com/auth/drive.appdata` (the value
   of the server client's `DriveScopes.DRIVE_APPDATA`; the Android artifacts do
   not ship that class).
2. `Identity.getAuthorizationClient(activity.applicationContext).authorize(request)`
   returns a `Task<AuthorizationResult>`. Play services silently returns a
   token when the grant is still valid; when it needs consent the result
   carries a `PendingIntent`, which `RuneActivity` launches with
   `startIntentSenderForResult` and routes back through
   `getAuthorizationResultFromIntent`.
   The **Context** overload is deliberate. The Activity overload registers a
   connectionless lifecycle helper, and Play services then resolves
   `androidx.fragment.app.FragmentActivity`; `RuneActivity` is a plain
   `android.app.Activity` with no AndroidX, so the Activity overload fails with
   `NoClassDefFoundError` before consent. The Context form returns the same
   consent `PendingIntent` while the Activity still launches it and receives
   the result.
3. `RuneActivity.onCreate` calls `MuninnAuthorization.install(this)` before
   Rune's native init. That hands Rust one global reference to the Kotlin
   object (`nativeInstallBridge`). A Connect or renewal calls the object's
   `requestFromNative()` through JNI; the bridge posts the request to the UI
   thread, so the sync worker never touches the activity directly.
4. On success the bridge computes a conservative expiry (55 minutes; the
   result carries no expiry and the token is opaque) and calls
   `nativeInstallAccessToken`. Rust copies it into a process-wide
   `Zeroizing<String>` (`crates/muninn-android/src/authorization.rs`) and
   `android_authorize_hook` turns it into a `TokenSet` with `refresh: None`.
   The token is read once and stored in the Keystore-backed credential store;
   it never reaches a log, a setting or the vault.
5. Cancel, no network, missing/outdated Play services and `DEVELOPER_ERROR`
   become a token-free status in Rust, which the Sync tab renders. The bridge
   catches its own exceptions; it never crashes the activity, and a failed
   attempt can be retried.

The manifest keeps no `VIEW`/`BROWSABLE` filter and no OAuth scheme. Play
services adds its required manifest entries (`com.google.android.gms.version`
and its activities) at build time from the vendored AARs.

### Renewal: access token only

Android authorization returns an access token, not a refresh token. The
access token is treated as living about **55 minutes**; before every run,
`android_sync_now` reads the stored token and reauthorizes when it is missing
or expires within **five minutes**. `AuthorizationClient` is called again:
silently when the grant is still valid, with Google's consent screen when it is
not. The new token and expiry replace the stored one, and the UI says it is
asking Play services rather than claiming the run already started.

If Google rejects the token during a run (401 or a revoked grant), the stored
credential is deleted so the next Sync Now reauthorizes instead of reusing a
dead token, and the card shows the failure. If the token expires *during* a run
and the engine reaches its refresh path, there is no refresh token to send; the
run fails closed with the grant-expiry copy rather than panicking. The web
token endpoint is never called from Android.

There are two independent clocks. The **access token** lasts about an hour
(55 minutes here) and renews silently. The consent screen is published (In
production), so the grant is not a short-lived trial grant; the access token is
still refreshed about hourly.

A refused or failed request reaches Rust immediately through
`nativeAuthorizationFailed`; the worker's own six-minute backstop only covers a
callback that never arrives. That is deliberately longer than the bridge's
five-minute in-flight window (`IN_FLIGHT_TIMEOUT_MILLIS`), so a consent screen
the person is still reading is never reported as a timeout while Play services
can still answer. A late answer from a superseded request is discarded by the
bridge's per-attempt id instead of failing the newer attempt. That id is
bridge-local: Rust still correlates by its process-wide generation, so two
overlapping native attempts share the newest token (the retry is idempotent).

### Build signing requirement

The Android OAuth client is public: it has no secret, and Play services
matches the package name `com.muninn.android` plus the signing certificate's
SHA-1. The identity of the installed APK selects the client; app code never
reads a client id or certificate.

Two Android clients are registered for this project:

| Build | Client id (registration only) | SHA-1 |
| --- | --- | --- |
| debug / sideload | `39034215624-5eh3qto7g11571gj713u26de8su27nuq.apps.googleusercontent.com` | `A3:2B:68:6C:3D:C8:7C:9C:84:E6:9F:3E:96:71:6C:26:BF:3F:D4:F3` |
| Play-installed | `39034215624-furjncah4pkc2d54idfgmuvdi0oqr7sm.apps.googleusercontent.com` | `F0:E5:69:79:CC:A3:D3:E4:B7:BD:AB:74:0E:6F:01:F5:F9:62:EE:09` |

- Debug builds sign with `~/.android/muninn-debug.keystore` (created only if
  missing). Its SHA-1 must stay the debug value above; a different debug
  keystore needs a new Android OAuth client.
- `scripts/android-build.sh` prints the SHA-1 after signing. It is evidence,
  not an input to app code.
- **Play App Signing re-signs the APK with Play's app-signing certificate**,
  which is not the upload key. That is why the Play-installed client uses the
  Play SHA-1. Never assume the debug or upload SHA-1 covers a Play build, and
  do not hardcode either certificate in the app.
- `apps.googleusercontent.com` appears in this document only as the
  registration name Google shows in the Cloud console; the app does not pass
  it.

The desktop client id and secret are unchanged and are not used on Android.

### Registering a client for a different key or Play App Signing

1. In the Google Cloud project, enable the **Google Drive API**.
2. Configure the OAuth consent screen (External) and keep it published (In
   production) so any Google account can sign in. Keep the privacy-policy URL
   current. With the screen published, the account allowed by the consent
   screen is the signed-in account; no separate list has to be maintained.
3. Create credentials → OAuth client ID → **Android**. Package name
   `com.muninn.android`; SHA-1 from the one signing key that will actually
   install the APK. An Android OAuth client holds exactly one SHA-1, so the
   debug key and Play's app-signing key are registered as two separate clients;
   the upload key is never used at runtime. An Android client has no redirect
   URI to enter.
4. Wait for the new client to activate. New clients can take minutes to hours.

### Activation delay and `DEVELOPER_ERROR` / code 10

A newly created Android client can take minutes to hours to become usable.
If authorization fails with `DEVELOPER_ERROR` (Play may report code 10), the
client is not active yet or package/signing SHA-1 does not match the installed
APK:

- confirm the package is `com.muninn.android`;
- compare the SHA-1 printed by the build with the client's registered SHA-1;
- wait and retry; do not create a second client for the same key in a loop.

If Google shows `access_denied` or an "unverified app" page, check that the
consent screen is published and that the account is allowed to use the app;
it is an authorization problem, not an app crash.

### Where tokens live

The credential store is `crates/muninn-android/src/credentials.rs`; the Kotlin
Keystore wrapper is `android/java/dev/rune/MuninnKeystore.kt`.

- The `AuthorizationClient` access token is persisted in the same
  Keystore-backed store the desktop's credentials use: `TokenSet { access,
  refresh: None, expires_unix_ms }`, encrypted at rest. The process-wide
  zeroizing holder in `crates/muninn-android/src/authorization.rs` is only the
  hand-off from Kotlin; it is not the durable copy.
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
- A Keystore invalidation (device reset, lock-screen change, wiped alias) or a
  blob version this build cannot read makes the data key unwrappable: Kotlin
  deletes the blob, the account `.cred` files and the alias, and reports a
  recoverable sign-out. A transient IO failure (full disk, interrupted write)
  keeps the alias and blob so the next launch can unwrap the same key instead
  of signing the person out. Tokens never go to logs, settings or the vault.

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

# 3. Settings > Sync: Drive-only card, authorization state (Missing), Connect /
#    Sync now / Cancel / Disconnect and a readable status line. Capture a
#    screenshot.

# 4. Disconnect with no token is safe and never deletes notes.
#    Expect "Nothing is connected. Local notes were not changed.", then open a
#    note and confirm its text is intact.

# 5. Connect: Play services completes authorization. A still-valid grant
#    returns without a screen; a fresh or expired one opens consent, which the
#    signed-in account approves. Then confirm the card moves to connected and
#    logcat shows "muninn: Google authorization token installed" without the
#    token.
adb logcat -c
# Tap Connect in the UI, then:
adb logcat -d | grep -E "FATAL EXCEPTION|AndroidRuntime|NoClassDefFoundError|muninn: Google authorization"
# Cancel must log a readable "Google authorization failed" status, not a crash.

# 6. Sync now with a Ready token publishes/pulls through the Drive app-data
#    folder. A second Sync now while one runs is refused.

# 7. Export vault: the palette row opens the system save dialog and writes
#    muninn-vault.zip to the folder you pick. Re-open it with `unzip -l` to see
#    the notes, boards and attachments; a cancelled dialog writes nothing.
adb shell am force-stop com.muninn.android
adb shell am start -W -n com.muninn.android/dev.rune.RuneActivity

# 8. Import vault: edit the open note and leave it unsaved, then run Import
#    vault. Expect the "save or discard" status line and an unchanged vault.
#    Save the note, import the same archive, and expect the vault to re-index.
#    Import into a fresh install (step 9) to prove the notes come back.

# 9. Keystore first run: clear app data to force it, relaunch, confirm the note
#    UI still starts and Connect reports the credential state (not a crash).
adb shell pm clear com.muninn.android   # destructive: resets to the starter vault
adb shell am start -W -n com.muninn.android/dev.rune.RuneActivity

# 10. No secrets in logcat.
adb logcat -d | grep -iE "ya29\.|1//0|access_token|refresh_token|client_secret"
# Expect no app lines. adb's own command echo is not app output.
```

If `/tmp` is full, point `TMPDIR` and `CARGO_TARGET_DIR` at a roomy cache.
The build script still looks for its APK below `target/<abi>/`; when
`CARGO_TARGET_DIR` points elsewhere, make `target` a symlink to it
(`ln -sfn "$CARGO_TARGET_DIR" target`) so the script's output checks resolve.

There is no launch-intent shortcut any more: Connect is the entry point, and
the authorization state is the evidence the bridge ran. Do not put a real
account or token in a bug report.

### Reporting a bug

GitHub issues are the right channel for a bug that needs triage or a fix: the
device and Android version, the app version or commit, what you expected, and
a screenshot or `adb logcat` excerpt. A DM is fine for a quick question, but
paste the report into an issue so the evidence is not lost.

### Device status (2026-12-07)

Tested on a Pixel 10 (Android 17, arm64 release APK signed with the registered
debug key, package `com.muninn.android`):

- Cold launch after installing stage 9b: no crash and no
  `NoClassDefFoundError`; the note UI and Sync tab render.
- The Sync card renders the authorization state row and the four actions.
- Connect on the unlocked device, with the signed-in account already
  authorized, returned silently through Play services: the card moved from not
  connected to connected and logcat showed
  `muninn: Google authorization token installed`. No consent screen was
  needed because the grant was still valid; a fresh or expired grant shows
  Play services' consent screen instead. The process stayed alive.
- Disconnect after that Connect removed the binding and its credential, moved
  the card back to not connected with "Credentials for this binding were
  removed. Local and remote notes were not deleted.", and the open note kept
  its text.
- A real **Sync now** round-trip was then verified by the app owner on the
  phone: the local vault's files arrived in the Android app-private vault
  through Drive's hidden app-data folder.
- No access-token or refresh-token string (`ya29.`, `1//0`, `access_token`,
  `refresh_token`, `client_secret`) appeared in logcat.
- Failure handling was exercised while bringing the bridge up: a missing
  `androidx.collection.ArraySet` and then the Activity overload's missing
  `androidx.fragment.app.FragmentActivity` both produced a readable status
  instead of a process crash. The first is fixed by vendoring
  `androidx.collection`; the second by using the Context overload, documented
  above.

**Cold-start ordering (fixed in code).** `init()` installs the sync hooks
before the activity can hand Rust the Keystore data key or the authorization
bridge. The host installs both the key and `MuninnAuthorization` before the
`RuneView` constructor and resolves the store lazily on each credential
operation, so Connect can use the key and reach Play services on the first
launch. If no key can be unwrapped, Connect still fails closed with "sign in
again" instead of crashing. Unit tests pin the Kotlin call order and the
fail-closed path.

## Not in this slice

- The Play services round-trip is implemented and device-verified (see
  **Device status**); Google Cloud console work remains manual: publishing the
  OAuth consent screen and keeping the debug and Play-app-signing Android
  clients registered. See **Sync** above.
- SAF **document-tree** folders are usable: the picker, the Vaults-tab list with
  Reconnect/Refresh/Remove, switching through `switch_vault_with_store`, the
  boot restore, `ACTION_VIEW` attachments and the honest sync refusal are in
  this build. What remains is **device verification** (the manual gates under
  **Local folder vaults** are not claimed to have run), cloud folders (Drive is
  sync, OneDrive is import/export), and cross-app locking. Biometrics and
  background sync remain deferred, and export/import still use the single-file
  SAF pickers.
- The app-private vault is unchanged; the phone Board now edits through the
  shared touch controls (see **Board on phones and touch tablets**).

## Vault choice on Android (decision, 2026-12-13)

The app-private vault remains the default and keeps `FsStore`'s atomic writes, mtimes and watcher. Following tester feedback, a **local SAF tree folder** (`ACTION_OPEN_DOCUMENT_TREE`, persisted grant) is available as an opt-in so Android users can open and switch a folder they own, like desktop's `--vault`. The first two prerequisites have shipped: real export/import through Rune's single-file SAF pickers (#468/#472) and honouring `last_vault` across restarts (#469/#474). The folder picker, the Settings › Vaults folder list with Reconnect/Refresh/Remove, and switching through `switch_vault_with_store` are now in the tree (#471); device verification is the remaining manual gate, not an absent feature.

Cloud folders are **not** a SAF live vault: Drive is served by the existing sync, OneDrive by import/export until a Graph integration. `MANAGE_EXTERNAL_STORAGE` stays out of the Play build. SAF vaults accept weaker guarantees (no atomic replace, no inode identity, no reliable change notification) and use a last-write-wins recovery copy; the explicit **Refresh** row in Settings › Vaults is the way to re-list. See `docs/research/android/05-mobile-plan.md` decision 2 and the umbrella issue for staged gates.

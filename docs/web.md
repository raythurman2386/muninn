# Web: architecture decision and staged plan

Status: records the #240 architecture decision (Option A below) and stages the
WASM port. The security boundary is #238. This is a plan, not a promise of order:
each slice is a separate PR with its own review, and the tracker checkboxes live
on #240.

## Current state (surveyed 26 Nov 2026)

**The framework is web-capable.** The pinned Rune (`f3e914e`) is not the
"experimental web target" #240 was written against:

- `wasm-bindgen` is a dependency of `rune-core`, `rune`, `rune-kit`,
  `rune-text`, `rune-image` and `rune-spell`.
- `App::canvas_id` mounts the app onto a page `<canvas>`
  (`app.rs:983`), with `fit_content_height` for inline embedding.
- A hidden **semantic DOM layer** mirrors headings, links and buttons over the
  canvas, so screen readers and browser Find-in-page work on a GPU-drawn UI.
- Web clipboard (copy events, PNG), web fonts (Geist + Geist Mono variable
  faces, self-hosted on the marketing site; OpenMono supplies box-drawing
  glyphs neither Geist face has), `Key::ContextMenu` and `OsCursor` all work
  on web.
- `rune-gpu` has WebGPU/WebGL health checks and a fallback path.
- `rune/scripts/web-build.sh` is a complete packaging path: `wasm-bindgen`
  CLI, optional `wasm-opt`, generated HTTPS-ready HTML, a `--dev --watch`
  loop, bundle size reporting and `--remap-path-prefix` so builder paths stay
  out of the artifact. Muninn's tree does not pull `rune-luau`, so **no WASI
  SDK is needed**; a Muninn web build is plain Rust → wasm-bindgen.

**Muninn's portability ladder** (CI-enforced where it exists):

| Crate | wasm32 status |
| --- | --- |
| `muninn-core` | **clean**, enforced by `xtask wasm-check` in CI (#237/#242) |
| `muninn-graph` | **clean**, same guard |
| `muninn-i18n` | **clean**, zero dependencies and pure data, enforced by `xtask wasm-check` in CI |
| `muninn-import` | one dependency (`anydoc`); needs a check, likely gateable |
| `muninn-ui` | ~21 of ~52 modules touch fs / clock / threads (see the boundary) |
| `muninn-sync` | the default `native` feature is hard-native (blocking `reqwest`, `keyring`, loopback auth, Tailnet host); the `web` feature compiles the engine, GitHub/Drive clients, credential contract and state keys for wasm32 |

`muninn-core` has ~137 filesystem call sites and five clock reads
(`SystemTime`/`Instant`). All of them sit behind `Vault::load` /
`walk` and the write paths — a single seam, not a scatter.

## The decision (#240): reuse `muninn-ui`

**Option A — chosen.** The browser front end reuses `muninn-ui` behind a
default `native` cargo feature, with a thin `muninn-web` crate for the
wasm entry point and web-only surfaces (OPFS, Web Locks, OAuth in the
browser). This replaces the ARCHITECTURE.md line that recommended a separate
front end; that recommendation predates the Rune web maturity above.

Why: the original argument for a separate front end was framework risk. That
risk has moved — the gating questions are now Muninn's own seams (fs, clock,
sync), which **every** architecture needs anyway, and which improve native
testability (a clock argument and a source-provider seam make headless tests
honest). Option B would rebuild the entire app UI (editor, reader, graph,
kanban, board, settings) in a second stack and double every future UI change;
for this project that is the expensive path, not the safe one.

**The early gate (slice 5) makes the decision reversible at the only point
where it is cheap to reverse.** The read-only demo is built *through*
feature-gated `muninn-ui`, not as a throwaway. If the demo fails on bundle
size, WebGPU/WebGL coverage, IME or a11y grounds, falling back to a separate
front end then costs only the demo itself — slices 2–4 are required by either
architecture and survive the pivot.

What stays **native-only, permanently** (the boundary, mostly from #238):

- The Desktop Google client secret (`MUNINN_GOOGLE_CLIENT_SECRET`) — never in a
  wasm bundle; web uses a public Web-application client id with PKCE/GIS.
- `muninn-sync`'s native transports (blocking `reqwest`), the OS keyring,
  loopback auth, the Tailscale host.
- Tray, autostart, self-update, native file dialogs, the vault-filesystem
  lease code (`fsutil`).
- On web these are replaced by new, web-only code (OPFS, Web Locks, GIS) —
  never by sharing the native implementation.

**Vault storage is not an OS folder.** The browser vault lives in this origin's
OPFS, private to the site and this browser profile. Settings › Vaults shows
that explanation instead of the desktop folder-path field, so there is no
"Open vault" or "New vault" action to promise a folder the build cannot reach.
Settings › Vaults has Export vault and Import vault actions (also in the command
palette) for the durable copy.

## Target: feature parity (recorded 27 Nov 2026)

The web build is a peer of the desktop app, not a viewer. By the end of the
stage it carries the same note functionality — Write, Read, Graph, Board and
Kanban over the same shared UI, a durable local vault, sync, attachments,
encryption — nothing that touches notes is desktop-only. What stays
desktop-only is OS integration that has no browser meaning (tray, autostart,
the global shortcut, self-update); that is the "complements" in the target:
the same vault, two doors.

The parity bar reshapes the late slices:

- Slice 6 owns **attachments and boards**, not just notes: the source seam
  today reports `![[pic.png]]` broken and lists no boards (per the slice-2
  handoff), so the OPFS source must expose non-note files and board files.
- Slice 6 also owns the **web store** behind the honest refusals of 4b:
  crash recovery, settings persistence, and the `LockRevs` high-water mark.
- **Tailscale is the one open parity question.** The commit-store host it
  needs is unreachable from a browser without a relay, so full parity needs
  either a self-hosted relay (slice 10) or an explicit "Tailscale is a
  desktop door" decision from Raymond. Slices 5-9 are required under any
  answer and proceed first.

## Slices

Slice 1 is merged (#237/#242: `xtask wasm-check`, the `wasm32 check (core,
graph)` CI job). The order below follows #240 with the decision applied.

### 2. `Vault::from_sources` + clock seam (enabling refactor)

Add a source seam so `muninn-core` can build a `Vault` from bytes a caller
supplies, and make time an argument.

- `Vault::load(root)` becomes a wrapper over `Vault::from_sources(...)`, where
  native feeds it the walked filesystem and web feeds it OPFS-read bytes.
  Writes move behind a small sink trait (atomic write, rename, trash,
  recovery) so the same index/preview logic serves both.
- Clock: the five `SystemTime`/`Instant` reads take a `now` argument (or an
  injected clock), per #240's "timestamps as arguments".
- Acceptance: the wasm guard stays green; native behavior is byte-identical
  (the existing suite); at least one test drives `from_sources` with
  non-filesystem sources.

### 3. Target gating + secret canary (#238)

- Gate the `option_env!` Google secret and every native-only module behind
  `#[cfg(feature = "native")]` (the new default feature) so a wasm build cannot
  link them by accident.
- CI canary: build the wasm target with
  `MUNINN_GOOGLE_CLIENT_SECRET=wasm-canary`; fail if the sentinel appears in
  any `.wasm`/`.rlib`. Build native and assert the real secret still resolves.
- Record the boundary in `SECURITY.md`.
- Acceptance: per #238 — no sentinel in the wasm artifact, native unchanged,
  no web OAuth path references the Desktop client id.

### 4. `muninn-ui` `native` feature

Move the ~21 native-coupled modules behind the feature:
`watch`, `doc_sync`, `board_sync`, `kanban_sync`, `sync_ui`, `recovery`,
`autostart`, `self_update`, `tray`, `lock_session`, `import_document`,
`omarchy`, and the fs/clock/threads spots in `state`, `settings`,
`kanban_edit`, `board_view`, `board_tools`, `board_edit`, `kanban_view`,
`kanban_dates`, `sidebar_drag`, `update`. The views themselves (editor,
reader, graph, kanban rendering, board rendering) are feature-neutral and
stay shared.

- Extend `xtask wasm-check` to
  `cargo check -p muninn-ui --no-default-features --target wasm32-unknown-unknown`
  (plus `muninn-i18n`, and `muninn-import` once seamed), so the guard that CI
  already runs grows with the port.
- Acceptance: the guard covers ui-no-native and is green; native builds and
  tests are unchanged (`--all-features` CI path identical).

### 5. `muninn-web` crate + read-only sample-vault demo — **the gate**

- A `cdylib` crate with a `#[wasm_bindgen]` entry that mounts the existing
  `view()` onto `<canvas id="…">`, renders the committed `vault/` sample
  read-only (no storage writes: the source seam supplies bytes, the sink
  trait is a no-op recorder).
- A `scripts/web-build.sh` modeled on Rune's (workspace-generic, no WASI
  dependency), producing a static folder behind nginx locally.
- **Measure and record**: bundle size (raw + gzip; budget suggestion: start
  worrying past ~8–10 MB gzip), WebGPU vs WebGL fallback behavior across
  Chrome/Firefox/Safari, IME typing in the editor, the semantic-DOM a11y
  spot-check.
- Acceptance (from #240): a browser demo renders the sample vault before
  storage or sync work begins. **Go/no-go review here**: this is where the
  Option A/B decision is re-confirmed against measured numbers.

### 6. OPFS vault — the parity slice

- An OPFS-backed source/sink implementing the slice-2 seams;
  `navigator.storage.persist()` on first write; **Web Locks API** for the
  single-writer guarantee (the native fs lease does not exist in a browser);
  export/import (download a zip; File System Access where available).
- **Attachments and boards** (parity bar): the source seam exposes non-note
  files (embeds resolve, sizes read) and `.excalidraw` board files, so the
  web vault renders boards and embeds exactly like the desktop one.
- **The web store** (parity bar): crash recovery, settings persistence and
  the `LockRevs` high-water mark move from the 4b honest refusals onto the
  OPFS store.
- Acceptance: create/rename/move/delete round-trip in OPFS survives reload;
  two tabs cannot hold the write lock; export/import is lossless; an
  attachment embed and a board render identically to desktop.

### 7. Static serving image

- Dockerfile + nginx config with `application/wasm`, CSP, COOP/CORP (needed
  for WebGPU), healthcheck — same shape as `Dockerfile.marketing`.
- Hosting is a separate decision (#240 non-goal: no new hosted service without
  one); the image is buildable and self-hostable first.

### 8–9. Sync in the browser

- GitHub via an async transport or a Web Worker + device-flow relay (slice 8).
- Google Drive via GIS web OAuth with a **public Web-application client id**
  and PKCE — never `MUNINN_GOOGLE_CLIENT_SECRET`, never the Desktop client id
  (slice 9, after the #238 canary exists).

#### 8a. The PAT transport — what landed, and the seam that remains

The auth decision is PAT entry with no hosted service: a probe showed
`api.github.com` is CORS-open, while GitHub's OAuth endpoints are browser
blocked, so device flow is impossible in page JS. 8a therefore builds the
transport, not a sign-in flow.

Two foundations were then verified in a real Chrome under the app's dev-server
conditions: a sync XHR from a dedicated worker to `api.github.com` returns 200
with a readable body, and a dedicated worker's sync OPFS access handle
(`getFileHandle` → `createSyncAccessHandle` → `write` → `flush` → `getSize` →
`close`) works. A third probe fixed the sleeper: on a non-isolated dev origin
(no COOP/COEP) `SharedArrayBuffer` is undefined, so `Atomics.wait` is available
only on the slice-7 image and the bounded spin fallback is required.

Landed and gated:

- `muninn-sync`'s non-default `web` feature compiles the browser's PAT surface
  for `wasm32`: the HTTP boundary and its status mapping, the GitHub client,
  the credential contract with its memory store, the journal's state-home API,
  the state-key table, and — from slice 8a-vault — the sync engine itself
  (`engine`, `inventory`, `apply`) over `muninn_core::VaultStore` and
  `StateHome`. `clients.rs`, the keyring, the secret, Tailnet and the *filesystem* lease
  implementation stay native; slice 9 un-gates the Drive client (its
  secret-bearing Desktop sign-in stays native). `xtask wasm-check` compiles
  the whole engine and both provider clients on wasm32.
- `muninn-web` carries the page↔worker message contract, the pure response
  parsing and the state-key pin (natively tested), plus a `worker` feature with
  the worker's synchronous XHR transport (pinned to `api.github.com`), the
  dedicated `muninn-sync-state/` OPFS state home, the `Atomics.wait` sleeper
  with a bounded non-isolated fallback, and the run-scoped PAT store.

The vault seam (8a-vault, #240): the engine takes the vault as a
`&dyn VaultStore`, the host state as a `&dyn StateHome`, and the lease as a
`&dyn SyncLease` through `run_sync_with_parts`. `run_sync`,
`run_sync_with_state_home` and the other native wrappers construct `FsStore`,
`NativeStateHome` and `FsLease`, so desktop bytes and lease files are unchanged.
`RunRequest.root` is no longer read by the engine at all: the store's root is
the only path it has, and a browser passes its vault label there. The engine's
inventory, local reads and apply write only through the store; the test suite
runs a full round against `MemoryStore` + `MemoryStateHome` with an empty
`state_dir`, which would fail at the first `std::fs` call.

Landed in 8a-entry: the **worker entry** that maps a `Run` message onto
`run_sync_with_parts`, plus the worker-side vault store. It is a second
wasm-bindgen bundle (`muninn-sync-worker`, built by `scripts/web-build.sh`
beside the page as `worker.js` + `worker/`) so the page's `app_bg.wasm` never
grows by the engine. The worker takes the named Web Lock before the blocking
call, walks `muninn-vault/` into a synchronous, case-sensitive mirror, passes
that mirror, the `muninn-sync-state/` home and a `SyncLease` over the held
lock to the engine, then flushes the vault and the state with sync access
handles and exits. The page half is `muninn_web::page_sync::spawn`: it
quiesces the page's vault flush, drains it, spawns the worker, waits for the
worker's `ready` handshake (a message posted before the worker's `onmessage`
exists is dropped by the browser, not queued), posts the run, relays events,
and re-reads OPFS into the page's mirror when the run ends (keeping any edit
made while it was in flight). §10's Tailscale question is unaffected.

Two smaller recorded differences of the web twin:

- **Sleeper.** `Atomics.wait` needs `crossOriginIsolated`. The slice-7 image
  set COOP/COEP and was isolated; slice 9 changed COOP to
  `same-origin-allow-popups` for the GIS popup, so the shipped image is no
  longer isolated and uses the fallback. It spins for at most 250 ms of a
  requested delay and then returns (a long `Retry-After` is retried sooner
  rather than blocking the worker). The worst case is documented on the
  sleeper.
- **Lease.** There is no filesystem lease. The page's boot already holds a
  `navigator.locks` lock for the vault (one writing tab), and a worker
  processes one message at a time; the run entry additionally takes the named
  Web Lock `muninn-sync-run` across tabs. No lease file and no timeout to
  steal.
- **State durability.** `StateHome` is synchronous and
  `createSyncAccessHandle()` is a Promise, so the worker answers the engine from
  a memory mirror and flushes with sync handles when the run yields. A worker
  killed mid-run loses that run's state writes (the previous flush survives);
  a later slice can pre-open handles for the four fixed keys to narrow that
  window. The browser's live sync gate (8b) must include a mid-run reload.
- **Vault durability.** The worker's vault store is the same mirror shape, and
  the run's vault writes reach OPFS only in the end-of-run flush (vault first,
  then state). A worker killed mid-run therefore leaves the vault exactly as
  the run found it; terminating the worker is the immediate cancel. The flush
  itself is per-file (truncate + write through one sync handle), not a
  transactional directory rename, so a crash inside it can leave a partial
  file that the next run treats as a local change and replans.

#### 8b. The Sync surface — what landed

The Settings › Sync tab is the browser twin of the desktop's. Slice 8b landed
GitHub only: device flow is impossible in page JS (the CORS evidence on #240),
so the auth is **personal access token entry with no hosted service**. Slice 9
adds Drive (§9); Tailscale is a desktop-only door until §10 is decided.

- **Form and config.** Owner, repository, branch (default `main`) and an
  optional path prefix are a `VaultSyncBinding` in `settings.json`, written
  through the same `web_save` path as the rest of the browser settings, so the
  JSON shape is the desktop's. The PAT is a masked field and is stored under
  `muninn/sync/github-pat` in the page's state home (`muninn-state/`), never in
  settings, never logged, never re-displayed; the copy that travels to a run is
  zeroized. Disconnect removes the binding and the key. The at-rest tradeoff is
  recorded in `muninn_ui::web_sync`'s module docs: origin-private storage is not
  an OS keychain, so any script on this origin or anyone with the browser
  profile can read it.
- **Runs.** Sync now builds the wire request (`muninn_web::page_request`), where
  `keep_both` is always true, and calls `page_sync::spawn`. The binding id is
  derived deterministically from the vault label and the (case-insensitive)
  repository, so the worker's journals are the same on every run; the operation
  id is fresh per Sync now. The page holds the terminal event until the post-run
  OPFS re-read has finished, so the UI's re-index reads the mirror the run's
  result was read into; the note list and the open note then reflect pulled
  files without a manual reload. A clean buffer is reloaded; a dirty one keeps
  its text and only the index refreshes, with the "changed while sync ran" note.
- **One run at a time.** A second Sync now is refused, and Disconnect asks for
  Cancel first. Cancel drops the run handle — the documented immediate cancel —
  because the worker stages every vault write until its end-of-run flush.
- **Conflicts.** Keep-both is the default, so a run normally converges. If the
  engine ever stops on conflicts, the status names the paths; an interactive
  per-file picker is not part of this slice and remains a follow-up (the desktop
  keeps both automatically too).

#### 9. Google Drive — GIS web OAuth, what landed

Drive is the browser's second provider. It inherits slice 8's worker, seams
and UI wholesale; the new pieces are the auth flow, the Drive client on
wasm32, the provider control and the web allowlist's Google hosts.

- **Auth.** The page loads Google Identity Services' token client
  (`https://accounts.google.com/gsi/client`) on the first Connect and asks it
  to open **Google's own popup**. There is no redirect page and no hosted
  service of ours. GIS performs the exchange; the callback hands the page an
  access token, sometimes a refresh token, and an `expires_in`. The page stores
  them in the state home under `muninn/sync/drive` as the desktop
  `TokenSet`'s JSON shape (`access_token`, `refresh_token`,
  `expires_unix_ms`, `account`), then queues a token-free event for the form.
  The run takes the tokens from that key, puts them in the worker's wire
  request exactly as the PAT travels, and the worker seeds the engine's
  `RunCredentials` with a `TokenSet`. Disconnect removes the binding and the
  key.
- **The at-rest tradeoff is the PAT's.** Origin-private storage is not an OS
  keychain: any script on this origin, or anyone with the browser profile, can
  read it. The surface never re-displays a Drive token (there is no token
  field); the copies that travel to a run are zeroized. The key is
  `muninn/sync/drive` rather than `muninn/sync/drive-<account>` because GIS's
  token flow discloses no account label unless an identity scope is requested,
  and this slice deliberately requests `drive.appdata` only. `web_sync::drive_key`
  keeps the `<account>` spelling ready for a later slice.
- **Refresh.** The engine already refreshes an access token within five
  minutes of expiry (or on the first 401) through the same transport. The
  worker's `oauth2.googleapis.com/token` call uses the **public** client id and
  no secret (`DriveClient::refresh_public`); the web allowlist admits the host.
  Google's token flow may grant no refresh token at all — the honest outcome is
  an `auth` failure when the access token expires and a Connect again, not a
  silent retry.
- **The client.** `drive.rs` is now shared (`any(native, web)`): the same
  pagination (100/page, `incompleteSearch` refused, 200-page cap), the same
  immutable blobs and commit manifests, the same head merge with keep-both
  conflict copies. Only the secret-bearing Desktop sign-in (loopback PKCE, the
  Desktop client) stays native. Its errors go through the worker's raw-detail
  contract, so the page's catalogued copy never doubles its prefix.
- **The UI.** The web Sync tab now draws the desktop's segmented provider
  control with two real options, GitHub and Drive; the "only provider" note is
  gone. GitHub keeps its four fields and masked PAT. Drive shows a store name
  and a connected/not status, never a token. Connect, Sync now, Cancel and
  Disconnect are the same buttons through the same `spawn` path, with the same
  terminal-event re-index. Tailscale stays a desktop-only door (§10).
- **The allowlist.** `ensure_web_allowed` widens from exactly `api.github.com`
  to that host plus `www.googleapis.com`, `oauth2.googleapis.com`,
  `accounts.google.com` and `upload.googleapis.com` — https only, no userinfo,
  no explicit port, an exact host match. The native Tailscale host and the
  browser-blocked GitHub OAuth pages remain refused.
- **Serving headers.** The image's CSP admits Google's Drive hosts in
  `connect-src`, `https://accounts.google.com` in `script-src` (the GIS loader
  sends `Cross-Origin-Resource-Policy: cross-origin`, so `require-corp` keeps
  working), and COOP changes to `same-origin-allow-popups` so the popup keeps
  its opener. `same-origin-allow-popups` means `crossOriginIsolated` is no
  longer set on the image; the sync sleeper's documented bounded-spin fallback
  applies (the `Atomics.wait` path is used only where isolation is on).

**Registering the web client id (Raymond's checklist).** The id is a
registration, not code; a build without it is honestly unconfigured.

1. Open <https://console.cloud.google.com/> and select the Muninn project
   (`muninn-514218`, the project that already owns the Desktop OAuth client).
2. **APIs & Services → OAuth consent screen**: keep the existing External app
   ("Muninn"); confirm the `.../auth/drive.appdata` scope is listed. The
   Desktop client's consent screen is the same one.
3. **APIs & Services → Credentials → Create credentials → OAuth client ID**,
   Application type **Web application**. Name it `Muninn Web`.
4. Under **Authorized JavaScript origins**, add every origin the browser build
   is served from, without a path. The public demo is
   `https://muninn-demo.ravenwoodsoftware.dev`; self-hosted deployments use
   their own origin (for the local image, `http://localhost:8080`). Add the
   exact scheme, host and port you use, because Google matches origins
   exactly. If a deployment advertises `https://vault.muninn.app`, register
   that origin too rather than assuming the demo host. Do **not** add an
   Authorized redirect URI: the GIS token client has none.
5. Copy the new **Client ID** (it ends in `.apps.googleusercontent.com`). It is
   the *Web application* client, not the Desktop one, and it has no secret to
   copy.
6. Build the page and worker with it:
   `MUNINN_GOOGLE_WEB_CLIENT_ID=<the new id> bash scripts/web-build.sh muninn-web --out target/web`.
   The id is public by design; do not set `MUNINN_GOOGLE_CLIENT_SECRET` for a
   web build, and never paste the Desktop client id here.
7. Open Settings › Sync › Drive. If the id is present, Connect opens Google's
   popup; if it is absent, the build says it needs configuration and Connect
   sends nothing.

#### Browser support, honestly

The page's write path is OPFS `FileSystemFileHandle.createWritable()`. Safari
15.2 through 16.3 expose OPFS and the worker's synchronous access handle but
not that page-side method, so those versions can read and sync a vault while
being unable to save a page edit. The boot detects this and opens read-only
with an explicit notice (`web.vault_cannot_save`) instead of letting a flush
fail silently. A full `createSyncAccessHandle` rewrite of the page store is
not part of this slice. The sync worker awaits `flush()`/`close()` when an
older Safari returns promises from them.

The generated shell keeps pinch-zoom enabled: no `maximum-scale` or
`user-scalable=no`, and no page-level `touch-action: none`. Rune's canvas
gestures are unchanged. The PWA ships separate `any` and padded `maskable`
icons plus a 180 px Apple touch icon; the offline shell precaches the actual
build output after the service worker is ready.

### 10. Tailscale parity — the open decision.
The desktop's third sync provider hosts a commit store on a Muninn device
reached over the tailnet; a browser cannot reach it directly. Full parity
(recorded target above) needs one of:

- a **self-hosted relay** (the parked server idea): a small Muninn-hosted
  relay service that proxies the browser to a tailnet device's commit store —
  a new hosted surface, so it needs Raymond's explicit OK and a security
  review; or
- an explicit **"Tailscale is a desktop door"** decision, recorded here the
  way tray/autostart are: the web build ships GitHub and Google Drive sync,
  and Tailscale sync stays a reason to also run the desktop app.

Either way the decision lands before the first web release, so the release
notes can say exactly what syncs where.

## Risks (revisited)

- **WebGPU coverage** — #240's gating risk, now testable at slice 5 with the
  WebGL fallback; the demo is the measurement, not the hope.
- **Bundle size** — rune + markdown + fonts; `wasm-opt` and the size report
  are already in the build script; the demo records the real number.
- **Storage eviction** — OPFS can be evicted; `persist()` plus export/import
  is the answer, and the UI must say so.
- **IME / mobile keyboards** — rune's changelog shows web input work; the demo
  includes a typing pass.
- **Rune pin drift** — the pin moves fast; that is exactly why the wasm guard
  must keep growing (slices 3–4) so drift fails CI instead of surprise.
- **Single writer** — Web Locks, with the same recovery-copy thinking as the
  native lease.

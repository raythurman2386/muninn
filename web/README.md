# Serving the browser vault

`Dockerfile.web` (repo root) builds the wasm bundle from source and serves it
with nginx on port 80. It is the deployment artifact for `muninn-web`; the
vault itself is still the static folder `scripts/web-build.sh` produces, and
the image is a thin packaging of that folder.

This slice ships the image. The public demo is deployed by GoForge from
`main`; anyone can also run the image on their own machine or server. The
browser surface is still experimental under `docs/compatibility.md` §9, and
the deployment URL is not a compatibility promise.

## Build and run

From the repo root:

```sh
docker build -f Dockerfile.web -t muninn-web .
docker run --rm -p 8080:80 muninn-web
```

Then open <http://localhost:8080/>. The container is healthy when `GET /`
returns 2xx:

```sh
docker inspect --format '{{.State.Health.Status}}' <container>
curl -sI http://localhost:8080/ | grep -iE 'content-security-policy|cross-origin'
```

The build needs network access (crates.io, the pinned Rune revision on
GitHub) and a few GB of disk for the Rust and wasm-bindgen build caches.
Stage 2 contains only nginx and the static files; Rust and the source never
reach the runtime image.

## Installable PWA

The generated folder is an installable, offline-capable web app: `index.html`
links `manifest.webmanifest` (standalone display, separate `any` and padded
`maskable` 192/512 px icons, and a 180 px Apple touch icon, all generated from
`assets/logo.svg`). The page registers `sw.js` and waits for
`navigator.serviceWorker.ready` **before** it imports `app.js` and starts the
wasm, so the first visit populates the cache before the page fetches its own
shell. The service worker caches only the **app shell** (HTML, wasm, JS,
fonts and icons) and its install list is generated from the finished build,
not hand-written; the cache name is stamped from the shell hash, so a new
deploy discards the old shell. Notes are never in `CacheStorage`: they live in
OPFS and sync through the worker. The loading screen warns that browsers may
evict site data under storage pressure and that export/import is the durable
copy; `navigator.storage.persist()` requests persistence on first write, and a
denial shows a notice. There is no active eviction detector yet.

`scripts/web-build.sh` copies the manifest, icons and a version-stamped worker
into the output, then asserts that every shipped file is listed in the
stamped `sw.js`; `--no-pwa` skips that for packaging experiments. nginx serves
the manifest as `application/manifest+json` and `sw.js` as JavaScript with
`Service-Worker-Allowed: /`, both revalidating.

The page shell keeps pinch-zoom enabled (no `maximum-scale` or
`user-scalable=no`, no page-level `touch-action: none`); Rune's own canvas
gestures are unchanged. A browser that exposes OPFS but not
`FileSystemFileHandle.createWritable()` (Safari 15.2 through 16.3) can read
the vault but cannot save page edits: it opens read-only with an explicit
notice instead of failing a flush silently. The sync worker still works on
those versions because it uses synchronous access handles; its `flush()` and
`close()` calls are awaited when Safari returns promises for them.

## The sync worker

The folder carries a second wasm-bindgen bundle beside the page: `worker.js`
(a module shim) and `worker/` (`sync_worker.js`, `sync_worker_bg.wasm` and the
worker's own inline-JS snippets). It is built by the same
`scripts/web-build.sh` invocation as the page; the page's `app_bg.wasm` does
not contain the engine. The worker is in its own subfolder because
wasm-bindgen's snippet folder names depend on the crate, not the contents, and
both sides import `muninn_lock` from one. The page starts the worker on demand
from the Sync surface (slice 8b); nothing runs it at boot.

A CSP detail: a worker inherits the page's Content-Security-Policy, and the
generated policy names `worker-src 'self' blob:`. `'self'` covers the sync
worker's same-origin file, and `blob:` is required because Rune's math
sandbox starts a dedicated worker from an inline Blob URL on the first
equation. `script-src` keeps `'wasm-unsafe-eval'`, so both workers can
instantiate their own wasm.

## Google Drive sign-in (slice 9)

Drive sync needs no relay and no redirect page: the page loads Google Identity
Services' client from `https://accounts.google.com/gsi/client` on the first
Connect and Google opens its own popup. That means this image's headers carry
two deliberate settings:

- `script-src`, `frame-src` and `connect-src` admit
  `https://accounts.google.com` (the GIS loader sends
  `Cross-Origin-Resource-Policy: cross-origin`, so `require-corp` still
  admits it), and `connect-src` admits `https://api.github.com`,
  `https://www.googleapis.com` and `https://oauth2.googleapis.com` for the two
  sync providers' data planes.
- `Cross-Origin-Opener-Policy` is **`same-origin-allow-popups`**. The OAuth
  popup reports back through `window.opener`; `same-origin` would sever it and
  Drive sign-in could not complete. `crossOriginIsolated` is therefore not set
  on this image, so the sync worker's `Atomics.wait` sleeper uses its
  documented bounded-spin fallback. WebGPU and the rest of the app do not need
  isolation.

The client id is a build input, not a secret. A build with no
`MUNINN_GOOGLE_WEB_CLIENT_ID` is honestly unconfigured: the Drive surface says
so and Connect sends nothing. The registration steps (a **Web application**
OAuth client bound to this deployment's origins) are in
`docs/web.md` at slice 9. Never set `MUNINN_GOOGLE_CLIENT_SECRET` for this
image and never use the Desktop client id; the #238 canary job checks that
the secret cannot reach a wasm artifact (a repository admin must make that
check required; see `docs/release-admin.md`).

## What nginx sends

- `Content-Type: application/wasm` for `app_bg.wasm` and the sync worker's
  `worker/sync_worker_bg.wasm` (declared in `web/nginx/default.conf`; the stock
  nginx table also knows it).
- A per-build Content-Security-Policy. `web/nginx/csp-hash.py` hashes every
  inline script in the built `index.html` (the failure handler and the boot
  module); script-src is `'self' 'wasm-unsafe-eval'` plus those hashes, with
  no `'unsafe-inline'`. `worker-src` is `'self' blob:`: `'self'` covers the
  sync worker's same-origin file, and `blob:` admits Rune's math sandbox
  worker, which the page starts from an inline Blob URL. `script-src`'s
  `'wasm-unsafe-eval'` covers wasm instantiation in both.
- `Cross-Origin-Opener-Policy: same-origin-allow-popups`,
  `Cross-Origin-Embedder-Policy: require-corp` and
  `Cross-Origin-Resource-Policy: same-origin`. This deliberately does **not**
  set `crossOriginIsolated`: the GIS Drive popup reports back through
  `window.opener`, which `same-origin` would sever. The sync worker's
  `Atomics.wait` sleeper therefore uses its bounded-spin fallback; WebGPU and
  the rest of the app do not need isolation. The GIS loader sends
  `Cross-Origin-Resource-Policy: cross-origin`, so `require-corp` still admits
  it.
- `no-cache` (revalidate) for `index.html`, `app.js`, `app_bg.wasm`,
  `worker.js`, `worker/sync_worker.js`, `worker/sync_worker_bg.wasm` and the
  `snippets/` folders because those names survive a rebuild; a week of caching
  for the stable Inter faces.
- gzip. `app_bg.wasm`, `app.js` and the sync worker's two files are
  pre-compressed into `.gz` files at image build time and served by
  `gzip_static`; HTML and any other text fall back to on-the-fly gzip. The
  stock nginx image has no brotli module.

## GoForge

- Dockerfile Path: `Dockerfile.web`
- Build Context: `.` (repo root)
- Health check: `GET /` must return 2xx (the image declares this as a
  `HEALTHCHECK`).

GoForge builds this Dockerfile from `main` and serves the demo. The repository
CI job `Web bundle / image / smoke` builds the static bundle, checks the CSP
hash, builds this image and HTTP-smokes it, but it does not push the image to a
registry or attach it to a GitHub release.

## Checking the CSP without a browser

After `bash scripts/web-build.sh muninn-web --out target/web`:

```sh
python3 web/nginx/csp-hash.py --html target/web/index.html \
  --out /tmp/security-headers.conf
python3 web/nginx/csp-hash.py --html target/web/index.html \
  --out /tmp/security-headers.conf --check
```

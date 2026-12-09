// Service worker for the installed Muninn browser vault.
//
// The vault itself lives in OPFS, not in this cache. Only the app shell (HTML,
// wasm, JS, fonts and icons) is cached; a deployed build changes the cache
// name, so an old shell is discarded when the bundle changes.
//
// __BUILD_VERSION__ is replaced by scripts/web-build.sh with a hash of the
// built shell, and the SHELL placeholder below with the files that build
// actually wrote (the page glue and wasm, the sync worker, snippets, fonts
// and icons). The source file is never served directly.
const VERSION = "__BUILD_VERSION__";
const CACHE = "muninn-shell-" + VERSION;
const SHELL = __SHELL_ASSETS__;

self.addEventListener("install", (event) => {
  event.waitUntil(caches.open(CACHE).then((cache) => cache.addAll(SHELL)).then(() => self.skipWaiting()));
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches.keys()
      .then((keys) => Promise.all(keys.filter((key) => key.startsWith("muninn-shell-") && key !== CACHE).map((key) => caches.delete(key))))
      .then(() => self.clients.claim())
  );
});

// The HTML is network-first (a deploy is visible on the next load) with the
// cached copy as the offline fallback. Hashed/stable assets are cache-first:
// their names follow the build, and the cache name rotates with them.
self.addEventListener("fetch", (event) => {
  const request = event.request;
  if (request.method !== "GET") return;
  const url = new URL(request.url);
  if (url.origin !== self.location.origin) return;

  if (request.mode === "navigate") {
    event.respondWith(
      fetch(request)
        .then((response) => {
          const copy = response.clone();
          // Keep the worker alive until the offline copy is written.
          return caches.open(CACHE)
            .then((cache) => cache.put("./index.html", copy))
            .then(() => response);
        })
        .catch(() => caches.match("./index.html").then((hit) => hit || Response.error()))
    );
    return;
  }

  event.respondWith(
    caches.match(request).then((cached) => {
      if (cached) return cached;
      return fetch(request).then((response) => {
        if (response.ok && response.type === "basic") {
          const copy = response.clone();
          caches.open(CACHE).then((cache) => cache.put(request, copy));
        }
        return response;
      });
    })
  );
});

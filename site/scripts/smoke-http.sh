#!/usr/bin/env bash
# HTTP smoke test for the served marketing site (the Docker image in CI, or a local nginx).
# Usage: site/scripts/smoke-http.sh http://127.0.0.1:8080
# Checks status codes, content types, cache headers, security headers (including CSP),
# gzip, video Range support, /privacy/, /docs/, /changelog/, /download/, /features/, sitemap, robots.txt and the branded 404.
set -euo pipefail
BASE="${1:?usage: smoke-http.sh BASE_URL}"
BASE="${BASE%/}"
fail=0

hdr() { curl -sS -o /dev/null -D - "$@" | tr -d '\r'; }
expect() { # name, haystack, regex
  if grep -qiE "$3" <<<"$2"; then echo "ok   $1"; else echo "FAIL $1 (want /$3/)"; fail=1; fi
}

h=$(hdr "$BASE/")
expect "/ 200" "$h" '^HTTP/[0-9.]+ 200'
expect "/ text/html" "$h" '^content-type: text/html'
expect "/ no-cache" "$h" '^cache-control: no-cache'
expect "/ nosniff" "$h" '^x-content-type-options: nosniff'
expect "/ referrer-policy" "$h" '^referrer-policy: strict-origin-when-cross-origin'
expect "/ x-frame-options" "$h" '^x-frame-options: SAMEORIGIN'
expect "/ no server version" "$h" '^server: nginx\s*$'

body=$(curl -sS "$BASE/")
expect "/ is the Astro build" "$body" '/_astro/[^"]+\.css'
expect "/ has the Umami tag once" "$(grep -o 'umami-app.ravenwoodsoftware.dev/script.js' <<<"$body" | wc -l)" '^1$'

h=$(hdr -H 'Accept-Encoding: gzip' "$BASE/")
expect "/ gzip" "$h" '^content-encoding: gzip'

css=$(grep -oE '/_astro/[^"]+\.css' <<<"$body" | head -1)
h=$(hdr -H 'Accept-Encoding: gzip' "$BASE$css")
expect "$css 200" "$h" '^HTTP/[0-9.]+ 200'
expect "$css text/css" "$h" '^content-type: text/css'
expect "$css immutable" "$h" '^cache-control: public, max-age=31536000, immutable'
expect "$css gzip" "$h" '^content-encoding: gzip'

for font in GeistVariable GeistMonoVariable; do
  h=$(hdr "$BASE/assets/fonts/$font.woff2")
  expect "$font 200" "$h" '^HTTP/[0-9.]+ 200'
  expect "$font font/woff2" "$h" '^content-type: font/woff2'
  expect "$font cache 1h" "$h" '^cache-control: public, max-age=3600'
done

h=$(hdr "$BASE/assets/img/dark/preview-1600.webp")
expect "still image/webp" "$h" '^content-type: image/webp'

h=$(hdr "$BASE/assets/logo.svg")
expect "logo image/svg+xml" "$h" '^content-type: image/svg\+xml'

v="$BASE/assets/video/dark-hero-tour.mp4"
h=$(hdr "$v")
expect "video 200" "$h" '^HTTP/[0-9.]+ 200'
expect "video video/mp4" "$h" '^content-type: video/mp4'
expect "video accept-ranges" "$h" '^accept-ranges: bytes'
h=$(hdr -H 'Range: bytes=0-1023' "$v")
expect "video Range 206" "$h" '^HTTP/[0-9.]+ 206'
expect "video Range content-range" "$h" '^content-range: bytes 0-1023/[0-9]+'
expect "video Range length" "$h" '^content-length: 1024'
h=$(hdr -H 'Range: bytes=1000000-' "$v")
expect "video open Range 206" "$h" '^HTTP/[0-9.]+ 206'

check_webm() {
  local name="$1" w="$2"
  local h
  h=$(hdr "$w")
  expect "$name 200" "$h" '^HTTP/[0-9.]+ 200'
  expect "$name video/webm" "$h" '^content-type: video/webm'
  expect "$name accept-ranges" "$h" '^accept-ranges: bytes'
  h=$(hdr -H 'Range: bytes=0-1023' "$w")
  expect "$name Range 206" "$h" '^HTTP/[0-9.]+ 206'
  expect "$name Range content-range" "$h" '^content-range: bytes 0-1023/[0-9]+'
  expect "$name Range length" "$h" '^content-length: 1024'
}
check_webm "dark webm" "$BASE/assets/video/dark-hero-tour.webm"
check_webm "light webm" "$BASE/assets/video/light-hero-tour.webm"

h=$(hdr "$BASE/definitely-not-here")
expect "missing page 404" "$h" '^HTTP/[0-9.]+ 404'
expect "404 keeps nosniff" "$h" '^x-content-type-options: nosniff'
expect "404 has CSP" "$h" '^content-security-policy:'
body404=$(curl -sS "$BASE/definitely-not-here")
expect "404 is branded" "$body404" 'Page not found'

# W3: CSP and the rest of the security headers on /
h=$(hdr "$BASE/")
expect "/ CSP header" "$h" '^content-security-policy:'
expect "/ CSP default-src self" "$h" "content-security-policy:.*default-src 'self'"
if grep -qi 'unsafe-inline' <<<"$h"; then echo "FAIL / CSP has no unsafe-inline"; fail=1; else echo "ok   / CSP has no unsafe-inline"; fi
if grep -qiE "content-security-policy:.*unsafe-inline" <<<"$h"; then echo "FAIL / CSP contains unsafe-inline"; fail=1; else echo "ok   / CSP has no unsafe-inline"; fi
expect "/ CSP allows Umami" "$h" "content-security-policy:.*umami-app\\.ravenwoodsoftware\\.dev"
expect "/ permissions-policy" "$h" '^permissions-policy: camera=\(\), microphone=\(\), geolocation=\(\), payment=\(\), usb=\(\)'

h=$(hdr "$BASE/privacy/")
expect "/privacy/ 200" "$h" '^HTTP/[0-9.]+ 200'
expect "/privacy/ text/html" "$h" '^content-type: text/html'
privacy=$(curl -sS "$BASE/privacy/")
expect "/privacy/ has the policy heading" "$privacy" 'Privacy Policy'
expect "/privacy/ has the effective date" "$privacy" 'Effective date: December 7, 2026'
expect "/privacy/ has the Umami tag once" "$(grep -o 'umami-app.ravenwoodsoftware.dev/script.js' <<<"$privacy" | wc -l)" '^1$'
# The page must render the repo file, not a hand-copied fork: a distinctive sentence.
expect "/privacy/ matches PRIVACY.md" "$privacy" 'Muninn does not create a Muninn account'

h=$(hdr "$BASE/robots.txt")
expect "/robots.txt 200" "$h" '^HTTP/[0-9.]+ 200'
expect "/robots.txt text/plain" "$h" '^content-type: text/plain'
robots=$(curl -sS "$BASE/robots.txt")
expect "/robots.txt has a Sitemap" "$robots" 'Sitemap: https://muninn.ravenwoodsoftware.dev/sitemap-index.xml'
expect "/robots.txt keeps content signals" "$robots" 'Content-Signal: search=yes,ai-train=no,use=reference'

h=$(hdr "$BASE/sitemap-index.xml")
expect "/sitemap-index.xml 200" "$h" '^HTTP/[0-9.]+ 200'
expect "/sitemap-index.xml xml" "$h" '^content-type: application/(xml|xml-sitemap|rss\+xml)|text/xml'
sitemap=$(curl -sS "$BASE/sitemap-index.xml")
expect "/sitemap-index.xml is a sitemap index" "$sitemap" 'sitemapindex'

h=$(hdr "$BASE/sitemap.xml")
expect "/sitemap.xml 200 (alias)" "$h" '^HTTP/[0-9.]+ 200'

h=$(hdr "$BASE/favicon.ico")
expect "/favicon.ico 200" "$h" '^HTTP/[0-9.]+ 200'
h=$(hdr "$BASE/favicon.svg")
expect "/favicon.svg 200" "$h" '^HTTP/[0-9.]+ 200'
expect "/favicon.svg svg" "$h" '^content-type: image/svg\+xml'
h=$(hdr "$BASE/site.webmanifest")
expect "/site.webmanifest 200" "$h" '^HTTP/[0-9.]+ 200'
expect "/site.webmanifest type" "$h" '^content-type: application/manifest\+json'
h=$(hdr "$BASE/assets/og.png")
expect "/assets/og.png 200" "$h" '^HTTP/[0-9.]+ 200'
expect "/assets/og.png png" "$h" '^content-type: image/png'

# Every inline script in the served HTML must have a sha256 in the CSP header.
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if ! node "$SCRIPT_DIR/csp.mjs" check --url "$BASE"; then
  echo "FAIL CSP hashes vs served HTML"
  fail=1
fi

for path in /changelog/ /docs/ /docs/getting-started/ /docs/keyboard-shortcuts/ /docs/sync-setup/ /docs/kanban-format/ /docs/a11y-checklist/ /docs/sync-safety/; do
  h=$(hdr "$BASE$path")
  expect "$path 200" "$h" '^HTTP/[0-9.]+ 200'
  expect "$path text/html" "$h" '^content-type: text/html'
done

# /sponsor/ and /press/ (W8). Kept at the end so a merge with W3/W4's
# extra checks applies cleanly above this block.
body=$(curl -sS "$BASE/sponsor/")
h=$(hdr "$BASE/sponsor/")
expect "/sponsor/ 200" "$h" '^HTTP/[0-9.]+ 200'
expect "/sponsor/ text/html" "$h" '^content-type: text/html'
expect "/sponsor/ heading" "$body" 'Sponsor Muninn'
expect "/sponsor/ GitHub Sponsors" "$body" 'https://github.com/sponsors/raythurman2386'
expect "/sponsor/ no payment form" "$(grep -ciE '<form' <<<"$body")" '^0$'
expect "/sponsor/ has the Umami tag once" "$(grep -o 'umami-app.ravenwoodsoftware.dev/script.js' <<<"$body" | wc -l)" '^1$'
expect "/sponsor/ og:image" "$body" 'property="og:image" content="https://muninn.ravenwoodsoftware.dev/assets/og/sponsor.png"'

body=$(curl -sS "$BASE/press/")
h=$(hdr "$BASE/press/")
expect "/press/ 200" "$h" '^HTTP/[0-9.]+ 200'
expect "/press/ text/html" "$h" '^content-type: text/html'
expect "/press/ heading" "$body" '<h1>Press</h1>'
expect "/press/ logo svg" "$body" '/assets/logo.svg'
expect "/press/ logo png" "$body" '/assets/logo.png'
expect "/press/ version" "$body" 'v0\.[0-9]+\.[0-9]+'
expect "/press/ has the Umami tag once" "$(grep -o 'umami-app.ravenwoodsoftware.dev/script.js' <<<"$body" | wc -l)" '^1$'
expect "/press/ og:image" "$body" 'property="og:image" content="https://muninn.ravenwoodsoftware.dev/assets/og/press.png"'

h=$(hdr "$BASE/assets/og.png")
expect "og home 200" "$h" '^HTTP/[0-9.]+ 200'
expect "og home png" "$h" '^content-type: image/png'
h=$(hdr "$BASE/assets/og/sponsor.png")
expect "og sponsor 200" "$h" '^HTTP/[0-9.]+ 200'
expect "og sponsor png" "$h" '^content-type: image/png'
h=$(hdr "$BASE/assets/logo.png")
expect "logo png 200" "$h" '^HTTP/[0-9.]+ 200'
expect "logo png type" "$h" '^content-type: image/png'

# W4: /download/ is built from the latest GitHub Release (or the committed snapshot).
h=$(hdr "$BASE/download/")
expect "/download/ 200" "$h" '^HTTP/[0-9.]+ 200'
expect "/download/ text/html" "$h" '^content-type: text/html'
download=$(curl -sS "$BASE/download/")
expect "/download/ has the heading" "$download" 'Download Muninn'
expect "/download/ links the Microsoft Store" "$download" 'apps.microsoft.com/detail/9N74QH5Q77TR'
expect "/download/ has the exact Microsoft Store link" "$download" '<a [^>]*href="https://apps\.microsoft\.com/detail/9N74QH5Q77TR"'
expect "/download/ Windows card links to the Store" "$download" '<a [^>]*href="https://apps\.microsoft\.com/detail/9N74QH5Q77TR" aria-label="Get Muninn Notes from the Microsoft Store"[^>]*><img [^>]*src="/assets/img/ms-store-badge-(dark|light)\.svg"'
expect "/download/ has the Store badge" "$download" '/assets/img/ms-store-badge-(dark|light)\.svg'
expect "/download/ names the Linux glibc requirement" "$download" 'glibc 2.35'
expect "/download/ says Ubuntu 22.04 can run both builds" "$download" 'Ubuntu 22.04 LTS and newer can run both builds'
expect "/download/ has a checksum" "$download" 'SHA-256'
expect "/download/ has a cosign verify snippet" "$download" 'cosign verify-blob'
expect "/download/ pins the cosign identity to the release tag" "$download" 'certificate-identity https://github.com/raythurman2386/muninn/.github/workflows/release.yml@refs/tags/v0\.[0-9]+\.[0-9]+'
if grep -q 'certificate-identity-regexp' <<<"$download"; then
  echo "FAIL /download/ still prints certificate-identity-regexp"; fail=1
else
  echo "ok   /download/ does not print certificate-identity-regexp"
fi
expect "/download/ has the Umami tag once" "$(grep -o 'umami-app.ravenwoodsoftware.dev/script.js' <<<"$download" | wc -l)" '^1$'
expect "/download/ nav points at /download/" "$download" 'href="/download/"'
expect "/download/ footer Privacy is /privacy/" "$download" 'href="/privacy/"'
expect "/download/ names Intel Macs not supported" "$download" 'Intel Macs not supported'
expect "/download/ og:image" "$download" 'property="og:image" content="https://muninn.ravenwoodsoftware.dev/assets/og/download.png"'

# /features/, /features/board/ and /features/kanban/ (W7). Kept at the end
# so earlier slices' checks apply cleanly above this block.
for path in /features/ /features/board/ /features/kanban/; do
  h=$(hdr "$BASE$path")
  body=$(curl -sS "$BASE$path")
  expect "$path 200" "$h" '^HTTP/[0-9.]+ 200'
  expect "$path text/html" "$h" '^content-type: text/html'
  expect "$path has the Umami tag once" "$(grep -o 'umami-app.ravenwoodsoftware.dev/script.js' <<<"$body" | wc -l)" '^1$'
  expect "$path og:image" "$body" 'property="og:image" content="https://muninn.ravenwoodsoftware.dev/assets/og/features.png"'
done
body=$(curl -sS "$BASE/features/")
expect "/features/ heading" "$body" '<h1>Features</h1>'
expect "/features/ Board link" "$body" '/features/board/'
expect "/features/ Kanban link" "$body" '/features/kanban/'
expect "/features/ Write section" "$body" 'id="write"'
body=$(curl -sS "$BASE/features/board/")
expect "/features/board/ heading" "$body" '<h1>Board</h1>'
expect "/features/board/ loop" "$body" 'loop-board'
body=$(curl -sS "$BASE/features/kanban/")
expect "/features/kanban/ heading" "$body" '<h1>Kanban</h1>'
expect "/features/kanban/ loop" "$body" 'loop-kanban-lanes'

h=$(hdr "$BASE/assets/media/stills/dark/board-drawn-1600.avif")
expect "still avif 200" "$h" '^HTTP/[0-9.]+ 200'
expect "still image/avif" "$h" '^content-type: image/avif'
h=$(hdr "$BASE/assets/media/stills/dark/kanban-lanes-1160.webp")
expect "kanban still webp 200" "$h" '^HTTP/[0-9.]+ 200'
expect "kanban still image/webp" "$h" '^content-type: image/webp'

check_webm "board loop webm" "$BASE/assets/media/loops/dark/loop-board-1600.webm"
v="$BASE/assets/media/loops/dark/loop-kanban-lanes-1160.mp4"
h=$(hdr "$v")
expect "kanban loop mp4 200" "$h" '^HTTP/[0-9.]+ 200'
expect "kanban loop video/mp4" "$h" '^content-type: video/mp4'
h=$(hdr -H 'Range: bytes=0-1023' "$v")
expect "kanban loop Range 206" "$h" '^HTTP/[0-9.]+ 206'

sitemap=$(curl -sS "$BASE/sitemap-index.xml")
# The sitemap index points at a urlset; check the urlset too if present.
mapfile=$(curl -sS "$BASE/sitemap-0.xml" 2>/dev/null || curl -sS "$BASE/sitemap.xml")
expect "sitemap lists /features/" "$sitemap $mapfile" 'https://muninn.ravenwoodsoftware.dev/features/'
expect "sitemap lists /features/board/" "$sitemap $mapfile" 'https://muninn.ravenwoodsoftware.dev/features/board/'
expect "sitemap lists /features/kanban/" "$sitemap $mapfile" 'https://muninn.ravenwoodsoftware.dev/features/kanban/'

# Early access (waitlist). Dockerfile.marketing builds with the flag on by
# default, so the default expectation is "on". Set WAITLIST_EXPECT=off for an
# image built with --build-arg PUBLIC_WAITLIST_ENABLED=false.
WAITLIST_EXPECT="${WAITLIST_EXPECT:-on}"
WAITLIST_ENDPOINT="${WAITLIST_ENDPOINT:-https://waitlist.ravenwoodsoftware.dev/api/waitlist}"
WAITLIST_SITEKEY="${WAITLIST_SITEKEY:-0x4AAAAAAGAr-ftoay609BpG}"
wl_origin=$(sed -E 's#^(https?://[^/]+).*#\1#' <<<"$WAITLIST_ENDPOINT")
wl_origin_re=$(sed -E 's/[.]/\\./g' <<<"$wl_origin")
h=$(hdr "$BASE/waitlist/")
csp=$(grep -i '^content-security-policy:' <<<"$(hdr "$BASE/")" || true)
home=$(curl -sS "$BASE/")
if [ "$WAITLIST_EXPECT" = on ]; then
  expect "/waitlist/ 200" "$h" '^HTTP/[0-9.]+ 200'
  wl=$(curl -sS "$BASE/waitlist/")
  expect "/waitlist/ has the form" "$wl" 'data-waitlist-form'
  expect "/waitlist/ form posts to the proxy" "$wl" "action=\"$WAITLIST_ENDPOINT\""
  expect "/waitlist/ has the Turnstile site key" "$wl" "data-sitekey=\"$WAITLIST_SITEKEY\""
  expect "/waitlist/ loads Turnstile" "$wl" 'src="https://challenges\.cloudflare\.com/turnstile/v0/api\.js"'
  expect "/waitlist/ has the honeypot" "$wl" 'name="website"'
  for p in check-email confirmed; do
    expect "/waitlist/$p/ 200" "$(hdr "$BASE/waitlist/$p/")" '^HTTP/[0-9.]+ 200'
  done
  expect "CSP script-src allows Turnstile" "$csp" "script-src [^;]*https://challenges\.cloudflare\.com"
  expect "CSP frame-src allows Turnstile" "$csp" "frame-src [^;]*https://challenges\.cloudflare\.com"
  expect "CSP connect-src allows the proxy" "$csp" "connect-src [^;]*$wl_origin_re"
  expect "CSP form-action allows the proxy" "$csp" "form-action [^;]*$wl_origin_re"
  expect "/ links to Early access" "$home" 'href="/waitlist/"'
else
  expect "/waitlist/ 404 (flag off)" "$h" '^HTTP/[0-9.]+ 404'
  if grep -qi 'challenges\.cloudflare\.com' <<<"$csp"; then echo "FAIL CSP mentions Turnstile with the flag off"; fail=1; else echo "ok   CSP has no Turnstile (flag off)"; fi
  if grep -q 'href="/waitlist/"' <<<"$home"; then echo "FAIL / links to /waitlist/ with the flag off"; fail=1; else echo "ok   / has no Early access link (flag off)"; fi
fi

if [ "$fail" -ne 0 ]; then echo "SMOKE: FAIL"; exit 1; fi
echo "SMOKE: PASS"

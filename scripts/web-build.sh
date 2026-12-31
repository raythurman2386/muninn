#!/usr/bin/env bash
# Build a Muninn package for the browser into a static, HTTPS-hostable folder.
#
# Adapted for this workspace from Rune's own `scripts/web-build.sh` at the
# pinned revision (f3e914e), which is the packaging path #240 chose to reuse:
# cdylib discovery, the size-oriented release profile, `wasm-bindgen --target
# web --out-name app`, the dep-info font copy, staged output, the generated
# HTML marker and the raw+gzip size report are Rune's. Muninn's differences
# are the generated page (WebGPU *or* WebGL2, and the OPFS vault note), the
# `--opt` fallback when `wasm-opt` is not installed, and the Rune marker
# renamed. The WASI SDK block is gone: Muninn does not link rune-luau, so its
# wasm build has no C or C++ in it.
#
# Since slice 8a-entry the page has a second bundle beside it: the sync worker
# (`muninn-sync-worker`), built into `worker/` and loaded by the generated
# `worker.js` shim. It is a separate wasm-bindgen output so the page's
# `app_bg.wasm` never carries the engine, and the worker build never carries
# Rune or the shared UI.
#
# Run from the workspace root. Produces a static, HTTPS-hostable folder.
set -euo pipefail
usage="usage: web-build.sh PACKAGE [--example NAME] [--out DIR] [--opt] [--dev] [--watch] [--no-html] [--names] [--out-name NAME] [--no-worker] [--no-faces] [--no-pwa]"
package=${1:?$usage}
shift
example=
out=target/web
opt=false
dev=false
watch=false
html=true
names=false
faces=true
pwa=true
out_name=app
# The page and the sync worker are two wasm-bindgen bundles: the page's
# `app_bg.wasm` must not grow by the engine, and the worker needs a second
# entry (`muninn-sync-worker`). Building the page therefore builds both by
# default; `--no-worker` is for the recursive worker build and for anyone
# packaging only the page.
build_worker=true
worker_package=muninn-sync-worker
worker_out_name=sync_worker
while (($#)); do
    case "$1" in
        --example) example=${2:?--example needs a name}; shift 2 ;;
        --out) out=${2:?--out needs a directory}; shift 2 ;;
        --opt) opt=true; shift ;;
        --dev) dev=true; shift ;;
        --watch) watch=true; shift ;;
        --no-html) html=false; shift ;;
        --names) names=true; shift ;;
        --out-name) out_name=${2:?--out-name needs a name}; shift 2 ;;
        --no-worker) build_worker=false; shift ;;
        --no-faces) faces=false; shift ;;
        --no-pwa) pwa=false; shift ;;
        -h|--help) echo "$usage"; exit 0 ;;
        *) echo "unknown option: $1" >&2; echo "$usage" >&2; exit 2 ;;
    esac
done
if [[ $package != muninn-web ]]; then
    # Only the page has a worker beside it. A future package with its own
    # worker can add the pair here rather than passing flags from outside.
    build_worker=false
fi
# Build with the toolchain's own cargo rather than a `cargo` wrapper on PATH, which may run
# the build on another machine and leave no wasm here. Set CARGO to choose a cargo binary.
cargo=${CARGO:-$(rustup which cargo 2>/dev/null || command -v cargo)}
# Calling the toolchain's cargo directly skips rustup's proxy, so pin the toolchain for the
# rustc it runs too: build scripts compile outside the repo, where rust-toolchain.toml can't reach.
if [[ -z ${RUSTUP_TOOLCHAIN:-} ]] && toolchain=$(rustup show active-toolchain 2>/dev/null); then
    export RUSTUP_TOOLCHAIN=${toolchain%% *}
fi
meta=$("$cargo" metadata --format-version 1 --no-deps)
selection=$(python3 -c '
import json,sys
m=json.load(sys.stdin); p=next((p for p in m["packages"] if p["name"]==sys.argv[1]),None)
if p is None: sys.exit("package is not a workspace member")
targets=[t for t in p["targets"] if "example" in t["kind"] and t["name"]==sys.argv[2]] if sys.argv[2] else [t for t in p["targets"] if "cdylib" in t["crate_types"]]
if not targets and not sys.argv[2]: targets=[t for t in p["targets"] if "bin" in t["kind"]]
if len(targets)!=1: sys.exit("select one cdylib, binary, or --example target")
t=targets[0]
print(m["workspace_root"]); print(m["target_directory"]); print(t["name"])
print("example" if sys.argv[2] else "lib" if "cdylib" in t["crate_types"] else "bin")
' "$package" "$example" <<< "$meta")
root=$(sed -n '1p' <<< "$selection")
target=$(sed -n '2p' <<< "$selection")
name=$(sed -n '3p' <<< "$selection")
kind=$(sed -n '4p' <<< "$selection")
if $dev; then
    # The debug profile without debug info, with dependencies at opt-level 1: an edit rebuilds
    # only this package, unoptimized, while Rune and the rest stay fast at run time.
    profile=web-dev
    build=(--profile web-dev --config 'profile.web-dev.inherits="dev"' --config 'profile.web-dev.debug=0'
        --config 'profile.web-dev.package."*".opt-level=1')
    # `"*"` covers only non-members, so name the workspace members this package depends on.
    while IFS= read -r member; do
        [[ -n $member ]] && build+=(--config "profile.web-dev.package.\"$member\".opt-level=1")
    done < <(python3 -c '
import json,sys
m=json.load(sys.stdin); by={p["name"]:p for p in m["packages"]}
todo=[sys.argv[1]]; seen=set()
while todo:
    for d in by[todo.pop()]["dependencies"]:
        if d.get("path") and d["name"] in by and d["name"] not in seen and d["kind"] is None:
            seen.add(d["name"]); todo.append(d["name"])
print("\n".join(sorted(seen - {sys.argv[1]})))
' "$package" <<< "$meta")
    opt=false
else
    profile=release
    build=(--release)
    # Defaults for size; set any of these to override, e.g. CARGO_PROFILE_RELEASE_LTO=fat for a smaller, slower build.
    export CARGO_PROFILE_RELEASE_OPT_LEVEL=${CARGO_PROFILE_RELEASE_OPT_LEVEL:-s} \
        CARGO_PROFILE_RELEASE_LTO=${CARGO_PROFILE_RELEASE_LTO:-thin} CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
        CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=debuginfo
    # Panic messages carry source paths; keep the builder's home folder out of a wasm meant for the public.
    # rustc applies the last matching prefix, so the narrower cargo home comes after the home folder.
    export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/home --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo"
fi
args=(--lib)
artifact="$target/wasm32-unknown-unknown/$profile/${name//-/_}.wasm"
if [[ $kind == example ]]; then args=(--example "$name"); artifact="$target/wasm32-unknown-unknown/$profile/examples/$name.wasm"; fi
if [[ $kind == bin ]]; then args=(--bin "$name"); artifact="$target/wasm32-unknown-unknown/$profile/$name.wasm"; fi
version=$(python3 -c 'import sys,tomllib; print(next(p["version"] for p in tomllib.load(open(sys.argv[1],"rb"))["package"] if p["name"]=="wasm-bindgen"))' "$root/Cargo.lock")
if ! command -v wasm-bindgen >/dev/null || [[ $(wasm-bindgen --version) != "wasm-bindgen $version" ]]; then
    echo "Install the matching CLI: cargo install wasm-bindgen-cli --version $version --locked" >&2
    exit 2
fi
marker='<!-- generated by muninn web-build.sh: delete this line to keep your own edits -->'

write_html_page() {
    local reload='' import_js="const { default: init } = await import('./$out_name.js');" init_js="await init();"
    if $watch; then
        reload='<script src="reload.js"></script>'
        import_js="const v = Date.now(); const { default: init } = await import('./$out_name.js?v=' + v);"
        init_js="await init({ module_or_path: './${out_name}_bg.wasm?v=' + v });"
    fi
    write_html_document "$reload" "$import_js" "$init_js"
}

write_html_document() {
    local reload=$1 import_js=$2 init_js=$3
    cat > "$out/index.html" <<HTML
<!doctype html>
$marker
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
<meta name="color-scheme" content="light dark">
<meta name="description" content="Muninn in the browser: the shared desktop UI over an OPFS-backed vault.">
<meta name="theme-color" media="(prefers-color-scheme: light)" content="#ffffff">
<meta name="theme-color" media="(prefers-color-scheme: dark)" content="#161616">
<meta name="apple-mobile-web-app-title" content="Muninn">
<meta name="apple-mobile-web-app-status-bar-style" content="black-translucent">
<link rel="manifest" href="./manifest.webmanifest">
<link rel="apple-touch-icon" href="./icons/apple-touch-icon-180.png">
<link rel="icon" href="./icons/icon-192.png">
<title>Muninn</title>
<style>html,body{margin:0;width:100%;height:100%;overflow:hidden;overscroll-behavior:none;background:#161616;color:#f5f5f5}@media(prefers-color-scheme:light){html,body{background:#fff;color:#161616}}#status{font:16px/1.5 Geist,ui-sans-serif,system-ui,sans-serif;padding:24px;max-width:42rem}#status small{display:block;margin-top:12px;opacity:.7}</style>
<div id="status">Loading the browser vault…<small>Edits are saved in this browser (OPFS); a second tab opens read-only. Browsers may evict site data when storage is low. Use Export vault in Settings › Vaults (or the command palette) for long-term safekeeping.</small></div>
$reload
<script>
// A boot failure must replace the loading line, not leave it up forever. The
// module below catches its own errors; this listener covers a module that
// fails to parse or load before its body runs.
window.muninnBootFailure = function (error) {
    var status = document.getElementById('status');
    if (status) {
        var detail = error && error.message ? error.message : 'the app failed to load';
        status.textContent = 'Muninn could not start: ' + detail;
    }
    console.error(error);
};
window.addEventListener('error', function (event) {
    // A resource load error (for example a third-party analytics beacon blocked
    // by this page's CSP) has no Error object and is not fatal to Muninn. Only
    // a real exception should replace the OPFS loading line.
    if (event.error && document.getElementById('status')) window.muninnBootFailure(event.error);
}, true);
window.addEventListener('unhandledrejection', function (event) {
    if (event.reason && document.getElementById('status')) window.muninnBootFailure(event.reason);
});
</script>
<script type="module" onerror="window.muninnBootFailure && window.muninnBootFailure('the boot module failed to load')">
try {
    // Rune draws with WebGPU where it exists and falls back to WebGL2 (the
    // \`webgl\` feature) where it does not; fail only when neither is available.
    if (!navigator.gpu && !document.createElement('canvas').getContext('webgl2'))
        throw new Error('Muninn needs WebGPU or WebGL2, and this browser (or page context) offers neither.');
    // The service worker precaches this bundle before the app starts. On a
    // first visit that is what makes the next load work offline: the app glue
    // and wasm are fetched after the cache is populated, so a reload can be
    // served from CacheStorage instead of hanging on the loading line.
    if ('serviceWorker' in navigator) {
        try {
            await navigator.serviceWorker.register('./sw.js');
            await navigator.serviceWorker.ready;
        } catch (error) {
            // A browser or policy that refuses the cache still boots online;
            // only the offline copy is lost.
            console.warn('Muninn: the offline cache is unavailable', error);
        }
    }
    $import_js
    $init_js
} catch (error) {
    window.muninnBootFailure(error);
}
</script>
</html>
HTML
}

# Installable-PWA assets. The service worker's cache name is stamped with the
# wasm hash so a new bundle invalidates the old shell. Only the app shell is
# cached: notes live in OPFS and are never written into a CacheStorage entry.
copy_pwa() {
    local icon
    mkdir -p "$out/icons"
    cp -f "$root/web/manifest.webmanifest" "$out/manifest.webmanifest"
    for icon in icon-192.png icon-512.png icon-maskable-192.png icon-maskable-512.png apple-touch-icon-180.png; do
        cp -f "$root/web/icons/$icon" "$out/icons/$icon"
    done
    cp -f "$root/web/sw.js" "$out/sw.js"
}

# Stamp the worker with a hash of the whole shell, not just the page wasm: the
# sync worker is a separate bundle and can change on its own. The asset list is
# taken from the finished build (page glue and wasm, worker/, snippets/, fonts,
# icons), so a first visit precaches everything the next load asks for; a
# hand-written list is what let app.js and app_bg.wasm miss the cache.
stamp_sw() {
    $pwa || return 0
    local version assets
    version=$(
        (cd "$out" && LC_ALL=C find . -type f ! -name sw.js ! -name .stamp ! -name '*.gz' ! -name '*.d.ts' -print0 \
            | LC_ALL=C sort -z | xargs -0 sha256sum | sha256sum | cut -c1-12)
    )
    assets=$(
        (cd "$out" && LC_ALL=C find . -type f ! -name sw.js ! -name .stamp ! -name '*.gz' ! -name '*.d.ts' ! -name reload.js -printf '%P\n' \
            | LC_ALL=C sort | python3 -c 'import json,sys; print(json.dumps(["./"] + ["./" + line for line in sys.stdin.read().splitlines() if line]))')
    )
    VERSION=$version SHELL_ASSETS=$assets python3 - "$root/web/sw.js" "$out/sw.js" <<'PY'
import json
import os
import sys

source = open(sys.argv[1], encoding="utf-8").read()
source = source.replace('"__BUILD_VERSION__"', json.dumps(os.environ["VERSION"]))
source = source.replace("__SHELL_ASSETS__", os.environ["SHELL_ASSETS"])
with open(sys.argv[2], "w", encoding="utf-8") as out:
    out.write(source)
PY
}

# A deterministic assertion that the offline shell lists what the build wrote.
# A headless-browser reload is not available in every environment; the file
# and stamped-sw.js check still catches a missing asset or a failed template.
verify_shell() {
    $pwa || return 0
    local missing=() rel
    if grep -qF '__SHELL_ASSETS__' "$out/sw.js"; then
        missing+=("sw.js still contains the __SHELL_ASSETS__ placeholder")
    fi
    for rel in index.html "$out_name.js" "${out_name}_bg.wasm" manifest.webmanifest \
        icons/icon-192.png icons/icon-512.png icons/icon-maskable-192.png icons/icon-maskable-512.png \
        icons/apple-touch-icon-180.png; do
        [[ -f $out/$rel ]] || missing+=("$rel is missing from the build")
        grep -qF "\"./$rel\"" "$out/sw.js" || missing+=("$rel is not in the service worker shell")
    done
    # Every file the build wrote must be in the install list: the hand-written
    # shell this replaces is how app.js and app_bg.wasm missed the cache.
    while IFS= read -r rel; do
        grep -qF "\"./$rel\"" "$out/sw.js" || missing+=("$rel is not in the service worker shell")
    done < <(cd "$out" && LC_ALL=C find . -type f ! -name sw.js ! -name .stamp ! -name '*.gz' ! -name '*.d.ts' -printf '%P\n' | LC_ALL=C sort)
    if ((${#missing[@]})); then
        echo "offline shell assertion failed:" >&2
        printf '  %s\n' "${missing[@]}" >&2
        return 1
    fi
    echo "Offline shell assertion: $(grep -o '"\./[^"]*"' "$out/sw.js" | wc -l) asset(s) precached"
}

# Rune's default fonts embed Inter cut to Latin, Greek and Cyrillic text and fetch the full faces from beside
# app.js once the first frame is up. Locate them in the build's dep-info first (normalizing Windows backslashes
# and Make-escaped spaces); Cargo omits non-path (git/registry) crates from dep-info, so fall back to following
# the package's resolved dependencies in cargo metadata when dep-info has no match.
copy_inter_faces() {
    local dep=$1 dest=$2 cut= dir= has_dep=0 full_meta= face=
    local faces=(Inter-Regular.ttf Inter-Medium.ttf Inter-SemiBold.ttf)
    if [[ -f $dep ]]; then
        has_dep=1
        cut=$(awk '
            {
                gsub(/\r$/, "")
                gsub(/\\ /, "\034")
                gsub(/\\/, "/")
                n = split($0, a, /[ \t]+/)
                for (i = 1; i <= n; i++) {
                    gsub(/\034/, " ", a[i])
                    sub(/:$/, "", a[i])
                    if (a[i] ~ /(^|\/)assets\/web\/first\/Inter-Regular\.ttf$/) {
                        print a[i]
                        exit
                    }
                }
            }
        ' "$dep") || return 1
        cut=${cut%$'\r'}
        if [[ -n $cut ]]; then
            dir=${cut%/first/Inter-Regular.ttf}
        fi
    fi
    if [[ -z $dir ]]; then
        if ! full_meta=$("$cargo" metadata --format-version 1 --offline --filter-platform wasm32-unknown-unknown); then
            echo "failed to locate Rune Inter faces: cargo metadata failed" >&2
            return 1
        fi
        dir=$(python3 -c '
import json, sys
m = json.load(sys.stdin)
pkg_name, kind, has_dep = sys.argv[1], sys.argv[2], sys.argv[3] == "1"
pkgs = {p["id"]: p for p in m["packages"]}
members = set(m.get("workspace_members", []))
root = next((p["id"] for p in m["packages"] if p["id"] in members and p["name"] == pkg_name), None)
if root is None:
    root = next((p["id"] for p in m["packages"] if p["name"] == pkg_name), None)
if root is None:
    sys.exit(f"failed to locate Rune Inter faces: package {pkg_name!r} not in cargo metadata")
resolve = m.get("resolve") or {}
nodes = {n["id"]: n for n in resolve.get("nodes", [])}
if root not in nodes:
    sys.exit(f"failed to locate Rune Inter faces: package {pkg_name!r} missing from resolve graph")
seen, todo, runes = {root}, [root], []
while todo:
    cur = todo.pop()
    node = nodes.get(cur)
    if node is None:
        continue
    if pkgs[cur]["name"] == "rune":
        runes.append((pkgs[cur], node))
    allow_dev = cur == root and kind == "example"
    for dep in node.get("deps", []):
        kinds = dep.get("dep_kinds") or [{"kind": None}]
        if not any(dk.get("kind") is None or (allow_dev and dk.get("kind") == "dev") for dk in kinds):
            continue
        pid = dep["pkg"]
        if pid not in seen and pid in pkgs:
            seen.add(pid)
            todo.append(pid)
embedded = [p for p, n in runes if "embedded-fonts" in n.get("features", []) and not (has_dep and p.get("source") is None)]
if not embedded:
    sys.exit(0)
dirs = set()
for p in embedded:
    parts = p["manifest_path"].replace("\\", "/").rsplit("/", 1)
    dirs.add((parts[0] + "/assets/web") if len(parts) == 2 else "assets/web")
if len(dirs) != 1:
    sys.exit("failed to locate Rune Inter faces: multiple rune packages with embedded-fonts found")
sys.stdout.write(next(iter(dirs)))
' "$package" "$kind" "$has_dep" <<< "$full_meta") || return 1
        dir=${dir%$'\r'}
    fi
    if [[ -n $dir ]]; then
        if [[ $dir != /* && $dir != [A-Za-z]:/* && -n ${root:-} && -d "$root/$dir" ]]; then
            dir="$root/$dir"
        fi
        for face in "${faces[@]}"; do
            if [[ ! -f "$dir/$face" ]]; then
                echo "missing Rune full Inter face: $dir/$face" >&2
                return 1
            fi
            cp "$dir/$face" "$dest/"
        done
    fi
}

build_once() {
    local start=$SECONDS
    "$cargo" build -p "$package" --target wasm32-unknown-unknown "${build[@]}" "${args[@]}" || return 1
    if [[ ! -f $artifact ]]; then
        echo "cargo finished but $artifact is missing. If cargo ran on another machine, set CARGO to a local cargo binary." >&2
        return 1
    fi
    # Build into a staging folder beside the output, then rename each file into place, so a
    # page loading mid-build never gets app.js and app_bg.wasm from different builds.
    local next="$out/.next"
    rm -rf "$next"
    mkdir -p "$next"
    # A release build drops the function-name section (over 40% of an unoptimized wasm); a `--dev`
    # build, or `--names` for profiling, keeps it so panics and profiles name their functions.
    local bindgen=(--target web --out-dir "$next" --out-name "$out_name")
    $dev || $names || bindgen+=(--remove-name-section)
    wasm-bindgen "${bindgen[@]}" "$artifact" || return 1
    if $opt; then
        if command -v wasm-opt >/dev/null; then
            local keep=()
            $names && keep=(-g)
            wasm-opt -Oz ${keep[@]+"${keep[@]}"} --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-reference-types --enable-exception-handling \
                "$next/${out_name}_bg.wasm" -o "$next/${out_name}_bg.opt.wasm" || return 1
            mv "$next/${out_name}_bg.opt.wasm" "$next/${out_name}_bg.wasm"
        else
            echo "--opt needs binaryen's wasm-opt on PATH; building unoptimized." >&2
        fi
    fi
    if $faces; then
        copy_inter_faces "${artifact%.wasm}.d" "$next" || return 1
    fi
    local entry
    for entry in "$next"/*; do
        if [[ -d $entry ]]; then
            rm -rf "${out:?}/$(basename "$entry")"
        fi
        mv -f "$entry" "$out/"
    done
    rmdir "$next"
    if $pwa; then
        copy_pwa
    fi
    if $html; then
        if [[ ! -e $out/index.html ]] || grep -qF "$marker" "$out/index.html"; then
            write_html_page
        else
            echo "Kept $out/index.html: it has no generated-by marker."
        fi
    fi
    if $watch; then
        cat > "$out/reload.js" <<'JS'
// Reloads the page when web-build.sh --watch finishes a build.
(() => {
    const url = new URL('.stamp', document.currentScript?.src ?? location.href);
    let last;
    setInterval(async () => {
        try {
            const stamp = await (await fetch(url, { cache: 'no-store' })).text();
            if (last !== undefined && stamp !== last) location.reload();
            last = stamp;
        } catch {}
    }, 500);
})();
JS
        echo "$(date +%s)-$RANDOM" > "$out/.stamp"
    else
        rm -f "$out/reload.js" "$out/.stamp"
    fi
    stamp_sw
    $dev || python3 -c 'import gzip,pathlib,sys; p=pathlib.Path(sys.argv[1]); b=p.read_bytes(); print(f"{p}: {len(b):,} bytes raw, {len(gzip.compress(b,mtime=0)):,} bytes gzip")' "$out/${out_name}_bg.wasm"
    echo "Built $profile in $((SECONDS - start)) s. Static folder: $out"
}

# Build the sync worker beside the page. It is a separate package with its own
# wasm-bindgen output (`worker/sync_worker.js` + `worker/sync_worker_bg.wasm`)
# and a tiny module shim (`worker.js`) that the page's spawn API loads. The
# worker gets its own subfolder because wasm-bindgen puts inline-JS snippets in
# a `snippets/<crate>-<hash>/` folder whose names depend only on the crate, not
# the contents: the page and the worker both import `muninn_lock` from one, so
# flattening both into `target/web` would overwrite the page's file.
#
# Recursing through this script keeps one definition of the release profile,
# the wasm-bindgen version check and the staged output; `--no-html` keeps the
# page's index, and `--no-worker` stops the recursion.
build_worker_once() {
    local worker_out="$out/worker"
    rm -rf "$worker_out"
    local args=("$worker_package" --out "$worker_out" --no-html --no-worker --no-faces --no-pwa --out-name "$worker_out_name")
    $dev && args+=(--dev)
    $opt && args+=(--opt)
    $names && args+=(--names)
    bash "$0" "${args[@]}" || return 1
    write_worker_shim
    stamp_sw
}

write_worker_shim() {
    local marker='// generated by muninn web-build.sh: delete this line to keep your own edits'
    if [[ -e $out/worker.js ]] && ! grep -qF "$marker" "$out/worker.js"; then
        echo "Kept $out/worker.js: it has no generated-by marker."
        return 0
    fi
    cat > "$out/worker.js" <<JS
$marker
// The dedicated sync worker (muninn-sync-worker). The wasm-bindgen start
// function installs onmessage, then posts a \`ready\` event; the page's spawn
// API sends the run only after that. This shim also buffers a message posted
// by any other caller before init resolves: a worker message delivered with
// no onmessage listener is dropped, not queued.
import init from './worker/${worker_out_name}.js';

const buffered = [];
const buffer = (event) => { buffered.push(event); };
self.onmessage = buffer;

await init();

// The Rust start replaced \`onmessage\`. Hand it whatever arrived while the
// wasm was loading. If start could not install a handler, keep buffering
// instead of calling the buffer in a loop.
const handler = self.onmessage;
if (handler && handler !== buffer) {
    for (const event of buffered.splice(0)) handler(event);
}
JS
}

if ! $watch; then
    build_once || exit 1
    if $build_worker; then
        build_worker_once || exit 1
    fi
    verify_shell || exit 1
    exit 0
fi
echo "Watching. Serve the folder with: python3 -m http.server 8000 -d $out (then open http://localhost:8000)"
# Poll the workspace members' files, skipping build output, and return once one changed after
# the build started (so an edit made during a build is not lost) or one appeared or went away.
wait_for_change() {
    META=$meta python3 - "$out" "$1" <<'PY'
import json, os, sys, time
out, since = os.path.realpath(sys.argv[1]), float(sys.argv[2])
m = json.loads(os.environ["META"])
root = m["workspace_root"]
dirs = {os.path.dirname(p["manifest_path"]) for p in m["packages"]}
def scan():
    seen = {}
    paths = [os.path.join(root, "Cargo.toml"), os.path.join(root, "Cargo.lock")]
    for top in dirs:
        for here, subdirs, files in os.walk(top):
            subdirs[:] = [d for d in subdirs if d not in ("target", "node_modules") and not d.startswith(".")
                          and os.path.realpath(os.path.join(here, d)) != out]
            paths += [os.path.join(here, f) for f in files]
    for path in paths:
        try: seen[path] = os.stat(path).st_mtime
        except OSError: pass
    return seen
first = scan()
while True:
    now = scan()
    if now.keys() != first.keys() or max(now.values(), default=0) >= since: break
    time.sleep(0.3)
PY
}
while true; do
    started=$(python3 -c 'import time; print(time.time())')
    if build_once && { ! $build_worker || build_worker_once; }; then :; else
        echo "Build failed; waiting for the next change." >&2
    fi
    wait_for_change "$started"
done

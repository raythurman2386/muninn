#!/usr/bin/env bash
# Write or check vendor/PROVENANCE.md for the Rune vendor patches.
#
#   scripts/vendor-rune-provenance.sh            # regenerate from vendor/
#   scripts/vendor-rune-provenance.sh --check    # compare vendor/ to the file
#
# The manifest records a SHA-256 for every vendored file. `--check` re-hashes
# the tree and fails on any drift, so a change to a patch cannot land without
# updating its provenance. Set RUNE_DIR to a Rune checkout at the pinned rev
# (default: the cargo git checkout for f3e914e) to also print which files
# differ from upstream; Muninn intentionally patches winit and wgpu-hal, and the
# manifest's "Differences from the pin" section records exactly those.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
manifest="$root/vendor/PROVENANCE.md"
pin="f3e914e863b5f24ce363fd2d9af49fa19d985b78"

crates=(
  accesskit_atspi_common
  accesskit_macos
  accesskit_windows
  naga
  parley_engine
  sctk-adwaita
  wgpu-hal
  winit
)

hash_tree() {
  for crate in "${crates[@]}"; do
    while IFS= read -r -d '' file; do
      rel="${file#"$root/vendor/"}"
      printf '%s  %s\n' "$(sha256sum "$file" | cut -d' ' -f1)" "$rel"
    done < <(find "$root/vendor/$crate" -type f -print0 | sort -z)
  done
}

if [[ "${1:-}" == "--check" ]]; then
  if [[ ! -f "$manifest" ]]; then
    echo "missing $manifest; run $0 first" >&2
    exit 1
  fi
  expected="$(mktemp)"
  actual="$(mktemp)"
  trap 'rm -f "$expected" "$actual"' EXIT
  awk '/^```sha256$/ {inside=1; next} /^```$/ {inside=0} inside' "$manifest" >"$expected"
  hash_tree >"$actual"
  if ! diff -u "$expected" "$actual"; then
    echo "vendor tree drifted from vendor/PROVENANCE.md; regenerate it" >&2
    exit 1
  fi
  echo "vendor/PROVENANCE.md matches the vendored tree"
  exit 0
fi

rune_dir="${RUNE_DIR:-$HOME/.cargo/git/checkouts/rune-c9b805e9ed8a3730/f3e914e}"
diffs=""
if [[ -d "$rune_dir/vendor" ]]; then
  diffs="$(mktemp)"
  for crate in "${crates[@]}"; do
    if [[ ! -d "$rune_dir/vendor/$crate" ]]; then
      echo "RUNE_DIR has no vendor/$crate; writing hashes only" >&2
      : >"$diffs"
      break
    fi
    diff -qr --exclude=.git "$root/vendor/$crate" "$rune_dir/vendor/$crate" 2>/dev/null |
      sed -E "s#^Files $root/vendor/([^ ]+) and .* differ#\1#; s#^Only in $root/vendor/([^:]+): (.*)#\1/\2 (added)#; s#^Only in $rune_dir/vendor/([^:]+): (.*)#\1/\2 (missing)#" \
        >>"$diffs" || true
  done
fi

{
  echo "# Vendored Rune patches"
  echo
  echo "These eight crates are copies of Rune's own \`vendor/\` directories, applied"
  echo "through the workspace \`[patch.crates-io]\` table. Upstream pin:"
  echo
  echo '```'
  echo "anomalyco/rune @ $pin"
  echo '```'
  echo
  echo "The SHA-256 table below is the provenance record. Verify it with:"
  echo
  echo '```sh'
  echo "scripts/vendor-rune-provenance.sh --check"
  echo '```'
  echo
  echo "Regenerate after an intentional patch with \`scripts/vendor-rune-provenance.sh\`."
  echo "Set \`RUNE_DIR\` to a checkout at the pin to refresh the difference section;"
  echo "without it the script still records the vendored hashes."
  echo
  if [[ -n "$diffs" ]]; then
    echo "## Differences from the pin"
    echo
    if [[ -s "$diffs" ]]; then
      echo "These files are intentionally not byte-identical to Rune's copy at the pin;"
      echo "they are Muninn fixes that Rune has not carried (or carries differently)."
      echo "A new difference must be listed here and reviewed."
      echo
      while IFS= read -r line; do
        echo "- \`$line\`"
      done <"$diffs"
    else
      echo "None: every vendored file matches the pin."
    fi
    rm -f "$diffs"
    echo
  fi
  echo "## Per-file SHA-256"
  echo
  echo '```sha256'
  hash_tree
  echo '```'
} >"$manifest"

echo "wrote $manifest"

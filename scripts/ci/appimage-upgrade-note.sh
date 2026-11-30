#!/bin/sh
# ONE-TIME: decide whether to prepend the AppImage rename note on
# `gh release create`. Print the note to stdout if it should be included,
# otherwise print nothing. Always exit 0 so a transient GitHub API error
# cannot abort the release step (which runs under `set -eu`).
#
# Drop this script (and its call in release.yml) after the first renamed
# AppImage release has shipped.
set -eu

# Backticks in this markdown are literal (the new AppImage file names),
# not command substitutions.
# shellcheck disable=SC2016
NOTE='**AppImage users on v0.12.0 or earlier:** the AppImage file name changed in this release (`Muninn-<version>-x86_64.AppImage` and `Muninn-<version>-aarch64.AppImage`), so the in-app updater cannot find the new asset (HTTP 404). Download the new AppImage once by hand from this release; later in-app updates work as before.'

repo=${GITHUB_REPOSITORY:-}

if [ -z "$repo" ]; then
  renamed_count=unknown
else
  # A failing `gh api` must not trip `set -e` for the whole script.
  renamed_count="$(gh api "repos/${repo}/releases?per_page=100" --jq '[.[].assets[].name] | map(select(startswith("Muninn-") and endswith(".AppImage"))) | length')" || renamed_count=unknown
fi

include_note() {
  printf '%s\n' "$1" >&2
  printf '%s' "$NOTE"
}

case "$renamed_count" in
  0)
    include_note "release: no Muninn-*.AppImage assets on prior releases; including the one-time rename note"
    ;;
  unknown|'')
    # Keep the note: dropping it on a flake would hide the 404 warning from
    # v0.12.0 users on the first renamed release. After that release ships,
    # this script should be removed so a later API error cannot resurrect it.
    include_note "release: could not count existing Muninn-*.AppImage assets; including the one-time rename note so a transient API error cannot drop it"
    ;;
  *[!0-9]*)
    include_note "release: unexpected asset count '${renamed_count}'; including the one-time rename note"
    ;;
  *)
    printf 'release: found %s existing Muninn-*.AppImage asset(s); skipping the one-time rename note\n' "$renamed_count" >&2
    ;;
esac

exit 0

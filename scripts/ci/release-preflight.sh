#!/bin/sh
# Validate a release tag before the Release workflow publishes assets.
#
#   scripts/ci/release-preflight.sh --tag v0.16.1 --commit "$SHA" \
#     --main-ref refs/remotes/origin/main --binary target/debug/muninn
#
# Checks, in order:
#   1. the tag is an annotated/lightweight ref that resolves to --commit;
#   2. the tag is the workspace version in --cargo prefixed with `v`;
#   3. --commit is an ancestor of --main-ref (origin/main);
#   4. the built binary prints `muninn <workspace version>`.
#
# It performs no network access and no `gh` call, so
# `scripts/tests/release-preflight.sh` can exercise every failure path in a
# temporary git repository. The workflow separately requires a successful CI
# run for the commit, which needs the Actions API.
set -eu

usage() {
  cat >&2 <<'EOF'
usage: release-preflight.sh --tag TAG --commit REV [options]

  --tag TAG          release tag, e.g. v0.16.1
  --commit REV       commit the tag must resolve to (SHA or ref)
  --main-ref REF     require --commit to be an ancestor of REF (e.g. origin/main)
  --binary PATH      run PATH --version and compare it with the tag
  --cargo PATH       workspace Cargo.toml (default: Cargo.toml)
  -h, --help         show this help
EOF
}

die() {
  printf 'release-preflight: %s\n' "$*" >&2
  exit 1
}

tag=
commit=
main_ref=
binary=
cargo=Cargo.toml

while [ "$#" -gt 0 ]; do
  case "$1" in
    --tag) tag=${2:?--tag needs a value}; shift 2 ;;
    --commit) commit=${2:?--commit needs a value}; shift 2 ;;
    --main-ref) main_ref=${2:?--main-ref needs a value}; shift 2 ;;
    --binary) binary=${2:?--binary needs a value}; shift 2 ;;
    --cargo) cargo=${2:?--cargo needs a value}; shift 2 ;;
    -h | --help) usage; exit 0 ;;
    *) usage; die "unknown argument: $1" ;;
  esac
done

[ -n "$tag" ] || { usage; die "--tag is required"; }
[ -n "$commit" ] || { usage; die "--commit is required"; }
[ -f "$cargo" ] || die "no Cargo.toml at $cargo"

case "$tag" in
  v[0-9]*) ;;
  *) die "tag '$tag' does not start with v<digit>; releases are tagged vX.Y.Z" ;;
esac

version=$(python3 - "$cargo" <<'PY'
import sys, tomllib

with open(sys.argv[1], "rb") as handle:
    manifest = tomllib.load(handle)
try:
    print(manifest["workspace"]["package"]["version"])
except KeyError:
    sys.exit("no [workspace.package] version in " + sys.argv[1])
PY
) || die "could not read the workspace version from $cargo"

[ "$tag" = "v$version" ] || die "tag '$tag' does not match Cargo.toml workspace version '$version' (expected v$version)"
printf 'release-preflight: tag %s matches workspace version %s\n' "$tag" "$version"

resolved=$(git rev-parse --verify "$commit^{commit}") ||
  die "commit '$commit' is not a commit in this repository"

tagged=$(git rev-parse --verify "refs/tags/$tag^{commit}") ||
  die "tag '$tag' is not available; fetch tags before running preflight"
[ "$tagged" = "$resolved" ] ||
  die "tag '$tag' points at $tagged, not at $resolved"
printf 'release-preflight: tag %s resolves to %s\n' "$tag" "$resolved"

if [ -n "$main_ref" ]; then
  main_commit=$(git rev-parse --verify "$main_ref^{commit}") ||
    die "main ref '$main_ref' is not available"
  git merge-base --is-ancestor "$resolved" "$main_commit" ||
    die "tagged commit $resolved is not an ancestor of $main_ref ($main_commit)"
  printf 'release-preflight: %s is an ancestor of %s\n' "$resolved" "$main_ref"
fi

if [ -n "$binary" ]; then
  [ -x "$binary" ] || die "binary '$binary' is not executable"
  printed=$("$binary" --version) ||
    die "'$binary --version' failed"
  [ "$printed" = "muninn $version" ] ||
    die "binary reports '$printed', expected 'muninn $version'"
  printf 'release-preflight: binary reports %s\n' "$printed"
fi

printf 'release-preflight: %s is ready to publish\n' "$tag"

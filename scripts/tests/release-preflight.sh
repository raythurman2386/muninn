#!/bin/sh
# Offline tests for scripts/ci/release-preflight.sh.
#
# Builds a throwaway git repository with a fake binary, so the tag/version,
# ancestry and binary checks run without network, GitHub or a Rust build.
set -eu

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
WORK=$(mktemp -d "${TMPDIR:-/tmp}/muninn-release-preflight.XXXXXX")
trap 'rm -rf "$WORK"' EXIT INT TERM

fails=0
check() {
  name=$1
  shift
  if "$@"; then
    printf 'ok - %s\n' "$name"
  else
    printf 'not ok - %s\n' "$name" >&2
    fails=$((fails + 1))
  fi
}
expect_fail() {
  name=$1
  shift
  if "$@"; then
    printf 'not ok - %s (expected failure)\n' "$name" >&2
    fails=$((fails + 1))
  else
    printf 'ok - %s\n' "$name"
  fi
}

cd "$WORK"
git init -q -b main
git config user.email preflight@example.invalid
git config user.name "Preflight Test"
printf '[workspace.package]\nversion = "1.2.3"\nedition = "2024"\n' > Cargo.toml
git add Cargo.toml
git commit -q -m "initial"
git tag -a v1.2.3 -m "v1.2.3"
first=$(git rev-parse HEAD)

cat > muninn-ok <<'SH'
#!/bin/sh
printf 'muninn 1.2.3\n'
SH
cat > muninn-bad <<'SH'
#!/bin/sh
printf 'muninn 9.9.9\n'
SH
chmod +x muninn-ok muninn-bad

run() {
  sh "$ROOT/scripts/ci/release-preflight.sh" --cargo Cargo.toml "$@"
}

check "matching tag, version, ancestry and binary" \
  run --tag v1.2.3 --commit "$first" --main-ref HEAD --binary ./muninn-ok

expect_fail "tag version drift" \
  run --tag v1.2.4 --commit "$first" --main-ref HEAD --binary ./muninn-ok

expect_fail "binary version drift" \
  run --tag v1.2.3 --commit "$first" --main-ref HEAD --binary ./muninn-bad

expect_fail "tag is not a v-prefixed version" \
  run --tag 1.2.3 --commit "$first" --main-ref HEAD --binary ./muninn-ok

# A later commit on main is still not what the tag points at.
git checkout -q -b next
printf 'note\n' > note.txt
git add note.txt
git commit -q -m "next"
next=$(git rev-parse HEAD)
git checkout -q main

expect_fail "tag does not point at the commit" \
  run --tag v1.2.3 --commit "$next" --main-ref next --binary ./muninn-ok

# Move the tag onto the later commit: now it is not an ancestor of main.
git tag -fa v1.2.3 -m "v1.2.3" "$next" >/dev/null

expect_fail "tagged commit is not on main" \
  run --tag v1.2.3 --commit "$next" --main-ref main --binary ./muninn-ok

if [ "$fails" -ne 0 ]; then
  printf '%s release-preflight test(s) failed\n' "$fails" >&2
  exit 1
fi
printf 'release-preflight: all fixture checks passed\n'

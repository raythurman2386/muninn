# Release and required-check administration

Most of a release is defined in this repository: the workflows, the preflight
script and the asset names. A few switches live in GitHub repository settings
and cannot be changed by a pull request. This page lists both, so a green
workflow is not mistaken for a complete release policy.

## What the repository enforces

### Release preflight

`.github/workflows/release.yml` runs `Release preflight` before any target is
built. For both a pushed `v*` tag and a manual dispatch it:

1. resolves the annotated tag to a commit;
2. requires the tag to equal `v` + `[workspace.package].version` in `Cargo.toml`;
3. builds `muninn-app` and requires its `--version` to print
   `muninn <version>`;
4. requires the tagged commit to be an ancestor of `origin/main`;
5. requires at least one successful `CI` workflow run for that exact commit.

Failures stop the build matrix and the release job. The checks that need only
git and a binary live in `scripts/ci/release-preflight.sh` and are covered
offline by `scripts/tests/release-preflight.sh`; the CI-run lookup uses the
Actions API and `actions: read`.

`workflow_dispatch` takes an existing tag name. It republishes assets; it does
not create or move a tag. Use it to recover a failed upload.

### Tags are immutable; assets are mutable

Published tags are not deleted or moved, so `v0.16.1` always means the same
source. Release assets are deliberately refreshable: a rerun uploads the full
asset set with `gh release upload --clobber`, which repairs a partial publish.
GitHub's immutable-releases setting stays off because it would make that repair
path impossible. The asset names in `docs/compatibility.md` §6 and the values
inside `checksums.txt` are the contract, not the upload timestamp.

### Secret canary

`cargo run -p xtask -- secret-canary` (the `secret canary (#238)` job in
`ci.yml`) is defined and runs on every push and pull request. It is **not yet a
required status check**: repository settings control that, and no file in this
repository can claim otherwise. A repository admin must add it to the required
checks and to the merge queue rules before it can block a merge.

## What a repository admin must configure

- [ ] Add a tag ruleset for `refs/tags/v*` that blocks deletion and
  non-fast-forward updates. The workflow and preflight cannot create it.
- [ ] Add the branch-protection required checks. Job names are stable; the
  matrix suffixes are part of each name:
  - `fmt / clippy / test / layers (ubuntu-latest)`
  - `fmt / clippy / test / layers (ubuntu-24.04-arm)`
  - `fmt / clippy / test / layers (macos-latest)`
  - `fmt / clippy / test / layers (windows-latest)`
  - `Dependency policy (cargo-deny)`
  - `wasm32 check (core, graph)`
  - `secret canary (#238)`
  - `rustdoc`
  - `Windows console / headless smoke`
  - `AppImage build / headless smoke`
  - `Android AAB`
  - `Web bundle / image / smoke`
  - `astro check / build`
  - `docker build / run / smoke` (site image)
- [ ] Add `secret canary (#238)` specifically. Treat it as required only after
  this is done; do not describe it as enforced before then.
- [ ] Enable a merge queue for `main` and add the same checks to the queue
  rules. `ci.yml` listens for `merge_group` so queue runs are honest.
- [ ] Keep immutable releases **off** while the `--clobber` rerun path is the
  documented recovery.
- [ ] Ensure the release tag ruleset and the preflight's `origin/main`
  ancestry check agree: a release tag is cut from `main`, never a side branch.
- [ ] Configure the Android upload-key repository secrets so a trusted push to
  `main` can produce a Play-ready `.aab` signed with the persistent upload key.
  The workflow reads these secrets only in its persistent step on `push` to
  `refs/heads/main`; pull request and `merge_group` runs never receive them and
  always build the ephemeral internal-only artifact. This is external
  repository-settings work:
  - `MUNINN_UPLOAD_KEYSTORE_BASE64`: base64 of the backed-up
    `~/.android/muninn-upload.keystore`, encoded without line wrapping (for
    example `base64 -w0 ~/.android/muninn-upload.keystore`);
  - `MUNINN_UPLOAD_KEYSTORE_PASS`: that keystore's password (the contents of
    `~/.android/muninn-upload.keystore.pass`);
  - `MUNINN_UPLOAD_KEYSTORE_ALIAS` (optional): the key alias, default
    `muninn-upload`.
  Keep the keystore and password file backed up offline. The first Play upload
  locks the upload key; losing it blocks updates until the Play Console upload
  certificate reset completes. The workflow requires the alias to open as a
  `PrivateKeyEntry` whose certificate SHA-1 is the documented persistent
  upload-key fingerprint
  `E0:28:8B:3E:7F:94:2B:9D:7E:26:9A:71:9D:5D:5C:04:E4:EA:E1:CF`; a mismatch,
  a non-`PrivateKeyEntry`, malformed or empty base64, or a partial/alias-only
  secret configuration fails the job. Never commit or log the base64, password
  or keystore bytes.
- [ ] Recommended defense in depth: place the upload-key secrets in a protected
  GitHub environment once the `Android AAB` job declares that environment in
  `ci.yml`. Today the gate is the push-to-main condition plus step-level secret
  scoping; moving secrets or adding environment protection is external admin
  work and is not active until both the repository setting and workflow change
  exist.

### Android CI signing modes

- **Trusted push to `main` with complete, verified secrets:** the `Android AAB`
  job uploads the `muninn-android-aab` artifact signed with the persistent
  upload key. Its `SIGNING-NOTICE.txt` and step summary record the commit, ref
  and that it is a non-tag main build (not a tagged release). Verify the
  upload-key SHA-256 and SHA-1 printed by the build against the backup before
  uploading to Play.
- **Pull requests and merge queue (`merge_group`) runs:** these never receive
  the upload-key repository secrets and always build with an ephemeral key,
  uploading `muninn-android-aab-internal-only` with a `SIGNING-NOTICE.txt` and
  step summary marking it for Play internal app sharing, device testing and
  review only. The notice also records commit, ref and the non-tag CI build
  status.
- **Trusted push to `main` without secrets:** the same ephemeral internal-only
  path runs with a fresh random key generated for every run (so its SHA-1
  changes each run; the historical example
  `55:BA:81:E4:13:74:21:CD:47:55:4C:91:1E:7C:E1:09:2B:62:48:38` is not a stable CI
  key).
- **Incomplete persistent configuration:** if only one of
  `MUNINN_UPLOAD_KEYSTORE_BASE64` or `MUNINN_UPLOAD_KEYSTORE_PASS` is set, or
  `MUNINN_UPLOAD_KEYSTORE_ALIAS` is set without both, the job fails rather than
  falling back to an ephemeral key. Malformed or empty base64, a missing alias,
  a non-`PrivateKeyEntry` or a fingerprint mismatch also fails persistent
  signing.

Temporary keystore and password files live under `$RUNNER_TEMP` with mode 0600,
are passed only to the `Build signed AAB` step and are removed by an
`if: always()` cleanup step. The internal-only artifact must not be enrolled or
uploaded to the Play listing: Play App Signing locks the first upload key, and
the throwaway key is not retained. Play enrollment and listing uploads use the
persistent local or repository-secret key. See `docs/android.md` for the
upload-key fingerprint and backup requirements.

The Fuzz workflow is scheduled and manual, not a per-PR required check.

## Why names matter

Branch protection matches job names, not workflow files or step names. Renaming
a job (or changing the `check` matrix keys) removes the old check from the
required set without an error. Update repository settings in the same change
that renames a job, and list the change in the pull request.

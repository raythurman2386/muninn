<!-- See CONTRIBUTING.md. Keep one topic per PR. Reference the issue: Fixes #123 -->

## What changed

<!-- What this PR changes and why. Link the issue. -->

-

## Tests

<!-- Tests added or changed, and the commands you ran. -->

- [ ] `cargo run -p xtask -- check` passes (fmt, clippy, tests, layers, i18n, wasm, cargo-deny, secret canary, script fixtures)
- [ ] New or changed behavior has a test that fails without the change
- [ ] `cargo run -p xtask -- layers` passes (if crate dependencies changed)
- [ ] Rune revision updated in `Cargo.toml` if the framework changed
- [ ] No new required-check or job-name change left undocumented (see `docs/release-admin.md`)

## Proof

<!--
What you ran and what you saw: command output, or screenshots / a short clip
for UI changes. Paste or link it here; never commit proof files.
No secrets or private note contents.
-->

## Provenance

<!--
Where the work came from. Link the gather brief or issue that scoped it, or
write "no brief" for a small self-contained fix.
-->

-

## Docs and changelog

- [ ] `CHANGELOG.md` updated under `## [Unreleased]` (or not user-visible)
- [ ] README / ARCHITECTURE updated for behavior, shortcut, or crate-boundary changes
- [ ] No secrets in code, logs, or committed files

## Deferred

<!-- Anything left out on purpose, with a follow-up issue if one exists. -->

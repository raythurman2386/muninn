# Optional Blood vault lint

[Muninn Vault Lint](https://github.com/raythurman2386/muninn-vault-lint) is an optional,
read-only companion CLI written in [Blood](https://github.com/anomalyco/blood) 0.0.19. It does not
replace Muninn or its built-in `--check` / `--list-links` commands; it adds an independent
implementation for CI, scripting and extra diagnostics.

## What it checks

- Broken wikilinks, with 1-based line numbers and Muninn-compatible link resolution.
- Broken heading fragments (`[[Note#Heading]]`) and block references (`[[Note#^block]]`).
- Duplicate titles (case-insensitive file stems), with deterministic note ordering.
- Unreadable or non-UTF-8 `.md` files, counted as skipped.

It also supports:

- `--list-links` — sorted, deduplicated `referrer -> target` lines compatible with
  `muninn --list-links`.
- `--json` — pretty JSON report for scripts.
- `--no-fragments` — skip heading/block validation.

## Install

Linux x86-64 (x86-64-v3 CPU, glibc 2.34+):

```sh
ver=0.1.1
curl -fsSLO "https://github.com/raythurman2386/muninn-vault-lint/releases/download/v${ver}/muninn-vault-lint-${ver}-linux-x86_64"
curl -fsSLO "https://github.com/raythurman2386/muninn-vault-lint/releases/download/v${ver}/SHA256SUMS.txt"
sha256sum -c SHA256SUMS.txt
chmod +x "muninn-vault-lint-${ver}-linux-x86_64"
```

Build from source with Blood `0.0.19` and Clang 16+:

```sh
git clone https://github.com/raythurman2386/muninn-vault-lint
cd muninn-vault-lint
blood pkg lock
blood build -o muninn-vault-lint
```

## Usage

```sh
muninn-vault-lint ~/notes
muninn-vault-lint --json ~/notes
muninn-vault-lint --list-links ~/notes
muninn-vault-lint --no-fragments ~/notes
```

Exit codes: `0` clean, `1` lint problems, `2` usage or vault read error. The CLI is read-only and
never modifies the vault.

## Performance comparison

Warm-cache snapshot (2026-12-22): Linux x86-64, Ryzen 5 7640HS, glibc 2.44; 30 runs after
3 warmups, stdout to `/dev/null`, wall time includes process startup (custom `wait4` harness);
`muninn 0.21.0` vs `muninn-vault-lint 0.1.1`.

| Workload | `muninn-vault-lint` | `muninn` | Result |
| --- | ---: | ---: | --- |
| Sample vault (18 notes): lint vs `--check` | **1.62 ms**, 7.3 MB RSS | 3.99 ms, 9.9 MB RSS | ~2.5× faster |
| Sample vault: `--list-links` | **1.44 ms**, 7.3 MB | 3.94 ms, 9.9 MB | ~2.7× faster |
| Official vault (245 notes): lint vs `--check` | **13.37 ms**, 7.3 MB | 18.89 ms, 13.6 MB | ~1.41× faster |
| Official vault: lint `--no-fragments` | **13.83 ms** | 18.89 ms | ~1.37× faster |
| Official vault: `--list-links` | **13.97 ms**, 7.3 MB | 24.74 ms, 13.8 MB | ~1.8× faster |
| Installed binary size | **410 KB** | 80 MB | ~200× smaller |

Caveats: the two tools do not do identical work — `muninn-vault-lint` also validates heading and
block fragments, reports line numbers and supports JSON; `--no-fragments` is the closest workload.
Small-vault timings are dominated by startup. `--list-links` output is byte-identical on both
vaults (49 lines sample, 541 lines official).

Existing attachment and board embeds are now resolved with Muninn’s attachment-path rules, so the official vault reports the same one broken link as `muninn --check` (v0.1.1).

## CI use in this repository

`.github/workflows/vault-lint.yml` runs the pinned `v0.1.1` Linux x86-64 release asset against
the sample `vault/` and a small clean fixture. It is a separate, optional workflow: it is not part
of the required `fmt / clippy / test / layers` or Windows checks and does not block merges unless
a maintainer adds it to branch protection. macOS arm64 and Windows binaries are not published
yet; the workflow is Linux-only by design.

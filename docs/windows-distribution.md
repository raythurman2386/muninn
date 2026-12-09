# Windows distribution brainstorm: Store, winget and a clean installer

Status: **decisions and VM checklist**, updated 2026-12-03. The Store package shipped in v0.13.0
and the **listing is live** (<https://apps.microsoft.com/detail/9N74QH5Q77TR>); the remaining work
below is the clean-VM verification matrix and the Store-CLI update decision (#349). Nothing has
been submitted to winget-pkgs.

### Provisional decisions (2026-11-30)

- **Store:** individual developer account, verified; the unsigned **MSIX was submitted and the
  listing is live**. The Store re-signed it, so no code-signing certificate was needed for this
  channel.
- **Direct/winget:** MSIX is the chosen format, but the signing spend is on hold. A signed
  sideload MSIX is still required for winget; until that decision is made, winget is deferred and
  the zip remains the downloadable Windows asset.
- **S1 prototype:** local-only manifest, logo generation and pack script now exist (see §4 and
  `packaging/windows/README.md`). No Partner Center or winget action has been taken.

## 1. What exists today (repository evidence)

| Area | Current state | Consequence for Windows distribution |
| --- | --- | --- |
| Release build | `.github/workflows/release.yml` builds `muninn.exe` on `windows-latest`, x86_64 only | No ARM64 slice; all Store/winget work starts x64 |
| Executable | GUI subsystem in release (`#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]`), `win_console::attach_parent_console()` reattaches for `--version`/`--help`/`--check` | Headless verification by winget must not rely on captured stdout alone; use `AppsAndFeaturesEntries` / installer metadata |
| Icon & version resource | `crates/muninn-app/build.rs` embeds `assets/muninn.ico` and version strings with `winresource`; `win_icon_tests.rs` guards `.rsrc` | Reuse the `.ico` and generate Store logo PNGs from `assets/logo.svg`; the exe is already shell-ready |
| Runtime deps | Static CRT; `scripts/ci/check-pe-imports.py` fails the build on a VC++ redistributable import | MSIX/MSI can stay framework-free; no bootstrapper dependency |
| Windows console smoke | `ci.yml` job `windows-console` | Extend with install/uninstall checks on the VM |
| Release assets | zip (exe + docs + `assets/` + sample `vault/`), four tarballs, two `.deb`, two AppImages, `install.sh`, `checksums.txt` + cosign bundle, GitHub attestations | New artifacts must join checksums, attestation and the asset glob list in the same job; the installer only needs the exe (icon/version are embedded), so it can drop `assets/` and `vault/` |
| Release mutability | tagged releases are refreshed with `gh release upload --clobber` (tag ruleset, not immutable releases) | **winget wants a version-specific, immutable URL + hash.** Plan a versioned asset name that is never rewritten, or accept hash-mismatch churn |
| Asset-name contract | `docs/compatibility.md` §6 names `muninn_<TAG>_windows_x86_64.zip`; §9 marks installer UX "not stable"; `CONTRIBUTING.md` §Release lists 12 assets | New stable asset names must be added to the compatibility contract and the release checklist; the site already shows a Windows aarch64 card that `release.yml` does not build |
| Settings / instance state | `%LOCALAPPDATA%\muninn` and config dir; single instance via lock/info files + local TCP | Works under MSIX full-trust virtualization; test with a packaged identity |
| Vault | `--vault` / `$MUNINN_VAULT` / "last vault" / `~/Muninn` | Keep `~/Muninn` outside the package: install files are read-only under `WindowsApps`, and uninstall must not delete notes |
| Autostart | `muninn-ui/src/autostart.rs` writes `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` via `reg.exe`, pointing at `current_exe()` | **Breaks in MSIX**: registry writes are virtualized and the exe path under `WindowsApps` is not a valid Run target. Needs a packaged path (StartupTask) or feature gating |
| Self-update | `muninn-ui/src/self_update.rs` returns `UpdateError::Unsupported` on Windows today; #254 was Unix-only | No Windows updater to disable yet. Keep it that way for packaged builds: the install dir is read-only and the Store owns updates |
| Privacy/network | `PRIVACY.md`; notify-only update check; optional Google Drive sync. `MUNINN_GOOGLE_CLIENT_SECRET` is injected at build time in `release.yml`; CI defines a `secret canary (#238)` job | Store needs a public privacy policy URL and IARC answers; give "Notes for certification" so testers can skip Google sign-in. Keep the canary job when packaging changes, and treat it as a required check only after a repository admin adds it (it is not required by the workflow file alone; see `docs/release-admin.md`) |
| Credentials | `keyring` v1 feature → Windows Credential Manager; `reqwest` uses rustls, no OpenSSL in the lockfile | No native crypto/OpenSSL toolchain needed in the packager; verify Credential Manager access works with package identity on the VM |
| Build inputs | Rune and friends are pinned git dependencies at rev `f3e914e…`; 8 vendored crate patches | Packager CI needs network for the git fetch; cross-compiling or offline builds need a vendoring decision |
| Crypto | per-note `MUNINN-NOTE-LOCK v2` (Argon2id + AES-256-GCM) | Store submission asks about cryptographic export classification; get an ECCN answer before submitting |

Issue #252 currently calls a Mac App Store listing a non-goal but explicitly asks for a Windows
installer and a signing decision. #239 records "unsigned builds accepted for now" and "no paid
signing in this round" — adding Store/winget is a change to those decisions and should be
recorded in the issues rather than implied.

## 2. Channel requirements (what each target actually demands)

### Microsoft Store — prefer the MSIX path

- A Partner Center developer account: registration is now **free** for both individual and
  company accounts via `storedeveloper.microsoft.com` (the old $19/$99 fees apply only through
  legacy entry points). Individual vs company cannot be converted later; company onboarding needs
  D-U-N-S/business verification. Start this early: verification can take days.
- Reserve the app name; `Identity/Name`, `Identity/Publisher`,
  `Properties/PublisherDisplayName` in `AppxManifest.xml` must match Partner Center exactly
  (case-sensitive). Version must be four-part `Major.Minor.Build.Revision`, e.g. `0.12.3.0`.
- **Store re-signs MSIX** after certification: no CA certificate, PFX, USB token or HSM needed.
  This is the cheapest route and the reason to prefer MSIX over submitting an EXE/MSI to the
  Store. The Store-managed update path then replaces our in-app updater for this channel.
- First submission is manual in Partner Center; later updates can be published from the CLI
  (`winapp store publish <msix> --appId <id>`, which wraps the Microsoft Store Developer CLI).
  CLI publishing requires a Partner Center Entra tenant and is currently free products only.
- Listing inputs: description, features, at least one screenshot (four or more recommended),
  Store logos in real PNGs at the required sizes, category, age-rating questionnaire, and a
  privacy policy URL — **always required for Win32/Desktop Bridge packaged apps**, even with no
  data collection. `PRIVACY.md` can be hosted on the docs site and linked.
- Local gates: install on a clean VM, run the Windows App Certification Kit (WACK), test keyboard
  and Narrator (overlaps with #250), test with networking off. Handle "no connection" gracefully.
- Crypto/export question: AES + Argon2id + TLS + signed updates likely need an ECCN answer during
  submission; confirm with counsel/Partner Center guidance rather than guessing.
- Local-only notes mean the UGC policy (11.12) should not apply: no user content is shared or
  viewable by other users online.

### winget (community repository)

- Installers must be MSIX, APPX, MSI or EXE (scripts/zips-as-scripts are disallowed). Manifests
  are multi-file YAML: version, defaultLocale, installer (+ optional locales), under
  `manifests/<first letter>/<Publisher>/<Package>/<Version>/`, e.g.
  `manifests/r/RaymondThurman/Muninn/0.12.3/...`. Use `wingetcreate new` and `winget validate`.
- **Silent install is mandatory**: MSI `/qn`, Inno `/VERYSILENT`, NSIS `/S`, MSIX has no UI.
- **MSIX in winget must be CA-signed** (SignatureSha256 in the manifest). Unsigned EXE/MSI can
  technically be accepted, but Defender/PUA scans are strict and SmartScreen will warn; signing
  is effectively the practical path.
- Installer URL must be version-specific and stable; `InstallerSha256` must match. This conflicts
  with `--clobber` re-uploads on reruns. Either freeze installer assets for a tag or keep winget
  pointed at a separate, immutable asset name.
- Automated validation installs as a **non-elevated user**, verifies uninstall, checks Defender,
  compares installer metadata (`AppsAndFeaturesEntries`), validates the icon and MSIX fields.
  Test locally with `winget settings --enable LocalManifestFiles`, `winget install --manifest ...`
  and `SandboxTest.ps1`.
- Submitting the manifest is a PR to `microsoft/winget-pkgs` (external, later). We can stage a
  draft manifest under `packaging/winget/` locally without publishing it.

### Direct-download installer

- Requirements: copy to a sensible per-user or machine-wide location, Start Menu and optional
  desktop shortcut, an Add/Remove Programs (ARP) entry, a silent path for automation, an
  uninstaller that removes only what it installed, and a stable upgrade story.
- Options:
  - **WiX v4/v5 MSI** (`.wxs` + `wix build`): best ARP/upgrade/enterprise semantics, standard
    `/qn` silent switch, supports per-user and per-machine. More authoring work, upgrade GUIDs to
    maintain.
  - **Inno Setup or NSIS EXE**: fastest to author, built-in uninstaller, `/VERYSILENT` or `/S`,
    accepted by winget; less enterprise-friendly, SmartScreen reputation still applies.
  - **Signed MSIX sideload**: one package layout shared with the Store, but needs a CA-signed
    package for anyone outside the store and is per-user only; `App Installer` handles updates.
- Keep the existing zip as the no-install portability path; the installer assets are additions.

## 3. Signing decision (the one that unlocks both Store and winget)

| Route | Cost (verify at purchase time) | Store | winget | SmartScreen |
| --- | --- | --- | --- | --- |
| Store re-signs MSIX | $0 + free developer account | Yes | No (the Store copy is not a downloadable signed MSIX for the community repo) | No warnings from Store install |
| Azure Artifact Signing (formerly Trusted Signing), Basic | ~$9.99/month, 5,000 signatures; paid Azure subscription; region/identity eligibility applies | Not accepted for Store MSI/EXE submissions, but fine for sideload MSIX | Yes for signed MSIX/MSI/EXE | Reputation builds over releases; no instant trust |
| Traditional OV/EV certificate | ~$129–$700+/year, possibly a token/cloud signer | Yes for MSI/EXE Store submissions | Yes | Same reputation rules as Artifact Signing since 2024 |

Current decision: **MSIX for the Store, unsigned** — Microsoft re-signs it at no cost, and the
individual account is already in verification. Keep the same layout for a future signed sideload
package, but **defer the signing purchase and winget submission** until the budget/region question
is settled. If signing stays off the table, the fallback for winget is an unsigned EXE/MSI with
documented SmartScreen steps, accepting PUA-scan and reputation risk. The earlier suggestion of
Azure Artifact Signing (~$120/year) is kept in the table for that later decision.

## 4. Code and pipeline work implied

1. **Package manifest + assets** — `packaging/windows/Package.appxmanifest` (or `winapp init`
   output) and generated Store logo PNGs from `assets/logo.svg`; manifest generated/versioned from
   `Cargo.toml` (`0.12.3` → `0.12.3.0`). Keep Store and sideload slices identical except signature.
2. **Packaged-runtime detection** — small helper using `GetCurrentPackageFullName` (via the
   existing `windows-sys` dependency or `windows` crate) so behavior can differ under identity.
3. **Autostart** — in a packaged build, use the manifest `uap5:StartupTask` instead of the
   registry Run key; otherwise hide/disable the setting with an explanatory message.
4. **Self-update** — keep the current Windows `Unsupported` behavior for packaged builds; the
   Store handles updates and `WindowsApps` cannot be rewritten. For MSI/EXE installs, decide
   whether updates stay notify-only (per-user installs cannot write Program Files) or require
   elevation.
5. **Installer payload** — ship just `muninn.exe` plus docs/licence; the zip's `assets/` (desktop
   file, RGBA tray icon) and sample `vault/` are for the portable tarball flow, not needed by an
   installed app. Generate Store logos from `assets/logo.svg`; reuse `assets/muninn.ico` for the
   manifest icon.
6. **Headless flags** — add a packaged execution alias (`uap5:ExecutionAlias`) if we want
   `muninn --check` to work from a terminal after a Store install; otherwise rely on installer
   metadata for winget and document CLI flags as zip-only.
7. **Release workflow** — add `microsoft/setup-WinAppCli`, `winapp pack --no-sign` (Store) and a
   signed pack (sideload/winget), WACK/validation, attestations, checksums and asset globs. Gate
   Store assets to stable tags (`v*` without `-`), since prereleases cannot go to the Store.
8. **Vault story** — keep the default `~/Muninn` vault outside the package; document that
   uninstall removes the app but never notes. Test first-run vault creation in a clean VM.
9. **Docs/contracts** — README install/uninstall table for each new asset, first-run
   SmartScreen/security notes, `PRIVACY.md` if listing behavior changes, `docs/compatibility.md` §6/§9
   and `CONTRIBUTING.md` §Release to cover the new stable asset names, and the decision in
   #252/#239/#255. Reconcile the site's Windows aarch64 download card with the actual build matrix.

## 5. Suggested slices and local acceptance tests

- **S0 decisions:** account type, publisher identity, app name, signing route, platform floor,
  x64-only vs ARM64, winget PackageIdentifier. Record in the issues.
- **S1 local package — prototype landed:** `packaging/windows/Package.appxmanifest`,
  `packaging/windows/README.md`, `scripts/gen-store-assets.ps1` (40 PNGs, generated), and
  `scripts/build-msix.ps1` (stamps identity/version, validates the layout, packs via `winapp`).
  Dry-run with `-SkipPack` passes locally. On the Windows VM, `winapp pack` succeeded after
  correcting the execution-alias element, and the signed dev package installed and launched as
  expected. Still to check on the VM: Start Menu name, no console window, file dialogs, tray and
  global shortcut, vault at `~/Muninn`, Narrator/keyboard pass, WACK, and uninstall.
- **S2 code fixes — landed and VM-verified:** `win_pkg.rs` detects MSIX identity via
  `GetCurrentPackageFullName`; `main.rs` installs `NativeAutostart::packaged()` for packaged builds,
  and that port refuses to write the registry Run key, pointing the user to the manifest
  `windows.startupTask` in Windows Settings. Added localized message `AutostartManagedByWindows`
  across all five message catalogs. Self-update remains `Unsupported` on Windows by design.
  VM verification: fmt/clippy clean, release build and signed MSIX pack succeeded, the installed
  app launches with package identity, and a deleted `HKCU\...\Run\Muninn` value is **not**
  recreated on launch. `cargo xtask i18n-lint` equivalents (`cargo run -p xtask -- i18n-lint`)
  pass. Two Windows-only test failures were pre-existing on clean `HEAD` and are now fixed: both
  came from the UI shortening temp-vault paths under `USERPROFILE` to `~/...`, while the tests
  expected the raw absolute path. `view::display_path` is now public and both tests use it.
  Full workspace `cargo test --locked --workspace --all-targets` and clippy are green.
- **S3 CI — landed locally, not pushed:** `release.yml` now installs WinApp CLI on the Windows
  job, generates Store assets, builds the unsigned Store MSIX, optionally builds a signed sideload
  MSIX when `MUNINN_WINDOWS_PFX_BASE64` / `MUNINN_WINDOWS_PFX_PASSWORD` secrets exist, attests
  `dist/*.msix`, and adds MSIX to artifacts, `checksums.txt` and the release asset glob.
  The four Store identity values are repository secrets (`MUNINN_STORE_*`) set with `gh secret set`;
  `build-msix.ps1 -ForStore` rejects the local-test defaults, so a missing secret fails the pack.
  Verified the secret-only path locally by temporarily hiding the gitignored identity file. Still
  requires a commit/push and a real tag run.

### Verification gates

- `cargo fmt --all -- --check` and `cargo clippy --locked --workspace --all-targets -- -D warnings`
  are clean. A third pre-existing Windows failure,
  `recovery_watch::external_create_is_visible_on_the_next_watch_tick`, failed only in the full
  parallel suite (it passed alone in 0.11 s); the test now nudges the directory mtime with a unique
  sentinel file each wait, matching the watcher's own unit test, so it can detect the new note
  reliably. Final full workspace run: `fmt=0`, `test=0`, `clippy=0`. (A disk-full linker failure and
  a poisoned shared `target/` from a clean-`HEAD` comparison were cleared with `cargo clean`.)
- ripwire 0.7.0 installed and verified against its published SHA-256: `--doctor` 9/9,
  `--quality-delta` `gating=0` exit 0, and `--edit-check` on all changed public symbols reports
  `incompatible=0`. `--test-gate` flags the broad blast radius expected from an i18n/view/entry-point
  change, not a new defect.
- **S4 Store:** the release workflow only builds/attests/publishes the MSIX on GitHub; it never
  submits to Partner Center. The **first submission must be manual** (listing, privacy URL, IARC,
  export question, notes for certification explaining the optional Google connection). Only after
  that first publication can updates go through the Store Developer CLI (`winapp store publish`),
  which needs an Entra tenant and free products, and is not wired into `release.yml` today.
- **S5 winget — dropped:** not pursuing, because a CA-signed MSIX would require a paid signing
  route. (The winget repository itself is free; it is the signing that costs.)
- **S6 docs + VM matrix:** clean VM install/uninstall for the Store package and the zip;
  admin and non-admin; signed vs unsigned warnings; zip still works.

## 6. Decisions and open questions

Answered (2026-11-30):

- Store account: **individual, verified**; the listing is live. The unsigned MSIX was accepted
  because the Store re-signs packages; no certificate purchase was needed for it.
- Reserved Store name: **Muninn Notes**. Keep the user-facing Start/taskbar name as `Muninn`
  (`-StartName Muninn`); no product rebranding is needed. The exact Partner Center identity values
  are kept in gitignored `.huginn/msix-identity.json` for local builds.
- Installer format: **MSIX** is the preferred shape for direct distribution too.
- **winget dropped** (2026-11-30): no manifest draft or signing purchase; the cost of a CA-signed
  MSIX is not justified right now.

### Store name: Muninn Notes (no rebranding)

The plain "Muninn" name was unavailable, so the reserved name is **Muninn Notes**. Every Store
product needs a unique reserved name, but it only has to be the package's `Properties/DisplayName`;
the Start/taskbar name can remain `Muninn`, and the app UI, logo, site, zip and future winget
identifier are unaffected.

1. Partner Center allows multiple reserved names per product and lets you pick one at publish time;
   unused reservations expire after three months. Avoid trailing version numbers/dates and
   unsupported special characters if another candidate is needed.
2. `build-msix.ps1` reads the reserved name plus identity values from gitignored
   `.huginn/msix-identity.json` (or explicit `-DisplayName` / `-StartName` parameters).
3. If the name is merely reserved by an unpublished app and you have rights to it, contact Microsoft
   Store support. Otherwise wait for the reservation to lapse, or keep multiple candidates.
4. A trademark conflict in the software category is a separate risk: a qualified name is safer
   than fighting a claim.

Still open:

1. Per-user MSIX only, or is a machine-wide MSI needed for enterprise use?
2. Add native ARM64 Windows now, or rely on x64 emulation for the first Store release?
3. Should the packaged build keep the optional Google Drive sync? If yes, provide test notes and
   make sure the app is fully usable offline for certification.
4. Who will do the manual first Store submission, and when? The release workflow will not do it.
5. Should these decisions be recorded in #239/#252/#255, or kept local until the Store package
   has passed WACK on the VM?

## 7. Release prep for v0.13.0

Local branch: `windows/store-packaging` (created from `main` at `46cbe98`; no commit or push yet).

Pattern from `release/0.12.3` (#344 → `v0.12.3`) and `post/0.12.3` (#345):

1. **Feature PR** on `windows/store-packaging`: all S1–S3 changes plus the three Windows test fixes.
   Suggested split: one commit for packaging/autostart/CI, one for the test fixes.
2. **Release commit in the same PR** (or a follow-up `release/0.13.0` branch): bump
   `Cargo.toml` workspace version and seven path-dependency pins `0.12.3` → `0.13.0`, regenerate
   `Cargo.lock` (ten package versions), and promote `CHANGELOG.md [Unreleased]` into a dated
   `## [0.13.0]` section covering the MSIX/Store support, packaged autostart, CI packaging, and
   the Windows test fixes.
3. **Docs in the PR**: README install table (Windows Store + MSIX asset), `docs/compatibility.md`
   §6 asset contract, §7 platform matrix and §9 "not stable" notes, `CONTRIBUTING.md` release
   asset count (11 → 12, or 13 with the optional signed asset), and this document's decisions.
4. **Green gate**: `cargo fmt`, `cargo test --workspace --all-targets`, `cargo clippy -D warnings`,
   `cargo run -p xtask -- i18n-lint`, ripwire quality/edit-checks, and a tag-dry-run packing check.
5. **Merge**, then push annotated tag `v0.13.0` from `main`. The workflow publishes the existing
   11 assets **plus** `Muninn-0.13.0-x64-unsigned-store.msix` (and the signed variant when the PFX
   secrets are set). Prerelease tags must not be used for the first Store submission.
6. **Post-tag PR** (`post/0.13.0`, following #345): refresh `site/src/data/github-release-snapshot.json`
   and the AUR recipe to 0.13.0. Add the Microsoft Store link to the download/marketing page in
   that PR or once the listing is live:
   `https://apps.microsoft.com/detail/9N74QH5Q77TR` (label it **Muninn Notes**, re-signing by the
   Store, automatic updates; keep the zip for portable use).

The Store submission itself stays manual and is not part of the workflow: see S4 above.

**Status (2026-12-02):** PR #346 was merged and `v0.13.0` shipped 12 assets including
`Muninn-0.13.0.0-x64-unsigned-store.msix`; the post-tag PR (#347) refreshed the site snapshot and AUR
recipe. **The Store listing is live:** <https://apps.microsoft.com/detail/9N74QH5Q77TR> resolves and
shows **Muninn Notes**, so the README row, the `/download/` callout and the landing-page note carry
the link (the three edits deferred on 2026-11-30 when the URL still returned HTTP 410). Remaining:
the clean-VM install/uninstall matrix and Store-managed updates, tracked in #349.

## 8. References

- Store readiness: <https://learn.microsoft.com/windows/apps/publish/store-readiness-checklist>
- Store signing & package requirements: <https://learn.microsoft.com/windows/apps/publish/publish-your-app/msix/app-package-requirements>
- Rust + winapp CLI guide: <https://learn.microsoft.com/windows/apps/dev-tools/winapp-cli/guides/rust>
- winapp CLI commands / `pack --no-sign` / `store publish`: <https://github.com/microsoft/WinAppCli/blob/main/docs/usage.md>
- Code-signing options and pricing: <https://learn.microsoft.com/windows/apps/package-and-deploy/code-signing-options>
- winget Authoring / Policies / Validation: <https://github.com/microsoft/winget-pkgs/blob/master/doc/Authoring.md>, <https://github.com/microsoft/winget-pkgs/blob/master/doc/Policies.md>, <https://github.com/microsoft/winget-pkgs/blob/master/doc/Validation.md>
- winget manifest schema (MSIX signature rule): <https://github.com/microsoft/winget-pkgs/blob/master/doc/manifest/schema/1.28.0/installer.md>
- MSIX filesystem/registry virtualization: <https://learn.microsoft.com/windows/msix/desktop/desktop-to-uwp-behind-the-scenes>
- Store policies (privacy 10.5.1, UGC 11.12): <https://learn.microsoft.com/windows/apps/publish/store-policies>
- Crypto export restrictions: <https://learn.microsoft.com/windows/apps/develop/security/export-restrictions-cryptography>

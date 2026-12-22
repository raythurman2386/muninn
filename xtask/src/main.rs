//! Workspace tasks for Muninn.
//!
//! Keeping fmt/clippy/test/layering/copy checks in one place means CI and contributors
//! run the same commands, and crate-boundary rules live next to the crates they describe.

#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

mod i18n_lint;

pub(crate) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("help");
    match dispatch(command, &args[1..]) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask: {error}");
            ExitCode::FAILURE
        }
    }
}

fn dispatch(command: &str, args: &[String]) -> Result<()> {
    match command {
        "fmt" => run_cargo(&["fmt", "--all"]),
        "fmt-check" => run_cargo(&["fmt", "--all", "--", "--check"]),
        "clippy" => run_cargo(&[
            "clippy",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ]),
        "test" => run_cargo(&["test", "--workspace", "--all-targets"]),
        "build" => run_cargo(&["build", "--workspace"]),
        "check" | "all" => {
            run_cargo(&["fmt", "--all", "--", "--check"])?;
            run_cargo(&[
                "clippy",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ])?;
            run_cargo(&["test", "--workspace", "--all-targets"])?;
            check_layers()?;
            i18n_lint::run()?;
            wasm_check()?;
            check_deny()?;
            secret_canary()?;
            check_scripts()?;
            println!("all checks passed");
            Ok(())
        }
        "layers" | "check-layers" => check_layers(),
        "i18n-lint" => i18n_lint::run(),
        "wasm-check" => wasm_check(),
        "secret-canary" => secret_canary(),
        "bundle" => bundle(),
        "snapshots" => snapshots(args),
        "run" => {
            let mut run = Command::new("cargo");
            run.args(["run", "-p", "muninn-app", "--"]);
            run.args(args);
            status(run)
        }
        "help" | "--help" | "-h" => {
            println!(
                "xtask: fmt | fmt-check | clippy | test | build | check | layers | i18n-lint | wasm-check | secret-canary | bundle | snapshots | run [args]"
            );
            Ok(())
        }
        other => Err(format!("unknown task {other}").into()),
    }
}

fn run_cargo(args: &[&str]) -> Result<()> {
    let mut command = Command::new("cargo");
    command.args(args);
    status(command)
}

fn status(mut command: Command) -> Result<()> {
    let status = command.status()?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("command failed with {status}").into())
    }
}

/// `xtask check` runs the same dependency policy as the `deny` CI job. Fail
/// with the install hint rather than a bare "No such file or directory".
fn check_deny() -> Result<()> {
    let mut command = Command::new("cargo");
    command
        .args([
            "deny",
            "--locked",
            "check",
            "advisories",
            "licenses",
            "sources",
            "bans",
        ])
        .current_dir(workspace_root()?);
    status(command).map_err(|error| {
        format!("{error} (install cargo-deny 0.22.0: `cargo install cargo-deny --locked`)").into()
    })
}

/// `xtask check` runs the offline POSIX-sh fixture tests. They are part of the
/// Linux CI job, but Windows has no `sh`; skip them there with a note instead
/// of failing the local full check.
fn check_scripts() -> Result<()> {
    if cfg!(windows) {
        println!("xtask: script fixtures skipped on Windows (no POSIX sh)");
        return Ok(());
    }
    let root = workspace_root()?;
    let fixtures = [
        "scripts/tests/install-sh.sh",
        "scripts/tests/apt-retry.sh",
        "scripts/tests/appimage.sh",
        "scripts/tests/glibc-check.sh",
        "scripts/tests/release-preflight.sh",
    ];
    for fixture in fixtures {
        println!("xtask: sh {fixture}");
        let mut command = Command::new("sh");
        command.arg(fixture).current_dir(&root);
        status(command)?;
    }
    Ok(())
}

pub(crate) fn workspace_root() -> Result<PathBuf> {
    Ok(Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("workspace root not found")?
        .to_path_buf())
}

fn metadata() -> Result<serde_json::Value> {
    let output = Command::new("cargo")
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .current_dir(workspace_root()?)
        .output()?;
    if !output.status.success() {
        return Err("cargo metadata failed".into());
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn check_layers() -> Result<()> {
    let metadata = metadata()?;
    let allowed = allowed_edges();
    let packages = metadata
        .get("packages")
        .and_then(serde_json::Value::as_array)
        .ok_or("metadata packages missing")?;
    let mut problems = Vec::new();
    for package in packages {
        let Some(name) = package.get("name").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let Some(allowed_for_crate) = allowed.get(name) else {
            if name.starts_with("muninn-") {
                problems.push(format!("{name} is missing from allowed_edges"));
            }
            continue;
        };
        let Some(dependencies) = package
            .get("dependencies")
            .and_then(serde_json::Value::as_array)
        else {
            continue;
        };
        for dependency in dependencies {
            let Some(dep_name) = dependency.get("name").and_then(serde_json::Value::as_str) else {
                continue;
            };
            if !dep_name.starts_with("muninn-") {
                continue;
            }
            if !allowed_for_crate.contains(dep_name) {
                problems.push(format!(
                    "{name} must not depend on {dep_name} (layering violation)"
                ));
            }
        }
    }
    if problems.is_empty() {
        println!("layering ok ({} workspace crates)", packages.len());
        Ok(())
    } else {
        for problem in &problems {
            eprintln!("{problem}");
        }
        Err(format!("{} layering violation(s)", problems.len()).into())
    }
}

fn allowed_edges() -> BTreeMap<&'static str, BTreeSet<&'static str>> {
    let mut allowed: BTreeMap<&'static str, BTreeSet<&'static str>> = BTreeMap::new();
    // The catalog is leaf data: English copy, typed helpers and date names. It
    // has no dependencies, so core, ui and app can all point at it (docs/i18n.md
    // §5.4). Sync, graph and xtask stay off it.
    allowed.insert("muninn-i18n", BTreeSet::new());
    allowed.insert("muninn-core", BTreeSet::from(["muninn-i18n"]));
    allowed.insert("muninn-graph", BTreeSet::from(["muninn-core"]));
    // Import conversion is pure: anydoc in, Markdown and images out. It never
    // reads the vault or the UI, so it is a leaf like i18n and sync.
    allowed.insert("muninn-import", BTreeSet::new());
    // Local OCR is a leaf: traits, derived-text cache and job planning. It
    // never reads the vault index or the UI, and M1 ships no engine and no
    // network. muninn-ui may depend on it later; nothing else may.
    allowed.insert("muninn-ocr", BTreeSet::new());
    // Sync is UI-free. It does not depend on the vault index: the file bytes
    // are the source of truth, and the UI coordinates editor/watcher state.
    // Slice 8a adds exactly one edge, to core's `StateHome`: sync's small host
    // state (base, journal, prepared, sha cache, staged bytes) goes through
    // that seam so a browser build can supply OPFS. Core stays leafward of
    // sync; no vault/UI dependency is introduced.
    allowed.insert("muninn-sync", BTreeSet::from(["muninn-core"]));
    // The stored-zip vault archive (#468): pure `VaultStore` work, so every
    // front end shares the codec without linking a host or the UI. It sits
    // leafward of the UI and may depend on core alone.
    allowed.insert("muninn-transfer", BTreeSet::from(["muninn-core"]));
    // The SAF vault store (stage 4b): pure `VaultStore` work over a byte-level
    // document backend, with no Android or JNI types, so it is host-tested with
    // a fake backend. Its JNI adapter is the separate crate below.
    allowed.insert("muninn-saf", BTreeSet::from(["muninn-core"]));
    // The Android-only JNI half: Kotlin's `dev.muninn.SafVault` through `jni`.
    // It depends on the store contract and nothing that could pull the UI into
    // the cdylib's audited boundary.
    allowed.insert("muninn-android-saf", BTreeSet::from(["muninn-saf"]));
    allowed.insert(
        "muninn-ui",
        BTreeSet::from([
            "muninn-core",
            "muninn-graph",
            "muninn-import",
            "muninn-ocr",
            "muninn-sync",
            "muninn-transfer",
            "muninn-i18n",
        ]),
    );
    allowed.insert(
        "muninn-app",
        BTreeSet::from([
            "muninn-core",
            "muninn-graph",
            "muninn-ui",
            "muninn-sync",
            "muninn-i18n",
        ]),
    );
    // The browser demo: the shared UI (no native features) over the sample
    // vault's bytes. Like the app it sits at the top; it adds no edge any
    // other front end could not have. Slice 8a adds `muninn-sync`: the sync
    // worker needs the PAT transport surface (the GitHub client, the HTTP
    // boundary's status mapping, the credential contract and the state-key
    // table) with its `web` feature, never the native engine. The edge is
    // wasm-only in Cargo.toml, so a native test build of this crate still
    // does not link a desktop transport.
    allowed.insert(
        "muninn-web",
        BTreeSet::from([
            "muninn-core",
            "muninn-i18n",
            "muninn-sync",
            "muninn-transfer",
            "muninn-ui",
        ]),
    );
    // The browser sync worker (slice 8a-entry): a second wasm-bindgen bundle
    // over `muninn-web`'s worker machinery (`worker` feature, page off) and
    // the engine. It is the only crate that links the engine into a worker and
    // owns the OPFS vault store; the page keeps only the spawn API and the
    // shared message contract, so `app_bg.wasm` does not grow by this edge.
    allowed.insert(
        "muninn-sync-worker",
        BTreeSet::from(["muninn-core", "muninn-sync", "muninn-web"]),
    );
    // The Android host: the same shared UI as the browser and desktop, with
    // no native desktop integrations. Rune owns the activity/JNI bridge. The
    // native Drive slice adds one edge to `muninn-sync`: the host implements
    // its `CredentialStore` over Android Keystore and supplies the public
    // sign-in/refresh seams. It never links the desktop integrations.
    allowed.insert(
        "muninn-android",
        BTreeSet::from([
            "muninn-core",
            "muninn-i18n",
            "muninn-android-saf",
            "muninn-sync",
            "muninn-transfer",
            "muninn-ui",
        ]),
    );
    allowed.insert("xtask", BTreeSet::new());
    allowed
}

/// The one target the portable crates are held to.
const WASM_TARGET: &str = "wasm32-unknown-unknown";

/// `xtask wasm-check`: keep the portable crates, the gated UI and the web
/// crate building for the browser.
///
/// `muninn-core`, `muninn-graph`, `muninn-i18n`, `muninn-transfer` and a
/// no-native `muninn-ui`
/// all compile for `wasm32-unknown-unknown`; `muninn-sync` is checked twice —
/// with its `native` feature off (the near-empty crate) and with `web` on
/// (the browser's surface: HTTP boundary, GitHub and Drive clients, credential
/// contract, state keys, and the engine over `VaultStore` + `StateHome`). It is
/// never checked with `native` on wasm. The UI's `native` feature is the
/// desktop-only boundary (filesystem, clock, threads, tray, sync transports), so
/// `--no-default-features` is the browser crate. `muninn-web` is the demo entry
/// point: all of it is wasm-only, so its `check`/`clippy` need no feature
/// juggling, and it now includes the sync worker's transport, state home,
/// sleeper and protocol. `muninn-sync-worker` is the second bundle: the page is
/// off (`--no-default-features --features worker` for its `muninn-web`
/// dependency) and the engine-to-worker entry is on. This is a compile-only
/// guard; it builds no bundle and runs nothing in a browser.
fn wasm_check() -> Result<()> {
    check_wasm_target()?;
    run_cargo(&[
        "check",
        "--locked",
        "-p",
        "muninn-core",
        "-p",
        "muninn-graph",
        "-p",
        "muninn-i18n",
        "-p",
        "muninn-transfer",
        "--target",
        WASM_TARGET,
    ])?;
    run_cargo(&[
        "clippy",
        "--locked",
        "-p",
        "muninn-core",
        "-p",
        "muninn-graph",
        "-p",
        "muninn-i18n",
        "-p",
        "muninn-transfer",
        "--target",
        WASM_TARGET,
        "--",
        "-D",
        "warnings",
    ])?;
    run_cargo(&[
        "check",
        "--locked",
        "-p",
        "muninn-sync",
        "--no-default-features",
        "--target",
        WASM_TARGET,
    ])?;
    run_cargo(&[
        "clippy",
        "--locked",
        "-p",
        "muninn-sync",
        "--no-default-features",
        "--target",
        WASM_TARGET,
        "--",
        "-D",
        "warnings",
    ])?;
    // The browser's transport surface (slices 8a and 9): the HTTP boundary and
    // its status mapping, the GitHub and Drive clients, the credential
    // contract and the state-key table. Still without the keyring or the
    // Desktop secret; the canary proves the latter.
    run_cargo(&[
        "check",
        "--locked",
        "-p",
        "muninn-sync",
        "--no-default-features",
        "--features",
        "web",
        "--target",
        WASM_TARGET,
    ])?;
    run_cargo(&[
        "clippy",
        "--locked",
        "-p",
        "muninn-sync",
        "--no-default-features",
        "--features",
        "web",
        "--target",
        WASM_TARGET,
        "--",
        "-D",
        "warnings",
    ])?;
    run_cargo(&[
        "check",
        "--locked",
        "-p",
        "muninn-ui",
        "--no-default-features",
        "--target",
        WASM_TARGET,
    ])?;
    run_cargo(&[
        "clippy",
        "--locked",
        "-p",
        "muninn-ui",
        "--no-default-features",
        "--target",
        WASM_TARGET,
        "--",
        "-D",
        "warnings",
    ])?;
    // The demo crate is the browser binary: muninn-ui with no native features,
    // the sample vault and the wasm entry. Nothing in it is native-only.
    run_cargo(&[
        "check",
        "--locked",
        "-p",
        "muninn-web",
        "--target",
        WASM_TARGET,
    ])?;
    run_cargo(&[
        "clippy",
        "--locked",
        "-p",
        "muninn-web",
        "--target",
        WASM_TARGET,
        "--",
        "-D",
        "warnings",
    ])?;
    // The sync worker's surface (slice 8a) is behind the off-by-default
    // `worker` feature so the page bundle does not carry it. Check it with the
    // feature on: this is CI's compile gate for sync XHR, sync OPFS handles,
    // the Atomics sleeper and the run-scoped credential store.
    run_cargo(&[
        "check",
        "--locked",
        "-p",
        "muninn-web",
        "--features",
        "worker",
        "--target",
        WASM_TARGET,
    ])?;
    run_cargo(&[
        "clippy",
        "--locked",
        "-p",
        "muninn-web",
        "--features",
        "worker",
        "--target",
        WASM_TARGET,
        "--",
        "-D",
        "warnings",
    ])?;
    // The worker build has the page off (`--no-default-features`): no Rune, no
    // shared UI, no page boot. This is the feature set the sync worker crate
    // compiles `muninn-web` with.
    run_cargo(&[
        "check",
        "--locked",
        "-p",
        "muninn-web",
        "--no-default-features",
        "--features",
        "worker",
        "--target",
        WASM_TARGET,
    ])?;
    run_cargo(&[
        "clippy",
        "--locked",
        "-p",
        "muninn-web",
        "--no-default-features",
        "--features",
        "worker",
        "--target",
        WASM_TARGET,
        "--",
        "-D",
        "warnings",
    ])?;
    // The worker's own wasm-bindgen bundle (slice 8a-entry): the OPFS vault
    // store, the message loop and the `run_sync_with_parts` call. Compile-only
    // like the rest of this check; the browser gate runs it.
    run_cargo(&[
        "check",
        "--locked",
        "-p",
        "muninn-sync-worker",
        "--target",
        WASM_TARGET,
    ])?;
    run_cargo(&[
        "clippy",
        "--locked",
        "-p",
        "muninn-sync-worker",
        "--target",
        WASM_TARGET,
        "--",
        "-D",
        "warnings",
    ])
}

/// Name the missing `rustup` step instead of letting cargo report a missing
/// `core` crate halfway through a dependency build.
fn check_wasm_target() -> Result<()> {
    let output = Command::new("rustc")
        .args(["--print", "target-libdir", "--target", WASM_TARGET])
        .output()?;
    let libdir = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let installed = output.status.success()
        && !libdir.is_empty()
        && std::fs::read_dir(&libdir).is_ok_and(|entries| {
            entries
                .filter_map(std::result::Result::ok)
                .any(|entry| entry.file_name().to_string_lossy().starts_with("libstd-"))
        });
    if installed {
        return Ok(());
    }
    let hint =
        format!("the {WASM_TARGET} target is not installed; run `rustup target add {WASM_TARGET}`");
    Err(hint.into())
}

/// The build-time env var and the sentinel the canary plants in it.
const SECRET_ENV: &str = "MUNINN_GOOGLE_CLIENT_SECRET";
const CANARY: &str = "wasm-canary";

/// `xtask secret-canary`: prove the Google Desktop secret cannot reach a wasm
/// artifact, and that native builds still bake it in.
///
/// The wasm half builds the browser crates with `MUNINN_GOOGLE_CLIENT_SECRET`
/// set to a sentinel, then scans every file cargo produced under the wasm
/// target directory. A hit names the offending file and fails. The native half
/// builds with the same sentinel and asserts it survives into the crate's
/// `rlib`, so a change that drops the secret from native builds fails here too
/// rather than only at runtime.
fn secret_canary() -> Result<()> {
    check_wasm_target()?;
    let target_dir = target_dir()?;

    run_cargo_env(
        &[
            "build",
            "--locked",
            "--target",
            WASM_TARGET,
            "-p",
            "muninn-core",
            "-p",
            "muninn-graph",
            "-p",
            "muninn-sync",
            "--no-default-features",
        ],
        SECRET_ENV,
        CANARY,
    )?;

    build_shipped_wasm_canaries()?;

    let wasm_dir = target_dir.join(WASM_TARGET);
    let scanned = scan_for_bytes(&wasm_dir, CANARY.as_bytes())?;
    if !scanned.hits.is_empty() {
        for hit in &scanned.hits {
            eprintln!("secret-canary: `{CANARY}` found in {}", hit.display());
        }
        return Err(format!(
            "{} of {} wasm artifact file(s) contain the sentinel",
            scanned.hits.len(),
            scanned.files
        )
        .into());
    }
    println!(
        "secret-canary: wasm ok ({} file(s) under {} contain no `{CANARY}`)",
        scanned.files,
        wasm_dir.display()
    );

    run_cargo_env(
        &["build", "--locked", "-p", "muninn-sync"],
        SECRET_ENV,
        CANARY,
    )?;

    let deps = target_dir.join("debug").join("deps");
    let mut rlibs = Vec::new();
    for entry in std::fs::read_dir(&deps)? {
        let path = entry?.path();
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.starts_with("libmuninn_sync") && name.ends_with(".rlib") {
            rlibs.push(path);
        }
    }
    if rlibs.is_empty() {
        return Err(format!(
            "no libmuninn_sync*.rlib under {}; the native build produced no artifact to check",
            deps.display()
        )
        .into());
    }
    let mut bundled = 0;
    for rlib in &rlibs {
        if contains_bytes(rlib, CANARY.as_bytes())? {
            bundled += 1;
        }
    }
    if bundled == 0 {
        return Err(format!(
            "none of the {} libmuninn_sync*.rlib file(s) under {} contain `{CANARY}`; the native build no longer bundles the secret",
            rlibs.len(),
            deps.display()
        )
        .into());
    }
    println!(
        "secret-canary: native ok ({bundled} of {} libmuninn_sync*.rlib file(s) contain `{CANARY}`)",
        rlibs.len()
    );
    Ok(())
}

/// Build the two bundles the project actually ships under the canary secret.
///
/// The original no-default build is nearly empty. The page is `muninn-web`
/// (its `page` feature pulls the `web` sync surface) and the second bundle is
/// `muninn-sync-worker`; a future path that references the Desktop secret
/// from shipped web code must fail the same scan.
fn build_shipped_wasm_canaries() -> Result<()> {
    run_cargo_env(
        &[
            "build",
            "--locked",
            "--target",
            WASM_TARGET,
            "-p",
            "muninn-web",
        ],
        SECRET_ENV,
        CANARY,
    )?;
    run_cargo_env(
        &[
            "build",
            "--locked",
            "--target",
            WASM_TARGET,
            "-p",
            "muninn-sync-worker",
        ],
        SECRET_ENV,
        CANARY,
    )?;
    Ok(())
}

/// Cargo's real target directory, so `CARGO_TARGET_DIR` and config overrides
/// point the canary at the artifacts that were just written.
fn target_dir() -> Result<PathBuf> {
    let metadata = metadata()?;
    let dir = metadata
        .get("target_directory")
        .and_then(serde_json::Value::as_str)
        .ok_or("metadata target_directory missing")?;
    Ok(PathBuf::from(dir))
}

fn run_cargo_env(args: &[&str], key: &str, value: &str) -> Result<()> {
    let mut command = Command::new("cargo");
    command
        .args(args)
        .current_dir(workspace_root()?)
        .env(key, value);
    status(command)
}

/// Every regular file under `root`, and which of them contain `needle`.
struct Scan {
    files: usize,
    hits: Vec<PathBuf>,
}

fn scan_for_bytes(root: &Path, needle: &[u8]) -> Result<Scan> {
    let mut scan = Scan {
        files: 0,
        hits: Vec::new(),
    };
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            let file_type = entry.file_type()?;
            if file_type.is_dir() {
                pending.push(path);
            } else if file_type.is_file() {
                scan.files += 1;
                if contains_bytes(&path, needle)? {
                    scan.hits.push(path);
                }
            }
        }
    }
    Ok(scan)
}

/// Whether a file contains `needle`, read in chunks so a large `.rlib` never
/// has to fit in memory at once.
fn contains_bytes(path: &Path, needle: &[u8]) -> Result<bool> {
    use std::io::Read;

    let mut file = std::fs::File::open(path)?;
    let mut chunk = vec![0u8; 64 * 1024];
    let mut carry = Vec::new();
    loop {
        let read = file.read(&mut chunk)?;
        if read == 0 {
            return Ok(false);
        }
        let mut window = Vec::with_capacity(carry.len() + read);
        window.extend_from_slice(&carry);
        window.extend_from_slice(&chunk[..read]);
        if window.windows(needle.len()).any(|slice| slice == needle) {
            return Ok(true);
        }
        let keep = needle.len().saturating_sub(1).min(window.len());
        carry = window[window.len() - keep..].to_vec();
    }
}

fn bundle() -> Result<()> {
    run_cargo(&["build", "--release", "-p", "muninn-app"])?;
    let root = workspace_root()?;
    let binary = root.join("target").join("release").join(binary_name());
    if binary.exists() {
        println!("bundled binary: {}", binary.display());
        Ok(())
    } else {
        Err(format!("expected binary at {}", binary.display()).into())
    }
}

fn binary_name() -> &'static str {
    if cfg!(windows) {
        "muninn.exe"
    } else {
        "muninn"
    }
}

/// Render the sample vault to `target/snapshots` for visual review.
fn snapshots(args: &[String]) -> Result<()> {
    run_cargo(&["build", "-p", "muninn-app"])?;
    let root = workspace_root()?;
    let binary = root.join("target").join("debug").join(binary_name());
    let out = root.join("target").join("snapshots");
    std::fs::create_dir_all(&out)?;
    let vault = root.join("vault");
    let scenes = if args.is_empty() {
        vec!["notes", "preview", "graph", "local", "light", "empty"]
    } else {
        args.iter().map(String::as_str).collect()
    };
    for scene in scenes {
        let image = out.join(format!("{scene}.png"));
        let mut command = Command::new(&binary);
        command
            .arg("--vault")
            .arg(&vault)
            .arg("--snap")
            .arg(&image)
            .arg("--scene")
            .arg(scene);
        status(command)?;
        println!("wrote {}", image.display());
    }
    Ok(())
}

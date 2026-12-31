//! Muninn: a local-first Markdown vault with a wikilink graph, built on Rune.
//!
//! The binary is deliberately small. Vault logic lives in `muninn-core`, layout math in
//! `muninn-graph`, and state plus views in `muninn-ui`.
//!
//! ```sh
//! cargo run -p muninn-app -- --vault vault
//! cargo run -p muninn-app -- --vault ~/notes
//! ```
//!
//! Without `--vault` or `$MUNINN_VAULT`, Muninn reopens the last vault recorded
//! in `$XDG_CONFIG_HOME/muninn/settings.json`, then falls back to `~/Muninn`.
//! A missing last vault folder is created empty on first run.
//!
//! `--check`, `--list-links`, `--search`, `--new-note` and `--export-zip` are
//! headless vault commands; they return before any Rune window or GPU context
//! exists. `--trace-autosave` adds every
//! autosave tick to `$XDG_STATE_HOME/muninn/session.log` (bare `--trace` is
//! Rune's own tooling flag and takes a file). `--theme omarchy|system|dark|light`
//! overrides the persisted theme for this session only (Omarchy is the
//! default: follow the shared Omarchy palette, else the system appearance).
//!
//! Only one windowed Muninn runs per user session ([`instance`], #42): a later
//! launch hands its activation token and `--vault` to the running app, which
//! shows its window (switching vaults when one was named), and exits 0.
//! `--new-instance` starts a separate app anyway.

// Release Windows builds are GUI-subsystem so an Explorer double-click shows
// only the app window. Debug builds keep the console for diagnostics; other
// platforms are unaffected.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use muninn_core::{Frontmatter, Vault, block_offset, heading_offset, parse_links};
use muninn_ui::fonts::{FAMILIES, FONTS};
use muninn_ui::{
    Mode, NativeAutostart, SHOW_SHORTCUT, Scope, Settings, SettingsTab, ShortcutPort, State,
    ThemeMode, TrayAction, TrayFactory, TrayPort, on_key, poll as poll_ui, tray_action, tray_spec,
    view,
};
use rune::AppSpec;
use serde_json::{Value, json};

mod fx;
mod instance;
#[cfg(all(windows, not(debug_assertions)))]
mod win_console;
#[cfg(windows)]
mod win_pkg;

/// Packaged MSIX builds use the manifest startup task; the zip uses the
/// registry Run key. The same binary can be run either way.
#[cfg(windows)]
fn is_packaged() -> bool {
    win_pkg::is_packaged()
}

#[cfg(not(windows))]
fn is_packaged() -> bool {
    false
}

/// `--trace-autosave` is parsed before Rune starts, but `init` is a plain
/// function pointer; this carries the flag between them.
static TRACE: AtomicBool = AtomicBool::new(false);

/// `--theme` is carried the same way: an unsaved session override that does
/// not touch the persisted theme preference.
static THEME: std::sync::Mutex<Option<ThemeMode>> = std::sync::Mutex::new(None);

fn run_app() {
    // In a GUI-subsystem release build, headless flags would print into the
    // void. Reattach to the parent console first so `--version`, `--help`,
    // `--check` and `--list-links` still write to the caller's terminal.
    #[cfg(all(windows, not(debug_assertions)))]
    win_console::attach_parent_console();

    // `--version` / `-V` print the version and exit, before Rune or a window
    // is touched (GK MF-C, #43).
    if std::env::args_os()
        .skip(1)
        .any(|arg| arg == std::ffi::OsStr::new("--version") || arg == std::ffi::OsStr::new("-V"))
    {
        println!("muninn {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    // Rune consumes `--help` for its own headless-tooling usage before
    // `extra_args`, so answer the app's help from the raw process arguments.
    if std::env::args_os()
        .skip(1)
        .any(|arg| arg == std::ffi::OsStr::new("--help") || arg == std::ffi::OsStr::new("-h"))
    {
        print_help(&mut std::io::stdout());
        return;
    }
    // Proof / test hook: print the LD_LIBRARY_PATH a spawned child would see
    // after AppRun's host-path restore, then exit. Debug builds only — this
    // must not ship in a release AppImage (N6).
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("MUNINN_DUMP_CHILD_ENV") {
        let report = muninn_core::child_library_path_report();
        if path == *std::ffi::OsStr::new("-") {
            print!("{report}");
        } else if let Err(error) = std::fs::write(&path, report) {
            eprintln!("muninn: could not write MUNINN_DUMP_CHILD_ENV: {error}");
            std::process::exit(2);
        }
        return;
    }
    // Rune claims `--theme` for its own headless appearance flag, so it is not
    // in `extra_args()`. Muninn's session override needs the raw arguments;
    // the app's other flags are there too, so one parse sees all of them.
    let args = raw_args();
    if let Some(session_theme) = run_cli(&args) {
        *THEME.lock().expect("theme lock") = session_theme;
    }
    TRACE.store(has_flag(&args, "--trace-autosave"), Ordering::Relaxed);
    let headless = rune::is_headless();
    if !headless {
        recover_previous_update();
        // Desktop backup/export hooks back Settings › Vaults and the palette's
        // Export/Import rows. Headless runs never register them, so their
        // palettes and snapshots stay host-neutral.
        muninn_ui::desktop_transfer::install();
    }
    // #42: one windowed Muninn per session. Taken before Rune or a GPU
    // context starts, so a second launch exits at once; held until exit.
    let instance = if headless || has_flag(&args, "--new-instance") {
        None
    } else {
        claim_instance(&args)
    };
    // Match the shipped `muninn.desktop` (`StartupWMClass` + hicolor icon) so
    // the OS can associate this window with the logo.
    rune::set_app_id("muninn");
    // Windows draws a window's title-bar and taskbar icon from WM_SETICON, not
    // from the exe's resource: without this the title bar shows the generic
    // app icon even though `build.rs` embedded the logo (#332). The group icon
    // `winresource` writes has resource id 1; Rune loads the 32 px image for
    // the title bar and 128 px for the taskbar. Must run before `run`.
    #[cfg(windows)]
    rune::set_app_icon_resource(1);
    let spec = AppSpec::<State> {
        fonts: FONTS,
        families: FAMILIES,
        min_size: Some((840.0, 560.0)),
        scenes: scenes(),
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::new("Muninn", (1180.0, 780.0), init, view)
    };
    let app = rune::App::new(spec).on_close(|s, tx| {
        // Best-effort: flush the open note on the normal close path. Autosave is
        // the crash net for SIGTERM/SIGKILL, which never run this hook; Rune's
        // `AppHandle::quit` / `Tx::quit` also bypass it.
        //
        // With a conflict pending (SAF-02), `save_now` refuses to overwrite the
        // changed file and returns `false`. That is intentional: closing must not
        // force-overwrite work the user has not resolved.
        //
        // LIF-01: settings are also written on each toggle/open, but the close
        // hook captures the final note/mode if the window is closed right after
        // a change that did not reach a mutator.
        //
        // #38 review B2: a board that can neither be saved nor copied to
        // recovery refuses the quit; the window comes back with the reason.
        if !s.flush_before_quit() {
            reopen_window();
            return;
        }
        // The app keeps running after a close (below) only so Close to tray
        // can hide the window. Without a live tray icon, closing quits as it
        // always has.
        if !s.closes_to_tray() {
            tx.quit();
        }
    });
    // Close to tray: `keep_running` makes a close hide the window and run
    // `on_close`, whose `tx.quit()` above ends the app unless the tray takes
    // over. Headless runs keep Rune's default close.
    let app = if headless { app } else { app.keep_running() };
    // Graph presets and the delete burn are painted into `El::effect` slots by
    // this compositor; with no slots (Classic, Off) it draws the plain frame.
    let app = app.compositor(fx::GraphFx::default());
    // The optional tray icon, login item and global shortcut (Settings ›
    // Appearance). The state gets a way to make each; it acts only while
    // its setting is on. Headless runs (`--snap`, `--tree`, scripts) get none.
    let handle = app.handle();
    let exit_handle = handle.clone();
    WINDOW.with(|w| *w.borrow_mut() = Some(handle.clone()));
    if let Some(primary) = &instance {
        let shown = handle.clone();
        if let Err(error) = primary.serve(move |request| show_request(&shown, request)) {
            eprintln!("muninn: {error}");
        }
    }
    app.init(move || {
        let mut state = init();
        if !headless {
            state.install_tray(tray_factory(handle.clone()));
            let autostart = if is_packaged() {
                NativeAutostart::packaged()
            } else {
                NativeAutostart::new()
            };
            state.install_autostart(Box::new(autostart));
            state.install_shortcut(Box::new(RuneShortcut::new(handle)));
            // #234: one notify-only release check on a worker thread. Headless
            // runs (`--snap`, `--check`, scripts) never reach this block.
            state.start_update_check();
        }
        state
    })
    .run();
    // `keep_running` keeps a wrong-GPU or failed-window launch alive without a
    // window. The poll loop reports and quits when that happens; this also
    // covers a run that returns after recording an error.
    if let Some(error) = exit_handle.window_error() {
        eprintln!("muninn: the window could not be shown: {error}");
        drop(instance);
        std::process::exit(1);
    }
    drop(instance);
}

/// Restore the previous binary when the last update never reached a visible
/// window, then relaunch the restored build.
fn recover_previous_update() {
    let state_root = muninn_ui::app_state_home().join("muninn");
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    match muninn_ui::self_update::recover_pending(&state_root, env!("CARGO_PKG_VERSION"), &exe) {
        Ok(muninn_ui::self_update::LaunchOutcome::Ok) => {}
        Ok(muninn_ui::self_update::LaunchOutcome::RolledBack { version }) => {
            eprintln!("muninn: {version} did not reach its window; restored the previous binary");
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt as _;
                let error = std::process::Command::new(&exe)
                    .args(std::env::args_os().skip(1))
                    .exec();
                eprintln!("muninn: could not restart the previous binary: {error}");
            }
            std::process::exit(1);
        }
        Err(error) => eprintln!("muninn: could not check the previous update: {error}"),
    }
}

fn main() {
    // Rune's headless `--tree` export builds the whole view tree in one
    // synchronous pass. Windows gives a process main thread only 1 MB of
    // stack, which overflows with the phone shell's deeper tree; a spawned
    // thread can have its own 16 MB stack. Only headless exports pay for it.
    #[cfg(windows)]
    if std::env::args_os().any(|arg| arg == "--tree" || arg == "--snap") {
        std::thread::Builder::new()
            .name("muninn-main".to_owned())
            .stack_size(16 * 1024 * 1024)
            .spawn(run_app)
            .expect("spawn headless app thread")
            .join()
            .expect("headless app thread");
        return;
    }
    run_app();
}

/// Run every headless command (exiting with its status) and return the
/// session theme for a normal windowed launch.
fn run_cli(args: &[String]) -> Option<Option<ThemeMode>> {
    match cli(args) {
        Cli::Check(path) => {
            let mut out = std::io::stdout().lock();
            std::process::exit(check_vault(&path, &mut out));
        }
        Cli::CheckJson(path) => {
            let mut out = std::io::stdout().lock();
            std::process::exit(check_vault_json(&path, &mut out));
        }
        Cli::ListLinks(path) => {
            let mut out = std::io::stdout().lock();
            std::process::exit(list_links(&path, &mut out));
        }
        Cli::ListLinksJson(path) => {
            let mut out = std::io::stdout().lock();
            std::process::exit(list_links_json(&path, &mut out));
        }
        Cli::Search { vault, query, json } => {
            let mut out = std::io::stdout().lock();
            let code = if json {
                search_vault_json(&vault, &query, &mut out)
            } else {
                search_vault(&vault, &query, &mut out)
            };
            std::process::exit(code);
        }
        Cli::NewNote {
            vault,
            rel,
            content,
            json,
        } => {
            let mut out = std::io::stdout().lock();
            std::process::exit(new_note(&vault, &rel, &content, json, &mut out));
        }
        Cli::ExportZip { vault, out } => {
            let mut stdout = std::io::stdout().lock();
            std::process::exit(export_zip(&vault, &out, &mut stdout));
        }
        Cli::Error(message) => {
            eprintln!("muninn: {message}\n");
            print_help(&mut std::io::stderr());
            std::process::exit(2);
        }
        Cli::Run(session_theme) => Some(session_theme),
    }
}

/// Become the running app, or hand this launch to the one already running
/// and exit 0. When the running app does not answer, say so and exit 1
/// rather than start a second one. When the lock folder cannot be set up at
/// all, warn and run without the check.
fn claim_instance(args: &[String]) -> Option<instance::Primary> {
    let paths = instance::Paths::from_env()?;
    let request = instance::Request::from_env(vault_arg(args));
    match instance::claim(&paths, &request, instance::ANSWER_WAIT) {
        Ok(instance::Claim::Primary(primary)) => Some(primary),
        Ok(instance::Claim::Forwarded) => std::process::exit(0),
        Err(error @ instance::Error::NoAnswer { .. }) => {
            eprintln!("muninn: {error}");
            std::process::exit(1);
        }
        Err(error) => {
            eprintln!("muninn: {error}; starting anyway");
            None
        }
    }
}

/// A later launch's request: open its vault when it named another one, then
/// show and focus the window (with the launcher's token where there is one).
fn show_request(handle: &rune::AppHandle<State>, request: instance::Request) {
    if let Some(vault) = request.vault {
        handle.update(move |s, _| {
            if !same_folder(&s.vault.root, &vault) {
                s.switch_vault(vault);
            }
        });
    }
    match request.token {
        Some(token) => handle.activate(token),
        None => handle.open(),
    }
}

fn same_folder(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// The global show-Muninn shortcut on Rune's `register_shortcut`. Binding
/// runs on a worker thread because a Wayland portal may ask for consent; the
/// result comes back on the UI thread through the app handle.
struct RuneShortcut {
    handle: rune::AppHandle<State>,
    id: Arc<Mutex<Option<rune::ShortcutId>>>,
}

impl RuneShortcut {
    fn new(handle: rune::AppHandle<State>) -> Self {
        Self {
            handle,
            id: Arc::new(Mutex::new(None)),
        }
    }
}

impl ShortcutPort for RuneShortcut {
    fn bind(&self) {
        let handle = self.handle.clone();
        let slot = Arc::clone(&self.id);
        // Rune refuses a registration before its host runs (`NotRunning`),
        // and `install_shortcut` runs inside `init`. A queued update runs
        // once the host is up; the worker then registers off the UI thread.
        self.handle.update(move |_, _| {
            std::thread::spawn(move || register_show_shortcut(&handle, &slot));
        });
    }

    fn unbind(&self) {
        let Some(id) = self.id.lock().expect("shortcut slot").take() else {
            return;
        };
        let handle = self.handle.clone();
        std::thread::spawn(move || {
            let _ = handle.unregister_shortcut(id);
        });
    }
}

/// Register [`SHOW_SHORTCUT`] (a worker thread: a Wayland portal may wait
/// on consent) and hand the outcome to the UI thread.
fn register_show_shortcut(handle: &rune::AppHandle<State>, slot: &Mutex<Option<rune::ShortcutId>>) {
    let shown = handle.clone();
    let result = SHOW_SHORTCUT
        .parse::<rune::Shortcut>()
        .and_then(|shortcut| {
            handle.register_shortcut(shortcut, move |_, tx| match tx.activation_token() {
                Some(token) => shown.activate(token),
                None => shown.open(),
            })
        })
        .map(|id| {
            *slot.lock().expect("shortcut slot") = Some(id);
        })
        .map_err(|error| error.to_string());
    handle.update(move |s, _| s.shortcut_result(result));
}

/// Builds Muninn's tray on [`rune::Tray`]. The tray calls back on its own
/// thread, so every pick is handed to the UI thread through the app handle.
fn tray_factory(handle: rune::AppHandle<State>) -> TrayFactory {
    Box::new(move |menu| {
        let handle = handle.clone();
        rune::Tray::new(tray_spec(menu), move |event| {
            if let Some(action) = tray_action(&event) {
                run_tray_action(&handle, action);
            }
        })
        .map(|tray| Box::new(tray) as Box<dyn TrayPort>)
        .map_err(|error| error.to_string())
    })
}

thread_local! {
    /// The app handle, so the `fn` close hook can bring the window back when
    /// a quit is refused.
    static WINDOW: std::cell::RefCell<Option<rune::AppHandle<State>>> =
        const { std::cell::RefCell::new(None) };
}

/// Show the window again after a refused close.
fn reopen_window() {
    WINDOW.with(|w| {
        if let Some(handle) = w.borrow().as_ref() {
            handle.open();
        }
    });
}

/// One tray pick, on the existing paths: Rune's `open`/`activate` show and
/// focus the window, New note is Cmd/Ctrl+N's field, Sync now is the Sync
/// tab's Sync Now (without showing the window), and Quit runs the close
/// flush first because `Tx::quit` skips `on_close`.
fn run_tray_action(handle: &rune::AppHandle<State>, action: TrayAction) {
    match action {
        TrayAction::Show(Some(token)) => handle.activate(token),
        TrayAction::Show(None) => handle.open(),
        TrayAction::NewNote => {
            handle.update(|s, _| s.tray_new_note());
            handle.open();
        }
        TrayAction::SyncNow => handle.update(|s, _| s.tray_sync_now()),
        TrayAction::Quit => {
            let reopen = handle.clone();
            handle.update(move |s, tx| {
                if s.flush_before_quit() {
                    tx.quit();
                } else {
                    // A board that cannot be saved or recovered: show why.
                    reopen.open();
                }
            });
        }
    }
}

/// Give the window's math client the runtime waker: a render that finishes on
/// the background worker wakes this window, and `poll` rebuilds the rows that
/// waited on it.
fn setup(s: &mut State, wake: rune::Waker) {
    s.math.set_waker(wake.clone());
    s.set_image_waker(wake);
}

/// Copy the vendored winit X11 fallback flag onto `State`, then run the UI
/// poll. Native Wayland never loads `libxkbcommon-x11`, so the notice must
/// not be inferred from process maps.
fn poll(s: &mut State, t: f64, tx: &mut rune::Tx) -> bool {
    #[cfg(target_os = "linux")]
    if winit::xkb_x11_keyboard_unavailable() {
        s.xkb_x11_keyboard_unavailable = true;
    }
    // A window host that could not create or keep the window records why. In
    // a `keep_running` app that is otherwise a silent invisible process, so
    // report it once and quit. A window that is visible is not a startup
    // failure (for example a later GPU loss) and keeps running.
    static REPORTED: AtomicBool = AtomicBool::new(false);
    static CONFIRMED: AtomicBool = AtomicBool::new(false);
    if let Some(handle) = WINDOW.with(|w| w.borrow().clone()) {
        let visible = handle.is_visible();
        if let Some(error) = windowless_failure(handle.window_error().as_deref(), visible) {
            if !REPORTED.swap(true, Ordering::Relaxed) {
                eprintln!("muninn: the window could not be shown: {error}");
            }
            tx.quit();
            return false;
        }
        if visible && !CONFIRMED.swap(true, Ordering::Relaxed) {
            s.confirm_self_update_launch();
        }
    }
    // Proof / test hooks. Debug builds only — must not ship in a release AppImage.
    #[cfg(debug_assertions)]
    maybe_inject_and_dump(s);
    let changed = poll_ui(s, t, tx);
    // Ask for the next poll *before* draining, as the Android host does: a
    // worker that finishes between the drain and this check still gets a wake
    // and its status line is painted.
    if muninn_ui::desktop_transfer::busy() {
        tx.wake_after(muninn_ui::desktop_transfer::POLL);
    }
    let drained = muninn_ui::desktop_transfer::drain(s);
    changed || drained
}

/// A window error with no visible window is a startup failure; a visible
/// window keeps running through a later GPU loss.
fn windowless_failure(error: Option<&str>, visible: bool) -> Option<String> {
    if visible {
        None
    } else {
        error.map(str::to_owned)
    }
}

/// Insert `MUNINN_INJECT_TEXT` into the editor once the vault is loaded, and
/// write `MUNINN_DUMP_UI` with the current notice and editor text. Used by the
/// isolated Wayland proof so we can show typing landed without depending on
/// a compositor virtual-keyboard protocol.
#[cfg(debug_assertions)]
fn maybe_inject_and_dump(s: &mut State) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static INJECTED: AtomicBool = AtomicBool::new(false);
    if !s.loading()
        && !INJECTED.swap(true, Ordering::Relaxed)
        && let Ok(text) = std::env::var("MUNINN_INJECT_TEXT")
        && !text.is_empty()
    {
        s.focus_editor();
        s.editor.insert(&text);
    }
    if let Ok(path) = std::env::var("MUNINN_DUMP_UI")
        && !path.is_empty()
        && !s.loading()
    {
        let notice = s.notice.as_deref().unwrap_or("<none>");
        let body = format!(
            "notice={notice}\nfallback_flag={}\nnotice_shown={}\neditor={}\n",
            s.xkb_x11_keyboard_unavailable,
            s.xkb_fallback_notice_shown,
            s.editor.text.replace('\n', "\\n"),
        );
        let _ = std::fs::write(path, body);
    }
}

fn init() -> State {
    let settings = Settings::load();
    let mut state = State::new(vault_path(rune::extra_args(), &settings));
    // Linux only: restore the host library path for http(s)/mailto opens so
    // an AppImage's bundled xkb libraries are not inherited by the browser.
    // macOS and Windows keep Rune's NSWorkspace / ShellExecuteW path.
    // Headless UI tests leave the flag off and keep using Tx::open_url.
    #[cfg(target_os = "linux")]
    {
        state.open_external_urls_via_host = true;
    }
    // Apply the saved language before the tray icon (installed by the caller
    // right after this) and the first frame. `State::new` already applied it;
    // repeating it here makes the startup order explicit and keeps a non-app
    // host on the same path.
    state.apply_saved_language();
    state.set_trace(TRACE.load(Ordering::Relaxed));
    if let Some(theme) = THEME.lock().expect("theme lock").take() {
        state.theme = theme;
    }
    state
}

/// The headless CLI surface, parsed from Rune's extra arguments before any
/// window or GPU context exists.
enum Cli {
    Run(Option<ThemeMode>),
    Check(PathBuf),
    CheckJson(PathBuf),
    ListLinks(PathBuf),
    ListLinksJson(PathBuf),
    Search {
        vault: PathBuf,
        query: String,
        json: bool,
    },
    NewNote {
        vault: PathBuf,
        rel: String,
        content: NoteContent,
        json: bool,
    },
    ExportZip {
        vault: PathBuf,
        out: PathBuf,
    },
    Error(String),
}

/// Where `--new-note` gets its body from.
enum NoteContent {
    /// The app's default new-note body: a `# Title` heading.
    Default,
    /// Exact text from `--content`.
    Text(String),
    /// UTF-8 bytes read from `--body-file`.
    File(PathBuf),
}

fn cli(args: &[String]) -> Cli {
    match parse_cli(args) {
        Ok(command) => command,
        Err(message) => Cli::Error(message),
    }
}

fn parse_theme_value(raw: &str) -> Result<ThemeMode, String> {
    match raw {
        "omarchy" => Ok(ThemeMode::Omarchy),
        "system" => Ok(ThemeMode::Follow),
        "dark" => Ok(ThemeMode::Dark),
        "light" => Ok(ThemeMode::Light),
        other => Err(format!(
            "--theme needs one of omarchy|system|dark|light, got {other:?}"
        )),
    }
}

#[derive(Clone, Copy)]
enum PendingCommand {
    Check,
    ListLinks,
    Search,
    NewNote,
    ExportZip,
}

fn parse_cli(args: &[String]) -> Result<Cli, String> {
    let mut theme = None;
    let mut json = false;
    let mut command: Option<(PendingCommand, Vec<String>)> = None;
    let mut content_flag: Option<String> = None;
    let mut body_file: Option<String> = None;
    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--json" {
            json = true;
            i += 1;
            continue;
        }
        if let Some(value) = arg.strip_prefix("--theme=") {
            theme = Some(parse_theme_value(value)?);
            i += 1;
            continue;
        }
        if arg == "--theme" {
            let value = args
                .get(i + 1)
                .ok_or_else(|| "--theme needs one of omarchy|system|dark|light".to_owned())?;
            theme = Some(parse_theme_value(value)?);
            i += 2;
            continue;
        }
        if arg == "--vault" {
            i = (i + 2).min(args.len());
            continue;
        }
        if arg.starts_with("--vault=") {
            i += 1;
            continue;
        }
        if let Some(value) = arg.strip_prefix("--content=") {
            content_flag = Some(value.to_owned());
            i += 1;
            continue;
        }
        if arg == "--content" {
            let value = args
                .get(i + 1)
                .cloned()
                .ok_or_else(|| "--content needs a value".to_owned())?;
            content_flag = Some(value);
            i += 2;
            continue;
        }
        if let Some(value) = arg.strip_prefix("--body-file=") {
            body_file = Some(value.to_owned());
            i += 1;
            continue;
        }
        if arg == "--body-file" {
            let value = args
                .get(i + 1)
                .cloned()
                .ok_or_else(|| "--body-file needs a value".to_owned())?;
            body_file = Some(value);
            i += 2;
            continue;
        }
        let spec = if arg == "--check" || arg.starts_with("--check=") {
            Some((PendingCommand::Check, "--check", 1usize, "<vault>"))
        } else if arg == "--list-links" || arg.starts_with("--list-links=") {
            Some((PendingCommand::ListLinks, "--list-links", 1, "<vault>"))
        } else if arg == "--search" || arg.starts_with("--search=") {
            Some((PendingCommand::Search, "--search", 2, "<vault> <query>"))
        } else if arg == "--new-note" || arg.starts_with("--new-note=") {
            Some((PendingCommand::NewNote, "--new-note", 2, "<vault> <rel>"))
        } else if arg == "--export-zip" || arg.starts_with("--export-zip=") {
            Some((
                PendingCommand::ExportZip,
                "--export-zip",
                2,
                "<vault> <out>",
            ))
        } else {
            None
        };
        if let Some((kind, flag, count, usage)) = spec {
            if command.is_some() {
                return Err("only one headless vault command may be used".to_owned());
            }
            let path_slots: &[bool] = match kind {
                PendingCommand::Check | PendingCommand::ListLinks => &[true],
                PendingCommand::Search => &[true, false],
                PendingCommand::NewNote | PendingCommand::ExportZip => &[true, true],
            };
            let (values, next) =
                command_values(args, i, flag, count, usage, &mut json, path_slots)?;
            command = Some((kind, values));
            i = next;
            continue;
        }
        i += 1;
    }
    match command {
        Some((PendingCommand::Check, values)) => Ok(if json {
            Cli::CheckJson(PathBuf::from(&values[0]))
        } else {
            Cli::Check(PathBuf::from(&values[0]))
        }),
        Some((PendingCommand::ListLinks, values)) => Ok(if json {
            Cli::ListLinksJson(PathBuf::from(&values[0]))
        } else {
            Cli::ListLinks(PathBuf::from(&values[0]))
        }),
        Some((PendingCommand::Search, values)) => Ok(Cli::Search {
            vault: PathBuf::from(&values[0]),
            query: values[1].clone(),
            json,
        }),
        Some((PendingCommand::NewNote, values)) => {
            let content = match (content_flag, body_file) {
                (Some(_), Some(_)) => {
                    return Err("--content and --body-file are mutually exclusive".to_owned());
                }
                (Some(text), None) => NoteContent::Text(text),
                (None, Some(path)) => NoteContent::File(PathBuf::from(path)),
                (None, None) => NoteContent::Default,
            };
            Ok(Cli::NewNote {
                vault: PathBuf::from(&values[0]),
                rel: values[1].clone(),
                content,
                json,
            })
        }
        Some((PendingCommand::ExportZip, values)) => {
            if json {
                return Err("--json is not supported by --export-zip".to_owned());
            }
            Ok(Cli::ExportZip {
                vault: PathBuf::from(&values[0]),
                out: PathBuf::from(&values[1]),
            })
        }
        None => {
            if json {
                return Err(
                    "--json needs --check or --list-links (or --search / --new-note)".to_owned(),
                );
            }
            Ok(Cli::Run(theme))
        }
    }
}

/// Take a command's positional values by ownership, skipping standalone
/// `--json` flags between the command and its values but never reinterpreting
/// a consumed value as another command or option.
fn command_values(
    args: &[String],
    start: usize,
    flag: &str,
    count: usize,
    usage: &str,
    json: &mut bool,
    path_slots: &[bool],
) -> Result<(Vec<String>, usize), String> {
    let mut values = Vec::with_capacity(count);
    let mut j = start;
    let joined = format!("{flag}=");
    if let Some(value) = args[start].strip_prefix(&joined) {
        if value.is_empty()
            || (path_slots.first().copied().unwrap_or(false) && known_option_name(value))
        {
            return Err(format!("{flag} needs {usage}"));
        }
        values.push(value.to_owned());
        j += 1;
    } else {
        j += 1;
    }
    while values.len() < count {
        match args.get(j) {
            Some(arg) if arg == "--json" => {
                *json = true;
                j += 1;
            }
            Some(arg) => {
                if path_slots.get(values.len()).copied().unwrap_or(false) && known_option_name(arg)
                {
                    return Err(format!("{flag} needs {usage}"));
                }
                values.push(arg.clone());
                j += 1;
            }
            None => break,
        }
    }
    if values.len() == count {
        Ok((values, j))
    } else {
        Err(format!("{flag} needs {usage}"))
    }
}

/// Recognized command-line options cannot stand in for a required path.
/// Values such as `--content` or negated search queries are validated by their
/// own option positions, not rejected globally.
fn known_option_name(arg: &str) -> bool {
    let name = arg.split_once('=').map_or(arg, |(name, _)| name);
    matches!(
        name,
        "--json"
            | "--theme"
            | "--vault"
            | "--trace-autosave"
            | "--new-instance"
            | "--check"
            | "--list-links"
            | "--search"
            | "--new-note"
            | "--export-zip"
            | "--content"
            | "--body-file"
            | "--help"
            | "-h"
            | "--version"
            | "-V"
            | "--trace"
            | "--tree"
            | "--scene"
            | "--size"
            | "--at"
            | "--snap"
            | "--script"
    )
}

/// Every process argument, including the flags Rune parses for itself.
fn raw_args() -> Vec<String> {
    std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|arg| arg == flag)
}

fn print_help(out: &mut impl std::io::Write) {
    let _ = writeln!(
        out,
        "Muninn {} — a local-first Markdown vault\n\
         \n\
         Usage:\n  \
         muninn [--vault PATH] [--trace-autosave] [--theme omarchy|system|dark|light] [--new-instance]\n  \
         muninn --check <vault> [--json]\n  \
         muninn --list-links <vault> [--json]\n  \
         muninn --search <vault> <query> [--json]\n  \
         muninn --new-note <vault> <rel> [--content <text> | --body-file <path>] [--json]\n  \
         muninn --export-zip <vault> <out>\n  \
         muninn --help\n  \
         muninn --version\n\
         \n\
         Options:\n  \
         --vault PATH     Open this vault (else $MUNINN_VAULT, the last vault, ~/Muninn)\n  \
         --theme MODE     Session theme override: omarchy (default), system, dark, light\n  \
         --trace-autosave Log every autosave tick to the session log\n  \
         --new-instance   Start a separate app even when Muninn is already running\n  \
         --json           Versioned JSON output for --check, --list-links, --search or --new-note\n  \
         --check          Headless: exit 0 if clean, 1 for broken links/fragments/duplicates, 2 if unreadable\n  \
         --list-links     Headless: one `referrer -> target` line per wikilink, sorted\n  \
         --search         Headless: search notes (title/body/operators); text or versioned JSON hits\n  \
         --new-note       Headless: create a note in an existing vault; never overwrites an existing file\n  \
         --content TEXT   Note body for --new-note (default: a `# Title` heading)\n  \
         --body-file PATH Read note body for --new-note from a UTF-8 file\n  \
         --export-zip     Headless: write a stored-zip backup of an existing vault (omits .muninn-trash)\n  \
         -V, --version    Print `muninn <version>` and exit",
        env!("CARGO_PKG_VERSION"),
    );
}

/// Version of the `--json` report objects. Bump only with an additive schema
/// change documented in `docs/compatibility.md`.
const INSPECT_JSON_SCHEMA_VERSION: u32 = 1;
const FOLDER_DEPTH_LIMIT: usize = 12;

/// One broken wikilink occurrence in the JSON report.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct BrokenLinkRow {
    referrer: String,
    line: usize,
    target: String,
    kind: &'static str,
}

/// One broken heading or block fragment occurrence in the JSON report.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct BrokenFragmentRow {
    referrer: String,
    line: usize,
    target: String,
    fragment: String,
    kind: &'static str,
}

/// One duplicate-title group.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DuplicateRow {
    title: String,
    notes: Vec<String>,
}

/// X-03: headless vault health check. The vault must already exist: `--check`
/// never creates a missing folder (unlike the app, which creates a first-run
/// vault). Returns the process exit code.
fn check_vault(root: &Path, out: &mut impl std::io::Write) -> i32 {
    if !root.is_dir() {
        let _ = writeln!(
            out,
            "error: {} is not a readable vault folder",
            root.display()
        );
        return 2;
    }
    let vault = match Vault::load(root) {
        Ok(vault) => vault,
        Err(error) => {
            let _ = writeln!(out, "error: could not read {}: {error}", root.display());
            return 2;
        }
    };
    let broken = vault.broken_links();
    let _ = writeln!(out, "notes: {}", vault.notes.len());
    let _ = writeln!(out, "broken links: {}", broken.len());
    for link in broken {
        for &referrer in &link.referrers {
            let _ = writeln!(out, "  {} -> {}", vault.notes[referrer].rel, link.target);
        }
    }

    let duplicates = duplicate_titles(&vault);
    let _ = writeln!(out, "duplicates: {}", duplicates.len());
    for duplicate in &duplicates {
        let _ = writeln!(
            out,
            "  {} ({} notes)",
            duplicate.title,
            duplicate.notes.len()
        );
    }

    let _ = writeln!(out, "skipped: {}", vault.skipped_count());
    let fragments = broken_fragment_rows(&vault);
    if !fragments.is_empty() {
        let _ = writeln!(out, "broken fragments: {}", fragments.len());
        for fragment in &fragments {
            let _ = writeln!(
                out,
                "  {} -> {}#{}",
                fragment.referrer, fragment.target, fragment.fragment
            );
        }
    }
    let (_, warning) = folder_depth_warning(&vault);
    if let Some(warning) = warning {
        let _ = writeln!(out, "warning: {warning}");
    }

    if broken.is_empty() && duplicates.is_empty() && fragments.is_empty() {
        0
    } else {
        1
    }
}

/// Versioned JSON report for `--check [--json]`.
fn check_vault_json(root: &Path, out: &mut impl std::io::Write) -> i32 {
    if !root.is_dir() {
        return write_json_error(
            out,
            "check",
            format!("{} is not a readable vault folder", root.display()),
        );
    }
    let vault = match Vault::load(root) {
        Ok(vault) => vault,
        Err(error) => {
            return write_json_error(
                out,
                "check",
                format!("could not read {}: {error}", root.display()),
            );
        }
    };
    let broken_links = broken_link_rows(&vault);
    let broken_fragments = broken_fragment_rows(&vault);
    let duplicates = duplicate_titles(&vault);
    let skipped_entries = skipped_note_entries(&vault);
    let (deepest, warning) = folder_depth_warning(&vault);
    let warnings: Vec<String> = warning.into_iter().collect();
    let failed = !broken_links.is_empty() || !broken_fragments.is_empty() || !duplicates.is_empty();

    let broken_links_json: Vec<Value> = broken_links
        .iter()
        .map(|row| {
            json!({
                "referrer": row.referrer.as_str(),
                "target": row.target.as_str(),
                "line": row.line,
                "kind": row.kind,
            })
        })
        .collect();
    let broken_fragments_json: Vec<Value> = broken_fragments
        .iter()
        .map(|row| {
            json!({
                "referrer": row.referrer.as_str(),
                "target": row.target.as_str(),
                "fragment": row.fragment.as_str(),
                "line": row.line,
                "kind": row.kind,
            })
        })
        .collect();
    let duplicates_json: Vec<Value> = duplicates
        .iter()
        .map(|row| {
            json!({
                "title": row.title.as_str(),
                "count": row.notes.len(),
                "notes": &row.notes,
            })
        })
        .collect();
    let report = json!({
        "schema_version": INSPECT_JSON_SCHEMA_VERSION,
        "command": "check",
        "notes": vault.notes.len(),
        "skipped": vault.skipped_count(),
        "skipped_entries": &skipped_entries,
        "broken_links": broken_links_json,
        "broken_fragments": broken_fragments_json,
        "duplicates": duplicates_json,
        "folder_depth": {
            "deepest": deepest,
            "limit": FOLDER_DEPTH_LIMIT,
        },
        "warnings": warnings,
    });
    if !write_json(out, &report) {
        return 2;
    }
    if failed { 1 } else { 0 }
}

/// X-03: every wikilink as `referrer -> target`, sorted. Resolved links use
/// the target note's vault-relative path; unresolved ones keep `missing:` so
/// the output is scriptable without a second lookup.
fn list_links(root: &Path, out: &mut impl std::io::Write) -> i32 {
    if !root.is_dir() {
        let _ = writeln!(
            out,
            "error: {} is not a readable vault folder",
            root.display()
        );
        return 2;
    }
    let vault = match Vault::load(root) {
        Ok(vault) => vault,
        Err(error) => {
            let _ = writeln!(out, "error: could not read {}: {error}", root.display());
            return 2;
        }
    };
    let mut lines = Vec::new();
    for note in &vault.notes {
        for link in parse_links(&note.source) {
            let target = if link.target.is_empty() {
                note.rel.clone()
            } else {
                vault.resolve(&link.target).map_or_else(
                    || format!("missing:{}", link.target),
                    |id| vault.notes[id].rel.clone(),
                )
            };
            lines.push(format!("{} -> {target}", note.rel));
        }
    }
    lines.sort();
    lines.dedup();
    for line in lines {
        let _ = writeln!(out, "{line}");
    }
    0
}

/// Versioned JSON link ledger for `--list-links [--json]`.
fn list_links_json(root: &Path, out: &mut impl std::io::Write) -> i32 {
    if !root.is_dir() {
        return write_json_error(
            out,
            "list-links",
            format!("{} is not a readable vault folder", root.display()),
        );
    }
    let vault = match Vault::load(root) {
        Ok(vault) => vault,
        Err(error) => {
            return write_json_error(
                out,
                "list-links",
                format!("could not read {}: {error}", root.display()),
            );
        }
    };
    let mut links: BTreeMap<(String, String, bool), usize> = BTreeMap::new();
    for note in &vault.notes {
        let Some(source) = note.readable_source() else {
            continue;
        };
        let body_start = Frontmatter::parse(source).body_start();
        for link in parse_links(source) {
            // `parse_links` already skips fenced blocks and inline code;
            // frontmatter is metadata, not note body, so skip it too.
            if link.start < body_start {
                continue;
            }
            let (target, resolved) = if link.target.is_empty() {
                (note.rel.clone(), true)
            } else if let Some(id) = vault.resolve(&link.target) {
                (vault.notes[id].rel.clone(), true)
            } else {
                (link.target.clone(), false)
            };
            links
                .entry((note.rel.clone(), target, resolved))
                .or_insert_with(|| line_number(source, link.start));
        }
    }
    let skipped_entries = skipped_note_entries(&vault);
    let links_json: Vec<Value> = links
        .into_iter()
        .map(|((referrer, target, resolved), line)| {
            json!({
                "referrer": referrer,
                "target": target,
                "resolved": resolved,
                "line": line,
            })
        })
        .collect();
    let report = json!({
        "schema_version": INSPECT_JSON_SCHEMA_VERSION,
        "command": "list-links",
        "notes": vault.notes.len(),
        "skipped": vault.skipped_count(),
        "skipped_entries": &skipped_entries,
        "links": links_json,
    });
    if !write_json(out, &report) {
        return 2;
    }
    0
}

/// Load an existing vault for a headless command. Unlike the app, these
/// commands never create a missing folder.
fn load_existing_vault(root: &Path) -> Result<Vault, String> {
    if !root.is_dir() {
        return Err(format!("{} is not a readable vault folder", root.display()));
    }
    Vault::load(root).map_err(|error| format!("could not read {}: {error}", root.display()))
}

/// Collapse a snippet to one whitespace-separated line for text output.
fn one_line_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Headless search over an existing vault using the search v2 query language.
/// Text output is one deterministic line per hit: `rel<TAB>title<TAB>score`,
/// plus a fourth `<TAB>snippet` field when the hit has a body snippet.
fn search_vault(root: &Path, query: &str, out: &mut impl std::io::Write) -> i32 {
    let vault = match load_existing_vault(root) {
        Ok(vault) => vault,
        Err(message) => {
            let _ = writeln!(out, "error: {message}");
            return 2;
        }
    };
    for hit in vault.search_v2(query) {
        let snippet = one_line_text(&hit.snippet);
        if snippet.is_empty() {
            let _ = writeln!(out, "{}\t{}\t{}", hit.rel, hit.title, hit.score);
        } else {
            let _ = writeln!(out, "{}\t{}\t{}\t{snippet}", hit.rel, hit.title, hit.score);
        }
    }
    0
}

/// Versioned JSON search report for `--search [--json]`.
fn search_vault_json(root: &Path, query: &str, out: &mut impl std::io::Write) -> i32 {
    let vault = match load_existing_vault(root) {
        Ok(vault) => vault,
        Err(message) => return write_json_error(out, "search", message),
    };
    let results: Vec<Value> = vault
        .search_v2(query)
        .into_iter()
        .map(|hit| {
            json!({
                "id": hit.id,
                "rel": hit.rel,
                "title": hit.title,
                "score": hit.score,
                "snippet": hit.snippet,
                "line": hit.line,
            })
        })
        .collect();
    let report = json!({
        "schema_version": INSPECT_JSON_SCHEMA_VERSION,
        "command": "search",
        "query": query,
        "results": results,
    });
    if !write_json(out, &report) {
        return 2;
    }
    0
}

/// Split a requested `--new-note` path into the core folder and title, and the
/// canonical vault-relative `.md` path. Backslashes, `.` segments and a
/// missing `.md` are handled here; absolute paths, `..`, hidden components and
/// non-portable names are refused before anything is written.
fn note_path_parts(rel: &str) -> Result<(String, String, String), String> {
    let Some(safe) = muninn_ui::vault_transfer::archive_safe_rel(rel) else {
        return Err(format!(
            "invalid note path {rel:?}: must be relative to the vault and stay inside it"
        ));
    };
    let mut parts: Vec<&str> = safe.split('/').map(str::trim).collect();
    let filename = parts.pop().expect("safe_rel returns a non-empty path");
    if parts
        .iter()
        .any(|part| part.is_empty() || part.starts_with('.'))
        || filename.is_empty()
        || filename.starts_with('.')
    {
        return Err(format!(
            "invalid note path {rel:?}: hidden path components are not vault notes"
        ));
    }
    for part in parts.iter().copied().chain(std::iter::once(filename)) {
        if let Some(error) = muninn_core::portable::component_error(part) {
            return Err(format!("invalid note path component {part:?}: {error:?}"));
        }
    }
    let title_raw = if filename.to_ascii_lowercase().ends_with(".md") {
        &filename[..filename.len() - 3]
    } else {
        filename
    };
    if title_raw.is_empty() {
        return Err(format!("invalid note path {rel:?}: empty note title"));
    }
    let title = muninn_core::portable::sanitise_component(title_raw);
    if title.is_empty()
        || title.starts_with('.')
        || muninn_core::portable::component_error(&title).is_some()
    {
        return Err(format!("invalid note path {rel:?}: invalid note title"));
    }
    let folder = parts.join("/");
    let normalized_rel = if folder.is_empty() {
        format!("{title}.md")
    } else {
        format!("{folder}/{title}.md")
    };
    Ok((folder, title, normalized_rel))
}

/// Headless note creation through the core's exclusive `create_new` path.
/// A missing vault is an error (never created), an existing note is never
/// overwritten (core chooses `Title 2.md`), and the output reports the actual
/// vault-relative path so a deduplicated create is visible.
fn new_note(
    root: &Path,
    rel: &str,
    content: &NoteContent,
    json: bool,
    out: &mut impl std::io::Write,
) -> i32 {
    let vault = match load_existing_vault(root) {
        Ok(vault) => vault,
        Err(message) => return write_command_error(out, "new-note", json, message),
    };
    let (folder, title, normalized_rel) = match note_path_parts(rel) {
        Ok(parts) => parts,
        Err(message) => return write_command_error(out, "new-note", json, message),
    };
    let body = match content {
        NoteContent::Default => format!("# {title}\n\n"),
        NoteContent::Text(text) => text.clone(),
        NoteContent::File(path) => match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                return write_command_error(
                    out,
                    "new-note",
                    json,
                    format!("could not read {}: {error}", path.display()),
                );
            }
        },
    };
    let path = match vault.create_note_with_body_in(&title, &folder, &body) {
        Ok(path) => path,
        Err(error) => {
            return write_command_error(
                out,
                "new-note",
                json,
                format!("could not create {normalized_rel}: {error}"),
            );
        }
    };
    let actual_rel =
        muninn_core::rel_path(&path, &vault.root).unwrap_or_else(|| muninn_core::slash_path(&path));
    let deduplicated = actual_rel != normalized_rel;
    if json {
        let report = json!({
            "schema_version": INSPECT_JSON_SCHEMA_VERSION,
            "command": "new-note",
            "rel": actual_rel,
            "deduplicated": deduplicated,
        });
        if !write_json(out, &report) {
            return 2;
        }
    } else if writeln!(out, "{actual_rel}").is_err() {
        return 2;
    }
    0
}

/// Headless backup: read an existing vault and write the shared stored-zip
/// archive atomically to `out_path` (default export omits `.muninn-trash/`).
fn export_zip(root: &Path, out_path: &Path, out: &mut impl std::io::Write) -> i32 {
    let vault = match load_existing_vault(root) {
        Ok(vault) => vault,
        Err(message) => {
            let _ = writeln!(out, "error: {message}");
            return 2;
        }
    };
    let store = vault.store();
    let bytes = match muninn_ui::vault_transfer::export_archive_bytes(&*store) {
        Ok(bytes) => bytes,
        Err(error) => {
            let _ = writeln!(out, "error: vault export failed: {error}");
            return 2;
        }
    };
    if let Err(error) = muninn_core::atomic_write(out_path, &bytes) {
        let _ = writeln!(
            out,
            "error: could not write {}: {error}",
            out_path.display()
        );
        return 2;
    }
    let _ = writeln!(
        out,
        "exported {} bytes to {}",
        bytes.len(),
        out_path.display()
    );
    0
}

/// Collected duplicate titles, keyed case-insensitively like the text report.
fn duplicate_titles(vault: &Vault) -> Vec<DuplicateRow> {
    let mut titles: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
    for note in &vault.notes {
        let entry = titles
            .entry(note.title.to_lowercase())
            .or_insert_with(|| (note.title.clone(), Vec::new()));
        entry.1.push(note.rel.clone());
    }
    titles
        .into_values()
        .filter_map(|(title, mut notes)| {
            if notes.len() <= 1 {
                return None;
            }
            notes.sort();
            Some(DuplicateRow { title, notes })
        })
        .collect()
}

/// Broken wikilink occurrences with 1-based lines and deterministic ordering.
fn broken_link_rows(vault: &Vault) -> Vec<BrokenLinkRow> {
    let mut rows = Vec::new();
    for note in &vault.notes {
        let Some(source) = note.readable_source() else {
            continue;
        };
        let body_start = Frontmatter::parse(source).body_start();
        for link in parse_links(source) {
            if link.start < body_start {
                continue;
            }
            if link.target.is_empty() || vault.resolve(&link.target).is_some() {
                continue;
            }
            if is_attachment_target(&link.target)
                && vault.attachment_path(&link.target, note.id).is_some()
            {
                continue;
            }
            rows.push(BrokenLinkRow {
                referrer: note.rel.clone(),
                line: line_number(source, link.start),
                target: link.target.clone(),
                kind: if is_attachment_target(&link.target) {
                    "attachment"
                } else {
                    "note"
                },
            });
        }
    }
    rows.sort();
    rows.dedup();
    rows
}

/// Broken heading/block fragments on links whose target note resolves.
fn broken_fragment_rows(vault: &Vault) -> Vec<BrokenFragmentRow> {
    let mut rows = Vec::new();
    for note in &vault.notes {
        let Some(source) = note.readable_source() else {
            continue;
        };
        let body_start = Frontmatter::parse(source).body_start();
        for link in parse_links(source) {
            if link.start < body_start {
                continue;
            }
            let Some(fragment) = link.heading.as_deref() else {
                continue;
            };
            let target_id = if link.target.is_empty() {
                Some(note.id)
            } else {
                vault.resolve(&link.target)
            };
            let Some(target_id) = target_id else {
                continue;
            };
            let target = &vault.notes[target_id];
            let Some(target_source) = target.readable_source() else {
                // A locked envelope has no readable headings to verify
                // against; never report its ciphertext as broken.
                continue;
            };
            let is_block = fragment.trim_start().starts_with('^');
            let broken = if is_block {
                block_offset(target_source, fragment).is_none()
            } else {
                heading_offset(target_source, fragment).is_none()
            };
            if broken {
                rows.push(BrokenFragmentRow {
                    referrer: note.rel.clone(),
                    line: line_number(source, link.start),
                    target: target.rel.clone(),
                    fragment: fragment.to_owned(),
                    kind: if is_block { "block" } else { "heading" },
                });
            }
        }
    }
    rows.sort();
    rows.dedup();
    rows
}

/// Vault-relative `.md` files the scan found but could not index, sorted.
/// `Vault::skipped_count` is the count; `Vault::files` supplies the names.
fn skipped_note_entries(vault: &Vault) -> Vec<String> {
    let indexed: BTreeSet<&str> = vault.notes.iter().map(|note| note.rel.as_str()).collect();
    let mut skipped: Vec<String> = vault
        .files()
        .into_iter()
        .filter(|file| {
            file.name.to_lowercase().ends_with(".md") && !indexed.contains(file.rel.as_str())
        })
        .map(|file| file.rel)
        .collect();
    skipped.sort();
    skipped
}

/// Deepest folder and the folder-depth warning, matching the text report.
fn folder_depth_warning(vault: &Vault) -> (usize, Option<String>) {
    let deepest = vault
        .dirs
        .iter()
        .map(|dir| {
            if dir.is_empty() {
                0
            } else {
                dir.split('/').count()
            }
        })
        .max()
        .unwrap_or(0);
    let warning = if deepest >= FOLDER_DEPTH_LIMIT {
        Some(format!(
            "folders nest {deepest} levels deep; the scan stops below {FOLDER_DEPTH_LIMIT}"
        ))
    } else {
        None
    };
    (deepest, warning)
}

/// Same attachment-extension rule as `muninn_core` (not exported publicly):
/// a non-Markdown extension names a board or attachment rather than a note.
fn is_attachment_target(target: &str) -> bool {
    let name = target.rsplit(['/', '\\']).next().unwrap_or(target);
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    !stem.is_empty() && !extension.is_empty() && !extension.eq_ignore_ascii_case("md")
}

/// 1-based line number of a byte offset in `source`.
fn line_number(source: &str, offset: usize) -> usize {
    let end = offset.min(source.len());
    source.as_bytes()[..end]
        .iter()
        .filter(|&&byte| byte == b'\n')
        .count()
        + 1
}

fn write_json(out: &mut impl std::io::Write, value: &Value) -> bool {
    let Ok(text) = serde_json::to_string_pretty(value) else {
        return false;
    };
    writeln!(out, "{text}").is_ok()
}

fn write_json_error(out: &mut impl std::io::Write, command: &str, message: String) -> i32 {
    let report = json!({
        "schema_version": INSPECT_JSON_SCHEMA_VERSION,
        "command": command,
        "error": message,
    });
    let _ = write_json(out, &report);
    2
}

/// Runtime error output for the new headless commands: versioned JSON to
/// stdout in `--json` mode, or the existing `error:` line in text mode.
fn write_command_error(
    out: &mut impl std::io::Write,
    command: &str,
    json: bool,
    message: String,
) -> i32 {
    if json {
        write_json_error(out, command, message)
    } else {
        let _ = writeln!(out, "error: {message}");
        2
    }
}

/// `--vault` wins over `$MUNINN_VAULT`, which wins over the last vault in
/// settings, which falls back to `~/Muninn`.
fn vault_path(args: &[String], settings: &Settings) -> PathBuf {
    if let Some(path) = vault_arg(args) {
        return path;
    }
    if let Some(path) = std::env::var_os("MUNINN_VAULT")
        && !path.is_empty()
    {
        return PathBuf::from(path);
    }
    settings.last_vault.clone().unwrap_or_else(default_vault)
}

fn vault_arg(args: &[String]) -> Option<PathBuf> {
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--vault"
            && let Some(path) = args.get(i + 1)
        {
            return Some(PathBuf::from(path));
        }
        if let Some(path) = arg.strip_prefix("--vault=") {
            return Some(PathBuf::from(path));
        }
        i += 1;
    }
    None
}

fn default_vault() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map_or_else(
            || PathBuf::from("vault"),
            |home| PathBuf::from(home).join("Muninn"),
        )
}

type Scene = (&'static str, fn(&mut State));

fn scenes() -> &'static [Scene] {
    &[
        ("notes", |s| s.set_mode(Mode::Editor)),
        ("preview", |s| s.set_mode(Mode::Preview)),
        ("docs-rich-markdown", |s| {
            if let Some(id) = s.vault.resolve("Rich Markdown") {
                s.load_note(id, false);
            }
            s.set_mode(Mode::Preview);
        }),
        ("graph", |s| {
            s.scope = Scope::Global;
            s.set_mode(Mode::Graph);
            s.graph.reheat();
        }),
        ("local", |s| {
            if let Some(id) = s.vault.resolve("Knowledge Graph") {
                s.load_note(id, false);
            }
            s.open_local_graph();
        }),
        ("light", |s| s.theme = muninn_ui::ThemeMode::Light),
        ("empty", |s| {
            s.selected = None;
            s.selected_path = None;
            s.editor.replace_text("");
            s.saved.clear();
            s.set_mode(Mode::Editor);
        }),
        // One scene per Settings tab, for review screenshots
        // (`scripts/settings-tab-snapshots.sh`).
        ("settings-vaults", |s| {
            settings_scene(s, SettingsTab::Vaults)
        }),
        ("settings-editor", |s| {
            settings_scene(s, SettingsTab::Editor)
        }),
        ("settings-appearance", |s| {
            settings_scene(s, SettingsTab::Appearance)
        }),
        ("settings-graph", |s| settings_scene(s, SettingsTab::Graph)),
        // The Sync tab per provider (`scripts/sync-settings-snapshots.sh`).
        ("settings-sync", |s| {
            settings_scene(s, SettingsTab::Sync);
            s.sync_ui.github_owner.replace_text("octocat");
            s.sync_ui.github_repo.replace_text("notes-sync");
            s.sync_ui.github_branch.replace_text("muninn-sync");
            s.sync_ui.github_prefix.replace_text("vault");
            s.sync_ui.status =
                "Scope saved for this vault. No token is stored in settings.".to_owned();
        }),
        ("settings-sync-drive", |s| {
            settings_scene(s, SettingsTab::Sync);
            s.set_sync_provider(1);
            s.sync_ui.drive_store.replace_text("Muninn");
            s.sync_ui.status =
                "Google Drive keeps an app-managed commit history in Muninn's private app data, not editable Markdown mirrors."
                    .to_owned();
        }),
        ("settings-sync-tailscale", |s| {
            settings_scene(s, SettingsTab::Sync);
            s.set_sync_provider(2);
            s.set_tailnet_role(1);
            s.sync_ui.tailnet_host.replace_text("minis.tail1234.ts.net");
            // A synthetic value; the field is masked, so the scene shows bullets.
            s.sync_ui
                .tailnet_key
                .replace_text("synthetic-key-for-the-snapshot-0123456789");
            s.sync_ui.status =
                "Join a host. Enter the host's full MagicDNS name and paste the key from Copy key on the host."
                    .to_owned();
        }),
        ("settings-sync-conflict", |s| {
            s.theme = muninn_ui::ThemeMode::Light;
            settings_scene(s, SettingsTab::Sync);
            s.sync_ui.status = "Last successful sync 1a2b3c4d. A note changed on two devices; \
                 both versions were kept: Daily (remote).md."
                .to_owned();
        }),
        // Board slice 2: the Board page (`scripts/ui-smoke.sh`).
        ("board", |s| s.set_mode(Mode::Board)),
        // Documentation stills for the sample vault.
        ("docs-board", |s| {
            s.open_board_at(s.vault.root.join("Muninn board.excalidraw"));
            s.set_mode(Mode::Board);
        }),
        ("docs-kanban", |s| {
            if let Some(id) = s.vault.resolve("Launch Week") {
                s.load_note(id, false);
            }
            s.set_mode(Mode::Kanban);
        }),
    ]
}

fn settings_scene(s: &mut State, tab: SettingsTab) {
    s.open_settings();
    s.set_settings_tab(tab);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_flag_accepts_both_spellings() {
        let separate = vec!["--vault".to_owned(), "/tmp/notes".to_owned()];
        assert_eq!(vault_arg(&separate), Some(PathBuf::from("/tmp/notes")));
        let joined = vec!["--vault=/tmp/notes".to_owned()];
        assert_eq!(vault_arg(&joined), Some(PathBuf::from("/tmp/notes")));
        assert_eq!(vault_arg(&["--other".to_owned()]), None);
    }

    #[test]
    fn a_window_error_is_fatal_only_when_no_window_is_visible() {
        assert_eq!(
            windowless_failure(Some("no GPU adapter"), false).as_deref(),
            Some("no GPU adapter")
        );
        assert_eq!(windowless_failure(Some("GPU device lost"), true), None);
        assert_eq!(windowless_failure(None, false), None);
    }

    #[test]
    fn the_last_public_scene_names_remain_stable() {
        let names: Vec<&str> = scenes().iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            [
                "notes",
                "preview",
                "docs-rich-markdown",
                "graph",
                "local",
                "light",
                "empty",
                "settings-vaults",
                "settings-editor",
                "settings-appearance",
                "settings-graph",
                "settings-sync",
                "settings-sync-drive",
                "settings-sync-tailscale",
                "settings-sync-conflict",
                "board",
                "docs-board",
                "docs-kanban",
            ]
        );
    }

    /// The `on_close` hook only calls `State::save_now`, so this proves the close path
    /// flushes a dirty buffer without needing a window or a Rune `Tx`.
    #[test]
    fn close_flush_writes_a_dirty_buffer() {
        use std::fs;
        use std::sync::atomic::{AtomicUsize, Ordering};

        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "muninn-app-close-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).expect("temp vault");
        let note = dir.join("Note.md");
        fs::write(&note, "original").expect("fixture");

        let mut state = State::with_state_home(dir.clone(), dir.with_extension("state"));
        assert_eq!(state.vault.notes.len(), 1);
        state.editor.replace_text("edited on close");
        assert!(state.dirty());

        assert!(state.save_now(), "dirty note should be written");
        assert!(!state.dirty());
        assert_eq!(fs::read_to_string(&note).expect("read"), "edited on close");

        drop(state);
        drop(fs::remove_dir_all(&dir));
    }
}

#[cfg(test)]
mod cli_tests;
// The icon resource is a Windows-only concern; see win_icon_tests.rs.
#[cfg(all(test, windows))]
mod win_icon_tests;

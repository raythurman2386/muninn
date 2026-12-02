//! End-to-end tests for `muninn --check` and `--list-links`, using the real
//! binary in a headless process (no window, no GPU context).

use std::path::Path;
use std::process::Output;

use muninn_core::testing::TempVault;

fn run(args: &[&str]) -> Output {
    let binary = env!("CARGO_BIN_EXE_muninn");
    std::process::Command::new(binary)
        .args(args)
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn check(path: &Path) -> Output {
    let path = path.to_str().expect("utf8 path");
    run(&["--check", path])
}

/// Run `--check` on a fresh fixture and return `(exit code, stdout)`.
fn check_files(files: &[(&str, &str)]) -> (i32, String) {
    let tmp = TempVault::new(files);
    let output = check(tmp.path());
    (output.status.code().unwrap_or(-1), stdout(&output))
}

#[test]
fn check_exit_one_reports_broken_links_and_duplicates() {
    let (code, text) = check_files(&[
        ("Home.md", "[[Missing]]"),
        ("a/Index.md", "a"),
        ("b/Index.md", "b"),
    ]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("broken links: 1"), "{text}");
    assert!(text.contains("Home.md -> Missing"), "{text}");
    assert!(text.contains("duplicates: 1"), "{text}");
    assert!(text.contains("Index (2 notes)"), "{text}");
}

#[test]
fn check_exit_zero_for_a_clean_vault() {
    let (code, text) = check_files(&[("Alpha.md", "[[Beta]]"), ("Beta.md", "back to [[Alpha]]")]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("broken links: 0"));
}

#[test]
fn check_exit_two_for_a_missing_vault_and_creates_nothing() {
    let tmp = TempVault::new(&[("Alpha.md", "one note")]);
    let missing = tmp.path().join("not-here");
    let output = check(&missing);
    assert_eq!(output.status.code(), Some(2), "{}", stdout(&output));
    assert!(!missing.exists(), "--check must not create a vault");
    assert!(stdout(&output).contains("not a readable vault folder"));
}

#[test]
fn list_links_follows_a_rename_unless_the_kanban_is_dirty() {
    let board = "---\nkanban-plugin: board\n---\n\n## To do\n\n- [ ] Review [[Roadmap]]\n";
    let tmp = TempVault::new(&[("Board.md", board), ("Roadmap.md", "plan\n")]);
    let path = tmp.path().to_str().expect("utf8 path");
    let before = stdout(&run(&["--list-links", path]));
    assert_eq!(before, "Board.md -> Roadmap.md\n", "{before}");

    let mut state = muninn_ui::State::with_state_home(
        tmp.path().to_path_buf(),
        tmp.path().with_extension("state"),
    );
    let board_id = state.vault.resolve("Board").expect("Board");
    state.open_kanban(board_id);
    let roadmap = state.vault.resolve("Roadmap").expect("Roadmap");
    state.begin_rename_note(roadmap);
    state.rename_field.replace_text("Plan");
    state.submit_rename_note();
    state.confirm_rename_note();
    let after = stdout(&run(&["--list-links", path]));
    assert_eq!(after, "Board.md -> Plan.md\n", "{after}");
    let disk = std::fs::read_to_string(tmp.path().join("Board.md")).expect("board");
    assert!(disk.contains("[[Plan]]"), "{disk}");

    let dirty = TempVault::new(&[("Board.md", board), ("Roadmap.md", "plan\n")]);
    let dirty_path = dirty.path().to_str().expect("utf8 path");
    let original = std::fs::read_to_string(dirty.path().join("Board.md")).expect("board");
    let before_dirty = stdout(&run(&["--list-links", dirty_path]));
    assert_eq!(before_dirty, "Board.md -> Roadmap.md\n");
    let mut state = muninn_ui::State::with_state_home(
        dirty.path().to_path_buf(),
        dirty.path().with_extension("state"),
    );
    let board_id = state.vault.resolve("Board").expect("Board");
    state.open_kanban(board_id);
    state.toggle_card_done(0, 0);
    let roadmap = state.vault.resolve("Roadmap").expect("Roadmap");
    state.begin_rename_note(roadmap);
    state.rename_field.replace_text("Later");
    state.submit_rename_note();
    state.confirm_rename_note();
    let still = stdout(&run(&["--list-links", dirty_path]));
    assert_eq!(
        still, "Board.md -> missing:Roadmap\n",
        "the dirty kanban still names Roadmap, which was renamed: {still}"
    );
    assert_eq!(
        std::fs::read_to_string(dirty.path().join("Board.md")).expect("board"),
        original
    );
    let edited = state
        .kanban
        .as_ref()
        .and_then(|shown| shown.board.as_ref())
        .expect("board")
        .source();
    assert!(edited.contains("- [x] Review [[Roadmap]]"), "{edited}");
    assert_eq!(
        state.notice.as_deref(),
        Some("Links in Board were not updated")
    );
}

#[test]
fn list_links_prints_sorted_referrer_target_lines() {
    let tmp = TempVault::new(&[
        ("Home.md", "[[Beta]] and [[Missing]]"),
        ("Beta.md", "[[Home]]"),
    ]);
    let path = tmp.path().to_str().expect("utf8 path");
    let output = run(&["--list-links", path]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        stdout(&output),
        "Beta.md -> Home.md\nHome.md -> Beta.md\nHome.md -> missing:Missing\n"
    );
}

#[test]
fn theme_flag_overrides_the_persisted_appearance_in_a_real_process() {
    // Rune consumes `--theme` for its own tooling, so a unit test of `cli()`
    // alone cannot catch the bug where the app never saw the flag. Drive the
    // real binary and read the painted root fill from its headless tree.
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let dir = tmp.path().with_extension("theme-home");
    let config = dir.join("config/muninn");
    std::fs::create_dir_all(&config).expect("config dir");
    std::fs::write(
        config.join("settings.json"),
        format!(
            "{{\"theme\":\"dark\",\"last_vault\":\"{}\"}}",
            tmp.path().display()
        ),
    )
    .expect("settings");

    let tree = |theme: &str| {
        let path = dir.join(format!("{theme}.json"));
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_muninn"))
            .args([
                "--vault",
                tmp.path().to_str().expect("utf8 vault"),
                "--tree",
                path.to_str().expect("utf8 tree"),
                "--scene",
                "notes",
                "--size",
                "800x600",
                "--at",
                "1",
                "--theme",
                theme,
            ])
            .env("HOME", &dir)
            .env("XDG_CONFIG_HOME", dir.join("config"))
            .env("XDG_STATE_HOME", dir.join("state"))
            .env("XDG_CACHE_HOME", dir.join("cache"))
            .env("XDG_DATA_HOME", dir.join("data"))
            .env("MUNINN_OMARCHY_COLORS", "")
            .output()
            .expect("run binary");
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            // Rune's headless tree needs a GPU adapter. Linux CI has no
            // graphics stack; the GPU-free invalid-flag test below still
            // proves `--theme` reaches the app's own parser everywhere.
            if stderr.contains("no GPU adapter") {
                eprintln!("skipping painted theme assertion: no GPU adapter");
                return None;
            }
            panic!("{stderr}");
        }
        let tree: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).expect("tree")).expect("tree json");
        Some(
            tree["elements"]
                .as_array()
                .expect("elements")
                .iter()
                .find(|element| element["key"] == "root")
                .and_then(|root| root["fill"].as_str())
                .expect("root fill")
                .to_owned(),
        )
    };

    let (Some(dark), Some(light)) = (tree("dark"), tree("light")) else {
        return;
    };
    assert_eq!(dark, "#161616ff");
    assert_eq!(light, "#ffffffff", "--theme light must win over saved dark");
}

#[test]
fn an_invalid_theme_flag_is_rejected_by_the_app() {
    let output = run(&["--theme=wobble"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("--theme needs one of"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn help_names_the_new_commands() {
    let output = run(&["--help"]);
    let text = stdout(&output);
    assert_eq!(output.status.code(), Some(0));
    assert!(text.contains("--check"), "{text}");
    assert!(text.contains("--list-links"), "{text}");
    assert!(text.contains("--trace-autosave"), "{text}");
    assert!(text.contains("--new-instance"), "{text}");
}

/// #42 end to end, before any window: a launch that finds the lock taken
/// hands its request over and exits 0, or exits 1 when nobody answers.
#[cfg(unix)]
mod single_instance {
    use std::fs::{self, File};
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;
    use std::process::Command;

    /// A fresh runtime folder in the temp folder (`TMPDIR`). The name is
    /// short so the socket stays beside the lock under macOS's long
    /// per-user temp folder rather than moving to the short fallback.
    fn runtime(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mc-{tag}-{}", std::process::id()));
        let socket = dir.join("muninn/instance.sock");
        assert!(
            socket.as_os_str().len() <= 100,
            "TMPDIR is too long for the socket to stay beside the lock: {}",
            socket.display()
        );
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("muninn")).unwrap();
        dir
    }

    fn launch(runtime: &PathBuf, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_muninn"));
        cmd.args(args)
            .env("XDG_RUNTIME_DIR", runtime)
            .env("XDG_ACTIVATION_TOKEN", "token-42")
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET");
        cmd
    }

    #[test]
    fn a_second_launch_hands_over_its_vault_and_token_and_exits_0() {
        let dir = runtime("forward");
        let lock = File::create(dir.join("muninn/instance.lock")).unwrap();
        lock.try_lock().unwrap();
        let listener = UnixListener::bind(dir.join("muninn/instance.sock")).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            stream.write_all(b"ok\n").unwrap();
            line
        });
        let output = launch(&dir, &["--vault", "/tmp/other-vault"])
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(0),
            "stderr {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let sent: serde_json::Value = serde_json::from_str(&server.join().unwrap()).unwrap();
        assert_eq!(sent["cmd"], "show");
        assert_eq!(sent["token"], "token-42");
        assert_eq!(sent["vault"], "/tmp/other-vault");
        drop(lock);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_running_app_that_never_answers_makes_the_launch_exit_1() {
        let dir = runtime("silent");
        let lock = File::create(dir.join("muninn/instance.lock")).unwrap();
        lock.try_lock().unwrap();
        fs::write(dir.join("muninn/instance.info"), "777\n").unwrap();
        let output = launch(&dir, &[]).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "stderr {stderr}");
        assert!(stderr.contains("pid 777"), "{stderr}");
        assert!(stderr.contains("--new-instance"), "{stderr}");
        drop(lock);
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_missing_check_path_prints_our_usage() {
    let output = run(&["--check"]);
    let text = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.status.code(), Some(2));
    assert!(text.contains("--check"), "{text}");
    assert!(text.contains("--list-links"), "{text}");
    assert!(text.contains("--trace-autosave"), "{text}");
}

/// GK MF-C (#43): `--version` / `-V` print `muninn <version>` and exit 0
/// without opening a window. Before, both fell through to the GUI. The child
/// is killed after 20 s, so a launch fails the test instead of hanging it.
#[test]
fn version_prints_the_crate_version_and_exits_without_a_window() {
    for flag in ["--version", "-V"] {
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_muninn"))
            .arg(flag)
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let start = std::time::Instant::now();
        while child.try_wait().unwrap().is_none() {
            if start.elapsed() > std::time::Duration::from_secs(20) {
                let _ = child.kill();
                panic!("{flag}: still running after 20 s (it launched the app)");
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let output = child.wait_with_output().unwrap();
        assert_eq!(
            stdout(&output),
            format!("muninn {}\n", env!("CARGO_PKG_VERSION")),
            "{flag}: stderr {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.status.code(), Some(0), "{flag}");
        assert!(output.stderr.is_empty(), "{flag}: nothing on stderr");
    }
}

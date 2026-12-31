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
fn check_exit_one_reports_broken_fragments_in_text() {
    let (code, text) = check_files(&[
        (
            "Home.md",
            "[[Target#Nope]] and [[Target#^missing]] and [[Target#Real]]",
        ),
        ("Target.md", "# Real\n\nparagraph ^here\n"),
    ]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("broken fragments: 2"), "{text}");
    assert!(text.contains("Home.md -> Target.md#Nope"), "{text}");
    assert!(text.contains("Home.md -> Target.md#^missing"), "{text}");
}

#[test]
fn check_fragments_skip_frontmatter_fences_inline_code_and_valid_targets() {
    let (code, text) = check_files(&[
        (
            "Home.md",
            "---\nref: [[Target#FromFrontmatter]]\n---\n\n\
             [[Target#Real]] [[Target#^good]]\n\
             `[[Target#InlineIgnored]]`\n\
             ```\n[[Target#FencedIgnored]]\n```\n",
        ),
        ("Target.md", "# Real\n\nparagraph ^good\n"),
    ]);
    assert_eq!(code, 0, "{text}");
    assert!(!text.contains("broken fragments"), "{text}");
}

#[test]
fn check_json_is_versioned_deterministic_and_covers_edges() {
    const LOCKED: &str = "MUNINN-NOTE-LOCK v2\n[[HiddenInEnvelope]]\n";
    let tmp = TempVault::new(&[
        (
            "Home.md",
            "---\ntitle: [[FrontmatterIgnored]]\n---\n\n\
             [[Missing]] and `[[InlineIgnored]]`\n\
             ```\n[[FencedIgnored]]\n```\n\
             [[Target#Real]] [[Target#Nope]] [[Target#^good]] [[Target#^absent]]\n\
             [[Plan.excalidraw]] [[Gone.excalidraw]]\n",
        ),
        ("Target.md", "# Real\n\nparagraph ^good\n"),
        ("Plan.excalidraw", "{}"),
        ("a/Index.md", "a"),
        ("b/Index.md", "b"),
        ("Locked.md", LOCKED),
    ]);
    std::fs::write(tmp.path().join("Broken.md"), [0xff, 0xfe, 0x00]).expect("invalid utf8 fixture");
    let path = tmp.path().to_str().expect("utf8 path");

    let after = run(&["--check", path, "--json"]);
    let before = run(&["--json", "--check", path]);
    let between = run(&["--check", "--json", path]);
    assert_eq!(after.status.code(), Some(1), "{}", stdout(&after));
    assert_eq!(before.status.code(), Some(1), "{}", stdout(&before));
    assert_eq!(
        stdout(&after),
        stdout(&before),
        "--json before and after path agree"
    );
    assert_eq!(
        stdout(&after),
        stdout(&between),
        "--json between flag and path agrees"
    );
    let text = stdout(&after);
    assert!(!text.contains(path), "no absolute path in JSON: {text}");
    let report: serde_json::Value = serde_json::from_str(&text).expect("valid json");

    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["command"], "check");
    assert_eq!(report["notes"], 5);
    assert_eq!(report["skipped"], 1);
    assert_eq!(report["skipped_entries"], serde_json::json!(["Broken.md"]));
    assert_eq!(report["warnings"], serde_json::json!([]));

    assert_eq!(
        report["broken_links"],
        serde_json::json!([
            {
                "referrer": "Home.md",
                "target": "Missing",
                "line": 5,
                "kind": "note",
            },
            {
                "referrer": "Home.md",
                "target": "Gone.excalidraw",
                "line": 10,
                "kind": "attachment",
            },
        ])
    );

    assert_eq!(
        report["broken_fragments"],
        serde_json::json!([
            {
                "referrer": "Home.md",
                "target": "Target.md",
                "fragment": "Nope",
                "line": 9,
                "kind": "heading",
            },
            {
                "referrer": "Home.md",
                "target": "Target.md",
                "fragment": "^absent",
                "line": 9,
                "kind": "block",
            },
        ])
    );

    assert_eq!(
        report["duplicates"],
        serde_json::json!([{
            "title": "Index",
            "count": 2,
            "notes": ["a/Index.md", "b/Index.md"],
        }])
    );
    assert_eq!(
        report["folder_depth"],
        serde_json::json!({"deepest": 1, "limit": 12})
    );
}

#[test]
fn check_json_reports_a_folder_depth_warning() {
    let deep = (1..=12)
        .map(|level| format!("d{level}"))
        .collect::<Vec<_>>()
        .join("/");
    let note = format!("{deep}/Deep.md");
    let tmp = TempVault::new(&[(note.as_str(), "deep")]);
    let path = tmp.path().to_str().expect("utf8 path");
    let output = run(&["--check", path, "--json"]);
    assert_eq!(output.status.code(), Some(0), "{}", stdout(&output));
    let report: serde_json::Value = serde_json::from_str(&stdout(&output)).expect("json");
    assert_eq!(
        report["folder_depth"],
        serde_json::json!({"deepest": 12, "limit": 12})
    );
    assert_eq!(
        report["warnings"],
        serde_json::json!(["folders nest 12 levels deep; the scan stops below 12"])
    );
}

#[test]
fn check_json_missing_vault_is_a_json_error_and_creates_nothing() {
    let tmp = TempVault::new(&[("Alpha.md", "one note")]);
    let missing = tmp.path().join("not-here");
    let path = missing.to_str().expect("utf8 path");
    let output = run(&["--check", path, "--json"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(!missing.exists());
    let report: serde_json::Value = serde_json::from_str(&stdout(&output)).expect("json");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["command"], "check");
    assert!(
        report["error"]
            .as_str()
            .is_some_and(|error| error.contains("not a readable vault folder")),
        "{report}"
    );
}

#[test]
fn json_without_check_or_list_links_is_a_usage_error() {
    let output = run(&["--json"]);
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--json needs --check or --list-links"),
        "{stderr}"
    );
}

#[test]
fn list_links_json_is_sorted_and_accepts_json_before_or_after_path() {
    let tmp = TempVault::new(&[
        (
            "Home.md",
            "---\nignored: [[FrontmatterIgnored]]\n---\n\n[[Beta]] and [[Missing]]\n",
        ),
        ("Beta.md", "[[Home]] and `[[CodeIgnored]]`\n"),
    ]);
    let path = tmp.path().to_str().expect("utf8 path");
    let after = run(&["--list-links", path, "--json"]);
    let before = run(&["--json", "--list-links", path]);
    assert_eq!(after.status.code(), Some(0), "{}", stdout(&after));
    assert_eq!(before.status.code(), Some(0), "{}", stdout(&before));
    assert_eq!(stdout(&after), stdout(&before));
    let report: serde_json::Value = serde_json::from_str(&stdout(&after)).expect("json");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["command"], "list-links");
    assert_eq!(report["notes"], 2);
    assert_eq!(report["skipped"], 0);
    assert_eq!(report["skipped_entries"], serde_json::json!([]));
    assert_eq!(
        report["links"],
        serde_json::json!([
            {"referrer": "Beta.md", "target": "Home.md", "resolved": true, "line": 1},
            {"referrer": "Home.md", "target": "Beta.md", "resolved": true, "line": 5},
            {"referrer": "Home.md", "target": "Missing", "resolved": false, "line": 5},
        ])
    );
}

#[test]
fn list_links_json_missing_vault_is_a_json_error() {
    let tmp = TempVault::new(&[("Alpha.md", "one note")]);
    let missing = tmp.path().join("not-here");
    let path = missing.to_str().expect("utf8 path");
    let output = run(&["--list-links", path, "--json"]);
    assert_eq!(output.status.code(), Some(2));
    let report: serde_json::Value = serde_json::from_str(&stdout(&output)).expect("json");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["command"], "list-links");
    assert!(
        report["error"]
            .as_str()
            .is_some_and(|error| error.contains("not a readable vault folder")),
        "{report}"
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

#[test]
fn help_lists_the_headless_vault_commands() {
    let output = run(&["--help"]);
    let text = stdout(&output);
    assert_eq!(output.status.code(), Some(0));
    for flag in [
        "--search",
        "--new-note",
        "--content",
        "--body-file",
        "--export-zip",
    ] {
        assert!(text.contains(flag), "{flag} missing from help:\n{text}");
    }
}

const LOCKED_NOTE: &str = "MUNINN-NOTE-LOCK v2\n\
    kdf=argon2id;m=19456;t=2;p=1;salt=AAAAAAAAAAAAAAAAAAAAAA\n\
    aead=aes-256-gcm;nonce=AAAAAAAAAAAAAAAA\n\
    note=U2VjcmV0\n\
    rev=1\n\n\
    AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\n";

#[test]
fn search_text_and_json_are_deterministic_and_keep_locked_bodies_closed() {
    let tmp = TempVault::new(&[
        ("Alpha.md", "# Alpha\n\norchard plan\n"),
        (
            "notes/Beta.md",
            "---\ntags: [work]\n---\n# Beta\n\nquiet meadow\n",
        ),
        ("Locked.md", LOCKED_NOTE),
    ]);
    let path = tmp.path().to_str().expect("utf8 path");

    let text = run(&["--search", path, "orchard"]);
    assert_eq!(text.status.code(), Some(0), "{}", stdout(&text));
    let text_out = stdout(&text);
    assert!(
        text_out.starts_with("Alpha.md\tAlpha\t"),
        "rel, title and score are tab-separated: {text_out:?}"
    );
    assert!(text_out.contains("orchard plan"), "{text_out:?}");

    let after = run(&["--search", path, "orchard", "--json"]);
    let before = run(&["--json", "--search", path, "orchard"]);
    assert_eq!(after.status.code(), Some(0), "{}", stdout(&after));
    assert_eq!(before.status.code(), Some(0), "{}", stdout(&before));
    assert_eq!(stdout(&after), stdout(&before));
    let report: serde_json::Value = serde_json::from_str(&stdout(&after)).expect("json");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["command"], "search");
    assert_eq!(report["query"], "orchard");
    let results = report["results"].as_array().expect("results");
    assert_eq!(results.len(), 1, "{report}");
    assert_eq!(results[0]["rel"], "Alpha.md");
    assert_eq!(results[0]["title"], "Alpha");
    assert!(results[0]["score"].as_u64().is_some());
    assert!(
        results[0]["snippet"]
            .as_str()
            .is_some_and(|snippet| snippet.contains("orchard"))
    );
    assert_eq!(results[0]["line"], 3);

    // A query starting with `-` reaches search v2 as negation, not as a flag.
    let negated = run(&["--search", path, "-tag:work", "--json"]);
    assert_eq!(negated.status.code(), Some(0), "{}", stdout(&negated));
    let report: serde_json::Value = serde_json::from_str(&stdout(&negated)).expect("json");
    let rels: Vec<&str> = report["results"]
        .as_array()
        .expect("results")
        .iter()
        .filter_map(|hit| hit["rel"].as_str())
        .collect();
    assert!(!rels.contains(&"notes/Beta.md"), "{rels:?}");

    // A locked envelope is never searched as body text, but its title is.
    let secret = run(&["--search", path, "AAAAAAAA", "--json"]);
    let report: serde_json::Value = serde_json::from_str(&stdout(&secret)).expect("json");
    assert_eq!(report["results"], serde_json::json!([]));
    let title = run(&["--search", path, "Locked", "--json"]);
    let report: serde_json::Value = serde_json::from_str(&stdout(&title)).expect("json");
    assert_eq!(report["results"][0]["rel"], "Locked.md");
    assert_eq!(report["results"][0]["snippet"], "");
    assert!(report["results"][0]["line"].is_null());
}

#[test]
fn search_errors_are_exit_two_and_never_create_a_vault() {
    let tmp = TempVault::new(&[("Alpha.md", "one note")]);
    let missing = tmp.path().join("not-here");
    let missing_path = missing.to_str().expect("utf8 path");

    let output = run(&["--search", missing_path, "note"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(!missing.exists(), "--search must not create a vault");
    assert!(stdout(&output).contains("not a readable vault folder"));

    let json = run(&["--search", missing_path, "note", "--json"]);
    assert_eq!(json.status.code(), Some(2));
    assert!(!missing.exists());
    let report: serde_json::Value = serde_json::from_str(&stdout(&json)).expect("json");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["command"], "search");
    assert!(report["error"].as_str().is_some(), "{report}");

    for args in [
        vec!["--search"],
        vec!["--search", missing_path],
        vec!["--search", missing_path, "--json"],
    ] {
        let output = run(&args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("--search"), "{args:?}: {stderr}");
    }
}

#[test]
fn new_note_creates_nested_notes_with_content_body_file_and_default_heading() {
    let tmp = TempVault::new(&[("Existing.md", "# Existing\n")]);
    let path = tmp.path().to_str().expect("utf8 path");

    // Nested path, `.md` appended, exact `--content`, JSON output.
    let output = run(&[
        "--new-note",
        path,
        "Notes/Plan",
        "--content",
        "body text\n",
        "--json",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stdout(&output));
    let report: serde_json::Value = serde_json::from_str(&stdout(&output)).expect("json");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["command"], "new-note");
    assert_eq!(report["rel"], "Notes/Plan.md");
    assert_eq!(report["deduplicated"], false);
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("Notes/Plan.md")).expect("nested note"),
        "body text\n"
    );

    // Default body is the app's `# Title` heading; flags before/after agree.
    let before = run(&["--json", "--new-note", path, "Daily/Today"]);
    assert_eq!(before.status.code(), Some(0), "{}", stdout(&before));
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("Daily/Today.md")).expect("default note"),
        "# Today\n\n"
    );
    let report: serde_json::Value = serde_json::from_str(&stdout(&before)).expect("json");
    assert_eq!(report["rel"], "Daily/Today.md");

    // `--body-file` reads a UTF-8 file verbatim.
    let body = tmp.path().with_extension("body.md");
    std::fs::write(&body, "# From file\n\nsaved bytes\n").expect("body fixture");
    let output = run(&[
        "--new-note",
        path,
        "FromFile",
        "--body-file",
        body.to_str().expect("utf8 body"),
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stdout(&output));
    assert_eq!(stdout(&output), "FromFile.md\n");
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("FromFile.md")).expect("file note"),
        "# From file\n\nsaved bytes\n"
    );
    let _ = std::fs::remove_file(&body);

    // Uppercase `.MD` is normalised to the vault's lowercase `.md`.
    let output = run(&["--new-note", path, "Upper.MD", "--content", "upper"]);
    assert_eq!(output.status.code(), Some(0), "{}", stdout(&output));
    assert_eq!(stdout(&output), "Upper.md\n");
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("Upper.md")).expect("upper note"),
        "upper"
    );

    // An empty `--content` is a real value rather than a missing argument, and
    // a frontmatter body is written verbatim instead of the default heading.
    let output = run(&["--new-note", path, "Empty.md", "--content", ""]);
    assert_eq!(output.status.code(), Some(0), "{}", stdout(&output));
    assert_eq!(stdout(&output), "Empty.md\n");
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("Empty.md")).expect("empty note"),
        ""
    );
    let frontmatter = "---\ntitle: Kept\n---\nBody\n";
    let output = run(&["--new-note", path, "Front.md", "--content", frontmatter]);
    assert_eq!(output.status.code(), Some(0), "{}", stdout(&output));
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("Front.md")).expect("frontmatter note"),
        frontmatter
    );

    // A value that looks like a flag belongs to `--content`, not the parser.
    let output = run(&["--new-note", path, "FlagText.md", "--content", "--json"]);
    assert_eq!(output.status.code(), Some(0), "{}", stdout(&output));
    assert_eq!(stdout(&output), "FlagText.md\n", "text mode, not JSON");
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("FlagText.md")).expect("flag-text note"),
        "--json"
    );
}

#[test]
fn new_note_never_overwrites_and_refuses_missing_vaults_and_escapes() {
    let tmp = TempVault::new(&[("Plan.md", "original")]);
    let path = tmp.path().to_str().expect("utf8 path");

    let second = run(&[
        "--new-note",
        path,
        "Plan.md",
        "--content",
        "second",
        "--json",
    ]);
    assert_eq!(second.status.code(), Some(0), "{}", stdout(&second));
    let report: serde_json::Value = serde_json::from_str(&stdout(&second)).expect("json");
    assert_eq!(report["rel"], "Plan 2.md");
    assert_eq!(report["deduplicated"], true);
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("Plan.md")).expect("original"),
        "original"
    );
    assert_eq!(
        std::fs::read_to_string(tmp.path().join("Plan 2.md")).expect("deduped"),
        "second"
    );

    let missing = tmp.path().join("not-here");
    let missing_path = missing.to_str().expect("utf8 path");
    let output = run(&["--new-note", missing_path, "Note.md", "--content", "x"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        !missing.exists(),
        "--new-note must not create a missing vault"
    );
    assert!(stdout(&output).contains("not a readable vault folder"));

    let escape = tmp.path().join("../escaped.md");
    let escape_exists_before = escape.exists();
    let output = run(&["--new-note", path, "../escaped.md", "--content", "bad"]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        escape.exists(),
        escape_exists_before,
        "no file escapes the vault"
    );
    assert!(!tmp.path().join("escaped.md").exists());

    for rel in [
        "/absolute.md",
        ".hidden/Note.md",
        "Notes/./.hidden.md",
        "Notes/.hidden/Note.md",
        "CON.md",
    ] {
        let output = run(&["--new-note", path, rel, "--content", "bad"]);
        assert_eq!(output.status.code(), Some(2), "{rel}: {}", stdout(&output));
    }
    assert!(!tmp.path().join(".hidden/Note.md").exists());
    assert!(!tmp.path().join("Notes/.hidden.md").exists());

    let both = run(&[
        "--new-note",
        path,
        "Both.md",
        "--content",
        "x",
        "--body-file",
        "y",
    ]);
    assert_eq!(both.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&both.stderr).contains("mutually exclusive"));
    assert!(!tmp.path().join("Both.md").exists());

    let json_error = run(&["--new-note", path, "../escape.md", "--json"]);
    assert_eq!(json_error.status.code(), Some(2));
    let report: serde_json::Value = serde_json::from_str(&stdout(&json_error)).expect("json");
    assert_eq!(report["command"], "new-note");
    assert!(report["error"].as_str().is_some());
}

#[test]
fn option_names_are_not_consumed_as_missing_positional_paths() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let path = tmp.path().to_str().expect("utf8 path");
    for flag in ["--content", "--snap"] {
        let output = run(&["--new-note", path, flag, "value"]);
        assert_eq!(output.status.code(), Some(2), "{flag}: {}", stdout(&output));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("--new-note"), "{flag}: {stderr}");
        assert!(!tmp.path().join(format!("{flag}.md")).exists());
        assert!(!tmp.path().join(flag).exists());
    }
}

#[test]
fn new_note_missing_values_and_body_file_errors_exit_two_with_usage() {
    let tmp = TempVault::new(&[("Alpha.md", "one note")]);
    let path = tmp.path().to_str().expect("utf8 path");
    for args in [
        vec!["--new-note"],
        vec!["--new-note", path],
        vec!["--new-note", path, "Note.md", "--content"],
        vec!["--new-note", path, "Note.md", "--body-file"],
    ] {
        let output = run(&args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("--new-note")
                || stderr.contains("--content")
                || stderr.contains("--body-file"),
            "{args:?}: {stderr}"
        );
    }
    let missing_body = tmp.path().join("absent-body.md");
    let output = run(&[
        "--new-note",
        path,
        "Note.md",
        "--body-file",
        missing_body.to_str().expect("utf8 body"),
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stdout(&output).contains("could not read"));
    assert!(!tmp.path().join("Note.md").exists());
}

#[test]
fn export_zip_is_atomic_read_only_and_keeps_envelopes_and_attachments() {
    let tmp = TempVault::new(&[
        ("Welcome.md", "# Welcome\n\n![[pic.png]]\n"),
        ("Locked.md", LOCKED_NOTE),
    ]);
    std::fs::write(tmp.path().join("pic.png"), b"png-bytes").expect("attachment");
    std::fs::create_dir_all(tmp.path().join("empty")).expect("empty folder");
    std::fs::create_dir_all(tmp.path().join(".muninn-trash/1700000000")).expect("trash fixture");
    std::fs::write(
        tmp.path().join(".muninn-trash/1700000000/Old.md"),
        "# Deleted\n",
    )
    .expect("trashed note");
    let path = tmp.path().to_str().expect("utf8 path");
    let out = tmp.path().with_extension("backup.zip");

    let output = run(&["--export-zip", path, out.to_str().expect("utf8 out")]);
    assert_eq!(output.status.code(), Some(0), "{}", stdout(&output));
    assert!(stdout(&output).contains("exported"), "{}", stdout(&output));
    let bytes = std::fs::read(&out).expect("archive written");
    assert!(bytes.starts_with(b"PK\x03\x04"), "stored zip magic");
    let entries = muninn_ui::vault_transfer::read_archive_entries(&bytes, Some("backup.zip"))
        .expect("archive");
    let names: Vec<&str> = entries.iter().map(|entry| entry.rel.as_str()).collect();
    assert!(names.contains(&"Welcome.md"), "{names:?}");
    assert!(names.contains(&"Locked.md"), "{names:?}");
    assert!(names.contains(&"pic.png"), "{names:?}");
    assert!(names.contains(&"empty/"), "{names:?}");
    assert!(
        names.iter().all(|name| !name.starts_with(".muninn-trash")),
        "default export omits trash: {names:?}"
    );
    let locked = entries
        .iter()
        .find(|entry| entry.rel == "Locked.md")
        .expect("locked note");
    assert_eq!(locked.bytes.as_deref(), Some(LOCKED_NOTE.as_bytes()));
    let pic = entries
        .iter()
        .find(|entry| entry.rel == "pic.png")
        .expect("attachment");
    assert_eq!(pic.bytes.as_deref(), Some(b"png-bytes".as_slice()));

    // Exporting again replaces the existing output atomically (no temp left).
    let output = run(&["--export-zip", path, out.to_str().expect("utf8 out")]);
    assert_eq!(output.status.code(), Some(0), "{}", stdout(&output));
    let leftovers: Vec<String> = std::fs::read_dir(out.parent().expect("out parent"))
        .expect("list output parent")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".backup.zip.") && name.ends_with(".tmp"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "atomic temp files cleaned: {leftovers:?}"
    );
    let _ = std::fs::remove_file(&out);

    // A missing vault errors before touching an existing output.
    let old = tmp.path().with_extension("old.zip");
    std::fs::write(&old, b"keep me").expect("old output");
    let missing = tmp.path().join("not-here");
    let output = run(&[
        "--export-zip",
        missing.to_str().expect("utf8 missing"),
        old.to_str().expect("utf8 old"),
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(!missing.exists(), "--export-zip must not create a vault");
    assert_eq!(std::fs::read(&old).expect("old output kept"), b"keep me");
    let _ = std::fs::remove_file(&old);

    let missing_value = run(&["--export-zip", path]);
    assert_eq!(missing_value.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&missing_value.stderr).contains("--export-zip"));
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

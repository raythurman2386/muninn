//! X-01 session log/diagnostics and DES-03 reduced-motion tests.
//!
//! Every test uses a private XDG state home beside the temp vault so the
//! developer's real `$XDG_STATE_HOME/muninn/session.log` is untouched.

use std::fs;
use std::path::PathBuf;

use muninn_core::testing::TempVault;
use muninn_ui::{Mode, State, poll};
use rune::Tx;

/// A state whose session log lives in `vault`'s sibling `<vault>.state`.
fn state_at(vault: &TempVault) -> (State, PathBuf) {
    let home = vault.path().with_extension("state");
    let state = State::with_state_home(vault.path().to_path_buf(), home.clone());
    (state, home)
}

fn log_text(home: &std::path::Path) -> String {
    fs::read_to_string(home.join("muninn").join("session.log")).expect("session log")
}

#[test]
fn session_log_records_open_and_save_failure_without_note_bodies() {
    let secret = "TOP-SECRET-BODY-TEXT";
    let tmp = TempVault::new(&[("Alpha.md", &format!("# Alpha\n\n{secret}\n"))]);
    let (mut s, home) = state_at(&tmp);

    let startup_log = log_text(&home);
    assert!(startup_log.contains("startup"), "{startup_log}");
    assert!(startup_log.contains("notes=1"), "{startup_log}");
    assert!(
        !startup_log.contains("Alpha.md"),
        "the startup line has counts, not note paths: {startup_log}"
    );
    assert!(
        !startup_log.contains(secret),
        "note bodies never reach the log"
    );
    assert!(
        !startup_log.contains("# Alpha"),
        "note bodies never reach the log"
    );

    let id = s.vault.resolve("Alpha").expect("Alpha");
    s.load_note(id, false);
    s.editor.replace_text("edited but unmovable\n");
    // Make the note path a directory so the atomic rename fails; a real IO
    // failure is the only way to reach the save-failed branch.
    let path = s.vault.notes[id].path.clone();
    fs::remove_file(&path).expect("remove note");
    fs::create_dir(&path).expect("block path");
    s.expected_disk = None;
    assert!(!s.save_now(), "the write must fail");

    let log = log_text(&home);
    assert!(log.contains("save-failed"), "{log}");
    assert!(log.contains("Alpha.md"), "{log}");
    assert!(
        !log.contains("edited but unmovable"),
        "buffers never reach the log"
    );
    drop(s);
    drop(fs::remove_dir_all(&home));
}

#[test]
fn trace_logs_autosave_ticks() {
    let tmp = TempVault::new(&[("Alpha.md", "# Alpha\n")]);
    let (mut s, home) = state_at(&tmp);
    let id = s.vault.resolve("Alpha").expect("Alpha");
    s.load_note(id, false);
    s.set_trace(true);
    s.editor.replace_text("# Alpha\n\nchanged\n");
    assert!(s.save_now(), "the buffered text reaches disk");

    let log = log_text(&home);
    assert!(log.contains("trace enabled"), "{log}");
    assert!(log.contains("autosave Alpha.md"), "{log}");
    drop(s);
    drop(fs::remove_dir_all(&home));
}

/// Every overlapping pair of drawn node rects, notes and tag nodes both.
fn drawn_overlaps(s: &State) -> Vec<(usize, usize)> {
    let nodes: Vec<(usize, [f32; 2], [f32; 2])> = s
        .visible_nodes()
        .into_iter()
        .filter_map(|id| muninn_ui::node_footprint(s, id).map(|(pos, size)| (id, pos, size)))
        .collect();
    let mut out = Vec::new();
    for (i, &(id_a, pos_a, size_a)) in nodes.iter().enumerate() {
        for &(id_b, pos_b, size_b) in &nodes[i + 1..] {
            let gap_x = (pos_a[0] - pos_b[0]).abs() - (size_a[0] + size_b[0]) / 2.0;
            let gap_y = (pos_a[1] - pos_b[1]).abs() - (size_a[1] + size_b[1]) / 2.0;
            if gap_x.max(gap_y) < 0.0 {
                out.push((id_a, id_b));
            }
        }
    }
    out
}

#[test]
fn reduced_motion_settles_the_graph_instead_of_freezing_the_seeds() {
    let tmp = TempVault::new(&[
        ("Alpha.md", "[[Beta]]"),
        ("Beta.md", "[[Gamma]]"),
        ("Gamma.md", "[[Alpha]]"),
    ]);
    let (mut s, home) = state_at(&tmp);
    s.reduced_motion_env = true;
    s.set_mode(Mode::Graph);
    assert_eq!(s.graph.heat, 1.0, "entering the graph reheats it");
    let seeds: Vec<[f32; 2]> = s.graph.nodes.iter().map(|node| node.pos).collect();
    let mut tx = Tx::default();
    let mut moved = false;
    let mut t = 0.0;
    let mut last = seeds.clone();
    let mut quiet = 0;
    // #429: reduced motion settles in quiet batches and does not paint the
    // motion, so poll reports only the landing frame. Wait for both that frame
    // and a genuinely quiet layout (heat zero and thirty still polls), not just
    // heat reaching zero: a small vault can reach zero heat with a few
    // sub-pixel steps still owed.
    for _ in 0..600 {
        t += 1.0 / 60.0;
        moved |= poll(&mut s, t, &mut tx);
        let now: Vec<[f32; 2]> = s.graph.nodes.iter().map(|node| node.pos).collect();
        if s.graph.heat == 0.0 && now == last {
            quiet += 1;
            if quiet == 30 {
                break;
            }
        } else {
            quiet = 0;
        }
        last = now;
    }
    let settled: Vec<[f32; 2]> = s.graph.nodes.iter().map(|node| node.pos).collect();
    assert!(moved, "the landing frame must report a change to paint");
    assert_ne!(
        settled, seeds,
        "reduced motion settles the graph instead of freezing the seeds"
    );
    assert_eq!(s.graph.heat, 0.0, "the quiet settle runs heat to zero");
    assert!(
        drawn_overlaps(&s).is_empty(),
        "drawn nodes still overlap after settling: {:?}",
        drawn_overlaps(&s)
    );

    // It then stays still: thirty quiet polls in a row move nothing and report
    // no visible change (the wake that finished the settle stops asking).
    for _ in 0..30 {
        t += 1.0 / 60.0;
        assert!(
            !poll(&mut s, t, &mut tx),
            "a dormant reduced-motion graph must not report a change"
        );
    }
    let held: Vec<[f32; 2]> = s.graph.nodes.iter().map(|node| node.pos).collect();
    assert_eq!(held, settled, "a settled graph never moves again");

    // The same layout still animates when reduced motion is off: a reheat
    // moves it before it settles again.
    s.reduced_motion_env = false;
    s.graph.reheat();
    let before: Vec<[f32; 2]> = s.graph.nodes.iter().map(|node| node.pos).collect();
    for _ in 0..5 {
        t += 1.0 / 60.0;
        poll(&mut s, t, &mut tx);
    }
    let after: Vec<[f32; 2]> = s.graph.nodes.iter().map(|node| node.pos).collect();
    assert_ne!(before, after, "the normal layout still steps");
    drop(s);
    drop(fs::remove_dir_all(&home));
}

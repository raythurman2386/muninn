//! Board slice 7: autosave and the board watcher.
//!
//! - **Autosave.** An open board with unsaved drawing is written once it has
//!   rested for the autosave delay (at least `doc_sync::AUTOSAVE_MIN`; a board
//!   file can be megabytes), or at most every `doc_sync::AUTOSAVE_MAX_AGE`
//!   while it keeps changing. It goes through the same guarded, atomic save
//!   as `⌘S` (`State::save_board`), so a file that another app changed or
//!   removed is never written over: the save is refused and the conflict bar
//!   (Keep mine / Save copy / Load theirs) decides. A move drag, a drawing
//!   drag or an open text editor is never saved half-way. A failed save is not
//!   retried on its own; the bar or `⌘S` does that. `"board_autosave":
//!   false` in `settings.json` turns it off (`⌘S` and the quit save remain).
//! - **Watcher.** Every `WATCH_INTERVAL` while Board is showing, each listed
//!   board's file metadata (modified time and length; no contents) is
//!   compared with the last look. The open board, when it changed: a clean
//!   board is re-read (the view stays; a write that only echoes Muninn's own
//!   bytes is skipped by its fingerprint, and one that only reformats the
//!   file is skipped by comparing the board it holds), and a board with
//!   unsaved drawing is flagged, never dropped (the s4 rules). Any other
//!   changed board has its list entry re-read. New and removed boards come
//!   from the vault watcher, whose folder times change then.

#[cfg(feature = "native")]
use std::collections::BTreeMap;
use std::path::Path;
#[cfg(feature = "native")]
use std::path::PathBuf;

use crate::board_view::BoardStatus;
#[cfg(feature = "native")]
use crate::doc_sync::file_state;
use crate::doc_sync::{AUTOSAVE_MAX_AGE, AUTOSAVE_MIN, DiskRule, Rest};
#[cfg(feature = "native")]
use crate::watch::FileState;
use crate::{Mode, State};

impl State {
    /// What a watcher may do with the open board, if one is open, when its
    /// file changed on disk. Both watchers (the board watcher and the vault
    /// watcher's `refresh_boards`) ask this, so they cannot drift apart.
    /// Unsaved drawing, or text typed into the editor and not committed, is
    /// flagged; a gesture, a draft or an open editor with nothing typed waits.
    pub(crate) fn open_board_disk_rule(&self) -> Option<DiskRule> {
        let open = self.board_open.as_ref()?;
        Some(DiskRule::of(
            open.dirty() || self.board_text_pending().is_some(),
            open.edit.gesture.is_some() || open.draft.is_some() || self.board_text.is_some(),
        ))
    }

    /// Per frame: autosave the open board once its drawing has rested.
    /// `true` when the status line changed (saved or failed).
    pub(crate) fn board_autosave_tick(&mut self, t: f64) -> bool {
        // Never write across a sync batch: the run may be applying files.
        if self.sync_is_running() {
            return false;
        }
        let delay = self.autosave_delay().max(AUTOSAVE_MIN);
        let busy = self.board_text.is_some() || !self.settings.board_autosave;
        let Some(open) = &self.board_open else {
            self.board_autosave_wait = None;
            return false;
        };
        if open.status != BoardStatus::Unsaved
            || open.conflict.is_some()
            || open.edit.gesture.is_some()
            || open.draft.is_some()
            || busy
        {
            // Pending until the gesture ends; a new change restarts the rest.
            if open.status != BoardStatus::Unsaved || open.conflict.is_some() {
                self.board_autosave_wait = None;
            }
            return false;
        }
        let generation = open.generation;
        if Rest::wait(
            &mut self.board_autosave_wait,
            generation,
            t,
            delay,
            AUTOSAVE_MAX_AGE,
        )
        .is_some()
        {
            return false;
        }
        self.board_autosave_wait = None;
        let saved = self.save_board();
        self.log_event(
            "board",
            if saved {
                "autosaved"
            } else {
                "autosave refused; kept unsaved"
            },
        );
        true
    }

    /// Per frame, every `WATCH_INTERVAL` on Board: notice boards another app
    /// changed. `true` when something on screen changed.
    ///
    /// native: there is no file watcher in a browser build; slice 5's source
    /// seam is where a web change signal will arrive.
    #[cfg(feature = "native")]
    pub(crate) fn board_watch_tick(&mut self, t: f64) -> bool {
        // Never reload across a sync batch: the run may be applying files.
        if self.sync_is_running() {
            return false;
        }
        if self.mode != Mode::Board {
            return false;
        }
        if t - self.last_board_watch < crate::state::WATCH_INTERVAL {
            return false;
        }
        self.last_board_watch = t;
        let mut paths: Vec<PathBuf> = self.boards.iter().map(|b| b.file.path.clone()).collect();
        if let Some(open) = &self.board_open
            && !paths.contains(&open.path)
        {
            paths.push(open.path.clone());
        }
        let now: BTreeMap<PathBuf, Option<FileState>> = paths
            .into_iter()
            .map(|p| {
                let state = file_state(&p);
                (p, state)
            })
            .collect();
        let before = std::mem::replace(&mut self.board_stats, now);
        let open_path = self.board_open.as_ref().map(|open| open.path.clone());
        // Other boards: changed since the last look. The open board also on
        // the first look (it may have changed since it was read; its
        // fingerprint makes that check cheap to get right).
        let changed: Vec<PathBuf> = self
            .board_stats
            .iter()
            .filter(|(path, state)| match before.get(*path) {
                Some(old) => old != *state,
                None => open_path.as_ref() == Some(*path),
            })
            .map(|(path, _)| path.clone())
            .collect();
        // #41 review GK2: text typed into the open editor and not committed
        // yet is unsaved work too, so their change raises the conflict; and
        // an open editor is never reloaded under, even with nothing typed
        // (its commit would write the old text over theirs).
        let rule = self.open_board_disk_rule();
        let mut visible = false;
        for path in changed {
            let open = self.board_open.as_mut().filter(|open| open.path == path);
            if let Some(open) = open {
                if rule == Some(DiskRule::Flag) {
                    let was = open.conflict;
                    open.check_disk();
                    if open.conflict != was {
                        self.log_event("watch", "open board changed on disk; kept unsaved");
                        visible = true;
                    }
                    continue;
                }
                if rule == Some(DiskRule::Later) {
                    // Look again next time, once the gesture is over or the
                    // editor has closed.
                    self.board_stats.remove(&path);
                    continue;
                }
                let reloaded = open.reload_from_watcher();
                if reloaded {
                    self.log_event("watch", "reloaded the open board");
                    self.refresh_board_summary(&path);
                    visible = true;
                }
                continue;
            }
            self.refresh_board_summary(&path);
            visible = true;
        }
        visible
    }

    #[cfg(not(feature = "native"))]
    pub(crate) fn board_watch_tick(&mut self, _t: f64) -> bool {
        false
    }

    /// When the next poll is needed for slice 7's timed work, so a resting
    /// window (which polls only at a wake it asked for) still runs it: soon
    /// while an autosave, a recovery copy or a settings write is pending,
    /// and at the watcher's next look while Board shows.
    pub(crate) fn board_wake(&self, t: f64) -> Option<std::time::Duration> {
        const PENDING: f64 = 0.25;
        // An unsaved board that autosave or the recovery copy has yet to
        // reach counts from its first change, before either has started its
        // wait (a key's change lands after this frame's poll).
        let unwritten = self.board_open.as_ref().is_some_and(|open| {
            let autosave = self.settings.board_autosave
                && open.status == BoardStatus::Unsaved
                && open.conflict.is_none();
            let copy = open.dirty() && open.recovered_at != Some(open.generation);
            autosave || copy
        });
        let pending = unwritten
            || self.board_autosave_wait.is_some()
            || self.board_recovery_wait.is_some()
            || self.settings_due.is_some();
        let watch = (self.mode == Mode::Board && !self.sync_is_running())
            .then(|| (crate::state::WATCH_INTERVAL - (t - self.last_board_watch)).max(0.0));
        let next = match (pending.then_some(PENDING), watch) {
            (Some(a), Some(b)) => a.min(b),
            (a, b) => a.or(b)?,
        };
        Some(std::time::Duration::from_secs_f64(next))
    }

    /// After Muninn itself wrote `path`: the board watcher and the vault
    /// watcher's folder time take the new state as theirs, so Muninn's own
    /// save is not mistaken for another app's (and does not rescan the vault).
    #[cfg(feature = "native")]
    pub(crate) fn board_written(&mut self, path: &Path) {
        // Taken even when the list did not hold the entry yet (a board the
        // walk skips, one added since the last look): the next look must
        // compare the file with what this save wrote, not report a change and
        // try to re-read it.
        self.board_stats
            .insert(path.to_path_buf(), file_state(path));
        let Some(parent) = path.parent() else {
            return;
        };
        let rel = parent
            .strip_prefix(&self.vault.root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .ok();
        // The folder stamp comes from the vault's own store, exactly as the
        // watcher snapshot read it: a native folder still gets the filesystem
        // mtime, and a logical store's per-write stamp is honored without
        // falling back to `std::fs` on a path that is not a real directory.
        let store = self.vault.store();
        // Only a folder the snapshot already carries: adding one it does not
        // (a folder the last vault scan has not seen) would itself read as a
        // change to the vault watcher.
        if let (Some(rel), Some(watched)) = (rel, self.watched.as_mut())
            && watched.dirs.contains_key(&rel)
        {
            let mtime = store.metadata(parent).ok().and_then(|meta| meta.modified);
            watched.dirs.insert(rel, mtime);
        }
    }

    #[cfg(not(feature = "native"))]
    pub(crate) fn board_written(&mut self, _path: &Path) {}
}

#[cfg(all(test, feature = "native"))]
mod tests {
    use super::*;
    use std::io;
    use std::sync::Arc;
    use std::time::{Duration, SystemTime};

    use muninn_core::testing::TempVault;
    use muninn_core::{
        EntryKind, MemoryStore, StoreCapabilities, StoreEntry, StoreMeta, VaultStore,
    };

    const BOARD: &str =
        r#"{"type":"excalidraw","version":2,"elements":[],"appState":{},"files":{}}"#;
    const DIR_STAMP: Duration = Duration::from_secs(1_700_000_000);

    /// A logical store whose folders carry a real logical stamp, so the test
    /// can tell a store metadata read from a failed host `fs::metadata`.
    struct StampedDirs(MemoryStore);

    impl VaultStore for StampedDirs {
        fn root(&self) -> &Path {
            self.0.root()
        }

        fn capabilities(&self) -> StoreCapabilities {
            self.0.capabilities()
        }

        fn read_to_string(&self, path: &Path) -> io::Result<String> {
            self.0.read_to_string(path)
        }

        fn read_bytes(&self, path: &Path) -> io::Result<Vec<u8>> {
            VaultStore::read_bytes(&self.0, path)
        }

        fn write_atomic(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            self.0.write_atomic(path, bytes)
        }

        fn create_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
            self.0.create_new(path, bytes)
        }

        fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
            self.0.rename(from, to)
        }

        fn remove_file(&self, path: &Path) -> io::Result<()> {
            self.0.remove_file(path)
        }

        fn create_dir(&self, path: &Path) -> io::Result<()> {
            self.0.create_dir(path)
        }

        fn create_dir_all(&self, path: &Path) -> io::Result<()> {
            self.0.create_dir_all(path)
        }

        fn remove_dir(&self, path: &Path) -> io::Result<()> {
            self.0.remove_dir(path)
        }

        fn remove_dir_all(&self, path: &Path) -> io::Result<()> {
            self.0.remove_dir_all(path)
        }

        fn read_dir(&self, path: &Path) -> io::Result<Vec<StoreEntry>> {
            self.0.read_dir(path)
        }

        fn metadata(&self, path: &Path) -> io::Result<StoreMeta> {
            let mut meta = self.0.metadata(path)?;
            if meta.kind == EntryKind::Dir {
                meta.modified = Some(SystemTime::UNIX_EPOCH + DIR_STAMP);
            }
            Ok(meta)
        }

        fn symlink_metadata(&self, path: &Path) -> io::Result<StoreMeta> {
            self.metadata(path)
        }

        fn same_file(&self, a: &Path, b: &Path) -> bool {
            self.0.same_file(a, b)
        }

        fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
            self.0.canonicalize(path)
        }
    }

    #[test]
    fn board_written_takes_the_parent_stamp_from_a_logical_store() {
        let vault = TempVault::new(&[("Home.md", "# Home\n")]);
        let home = TempVault::new(&[]);
        let mut state =
            State::with_state_home(vault.path().to_path_buf(), home.path().to_path_buf());
        let root = PathBuf::from("/board-logical");
        let inner = MemoryStore::new(&root);
        inner.put_file("Home.md", b"# Home\n");
        inner.put_file("Work/Board.excalidraw", BOARD.as_bytes());
        let store: Arc<dyn VaultStore> = Arc::new(StampedDirs(inner));
        state.install_store(store).expect("logical store installs");
        state.refresh_watch();
        let expected = Some(SystemTime::UNIX_EPOCH + DIR_STAMP);
        assert_eq!(
            state.watched.as_ref().expect("snapshot").dirs.get("Work"),
            Some(&expected),
            "the snapshot read the logical folder stamp"
        );

        // Move the snapshot's stored stamp away, then let `board_written`
        // refresh it from the store.
        state
            .watched
            .as_mut()
            .expect("snapshot")
            .dirs
            .insert("Work".to_owned(), None);
        let board = root.join("Work/Board.excalidraw");
        state.board_written(&board);
        assert_eq!(
            state.watched.as_ref().expect("snapshot").dirs.get("Work"),
            Some(&expected),
            "board_written refreshed the folder through the store"
        );
        assert!(
            state.board_stats.contains_key(&board),
            "the written board state was recorded"
        );
    }

    #[test]
    fn board_wake_drops_the_expired_watcher_deadline_during_sync() {
        let vault = TempVault::new(&[("Home.md", "# Home\n")]);
        let home = muninn_core::testing::TempVault::new(&[]);
        let mut state =
            State::with_state_home(vault.path().to_path_buf(), home.path().to_path_buf());
        state.mode = Mode::Board;
        assert_eq!(
            state.board_wake(100.0),
            Some(Duration::ZERO),
            "an expired watcher wakes immediately while idle"
        );
        state.web_sync.phase = crate::web_sync::WebSyncPhase::Running;
        assert_eq!(
            state.board_wake(100.0),
            None,
            "the watcher deadline is suppressed while sync runs"
        );
    }
}

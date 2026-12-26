//! The Board page (`Mode::Board`): the vault's `.excalidraw` boards and the
//! board canvas.
//!
//! The page lists the boards found on disk with their element counts (read
//! through `muninn_core::Board`). Picking one opens it on a canvas
//! ([`BoardScene`]) with a pan and zoom camera ([`BoardCam`]). Drawing tools
//! and saving are in `board_tools.rs` (slice 4); select, move, delete and
//! undo come in slice 5, text in slice 6, autosave and the watcher in slice 7.
//!
//! Camera behaviour:
//!
//! - A board opens fitted to its content, unless it was open earlier in the
//!   session (its view is remembered per board) or it is the board restored
//!   from the last session (its view is in `settings.json`, never in the file).
//! - Switching modes and coming back keeps the open board and its view. The
//!   file is re-read from disk on the way back in (unless it has unsaved
//!   drawing, which stays as it is), and the view stays put.
//! - Restarting reopens the last board at the view it had when settings were
//!   last saved: on a board pick, a drag or key gesture, a fit, a mode switch
//!   and on close. A plain wheel zoom is saved by the next of those.
//!   A board is only remembered once a frame has drawn it, so one that
//!   cannot be drawn is not reopened on the next launch.
//! - While the view has never been touched, a canvas resize refits it.

use std::path::{Path, PathBuf};

use muninn_core::{Board, BoardFile};
use muninn_i18n::{
    Key as TextKey, board_canvas as canvas_label, board_could_not_read, board_kept_as_is, boards,
    elements, linked_note_hint, not_saved, t, unsaved_saves,
};
use rune::{
    Align, Color, Cursor, Drag, El, KeyEvent, MagnifyEvent, Phase, PointerButton, ScrollSpec,
    TextStyle, Tx, WheelEvent, canvas, col, el, icon, row, spacer, text,
};
use rune_kit::Kit;
use rune_theme_opencode::icons as ic;

use crate::board_camera::{BoardCam, BoardView, KEY_PAN, KEY_ZOOM, WHEEL_IN, WHEEL_OUT};
use crate::board_tools::{self, Draft, fingerprint};
use crate::doc_sync::{DiskRule, conflict_bar, disk_conflict};
use crate::{BoardScene, Mode, State};

/// A process-wide serial for [`BoardScene`] replacements. The canvas memo uses
/// it instead of cloning the shape every frame; a unique value also stops a
/// reopened board from reusing the previous board's cached canvas.
static SCENE_SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_scene_rev() -> u64 {
    SCENE_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The unsaved indicator on Board and the Kanban page, with the platform's
/// save chord.
pub(crate) fn unsaved_label() -> String {
    let chord = if cfg!(target_os = "macos") {
        "⌘S"
    } else {
        "Ctrl+S"
    };
    unsaved_saves(chord)
}

/// Whether the open board's drawing is on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BoardStatus {
    /// As loaded; nothing drawn yet.
    Clean,
    /// Drawn on since the last save.
    Unsaved,
    /// The last save wrote everything.
    Saved,
    /// The last save was refused or failed; the drawing is still in memory.
    Failed(String),
}

/// Why the open board's file no longer matches its unsaved drawing (#38
/// review B1/B2): the shared [`DocConflict`](crate::DocConflict).
pub type BoardConflict = crate::doc_sync::DocConflict;

/// The board on the canvas: its drawing and camera.
pub struct OpenBoard {
    pub path: PathBuf,
    /// The vault the board was opened from; it is only ever saved back there.
    pub vault_root: PathBuf,
    /// The board as loaded plus what was drawn on it, or `None` when the file
    /// could not be read (then it is never written).
    pub model: Option<Board>,
    /// Fingerprint of the file's bytes as last read or written.
    pub disk: Option<u64>,
    pub status: BoardStatus,
    /// Set while the drawing is unsaved and the file changed or vanished.
    pub conflict: Option<BoardConflict>,
    /// Bumped on every change to the model, so the recovery copy is only
    /// rewritten when there is something new in it.
    pub(crate) generation: u64,
    /// The generation last written to the recovery copy, if one exists.
    pub(crate) recovered_at: Option<u64>,
    /// The element being drawn, if a drag with a tool is under way.
    pub draft: Option<Draft>,
    /// The drawing, or why the file could not be read.
    pub scene: Result<BoardScene, String>,
    /// Bumped whenever `scene` is replaced, so the canvas's memo rebuilds for
    /// the new drawing (and not for a camera move).
    pub(crate) scene_rev: u64,
    pub cam: BoardCam,
    /// The canvas size in points, from the last layout.
    pub canvas: [f32; 2],
    /// Fit once the canvas has a size (a first open with no stored view).
    pub needs_fit: bool,
    /// The view has not been moved by the user since its fit, so a resize
    /// refits it.
    pub auto_fit: bool,
    view_at_press: BoardView,
    /// How far the board is from being remembered for the next launch (see
    /// [`Shown`]). A board is only written to `settings.json` once a frame
    /// has drawn it, so a board that crashes on its first draw is not
    /// reopened on every launch.
    shown: Shown,
    /// Selection, gesture and undo history (slice 5).
    pub edit: crate::BoardEdit,
    /// The session this board was restored from, kept until a frame has
    /// shown it (during the startup scan, or while the app stays in another
    /// mode) so a settings write or quit then does not forget it.
    restored: Option<BoardSession>,
}

/// Steps from opening a board to remembering it for the next launch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Shown {
    /// No frame has drawn it yet.
    Not,
    /// A frame drew it (its canvas reported where it was drawn).
    Drawn,
    /// The frame after that one started: the draw finished without a panic.
    Survived,
    /// Written to `settings.json`.
    Remembered,
}

impl OpenBoard {
    fn load(path: PathBuf, view: Option<BoardView>, vault_root: PathBuf) -> OpenBoard {
        let (model, disk, scene) = read_board(&path);
        let (origin, size) = world_of(&scene);
        OpenBoard {
            path,
            vault_root,
            model,
            disk,
            status: BoardStatus::Clean,
            conflict: None,
            generation: 0,
            recovered_at: None,
            draft: None,
            scene_rev: next_scene_rev(),
            scene,
            cam: BoardCam::new(view.unwrap_or_default(), origin, size),
            canvas: [0.0; 2],
            needs_fit: view.is_none(),
            auto_fit: view.is_none(),
            view_at_press: view.unwrap_or_default(),
            shown: Shown::Not,
            edit: crate::BoardEdit::default(),
            restored: None,
        }
    }

    /// Re-read the file and keep the view where it is. Unsaved drawing is
    /// kept instead: the file is not read over it. `true` when the file held a
    /// different board and the drawing on screen was rebuilt from it.
    fn reload(&mut self) -> bool {
        if self.dirty() {
            return false;
        }
        let disk = self.disk;
        let text = crate::doc_sync::read_text(&self.path).ok();
        // The file still holds the bytes Muninn loaded or last wrote (the
        // watcher saw Muninn's own save): nothing to re-read, and no refit or
        // history reset under the user's feet.
        if disk.is_some() && text.as_deref().map(fingerprint) == disk {
            return false;
        }
        // The bytes differ but the board does not: another writer (a sync
        // client, Excalidraw saving the same drawing, a reformat) rewrote the
        // file without changing what it holds. Take its bytes as the ones
        // Muninn last read and leave the drawing, the history, the selection
        // and the view alone; re-reading here rebuilt the whole board, which
        // looked for a frame like it had just been loaded again.
        if let Some(text) = &text
            && self.holds_same_board(text)
        {
            self.disk = Some(fingerprint(text));
            return false;
        }
        (self.model, self.disk, self.scene) = read_board(&self.path);
        self.scene_rev = next_scene_rev();
        self.status = BoardStatus::Clean;
        self.conflict = None;
        // Undo steps name elements by id; once another app has changed the
        // file they could put back states over its edits, so they go.
        if self.disk != disk {
            self.edit = crate::BoardEdit::default();
        }
        self.prune_selection();
        let (origin, size) = world_of(&self.scene);
        self.cam.rebase(origin, size);
        if self.auto_fit {
            self.fit();
        }
        true
    }

    /// The board watcher saw the file change (slice 7): re-read it as
    /// [`OpenBoard::reload`] does, unless it has unsaved drawing. `true` when
    /// the board on screen changed (a rewrite that kept the drawing is not a
    /// reload and does not wake the window).
    #[cfg(feature = "native")]
    pub(crate) fn reload_from_watcher(&mut self) -> bool {
        self.reload()
    }

    /// Whether `text` holds the board Muninn already has in memory, however it
    /// is written out: the board itself, not its bytes. Used so a writer that
    /// only reformats the file is not mistaken for one that changed the board.
    fn holds_same_board(&self, text: &str) -> bool {
        let Some(model) = &self.model else {
            return false;
        };
        Board::from_json(text).is_ok_and(|read| read.to_json() == model.to_json())
    }

    /// Centre the content in the canvas (deferred until the canvas has a size).
    pub fn fit(&mut self) {
        let Some(target) = self.fit_target() else {
            self.needs_fit = true;
            return;
        };
        self.cam.set(target);
        self.needs_fit = false;
    }

    /// The view that fits the drawing in the canvas, or `None` until the canvas
    /// has a size. A key, a button or an empty-canvas click glides to it.
    #[must_use]
    fn fit_target(&self) -> Option<BoardView> {
        if self.canvas[0] < 1.0 || self.canvas[1] < 1.0 {
            return None;
        }
        let bounds = self.scene.as_ref().ok().and_then(|s| s.bounds);
        Some(BoardView::fitted(bounds, self.canvas))
    }

    fn centre(&self) -> [f32; 2] {
        [self.canvas[0] / 2.0, self.canvas[1] / 2.0]
    }

    /// Unsaved drawing, including a save that failed.
    #[must_use]
    pub fn dirty(&self) -> bool {
        matches!(self.status, BoardStatus::Unsaved | BoardStatus::Failed(_))
    }

    /// Compare the file with what Muninn last read or wrote, and flag the
    /// unsaved drawing when it changed or vanished (cleared when it is back).
    pub(crate) fn check_disk(&mut self) {
        let disk = self.disk;
        self.conflict = disk_conflict(
            &self.path,
            |text| Some(fingerprint(text)) == disk,
            self.conflict,
        );
    }

    /// A board opened from a recovered drawing rather than its file (#38
    /// review B2): unsaved, and flagged when the file is gone or holds
    /// something else, so writing over it is always an explicit Keep mine.
    pub(crate) fn recovered(path: PathBuf, model: Board, vault_root: PathBuf) -> OpenBoard {
        let on_disk = crate::doc_sync::read_text(&path).ok();
        let same = on_disk.as_deref() == Some(model.to_json().as_str());
        let disk = on_disk.as_deref().filter(|_| same).map(fingerprint);
        let conflict = match on_disk {
            None => Some(BoardConflict::Missing),
            Some(_) if !same => Some(BoardConflict::Changed),
            Some(_) => None,
        };
        let scene = Ok(BoardScene::build(&model));
        let (origin, size) = world_of(&scene);
        let mut open = OpenBoard {
            path,
            vault_root,
            model: Some(model),
            disk: None,
            status: if same {
                BoardStatus::Clean
            } else {
                BoardStatus::Unsaved
            },
            conflict,
            generation: 0,
            recovered_at: Some(0),
            edit: crate::BoardEdit::default(),
            draft: None,
            scene_rev: next_scene_rev(),
            scene,
            cam: BoardCam::new(BoardView::default(), origin, size),
            canvas: [0.0; 2],
            needs_fit: true,
            auto_fit: false,
            view_at_press: BoardView::default(),
            shown: Shown::Not,
            restored: None,
        };
        // A Changed board keeps the file's fingerprint unknown: a plain save
        // is refused and the conflict bar decides.
        open.disk = disk;
        open
    }

    /// Redraw after the model changed, keeping the view (its eye and zoom
    /// are scene units, so the world element's new extent does not move it).
    pub(crate) fn rebuild(&mut self) {
        self.generation += 1;
        if let Some(model) = &self.model {
            self.scene = Ok(BoardScene::build(model));
            self.scene_rev = next_scene_rev();
            let (origin, size) = world_of(&self.scene);
            self.cam.rebase(origin, size);
        }
    }
}

/// Read a board file once: the model, the bytes' fingerprint and the scene.
fn read_board(path: &Path) -> (Option<Board>, Option<u64>, Result<BoardScene, String>) {
    let text = match crate::doc_sync::read_text(path) {
        Ok(text) => text,
        Err(e) => return (None, None, Err(e.to_string())),
    };
    match Board::from_json(&text) {
        Ok(board) => {
            let scene = BoardScene::build(&board);
            (Some(board), Some(fingerprint(&text)), Ok(scene))
        }
        Err(e) => (None, Some(fingerprint(&text)), Err(e.to_string())),
    }
}

fn world_of(scene: &Result<BoardScene, String>) -> ([f32; 2], [f32; 2]) {
    scene
        .as_ref()
        .map_or(([0.0; 2], [1.0; 2]), |s| (s.origin, s.size))
}

/// The board to reopen after a restart, as saved in `settings.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct BoardSession {
    /// Vault-relative path with `/` separators.
    pub rel: String,
    pub view: Option<BoardView>,
}

/// One board in the vault, as last read from disk.
#[derive(Clone, Debug, PartialEq)]
pub struct BoardSummary {
    pub file: BoardFile,
    /// Live (drawn) elements and how many of all elements Muninn keeps as-is
    /// because it does not model their type, or why the file could not be read.
    pub counts: Result<BoardCounts, String>,
}

/// Element counts for [`BoardSummary`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoardCounts {
    pub live: usize,
    pub raw: usize,
}

impl BoardCounts {
    fn of(board: &Board) -> BoardCounts {
        BoardCounts {
            live: board.live_elements().count(),
            raw: board
                .elements
                .iter()
                .filter(|e| e.shape().is_none())
                .count(),
        }
    }
}

impl BoardSummary {
    fn read(file: BoardFile) -> BoardSummary {
        // #240 (slice 6b): read through the vault store (`doc_sync::read_text`),
        // like `read_board` — a browser build reads the board's bytes from its
        // OPFS mirror, and a native vault's registered store is the same
        // `fs::read_to_string` `Board::load` used.
        let counts = crate::doc_sync::read_text(&file.path)
            .map_err(|e| e.to_string())
            .and_then(|text| Board::from_json(&text).map_err(|e| e.to_string()))
            .map(|board| BoardCounts::of(&board));
        BoardSummary { file, counts }
    }

    /// `12 elements`, `1 element · 2 kept as-is`, or the read error.
    #[must_use]
    pub fn detail(&self) -> String {
        match &self.counts {
            Ok(c) if c.raw == 0 => elements(c.live),
            Ok(c) => board_kept_as_is(&elements(c.live), c.raw),
            Err(e) => board_could_not_read(e),
        }
    }
}

impl State {
    /// Re-read the vault's boards from disk. The file is the source of truth,
    /// so this runs on entering Board mode and after a vault reload rather
    /// than caching across sessions. A selection whose file is gone clears.
    pub fn refresh_boards(&mut self) {
        self.relist_boards();
        // #38 review B1: unsaved drawing is never dropped. Its file may have
        // been removed, renamed or changed meanwhile; the board stays open,
        // flagged, until the user saves it somewhere or discards it.
        //
        // #41 review GK2b: the same rule as the board watcher. An atomic save
        // by another app (temp file + rename) changes the folder's time, so
        // this vault-watcher path sees it first: typed, uncommitted text is
        // unsaved work (flag, never reload), and an open editor with nothing
        // typed is not reloaded under (the board watcher looks again once
        // it closes).
        match self.open_board_disk_rule() {
            Some(DiskRule::Flag) => {
                if let Some(open) = &mut self.board_open {
                    let was = open.conflict;
                    open.check_disk();
                    let flagged = open.conflict != was;
                    self.board_selected = Some(open.path.clone());
                    if flagged {
                        self.log_event("watch", "open board changed on disk; kept unsaved");
                    }
                }
                return;
            }
            Some(DiskRule::Later) => {
                if let Some(open) = &self.board_open {
                    let path = open.path.clone();
                    self.board_stats.remove(&path);
                    self.board_selected = Some(path);
                }
                return;
            }
            Some(DiskRule::Reload) | None => {}
        }
        if let Some(path) = &self.board_selected
            && !self.boards.iter().any(|b| &b.file.path == path)
        {
            self.board_selected = None;
        }
        match (&self.board_selected, &mut self.board_open) {
            (Some(path), Some(open)) if &open.path == path => {
                // Coming back to the board re-reads it, unless it has unsaved
                // drawing (the view stays); the reply is for the watcher.
                open.reload();
            }
            (Some(path), _) => {
                let path = path.clone();
                let view = self.board_views.get(&path).copied();
                self.board_open = Some(OpenBoard::load(path, view, self.vault.root.clone()));
            }
            (None, _) => self.board_open = None,
        }
        if self.board_selected.is_none()
            && let Some(session) = self.board_restore.take()
            && let Some(b) = self.boards.iter().find(|b| b.file.rel == session.rel)
        {
            let path = b.file.path.clone();
            self.board_selected = Some(path.clone());
            let mut open = OpenBoard::load(path, session.view, self.vault.root.clone());
            open.restored = Some(session);
            self.board_open = Some(open);
        }
    }

    /// Slice 7: list the vault's board files for the sidebar (a folder walk;
    /// nothing is parsed).
    pub(crate) fn list_sidebar_boards(&mut self) {
        self.sidebar_boards = self.vault.boards();
    }

    /// Slice 7: open a board from outside Board mode (the sidebar's Boards
    /// section, a note's `![[Board.excalidraw]]` embed): switch to Board and
    /// pick it, as a click in Board's own list does.
    pub fn open_board_at(&mut self, path: PathBuf) {
        // #439: a board picked from the Vault index enters Board, so the page
        // does not stay behind the canvas.
        self.close_vault_index();
        self.set_mode(Mode::Board);
        if self.mode == Mode::Board {
            self.select_board(path);
        }
    }

    /// Re-read the board list only; the open board is left as it is.
    pub(crate) fn relist_boards(&mut self) {
        self.boards = self
            .vault
            .boards()
            .into_iter()
            .map(BoardSummary::read)
            .collect();
        self.sidebar_boards = self.boards.iter().map(|b| b.file.clone()).collect();
        // #188: the picker reads the same list; keep its highlight on a row (or
        // the New board footer) when boards went away.
        if let Some(at) = self.board_picker {
            self.board_picker = Some(at.min(self.boards.len()));
        }
        // Slice 7: the board watcher's baseline is the files as just read.
        self.board_stats = self
            .boards
            .iter()
            .map(|b| {
                (
                    b.file.path.clone(),
                    crate::doc_sync::file_state(&b.file.path),
                )
            })
            .collect();
    }

    /// Per frame: remember the open board for the next launch once a frame
    /// has drawn it and the next frame has begun, so the draw finished.
    /// Returns true when settings were written (nothing visible changed).
    pub(crate) fn board_shown_tick(&mut self, tx: &mut Tx) -> bool {
        let Some(open) = &mut self.board_open else {
            return false;
        };
        match open.shown {
            Shown::Drawn => {
                open.shown = Shown::Survived;
                tx.wake_after(std::time::Duration::from_millis(16));
                false
            }
            Shown::Survived => {
                open.shown = Shown::Remembered;
                open.restored = None;
                self.save_settings();
                true
            }
            Shown::Not | Shown::Remembered => false,
        }
    }

    /// Re-read one board's list entry (its counts) after a save.
    pub(crate) fn refresh_board_summary(&mut self, path: &Path) {
        if let Some(b) = self.boards.iter_mut().find(|b| b.file.path == path) {
            *b = BoardSummary::read(b.file.clone());
        }
    }

    /// Slice 7: after Muninn saved the open board, its list entry is counted
    /// from the drawing in memory, not by parsing the file it just wrote.
    pub(crate) fn summarise_open_board(&mut self) {
        let Some(open) = &self.board_open else {
            return;
        };
        let Some(model) = &open.model else {
            return;
        };
        if let Some(b) = self.boards.iter_mut().find(|b| b.file.path == open.path) {
            b.counts = Ok(BoardCounts::of(model));
        }
    }

    /// Select a listed board by its absolute path (`BoardFile::path`) and
    /// open it on the canvas. Picking the board that is already open keeps
    /// its view. Unsaved drawing on the open board is saved first; when that
    /// save fails, the open board stays open.
    pub fn select_board(&mut self, path: PathBuf) {
        self.commit_board_text();
        // #73: the prompt belongs to the old board's selection.
        self.cancel_board_note_link();
        if self
            .board_open
            .as_ref()
            .is_some_and(|open| open.path == path)
        {
            self.board_selected = Some(path);
            return;
        }
        if !self.save_board() {
            return;
        }
        if let Some(open) = &mut self.board_open {
            open.draft = None;
            // A glide in flight belongs to the board being left; remember the
            // view it was heading for, not the pose it passed through.
            open.cam.land();
        }
        self.stash_board_view();
        let view = self.board_views.get(&path).copied();
        // The canvas keeps its size from board to board, so a new board can
        // fit now instead of waiting for a layout change that never comes.
        let canvas = self.board_open.as_ref().map(|open| open.canvas);
        self.board_selected = Some(path.clone());
        let mut open = OpenBoard::load(path, view, self.vault.root.clone());
        if let Some(canvas) = canvas {
            open.canvas = canvas;
            if open.needs_fit {
                open.fit();
            }
        }
        self.board_open = Some(open);
        self.save_settings();
    }

    /// #188: open the header's board picker, its keyboard starting on the open
    /// board (or the first row when none is open).
    pub fn open_board_picker(&mut self) {
        let at = self
            .board_selected
            .as_ref()
            .and_then(|path| self.boards.iter().position(|b| &b.file.path == path))
            .unwrap_or(0);
        self.board_picker = Some(at);
    }

    /// Close the header's board picker.
    pub fn close_board_picker(&mut self) {
        self.board_picker = None;
    }

    /// Show or hide the header's board picker (its button).
    pub fn toggle_board_picker(&mut self) {
        if self.board_picker.is_some() {
            self.close_board_picker();
        } else {
            self.open_board_picker();
        }
    }

    /// The picker's keys: Up/Down move its highlight, Home/End jump to the
    /// ends, Enter opens the highlighted row (the footer makes a board).
    /// Escape and a press outside are the modal's.
    pub fn board_picker_key(&mut self, e: &KeyEvent) -> bool {
        let Some(at) = self.board_picker else {
            return false;
        };
        if e.mods != rune::Mods::default() {
            return false;
        }
        match e.key {
            rune::Key::Up => self.board_picker = Some(at.saturating_sub(1)),
            rune::Key::Down => self.board_picker = Some((at + 1).min(self.boards.len())),
            rune::Key::Home => self.board_picker = Some(0),
            rune::Key::End => self.board_picker = Some(self.boards.len()),
            rune::Key::Enter => self.activate_board_picker(),
            _ => return false,
        }
        true
    }

    /// Enter in the picker: open the highlighted board, or make one from the
    /// footer when the highlight is on it.
    pub fn activate_board_picker(&mut self) {
        let Some(at) = self.board_picker else {
            return;
        };
        if at < self.boards.len() {
            self.pick_board_row(at);
        } else {
            self.new_board_from_picker();
        }
    }

    /// Pick the picker's row `i`: close the list, then open that board.
    pub fn pick_board_row(&mut self, i: usize) {
        self.close_board_picker();
        if let Some(path) = self.boards.get(i).map(|b| b.file.path.clone()) {
            self.select_board(path);
        }
    }

    /// The picker's footer: make a board (and open it) with the list closed.
    pub fn new_board_from_picker(&mut self) {
        self.close_board_picker();
        self.new_board();
    }

    /// Remember the open board's view for this session.
    fn stash_board_view(&mut self) {
        if let Some(open) = &self.board_open
            && !open.needs_fit
        {
            self.board_views.insert(open.path.clone(), open.cam.view());
        }
    }

    /// What `settings.json` keeps for the next launch: the open board and its
    /// view, or a restore that has not been applied yet.
    #[must_use]
    ///
    /// A board no frame has drawn yet is not remembered: if drawing a
    /// newly picked board crashed, the next launch must not reopen it. A
    /// board restored from the last launch keeps that session until it has
    /// been shown, whether or not the startup scan still runs (the app may
    /// stay in Write and never draw it).
    pub fn board_session(&self) -> Option<BoardSession> {
        let Some(open) = &self.board_open else {
            return self.board_restore.clone();
        };
        if open.shown < Shown::Remembered {
            return open.restored.clone();
        }
        let rel = self
            .boards
            .iter()
            .find(|b| b.file.path == open.path)?
            .file
            .rel
            .clone();
        Some(BoardSession {
            rel,
            view: (!open.needs_fit).then(|| open.cam.view()),
        })
    }

    /// Forget every open board and remembered view (another vault opened).
    pub fn clear_boards(&mut self) {
        self.cancel_board_note_link();
        self.close_board_picker();
        self.boards.clear();
        self.board_selected = None;
        self.board_open = None;
        self.board_views.clear();
        self.board_restore = None;
    }

    /// Fit the open board's content to the canvas. A key, a button or an
    /// empty-canvas click glides there; reduced motion lands at once.
    pub fn fit_board(&mut self) {
        let Some(target) = self.board_open.as_ref().and_then(OpenBoard::fit_target) else {
            if let Some(open) = &mut self.board_open {
                open.needs_fit = true;
            }
            return;
        };
        self.board_camera_to(target);
        if let Some(open) = &mut self.board_open {
            open.needs_fit = false;
            open.auto_fit = false;
        }
        self.save_settings_soon();
    }

    /// Zoom the open board about the canvas centre. Like the graph, the change
    /// is a glide unless motion is reduced; the wheel stays direct.
    pub fn zoom_board(&mut self, factor: f32) {
        let Some(open) = &self.board_open else {
            return;
        };
        let mut target = open.cam.goal();
        target.zoom_at(open.centre(), factor);
        if let Some(open) = &mut self.board_open {
            open.auto_fit = false;
            open.needs_fit = false;
        }
        self.board_camera_to(target);
        self.save_settings_soon();
    }

    /// Pan the open board by screen points. Arrow keys glide; a drag or a
    /// shift-wheel pans directly.
    pub fn pan_board(&mut self, dx: f32, dy: f32) {
        let Some(open) = &self.board_open else {
            return;
        };
        let mut target = open.cam.goal();
        target.pan_by(dx, dy);
        if let Some(open) = &mut self.board_open {
            open.auto_fit = false;
            open.needs_fit = false;
        }
        self.board_camera_to(target);
        self.save_settings_soon();
    }

    /// Move the open board's camera to `target`: a spring glide when motion is
    /// allowed, or an immediate set under reduced motion. The graph camera
    /// makes the same choice in `ease_camera_to`.
    fn board_camera_to(&mut self, target: BoardView) {
        let reduced = self.reduced_motion();
        let now = self.now;
        let Some(open) = &mut self.board_open else {
            return;
        };
        if reduced {
            open.cam.set(target);
        } else {
            open.cam.glide_to(target, now);
        }
    }

    /// Step an in-flight board camera glide at `now`. Returns true when the
    /// visible camera moved, so `poll` only reports a frame the user can see.
    pub(crate) fn advance_board_camera(&mut self) -> bool {
        let reduced = self.reduced_motion();
        let now = self.now;
        let Some(open) = &mut self.board_open else {
            return false;
        };
        if !open.cam.gliding() {
            return false;
        }
        if reduced {
            // The setting flipped mid-flight: land at once, as the graph does.
            let before = open.cam.view();
            open.cam.land();
            let moved = open.cam.view() != before;
            if moved {
                self.save_settings_soon();
            }
            return moved;
        }
        let moved = open.cam.advance(now);
        if !open.cam.gliding() {
            // Write the landed view rather than the pose the glide passed
            // through; `settings_tick` runs after the spring settles.
            self.save_settings_soon();
        }
        moved
    }

    /// Whether a board camera glide still has frames left to draw. `poll` asks
    /// Rune for the next frame only while this is true, so reduced motion
    /// (which never starts a glide) leaves the window asleep.
    #[must_use]
    pub fn board_camera_gliding(&self) -> bool {
        self.board_open
            .as_ref()
            .is_some_and(|open| open.cam.gliding())
    }

    /// Finish a board camera glide in flight at its target: leaving the page or
    /// quitting must not save a half-travelled view.
    pub(crate) fn land_board_camera(&mut self) {
        if let Some(open) = &mut self.board_open {
            open.cam.land();
        }
    }

    /// The open board's view, for tests and the zoom readout.
    #[must_use]
    pub fn board_view(&self) -> Option<BoardView> {
        self.board_open.as_ref().map(|open| open.cam.view())
    }

    /// Board-only keys: `+`/`-` zoom, `0`/`F` fit, arrows pan, and the tool
    /// letters (`board_tools.rs`). Kept on `State`, like the graph's, so they
    /// work without a window.
    pub fn board_key(&mut self, e: &KeyEvent) -> bool {
        if self.mode != Mode::Board
            || self.board_open.is_none()
            || e.mods.cmd
            || e.mods.ctrl
            || e.mods.alt
        {
            return false;
        }
        // Arrows move the selection (Shift: a bigger step); with nothing
        // selected they pan.
        let step = if e.mods.shift {
            crate::NUDGE_BIG
        } else {
            crate::NUDGE
        };
        match &e.key {
            rune::Key::Left if self.nudge_board(-step, 0.0) => {}
            rune::Key::Right if self.nudge_board(step, 0.0) => {}
            rune::Key::Up if self.nudge_board(0.0, -step) => {}
            rune::Key::Down if self.nudge_board(0.0, step) => {}
            rune::Key::Left => self.pan_board(KEY_PAN, 0.0),
            rune::Key::Right => self.pan_board(-KEY_PAN, 0.0),
            rune::Key::Up => self.pan_board(0.0, KEY_PAN),
            rune::Key::Down => self.pan_board(0.0, -KEY_PAN),
            // On Board these never reach the note list's Delete.
            rune::Key::Delete | rune::Key::Backspace => {
                self.delete_board_selection();
            }
            rune::Key::Text(t) => match t.as_str() {
                "h" | "H" => self.set_board_hand(!self.board_hand),
                "+" | "=" => self.zoom_board(KEY_ZOOM),
                "-" | "_" => self.zoom_board(1.0 / KEY_ZOOM),
                "0" | "f" | "F" => self.fit_board(),
                t => return board_tools::tool_key(self, t),
            },
            _ => return false,
        }
        true
    }

    fn drag_board(&mut self, drag: &Drag) {
        let Some(open) = &mut self.board_open else {
            return;
        };
        if drag.phase == Phase::Down {
            open.view_at_press = open.cam.view();
            open.auto_fit = false;
            open.needs_fit = false;
        }
        let mut view = open.view_at_press;
        if !drag.cancelled() {
            view.pan_by(drag.dx, drag.dy);
        }
        open.cam.set(view);
        if drag.phase == Phase::Up {
            self.save_settings();
        }
    }

    /// The selected board's summary, if it is still listed.
    #[must_use]
    pub fn selected_board(&self) -> Option<&BoardSummary> {
        let path = self.board_selected.as_ref()?;
        self.boards.iter().find(|b| &b.file.path == path)
    }
}

pub fn board(s: &State, k: &Kit) -> El {
    // Short landscape reclaims the last 20 pt of height to keep the touch
    // editor, Done and controls from overlapping inside the canvas.
    let bottom = if s.short_landscape() {
        s.spaced(4.0)
    } else {
        crate::view::page_bottom_pad(s)
    };
    let mut page = col()
        .key("board-page")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(header(s, k))
        .child(
            row()
                .key("board-body")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .px(crate::view::page_gutter(s))
                .pb(bottom)
                .child(surface(s, k)),
        );
    // #188: the board list floats under its header button; the surface takes
    // the whole body width instead of a second, page-local rail.
    if s.board_picker.is_some() {
        page = page.child(board_picker(s, k));
    }
    page
}

/// Room a pinned Board overlay has inside the canvas: the main column after
/// the permanent sidebar, body gutters and the 12 pt inset on both sides.
pub(crate) fn canvas_chrome_width(s: &State) -> f32 {
    let short = s.short_landscape();
    let inset = if short { 4.0 } else { 12.0 };
    (crate::view::main_width(s) - crate::view::page_gutter(s) * 2.0 - inset * 2.0).max(120.0)
}

fn header(s: &State, k: &Kit) -> El {
    row()
        .min_h(58.0)
        .min_w(0.0)
        .px(crate::view::page_gutter(s))
        .gap(s.spaced(10.0))
        .center_y()
        .flex_wrap()
        .child(board_picker_button(s, k))
        .child(spacer())
        .child(new_board_button(s, k, "board-new"))
}

/// #188: `Boards · N` is the picker's button: it says what the page is and
/// opens the list of boards.
fn board_picker_button(s: &State, k: &Kit) -> El {
    let open = s.board_picker.is_some();
    let touch = s.touch_chrome();
    row()
        .key("board-picker")
        .h(if touch { 48.0 } else { 30.0 })
        .px(s.spaced(8.0))
        .gap(s.spaced(7.0))
        .radius(7.0)
        .center_y()
        .fill(if open {
            k.c.layer_03
        } else {
            Color::TRANSPARENT
        })
        .hover(k.c.hover)
        .press(k.c.pressed)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(t(TextKey::BoardPagePickerLabel))
        .help(t(TextKey::BoardPagePickerHelp))
        .expanded(open)
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .press_on_return()
        .on_press(|s: &mut State| s.toggle_board_picker())
        .child(
            text(t(TextKey::BoardPageTitle))
                .font(k.ty.ui_medium)
                .color(k.c.text_base),
        )
        .child(
            text(boards(s.boards.len()))
                .key("board-count")
                .font(crate::view::caption(k))
                .color(k.c.text_faint),
        )
        .child(
            icon(&ic::CHEVRON_DOWN, 10.0)
                .color(k.c.icon_muted)
                .icon_rotation(if open { std::f32::consts::PI } else { 0.0 }),
        )
}

/// #188: the floating board list, pinned under the header button. One focus
/// stop: Up/Down move the highlight (the open board, or the footer), Enter
/// opens it. Escape, a press outside, or picking a row closes the list and
/// gives the button back the keyboard.
fn board_picker(s: &State, k: &Kit) -> El {
    // The footer (New board) is the row after the last board, so the keyboard
    // can reach it as well.
    let at = s.board_picker.unwrap_or(0);
    let mut rows = col()
        .key("board-picker-rows")
        .w_full()
        .min_w(0.0)
        .gap(s.spaced(2.0))
        // About 60% of the page, so a long vault scrolls rather than running
        // off the window.
        .max_h((s.window_height.get() * 0.6).max(120.0))
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    if s.boards.is_empty() {
        rows = rows.child(
            text(t(TextKey::NoBoards))
                .key("board-list-empty")
                .font(crate::view::caption(k))
                .color(k.c.text_faint)
                .padding(s.spaced(8.0)),
        );
    }
    let touch = s.touch_chrome();
    for (i, b) in s.boards.iter().enumerate() {
        let on = s.board_selected.as_ref() == Some(&b.file.path);
        let detail = b.detail();
        let highlighted = at == i;
        rows = rows.child(
            col()
                .key(format!("board-row-{i}"))
                .w_full()
                .min_w(0.0)
                .min_h(if touch { 48.0 } else { 0.0 })
                .px(s.spaced(10.0))
                .py(s.spaced(7.0))
                .gap(s.spaced(2.0))
                .radius(7.0)
                .fill(if on {
                    k.c.layer_03
                } else if highlighted {
                    k.alpha(k.c.text_accent, 0.13)
                } else {
                    Color::TRANSPARENT
                })
                .outline(if highlighted { 1.0 } else { 0.0 }, -1.0, k.c.text_accent)
                .hover(k.c.hover)
                .cursor(Cursor::Pointer)
                // The list opens on the open board; the highlight starts there.
                .focus_selected(on)
                .role("option")
                .label(format!("{} · {}", b.file.title, detail))
                .on_press(move |s: &mut State| s.pick_board_row(i))
                .child(board_row_body(
                    s,
                    k,
                    &b.file.title,
                    &detail,
                    (None, Some(format!("board-row-{i}-detail"))),
                    on,
                    true,
                )),
        );
    }
    let mut list = col()
        .key("board-picker-list")
        .w(280.0)
        .min_w(0.0)
        .gap(s.spaced(2.0))
        .padding(s.spaced(6.0))
        .radius(10.0)
        .fill(k.c.layer_02)
        .border(1.0, k.c.border_base)
        .role("listbox")
        .label(t(TextKey::BoardPagePickerMenu))
        // The panel is the one Tab stop; it owns Up/Down/Enter and the modal
        // owns Escape and the press outside.
        .focusable(true)
        .no_focus_ring()
        .focus_return("board-picker")
        .on_key(|s: &mut State, e: &KeyEvent, _: &mut Tx| s.board_picker_key(e))
        .modal(true, |s: &mut State| s.close_board_picker())
        .child(rows);
    list = list.child(
        row()
            .key("board-picker-new")
            .w_full()
            .h(if touch { 48.0 } else { 30.0 })
            .px(s.spaced(10.0))
            .gap(s.spaced(6.0))
            .radius(6.0)
            .center_y()
            .fill(if at == s.boards.len() {
                k.alpha(k.c.text_accent, 0.13)
            } else {
                Color::TRANSPARENT
            })
            .outline(
                if at == s.boards.len() { 1.0 } else { 0.0 },
                -1.0,
                k.c.text_accent,
            )
            .hover(k.c.hover)
            .press(k.c.pressed)
            .cursor(Cursor::Pointer)
            .role("button")
            .label(t(TextKey::BoardPageNew))
            .on_press(|s: &mut State| s.new_board_from_picker())
            .child(icon(&ic::PLUS, 12.0).color(k.c.text_accent))
            .child(
                text(t(TextKey::BoardPageNew))
                    .font(k.ty.ui_compact)
                    .color(k.c.text_base),
            ),
    );
    list.absolute(crate::view::page_gutter(s), 58.0)
}

/// Slice 8: New board (an empty `Untitled board.excalidraw`, opened).
fn new_board_button(s: &State, k: &Kit, key: &str) -> El {
    let touch = s.touch_chrome();
    row()
        .key(key.to_owned())
        .h(if touch { 48.0 } else { 28.0 })
        .px(s.spaced(10.0))
        .gap(s.spaced(6.0))
        .radius(7.0)
        .center_y()
        .border(1.0, k.c.border_muted)
        .hover(k.c.hover)
        .press(k.c.pressed)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(t(TextKey::BoardPageNew))
        .help(t(TextKey::BoardPageNew))
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .press_on_return()
        .on_press(|s: &mut State| s.new_board())
        .child(icon(&ic::PLUS, 12.0).color(k.c.text_accent))
        .child(
            text(t(TextKey::BoardPageNew))
                .font(k.ty.ui_compact)
                .color(k.c.text_base),
        )
}

/// One board row's title and its second line, shared by the page's picker and
/// the notes sidebar's Boards section so the two cannot fork: a board reads
/// the same wherever it is listed.
///
/// `stacked` puts the detail under the title (the picker's list); otherwise it
/// follows the title on one line (the sidebar's compact rows). `current` is
/// the open board, whose title carries the accent and whose detail uses the
/// stronger secondary ink (the picker also fills its row).
pub(crate) fn board_row_body(
    s: &State,
    k: &Kit,
    title: &str,
    detail: &str,
    keys: (Option<String>, Option<String>),
    current: bool,
    stacked: bool,
) -> El {
    let mut title_el = text(title.to_owned())
        .font(k.ty.ui_compact)
        .color(if current {
            k.c.text_accent
        } else {
            k.c.text_base
        })
        .truncate();
    if let Some(key) = keys.0 {
        title_el = title_el.key(key);
    }
    let mut detail_el = text(detail.to_owned())
        .font(crate::view::caption(k))
        // #72 follow-up: on the selected row this sits on `layer_03` under a
        // highlight, where `faint` would be under 4.5:1; the stronger
        // secondary ink clears it in both themes.
        .color(if current {
            k.c.text_muted
        } else {
            k.c.text_faint
        })
        .truncate();
    if let Some(key) = keys.1 {
        detail_el = detail_el.key(key);
    }
    if stacked {
        col()
            .w_full()
            .min_w(0.0)
            .gap(s.spaced(2.0))
            .child(title_el)
            .child(detail_el)
    } else {
        row()
            .grow(1.0)
            .min_w(0.0)
            .gap(s.spaced(6.0))
            .center_y()
            .child(title_el)
            .child(detail_el)
    }
}

/// The page's title/detail strip. On a phone its copy wraps and stacks; on
/// desktop it stays the single 36pt line with a truncating detail.
fn board_heading(
    s: &State,
    k: &Kit,
    title: String,
    detail: String,
    status: Option<(String, Color)>,
) -> El {
    let phone = s.compact();
    // #43: a double click on the open board's title renames it in place.
    let renaming = !phone
        && s.board_open
            .as_ref()
            .is_some_and(|open| s.renaming_board_at(&open.path, crate::BoardPlace::Header));
    let title = if renaming {
        let width = if s.touch_chrome() {
            320.0_f32.min((crate::view::main_width(s) - s.spaced(28.0) * 2.0).max(180.0))
        } else {
            320.0
        };
        col()
            .w(width)
            .child(crate::board_rename::rename_field(s, k))
    } else {
        let title = text(title)
            .key("board-surface-title")
            .font(k.ty.ui_medium)
            .color(k.c.text_base);
        if s.board_open.is_some() && !phone {
            title
                .label(t(TextKey::BoardPageTitleLabel))
                .on_double_press(|s: &mut State| {
                    s.begin_rename_open_board();
                })
        } else if phone {
            title.wrap_anywhere().min_w(0.0)
        } else {
            title
        }
    };
    let detail = text(detail)
        .key("board-surface-detail")
        .font(crate::view::caption(k))
        .color(k.c.text_muted);
    let detail = if phone {
        detail.wrap_anywhere().min_w(0.0)
    } else {
        detail.truncate()
    };
    let mut heading = if phone {
        col().w_full().min_w(0.0).gap(s.spaced(2.0))
    } else {
        row().min_h(36.0).gap(s.spaced(10.0)).center_y()
    }
    .child(title)
    .child(detail);
    let shown_status = status.filter(|(label, _)| !label.is_empty());
    if phone {
        // Reserve the status line even while clean: typing flips it to
        // Unsaved, and letting that line appear mid-edit would shrink the
        // canvas under the text editor and its Done button.
        let state = match shown_status {
            Some((label, color)) => text(label)
                .key("board-save-state")
                .font(crate::view::caption(k))
                .color(color)
                .wrap_anywhere()
                .min_w(0.0),
            None => el().h(crate::view::caption(k).line_height),
        };
        heading = heading.child(state);
    } else if let Some((label, color)) = shown_status {
        heading = heading.child(spacer()).child(
            text(label)
                .key("board-save-state")
                .font(crate::view::caption(k))
                .color(color),
        );
    }
    heading
}

fn surface(s: &State, k: &Kit) -> El {
    // #40 recheck: text typed but not committed is unsaved too.
    let typing = s.board_text_pending().is_some();
    let status = s.board_open.as_ref().map(|open| match &open.status {
        BoardStatus::Clean | BoardStatus::Saved if typing => (unsaved_label(), k.c.text_accent),
        BoardStatus::Clean => (String::new(), k.c.text_faint),
        BoardStatus::Unsaved => (unsaved_label(), k.c.text_accent),
        BoardStatus::Saved => (t(TextKey::StatusSaved).to_owned(), k.c.text_faint),
        BoardStatus::Failed(e) => (not_saved(e), k.c.text_accent),
    });
    let (title, detail) = match (s.selected_board(), s.board_open.as_ref()) {
        (Some(b), _) => (
            b.file.title.clone(),
            format!("{} · {}", b.file.rel, b.detail()),
        ),
        // An unsaved board whose file is gone is not in the list any more.
        (None, Some(open)) => (
            open.path
                .file_stem()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
            open.path
                .strip_prefix(&open.vault_root)
                .unwrap_or(&open.path)
                .to_string_lossy()
                .replace('\\', "/"),
        ),
        // Slice 8: with no boards at all the placeholder below says so; #188
        // drops the heading so the page says it once.
        (None, None) if s.boards.is_empty() => (
            t(TextKey::BoardPageEmptyTitle).to_owned(),
            t(TextKey::BoardPageEmptyDetail).to_owned(),
        ),
        // Parked P5: nothing is picked, so no board is "empty".
        (None, None) => (
            t(TextKey::BoardPageNoSelectionTitle).to_owned(),
            t(TextKey::BoardPageNoSelectionDetail).to_owned(),
        ),
    };
    let hide_heading = s.short_landscape() || compact_text_editor(s);
    let conflict = s
        .board_open
        .as_ref()
        .and_then(|open| open.conflict)
        .map(|conflict| {
            conflict_bar(
                s,
                k,
                "board",
                conflict,
                [
                    State::board_keep_mine,
                    State::board_save_copy,
                    State::board_discard,
                ],
            )
        });
    let heading = board_heading(s, k, title, detail, status);
    let (heading, conflict) = match (conflict, hide_heading) {
        (Some(bar), false) => (heading.child(bar), None),
        (bar, _) => (heading, bar),
    };
    let body = match s.board_open.as_ref() {
        Some(open) => match &open.scene {
            Ok(scene) => board_canvas(s, k, open, scene),
            Err(e) => placeholder_with_gap(
                k,
                "board-placeholder",
                &ic::DOT_GRID,
                t(TextKey::BoardPageUnreadableTitle),
                e,
                s.compact(),
                s.spaced(8.0),
            ),
        },
        // Slice 8: an empty Board shows the no-board placeholder once; the
        // header's New board is the one way in (#188 drops the copy inside).
        None if s.boards.is_empty() => placeholder_with_gap(
            k,
            "board-placeholder",
            &ic::DOT_GRID,
            t(TextKey::NoBoards),
            t(TextKey::BoardPageEmptyHint),
            s.compact(),
            s.spaced(8.0),
        ),
        None => placeholder_with_gap(
            k,
            "board-placeholder",
            &ic::DOT_GRID,
            t(TextKey::BoardPageNoOpenTitle),
            t(TextKey::BoardPageNoOpenDetail),
            s.compact(),
            s.spaced(8.0),
        )
        .child(new_board_button(s, k, "board-new-empty")),
    };
    let mut panel = col()
        .key("board-surface")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .gap(s.spaced(6.0));
    // #188: with no boards at all, the placeholder is the whole story; the
    // heading would say "No boards yet" a second time. Short landscape hides
    // the heading to keep the canvas usable, but a disk conflict still needs
    // its resolution bar on screen.
    if hide_heading {
        if let Some(bar) = conflict {
            panel = panel.child(bar);
        }
    } else if !(s.board_open.is_none() && s.boards.is_empty()) {
        panel = panel.child(heading);
    }
    panel.child(body)
}

/// An empty or error state filling the page: a glyph, a title (keyed
/// `{key}-title`) and a detail line. Board and Kanban both use it.
pub(crate) fn placeholder(
    k: &Kit,
    key: &str,
    glyph: &'static rune::Icon,
    title: &str,
    detail: &str,
    compact: bool,
) -> El {
    placeholder_with_gap(k, key, glyph, title, detail, compact, 8.0)
}

fn placeholder_with_gap(
    k: &Kit,
    key: &str,
    glyph: &'static rune::Icon,
    title: &str,
    detail: &str,
    compact: bool,
    gap: f32,
) -> El {
    let mut card = col()
        .key(key)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .radius(10.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_muted)
        .center()
        .gap(gap)
        .child(icon(glyph, 22.0).color(k.c.icon_muted));
    let title = text(title.to_owned())
        .key(format!("{key}-title"))
        .font(k.ty.ui_medium)
        .color(k.c.text_base);
    let detail = text(detail.to_owned())
        .font(crate::view::caption(k))
        .color(k.c.text_faint);
    if compact {
        // A single unwrapped hint runs off both edges at 360dp. Wrapping at
        // the card's width keeps every line inside it; the title (which may
        // also be long in a translation) gets the same treatment.
        card = card
            .child(title.wrap_anywhere().w_full().align(Align::Center))
            .child(detail.wrap_anywhere().w_full().align(Align::Center));
    } else {
        card = card.child(title).child(detail);
    }
    card
}

/// The canvas's accessible name (#72): the element count, the picked tool and
/// the selection, so a screen reader says more than "canvas".
fn board_canvas_label(s: &State, scene: &BoardScene) -> String {
    let tool = if s.board_hand {
        "hand"
    } else {
        s.board_tool.map_or("select", crate::BoardTool::name)
    };
    canvas_label(
        &elements(scene.drawn + scene.outlined),
        tool,
        s.board_selection().len(),
    )
}

/// The read-only drawing: a world element sized to the board's content that
/// the camera offsets and scales, as the graph canvas does.
fn board_canvas(s: &State, k: &Kit, open: &OpenBoard, scene: &BoardScene) -> El {
    let mut world = el()
        .key("board-world")
        .size(scene.size[0], scene.size[1])
        .pin(Some(0.0), Some(0.0), None, None)
        .live_offset(&open.cam.live_offset)
        .live_scale(&open.cam.live_zoom)
        // Until the first fit lands the camera is not placed yet: draw nothing
        // rather than flash the board at the wrong spot.
        .opacity(if open.needs_fit { 0.0 } else { 1.0 })
        .child(rune::memo(
            format!("board-canvas-shape-{}", open.scene_rev),
            open.scene_rev,
            move || {
                // Cloned only when the drawing changes, never on a pan, zoom
                // or selection frame.
                canvas(scene.shape.clone())
                    .size(scene.size[0], scene.size[1])
                    .pin(Some(0.0), Some(0.0), None, None)
            },
        ));
    // Text is rasterized at its on-screen size; keep that bounded however far
    // the camera zooms in (see `MAX_SCREEN_FONT`).
    let zoom = open.cam.view().zoom.max(f32::MIN_POSITIVE);
    let editing = s.board_text.as_ref().and_then(|t| t.id.as_deref());
    for (i, t) in scene.texts.iter().enumerate() {
        if editing == Some(t.id.as_str()) {
            // Slice 6: the editor stands in for the text it edits.
            continue;
        }
        let font_size = t.font_size.min(crate::board_scene::MAX_SCREEN_FONT / zoom);
        let mut block =
            col()
                .key(format!("board-text-{i}"))
                .pin(Some(t.at[0]), Some(t.at[1]), None, None);
        for line in &t.lines {
            block = block.child(
                text(line.clone())
                    .font(TextStyle {
                        line_height: font_size * t.line_height,
                        ..TextStyle::new(font_size, 400.0)
                    })
                    .color(t.color),
            );
        }
        world = world.child(block);
    }
    let mut canvas_el = el()
        .key("board-canvas")
        // #72: the canvas is named for assistive technology: what is drawn,
        // the picked tool, and the selection. The keyboard still drives it
        // through the global Board keys, so it need not take focus itself.
        .role("canvas")
        .label(board_canvas_label(s, scene))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .radius(10.0)
        .clip_soft(10.0)
        .fill(scene.paper)
        .border(1.0, k.c.border_muted)
        .cursor(if s.board_tool == Some(crate::BoardTool::Text) {
            Cursor::Text
        } else if s.board_tool.is_some() {
            Cursor::Crosshair
        } else if s.board_hand {
            Cursor::Grab
        } else {
            Cursor::Default
        })
        .on_drawn_layout_tx(|s: &mut State, r: [f32; 4], tx: &mut Tx| {
            let Some(open) = &mut s.board_open else {
                return;
            };
            if open.shown == Shown::Not {
                open.shown = Shown::Drawn;
                tx.wake_after(std::time::Duration::from_millis(16));
            }
            let size = [r[2], r[3]];
            let resized =
                (open.canvas[0] - size[0]).abs() > 0.5 || (open.canvas[1] - size[1]).abs() > 0.5;
            if resized || open.needs_fit {
                open.canvas = size;
                if open.needs_fit || open.auto_fit {
                    open.fit();
                }
                tx.instant();
            }
        })
        .on_wheel(|s: &mut State, e: WheelEvent, _: &mut Tx| {
            let Some(open) = &mut s.board_open else {
                return false;
            };
            // #187: a stroke holds the camera at its press pose, so a wheel
            // that arrives mid-stroke applies after the release instead.
            if open.draft.is_some() {
                return false;
            }
            open.auto_fit = false;
            open.needs_fit = false;
            if e.mods.shift {
                // Rune's delta already moves content the fingers' way.
                open.cam.pan_by(e.dx, e.dy);
            } else {
                let delta = if e.dy.abs() > f32::EPSILON {
                    e.dy
                } else {
                    e.dx
                };
                let factor = if delta < 0.0 { WHEEL_IN } else { WHEEL_OUT };
                open.cam.zoom_at([e.x, e.y], factor);
            }
            // Not live-only: the zoom readout in the corner changes with it.
            true
        })
        .on_magnify(|s: &mut State, e: MagnifyEvent, _: &mut Tx| {
            let Some(open) = &mut s.board_open else {
                return false;
            };
            // #187: as the wheel above: a live stroke keeps its press pose.
            if open.draft.is_some() {
                return false;
            }
            open.auto_fit = false;
            open.needs_fit = false;
            open.cam.zoom_at([e.x, e.y], 1.0 + e.delta);
            true
        })
        .pointer_buttons([PointerButton::Primary])
        .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
            // #40 recheck B1: what this press changes (an edit, an editor
            // opened) reaches the recovery copy without more input.
            tx.wake_after(crate::board_safety::BOARD_EDIT_WAKE);
            // Slice 6: a press outside the open text editor commits it, and
            // that click does nothing else.
            if d.phase == Phase::Down && s.commit_board_text() {
                s.board_text_swallow = true;
                return;
            }
            if s.board_text_swallow {
                if d.phase == Phase::Up {
                    s.board_text_swallow = false;
                }
                return;
            }
            if s.board_tool.is_some() {
                // The preview is part of the view, so this rebuilds.
                s.draw_board(d);
            } else if s.board_hand {
                s.drag_board(d);
                tx.live_only();
            } else {
                // Select, move or marquee (slice 5); the outline rebuilds.
                // #73: a command-click on a linked element opens its note.
                let mods = tx.mods();
                s.edit_board(d, mods.shift, mods.cmd);
            }
        })
        .on_double_press_tx(|s: &mut State, tx: &mut Tx| {
            // A double click while drawing is two clicks, and one on an
            // element selects it; only one on empty canvas fits.
            if s.board_tool.is_none() && s.board_selection().is_empty() {
                s.fit_board();
            } else if s.board_tool.is_none() {
                // Slice 6: one text element selected: edit it in place. #73: a
                // shape with no label gets one, unless the click extends the
                // selection (Shift), which is a selection gesture, not typing.
                s.board_double_press(tx.mods().shift);
            }
        })
        .child(world);
    if let Some(editor) = crate::board_text::editor(s, open.cam.view()) {
        canvas_el = canvas_el.child(editor);
    }
    if scene.bounds.is_none() {
        // #72: the placeholder is canvas ink, so it follows the paper
        // (`#808080` is 3.95:1 on white and vanishes on a dark board).
        let empty_ink = crate::contrast::at_least(
            rune::color::hex("#808080").unwrap_or(Color::BLACK),
            scene.paper,
            crate::contrast::TEXT,
        );
        canvas_el = canvas_el.child(
            col()
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .center()
                .child(
                    text(t(TextKey::BoardPageEmptyCanvas))
                        .key("board-empty")
                        .font(k.ty.ui)
                        .color(empty_ink),
                ),
        );
    }
    if let Some(layer) = board_tools::preview(open, s.new_board_ink()) {
        canvas_el = canvas_el.child(layer);
    }
    if let Some(layer) = crate::board_edit::overlay(open, s.touch_chrome()) {
        canvas_el = canvas_el.child(layer);
    }
    if let Some(prompt) = crate::board_note_link::prompt(s, k) {
        canvas_el = canvas_el.child(prompt);
    }
    let touch = s.touch_chrome();
    if touch {
        // Long press (Rune's touch secondary press) selects with finger slop.
        canvas_el = canvas_el.on_secondary_press_local(|s: &mut State, p, _tx| {
            s.board_long_press(p.x, p.y);
        });
    }
    let mut canvas_el = if touch {
        canvas_el.child(touch_chrome_layer(s, k))
    } else {
        canvas_el
            .child(board_tools::toolbar(s, k))
            // #69: the palette opens under the toolbar's colour button.
            .child(crate::board_palette::panel(s, k))
    };
    if touch {
        canvas_el = canvas_el.child(touch_bottom_layer(s, k));
    } else {
        if let Some(status) = board_link_status(s, k) {
            canvas_el = canvas_el.child(status);
        }
        canvas_el = canvas_el
            .child(board_controls(s, k))
            .child(board_hint(s, k));
    }
    canvas_el
}

/// The touch Board's top overlay column: the wrapped (or, in short
/// landscape, horizontally scrollable) toolbar and the palette beneath it.
fn touch_chrome_layer(s: &State, k: &Kit) -> El {
    if compact_text_editor(s) && !s.board_palette {
        return el();
    }
    let short = s.short_landscape();
    let inset = if short { 4.0 } else { 12.0 };
    let mut chrome = col()
        .key("board-chrome")
        .pin(Some(inset), Some(inset), None, None)
        .min_w(0.0)
        .max_w(canvas_chrome_width(s))
        .items_start()
        .gap(s.spaced(if s.compact() { 4.0 } else { 6.0 }))
        .child(board_tools::toolbar(s, k));
    if s.board_palette {
        chrome = chrome.child(crate::board_palette::panel(s, k));
    }
    chrome
}

/// The touch Board's bottom overlay stack. Portrait stacks the hint or
/// selection actions above the controls; short landscape merges them into
/// one row, or hides the stack while the palette owns the space.
fn touch_bottom_layer(s: &State, k: &Kit) -> El {
    if s.short_landscape() {
        return if s.board_palette {
            el()
        } else {
            short_touch_bottom(s, k)
        };
    }
    let inset = if s.compact() { 8.0 } else { 12.0 };
    let mut stack = col()
        .key("board-bottom")
        .pin(Some(inset), None, Some(inset), Some(12.0))
        .min_w(0.0)
        .gap(s.spaced(6.0));
    if !s.board_palette
        && let Some(status) = board_link_status(s, k)
    {
        stack = stack.child(status);
    }
    if let Some(done) = crate::board_text::done_button(s, k) {
        stack = stack.child(row().w_full().min_w(0.0).justify_end().child(done));
    } else if s.board_palette {
        // The open palette owns the space above the controls; the hint and
        // selection bar return as soon as it closes.
    } else if let Some(actions) = selection_actions(s, k) {
        stack = stack.child(actions);
    } else {
        stack = stack.child(board_hint(s, k));
    }
    stack.child(board_controls(s, k))
}

fn short_touch_bottom(s: &State, k: &Kit) -> El {
    let mut stack = col()
        .key("board-bottom")
        .pin(Some(4.0), None, Some(4.0), Some(4.0))
        .min_w(0.0)
        .gap(s.spaced(2.0));
    if let Some(status) = board_link_status(s, k) {
        stack = stack.child(status);
    }
    let controls = board_controls(s, k);
    let leading = crate::board_text::done_button(s, k).or_else(|| selection_actions(s, k));
    let row = row().w_full().min_w(0.0).center_y().gap(s.spaced(4.0));
    if let Some(leading) = leading {
        stack.child(row.child(leading).child(spacer()).child(controls))
    } else {
        stack.child(row.justify_end().child(controls))
    }
}

/// Height of the bottom controls bar: 48 pt controls plus padding on touch,
/// the unchanged 30 pt desktop bar otherwise.
pub(crate) fn controls_height(s: &State) -> f32 {
    if s.touch_chrome() {
        let pad = if s.compact() {
            s.spaced(1.0)
        } else {
            s.spaced(3.0)
        };
        48.0 + 2.0 * pad
    } else {
        30.0
    }
}

/// True while the touch text editor is open with the software keyboard up
/// (or in short landscape), when the Board toolbar, heading and vault strip
/// step aside so the editor, Done and controls fit inside the canvas.
pub(crate) fn compact_text_editor(s: &State) -> bool {
    s.board_text.is_some()
        && s.touch_chrome()
        && (s.short_landscape() || s.keyboard_inset.get() > 0.0)
}

/// Touch selection actions: Edit text, Link note and Delete, each a 48 dp
/// icon button named for assistive technology. Shown while something is
/// selected on touch.
fn selection_actions(s: &State, k: &Kit) -> Option<El> {
    if !s.touch_chrome() || s.board_selection().is_empty() {
        return None;
    }
    let mut bar = row()
        .key("board-selection-actions")
        .min_w(0.0)
        .gap(s.spaced(6.0))
        .radius(7.0);
    if !s.short_landscape() {
        bar = bar.w_full();
    }
    // Edit text only acts on one text-capable element (a text element or a
    // shape's editable label/label slot); lines, freehand and multi-selection
    // keep the bar without a dead button.
    if s.can_edit_selected_board_text() {
        bar = bar.child(selection_action(
            k,
            &ic::EDIT,
            "board-selection-edit-text",
            TextKey::BoardEditText,
            |s, tx| {
                s.edit_selected_board_text();
                tx.blur();
            },
        ));
    }
    Some(
        bar.child(selection_action(
            k,
            &ic::LINK,
            "board-selection-link-note",
            TextKey::BoardLinkTitle,
            |s, tx| {
                s.begin_board_note_link();
                tx.blur();
            },
        ))
        .child(selection_action(
            k,
            &ic::TRASH,
            "board-selection-delete",
            TextKey::CommonDelete,
            |s, tx| {
                s.delete_board_selection();
                tx.blur();
            },
        )),
    )
}

fn selection_action(
    k: &Kit,
    glyph: &'static rune::Icon,
    key: &str,
    label: TextKey,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    control(k, glyph, key, label, 48.0, 0.0, press).fill(k.c.layer_01)
}

fn board_controls(s: &State, k: &Kit) -> El {
    let zoom = s.board_view().map_or(1.0, |v| v.zoom);
    let compact = s.compact();
    let touch = s.touch_chrome();
    let target = if touch { 48.0 } else { 24.0 };
    let mut bar = row()
        .key("board-controls")
        .radius(7.0)
        .center_y()
        .fill(k.alpha(k.c.layer_02, 0.96))
        .border(1.0, k.c.border_base);
    if touch {
        // The touch bottom bar lives in the canvas's bottom stack, so it
        // pushes the hint and selection actions up rather than overlapping
        // them; its five 48 pt controls fit a 320 dp phone.
        bar = bar
            .min_w(0.0)
            .h(controls_height(s))
            .padding(s.spaced(if compact { 1.0 } else { 3.0 }))
            .gap(s.spaced(if compact { 1.0 } else { 6.0 }));
        if !s.short_landscape() {
            bar = bar.w_full().flex_wrap().justify_end();
        }
        bar = bar
            .child(control(
                k,
                &ic::RESET,
                "board-undo",
                TextKey::BoardUndo,
                target,
                0.0,
                |s: &mut State, _| {
                    s.undo_board();
                },
            ))
            .child(control(
                k,
                &ic::RESET,
                "board-redo",
                TextKey::BoardRedo,
                target,
                std::f32::consts::PI,
                |s: &mut State, _| {
                    s.redo_board();
                },
            ));
    } else {
        // Desktop keeps its pinned 24 pt control shelf unchanged.
        bar = bar
            .pin(None, None, Some(12.0), Some(12.0))
            .h(30.0)
            .padding(s.spaced(3.0))
            .gap(s.spaced(2.0));
    }
    bar = bar.child(control(
        k,
        &ic::MINUS,
        "board-zoom-out",
        TextKey::BoardZoomOut,
        target,
        0.0,
        |s: &mut State, _| {
            s.zoom_board(1.0 / KEY_ZOOM);
        },
    ));
    if !compact {
        bar = bar.child(
            text(format!("{:.0}%", zoom * 100.0))
                .key("board-zoom")
                .font(k.ty.small_medium)
                .color(k.c.text_muted)
                .w(46.0 * (k.ty.ui.size / 13.0).max(1.0)),
        );
    }
    bar = bar.child(control(
        k,
        &ic::PLUS,
        "board-zoom-in",
        TextKey::BoardZoomIn,
        target,
        0.0,
        |s: &mut State, _| {
            s.zoom_board(KEY_ZOOM);
        },
    ));
    // A second `board-fit` key would be ambiguous to AT: this is the one Fit
    // control on touch and the desktop control shelf alike.
    bar.child(control(
        k,
        &ic::EXPAND,
        "board-fit",
        TextKey::HelpBoardFitTheDrawing,
        target,
        0.0,
        |s: &mut State, _| s.fit_board(),
    ))
}

fn control(
    k: &Kit,
    glyph: &'static rune::Icon,
    key: &str,
    label: TextKey,
    target: f32,
    turn: f32,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    row()
        .key(key)
        .role("button")
        .label(t(label))
        .help(t(label))
        .size(target, target)
        .radius(if target >= 44.0 { 8.0 } else { 5.0 })
        .center()
        .hover(k.c.hover)
        .press(k.c.pressed)
        .cursor(Cursor::Pointer)
        .focusable(true)
        .focus_ring(2.0, 1.0, k.c.text_accent)
        .press_on_return()
        .on_press_tx(press)
        .child(
            icon(glyph, if target >= 44.0 { 18.0 } else { 12.0 })
                .color(k.c.icon_muted)
                .icon_rotation(turn),
        )
}

/// #73: with a linked element selected, the hint names the note and how to
/// open it. On touch it sits in the bottom stack; on desktop it stays pinned
/// above the canvas hint.
fn board_link_status(s: &State, k: &Kit) -> Option<El> {
    let label = s.board_selected_note_label()?;
    let status = text(linked_note_hint(&label))
        .key("board-link-status")
        .font(crate::view::caption(k))
        .color(k.c.text_accent);
    if s.touch_chrome() {
        return Some(
            col()
                .w_full()
                .min_w(0.0)
                .px(s.spaced(9.0))
                .py(s.spaced(4.0))
                .radius(6.0)
                .fill(k.alpha(k.c.bg_deep, 0.78))
                .child(status.wrap_anywhere().w_full().min_w(0.0)),
        );
    }
    Some(
        row()
            .pin(Some(12.0), None, None, Some(44.0))
            .h(26.0)
            .px(s.spaced(9.0))
            .radius(6.0)
            .center_y()
            .fill(k.alpha(k.c.bg_deep, 0.78))
            .child(status),
    )
}

fn board_hint(s: &State, k: &Kit) -> El {
    let hint = text(t(TextKey::BoardPageHint))
        .font(crate::view::caption(k))
        .color(k.c.text_faint);
    // Keyed, as the toolbar is: a selection outline or a drawing preview
    // added before it in the canvas would otherwise give it a new place in
    // the tree, and it slid in again from the corner (Raymond's report).
    if s.touch_chrome() {
        // The full shortcut strip is far wider than a phone, so compact gets
        // one sentence; touch tablets keep the full strip wrapped. The bottom
        // stack places it above the controls, never under them.
        return if s.compact() {
            let compact_hint = text(t(TextKey::BoardPageHintCompact))
                .font(crate::view::caption(k))
                .color(k.c.text_faint);
            col()
                .key("board-hint")
                .w_full()
                .min_w(0.0)
                .px(s.spaced(9.0))
                .py(s.spaced(4.0))
                .radius(6.0)
                .fill(k.alpha(k.c.bg_deep, 0.78))
                .child(compact_hint.wrap_anywhere().w_full().min_w(0.0))
        } else {
            col()
                .key("board-hint")
                .w_full()
                .min_w(0.0)
                .px(s.spaced(9.0))
                .py(s.spaced(4.0))
                .radius(6.0)
                .fill(k.alpha(k.c.bg_deep, 0.78))
                .child(hint.wrap().w_full().min_w(0.0))
        };
    }
    row()
        .key("board-hint")
        .pin(Some(12.0), None, None, Some(12.0))
        .h(26.0)
        .px(s.spaced(9.0))
        .radius(6.0)
        .center_y()
        .fill(k.alpha(k.c.bg_deep, 0.78))
        .child(hint)
}

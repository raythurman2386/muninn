//! Background OCR of image attachments (#M3).
//!
//! One worker at a time, like document import: a `std::thread` sends progress
//! through `mpsc`, and [`crate::poll`] drains it. Bytes come from
//! [`muninn_core::VaultStore::read_bytes`], never from a raw path walk, so a
//! later Android SAF vault can use the same planner. The cache stays in the
//! state home. Locked notes never produce a vault sidecar, and an attachment
//! that is not referenced by any readable note is skipped while a locked note
//! is still closed.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use std::time::SystemTime;

use muninn_core::{EntryKind, Vault, VaultStore};
use muninn_i18n::{Key as TextKey, t};
use muninn_ocr::{
    AttachmentRef, DerivedCache, IndexControl, IndexEvent, IndexJob, MODELS, ModelHealth,
    OcrsReader, TextReader, check_models, install_model, is_image_attachment, model_dir, plan_jobs,
    sha256_hex, write_indexed,
};

use crate::State;
use crate::recovery::vault_id;

/// How often `poll` checks an OCR run in flight.
pub(crate) const OCR_WAKE: Duration = Duration::from_millis(120);

/// Battery percent below which Android background OCR waits, even while charging.
pub const OCR_LOW_BATTERY: u8 = 20;

/// Whether background OCR may run.
///
/// Desktop is unrestricted. Android runs only while charging and at or above
/// [`OCR_LOW_BATTERY`], unless the person pressed Recognize now.
#[must_use]
pub fn ocr_may_run(limited: bool, charging: bool, percent: u8, on_demand: bool) -> bool {
    if !limited || on_demand {
        return true;
    }
    charging && percent >= OCR_LOW_BATTERY
}

/// Record the phone's charging state and battery percent.
///
/// The Android host calls this from its poll. Desktop never limits OCR this way.
pub fn set_ocr_power(state: &mut State, limited: bool, charging: bool, percent: u8) -> bool {
    let was_allowed = ocr_may_run(
        state.ocr_power_limited,
        state.ocr_charging,
        state.ocr_battery_percent,
        state.ocr_on_demand,
    );
    state.ocr_power_limited = limited;
    state.ocr_charging = charging;
    state.ocr_battery_percent = percent.min(100);
    let now_allowed = ocr_may_run(
        state.ocr_power_limited,
        state.ocr_charging,
        state.ocr_battery_percent,
        state.ocr_on_demand,
    );
    if !was_allowed && now_allowed {
        state.ocr_search_ready = false;
        state.request_ocr_plan();
    }
    was_allowed != now_allowed
}

/// Android starts limited until Kotlin reports a battery state. Desktop does not.
#[must_use]
pub fn ocr_power_limited_default() -> bool {
    cfg!(target_os = "android")
}

/// How long OCR waits after the last edit before the next image.
const OCR_INPUT_IDLE: f64 = 1.0;

fn fnv_hash(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Cached catalog check: file sizes and mtimes, plus the health they produced.
pub(crate) type ModelHealthCache = (Vec<(u64, u128)>, ModelHealth);

/// Size and modification time of each catalog file, or zeros when it is absent.
fn model_stamp(dir: &Path) -> Vec<(u64, u128)> {
    MODELS
        .iter()
        .map(|model| {
            let Ok(meta) = std::fs::metadata(dir.join(model.name)) else {
                return (0, 0);
            };
            let mtime = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            (meta.len(), mtime)
        })
        .collect()
}

/// Visible OCR status for settings and the status bar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct OcrStatus {
    pub done: usize,
    pub total: usize,
    pub running: bool,
    pub paused: bool,
    pub message: Option<String>,
}

/// Download outcome from the model worker.
pub(crate) enum DownloadMessage {
    Ok,
    Failed(String),
}

impl State {
    /// Whether OCR work or a model download is in flight.
    #[must_use]
    pub fn ocr_busy(&self) -> bool {
        self.ocr_inbox.is_some() || self.ocr_download.is_some()
    }

    /// Settings › Editor › Recognize text in images.
    #[must_use]
    pub fn recognize_text_in_images(&self) -> bool {
        self.settings.recognize_text_in_images
    }

    /// Flip the OCR toggle. Off cancels any run; on starts one when models are ready.
    pub fn set_recognize_text_in_images(&mut self, on: bool) {
        if self.settings.recognize_text_in_images == on {
            return;
        }
        self.settings.recognize_text_in_images = on;
        self.save_settings_soon();
        if on {
            self.reload_ocr_search();
            self.request_ocr_plan();
        } else {
            self.cancel_ocr();
            #[cfg(feature = "native")]
            self.cancel_import();
            self.ocr_status = OcrStatus::default();
            self.ocr_search_generation = self.ocr_search_generation.wrapping_add(1);
            self.ocr_refresh = None;
            self.ocr_search.clear();
            self.ocr_hashes.clear();
            self.ocr_search_ready = false;
        }
    }

    /// Model folder health for the open state home.
    ///
    /// The catalog check reads and hashes every model file. Settings and the
    /// background poll ask on every frame, so the result is reused until a
    /// catalog file's size or modification time changes.
    #[must_use]
    pub fn ocr_model_health(&self) -> ModelHealth {
        let dir = model_dir(&self.state_home);
        let stamp = model_stamp(&dir);
        if let Some((cached_stamp, health)) = self.ocr_health.borrow().as_ref()
            && *cached_stamp == stamp
        {
            return health.clone();
        }
        let health = check_models(Some(&dir));
        *self.ocr_health.borrow_mut() = Some((stamp, health.clone()));
        health
    }

    /// Start a model download. Only the settings button calls this.
    pub fn download_ocr_models(&mut self) {
        if self.ocr_download.is_some() {
            return;
        }
        let dir = model_dir(&self.state_home);
        let (sender, receiver) = mpsc::channel();
        self.ocr_download = Some(receiver);
        self.ocr_status.message = Some(t(TextKey::SettingsOcrDownloading).to_owned());
        thread::spawn(move || {
            let message = match download_models(&dir) {
                Ok(()) => DownloadMessage::Ok,
                Err(error) => DownloadMessage::Failed(error),
            };
            let _ = sender.send(message);
        });
    }

    /// Delete this vault's OCR cache.
    pub fn clear_ocr_cache(&mut self) {
        let control = self.ocr_control.clone();
        if let Some(control) = control.as_ref() {
            control.cancel();
        }
        let _gate = control.as_ref().map(|control| control.publish_gate());
        self.ocr_inbox = None;
        self.ocr_control = None;
        self.ocr_status = OcrStatus::default();
        self.ocr_on_demand = false;
        self.ocr_on_demand_pending = false;
        let result = self.ocr_cache().and_then(|cache| cache.clear());
        // Rebuild the in-memory copy even after a partial delete: otherwise
        // entries already removed from disk keep matching from memory.
        self.reload_ocr_search();
        match result {
            Ok(_) => {
                self.ocr_status.message = Some(t(TextKey::SettingsOcrCacheCleared).to_owned());
                self.request_ocr_plan();
            }
            Err(error) => {
                self.ocr_status.message = Some(error.to_string());
            }
        }
    }

    /// Ask for one OCR pass. Idle polls do not plan; a vault open, a file
    /// change, the settings toggle, or a finished model download does.
    pub(crate) fn request_ocr_plan(&mut self) {
        if self.settings.recognize_text_in_images {
            self.ocr_plan_requested = true;
        }
    }

    /// A vault scan or watcher saw image metadata change: refresh current
    /// hashes even when models are missing, then plan any new OCR work.
    pub(crate) fn note_ocr_images_changed(&mut self) {
        if self.settings.recognize_text_in_images {
            self.ocr_search_generation = self.ocr_search_generation.wrapping_add(1);
            self.ocr_refresh = None;
            self.ocr_search_ready = false;
            self.request_ocr_plan();
        }
    }

    /// Drain OCR progress and download results. Called from [`crate::poll`].
    pub(crate) fn poll_ocr(&mut self) -> bool {
        let mut changed = false;
        if let Some(inbox) = self.ocr_download.as_ref() {
            match inbox.try_recv() {
                Ok(DownloadMessage::Ok) => {
                    self.ocr_download = None;
                    self.ocr_status.message = Some(t(TextKey::SettingsOcrDownloadDone).to_owned());
                    changed = true;
                    self.reload_ocr_search();
                    self.request_ocr_plan();
                }
                Ok(DownloadMessage::Failed(error)) => {
                    self.ocr_download = None;
                    self.ocr_status.message = Some(error);
                    changed = true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.ocr_download = None;
                    changed = true;
                }
            }
        }

        if let Some((generation, outcome)) = self
            .ocr_refresh
            .as_ref()
            .map(|(generation, receiver)| (*generation, receiver.try_recv()))
        {
            match outcome {
                Ok(result) => {
                    self.ocr_refresh = None;
                    if generation == self.ocr_search_generation {
                        match result {
                            OcrRefreshResult::Loaded(snapshot) => {
                                self.ocr_hashes = snapshot.hashes;
                                self.ocr_hash_stamp = snapshot.stamps;
                                self.ocr_search = snapshot.entries;
                                self.ocr_search_ready = true;
                            }
                            OcrRefreshResult::Failed => {
                                self.ocr_hashes.clear();
                                self.ocr_hash_stamp.clear();
                                self.ocr_search.clear();
                                self.ocr_search_ready = false;
                            }
                        }
                        changed = true;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.ocr_refresh = None;
                }
            }
        }

        if !self.settings.recognize_text_in_images {
            self.ocr_plan_requested = false;
            self.ocr_on_demand = false;
            self.ocr_on_demand_pending = false;
            if self.ocr_inbox.is_some() {
                self.cancel_ocr();
                changed = true;
            }
            return changed;
        }
        if !self.ocr_search_ready && self.ocr_refresh.is_none() && !self.loading() {
            self.reload_ocr_search();
        }

        let power_ok = ocr_may_run(
            self.ocr_power_limited,
            self.ocr_charging,
            self.ocr_battery_percent,
            self.ocr_on_demand,
        );
        self.note_ocr_input();
        if let Some(control) = self.ocr_control.as_ref() {
            if self.ocr_paused_for_input() || !power_ok {
                if !control.is_paused() {
                    control.pause();
                    self.ocr_status.paused = true;
                    if !power_ok {
                        self.ocr_status.message =
                            Some(t(TextKey::SettingsOcrBatteryPaused).to_owned());
                    }
                    changed = true;
                }
            } else if control.is_paused() {
                control.resume();
                self.clear_power_paused();
                changed = true;
            }
        }

        let mut finished = false;
        if let Some(inbox) = self.ocr_inbox.as_ref() {
            loop {
                match inbox.try_recv() {
                    Ok(IndexEvent::Progress { done, total, .. }) => {
                        self.ocr_status.done = done;
                        self.ocr_status.total = total;
                        self.ocr_status.running = true;
                        changed = true;
                    }
                    Ok(IndexEvent::Paused) => {
                        self.ocr_status.paused = true;
                        changed = true;
                    }
                    Ok(IndexEvent::Finished { done }) => {
                        self.ocr_status.done = done;
                        self.ocr_status.running = false;
                        self.ocr_status.paused = false;
                        finished = true;
                        changed = true;
                    }
                    Ok(IndexEvent::Cancelled { done }) => {
                        self.ocr_status.done = done;
                        self.ocr_status.running = false;
                        self.ocr_status.paused = false;
                        finished = true;
                        changed = true;
                    }
                    Ok(IndexEvent::Error(message)) => {
                        self.ocr_status.running = false;
                        self.ocr_status.paused = false;
                        self.ocr_status.message = Some(message);
                        finished = true;
                        changed = true;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        finished = true;
                        break;
                    }
                }
            }
        }
        if finished {
            self.reload_ocr_search();
        }
        if finished {
            self.ocr_inbox = None;
            self.ocr_control = None;
            self.ocr_on_demand = self.ocr_on_demand_pending && self.ocr_plan_requested;
            self.ocr_on_demand_pending = false;
        }
        if self.ocr_inbox.is_none() && self.ocr_plan_requested && !self.loading() {
            let power_ok = ocr_may_run(
                self.ocr_power_limited,
                self.ocr_charging,
                self.ocr_battery_percent,
                self.ocr_on_demand,
            );
            if power_ok {
                self.ocr_plan_requested = false;
                self.start_ocr_if_ready();
                changed = true;
            } else if !self.ocr_status.paused {
                self.ocr_status.paused = true;
                self.ocr_status.message = Some(t(TextKey::SettingsOcrBatteryPaused).to_owned());
                changed = true;
            }
        }
        changed
    }

    /// Clear the battery-pause indicator when OCR is allowed to run again.
    fn clear_power_paused(&mut self) {
        let battery = t(TextKey::SettingsOcrBatteryPaused);
        if self.ocr_status.message.as_deref() == Some(battery) {
            self.ocr_status.message = None;
        }
        self.ocr_status.paused = false;
    }

    /// Stop the worker and fence off any in-flight cache publish.
    pub(crate) fn cancel_ocr(&mut self) {
        if let Some(control) = self.ocr_control.as_ref() {
            control.cancel();
            let _gate = control.publish_gate();
        }
        self.ocr_inbox = None;
        self.ocr_control = None;
        self.ocr_status.running = false;
        self.ocr_status.paused = false;
        self.ocr_on_demand = false;
        self.ocr_on_demand_pending = false;
    }

    /// Run the current OCR queue even when the phone is on battery.
    ///
    /// When a worker is already active, the press also authorizes the pending
    /// follow-up plan so images discovered during the run are not stranded.
    pub fn recognize_ocr_now(&mut self) {
        self.ocr_on_demand = true;
        if self.ocr_inbox.is_some() {
            self.ocr_on_demand_pending = true;
        }
        self.start_ocr_if_ready();
    }

    /// Stop crossing images when the Android host backgrounds the window.
    ///
    /// Frame polling stops while paused, so a later unplug cannot reach the
    /// worker through the scheduler. Pausing at the lifecycle boundary keeps
    /// at most the current in-progress image finishing in the background.
    pub fn pause_ocr_for_background(&mut self) {
        if let Some(control) = self.ocr_control.as_ref() {
            control.pause();
        }
    }

    /// Whether Android power rules are currently holding OCR back.
    #[must_use]
    pub fn ocr_waiting_for_power(&self) -> bool {
        !ocr_may_run(
            self.ocr_power_limited,
            self.ocr_charging,
            self.ocr_battery_percent,
            self.ocr_on_demand,
        )
    }

    fn start_ocr_if_ready(&mut self) {
        if !self.settings.recognize_text_in_images {
            self.ocr_on_demand = false;
            self.ocr_plan_requested = false;
            return;
        }
        if self.ocr_inbox.is_some() || self.loading() {
            self.ocr_plan_requested = true;
            return;
        }
        if !ocr_may_run(
            self.ocr_power_limited,
            self.ocr_charging,
            self.ocr_battery_percent,
            self.ocr_on_demand,
        ) {
            self.ocr_plan_requested = true;
            self.ocr_status.paused = true;
            self.ocr_status.message = Some(t(TextKey::SettingsOcrBatteryPaused).to_owned());
            return;
        }
        self.clear_power_paused();
        match self.ocr_model_health() {
            ModelHealth::Ok => {}
            other => {
                self.ocr_on_demand = false;
                self.ocr_on_demand_pending = false;
                self.ocr_status.message = Some(other.describe());
                return;
            }
        }
        let Ok(cache) = self.ocr_cache() else {
            self.ocr_on_demand = false;
            self.ocr_on_demand_pending = false;
            return;
        };
        let rels = candidate_rels(&self.vault);
        let store = self.vault.store();
        let root = self.vault.root.clone();
        let models = model_dir(&self.state_home);
        let control = IndexControl::new();
        let (sender, receiver) = mpsc::channel();
        self.ocr_control = Some(control.clone());
        self.ocr_inbox = Some(receiver);
        self.ocr_status.running = true;
        self.ocr_status.done = 0;
        self.ocr_status.total = rels.len();
        self.ocr_plan_requested = false;
        thread::spawn(move || {
            index_rels(store, &root, &rels, &cache, &models, &control, &sender);
        });
    }

    /// Load cache entries and current image hashes into memory.
    ///
    /// Search reads this index. It does not open the JSON files again on each
    /// keystroke. Unchanged images keep the hash from the last load. The index
    /// only publishes as ready after the cache load succeeds, and it never
    /// reads image bytes for attachments the background worker would skip or
    /// before the recognition models are ready. A power block stops new
    /// recognition only; cached text stays searchable.
    pub(crate) fn reload_ocr_search(&mut self) {
        self.ocr_search.clear();
        self.ocr_search_ready = false;
        self.ocr_search_generation = self.ocr_search_generation.wrapping_add(1);
        self.ocr_refresh = None;
        if !self.settings.recognize_text_in_images {
            self.ocr_hashes.clear();
            self.ocr_hash_stamp.clear();
            return;
        }
        let Ok(cache) = self.ocr_cache() else {
            return;
        };
        if self.ocr_model_health() != ModelHealth::Ok {
            self.ocr_hashes.clear();
            self.ocr_hash_stamp.clear();
            self.ocr_search_ready = true;
            return;
        }
        let rels = candidate_rels(&self.vault);
        let store = self.vault.store();
        let root = self.vault.root.clone();
        if store.capabilities().local_path {
            match build_search_snapshot(
                store.as_ref(),
                &root,
                &rels,
                &cache,
                self.ocr_hashes.clone(),
                self.ocr_hash_stamp.clone(),
            ) {
                Some(snapshot) => {
                    self.ocr_hashes = snapshot.hashes;
                    self.ocr_hash_stamp = snapshot.stamps;
                    self.ocr_search = snapshot.entries;
                    self.ocr_search_ready = true;
                }
                None => {
                    self.ocr_hashes.clear();
                    self.ocr_hash_stamp.clear();
                }
            }
        } else {
            // A SAF provider can stall for an unbounded time. Keep its reads
            // off the UI thread and publish the snapshot when poll drains it.
            let generation = self.ocr_search_generation;
            let (sender, receiver) = mpsc::channel();
            self.ocr_refresh = Some((generation, receiver));
            let hashes = self.ocr_hashes.clone();
            let stamps = self.ocr_hash_stamp.clone();
            thread::spawn(move || {
                let result = match build_search_snapshot(
                    store.as_ref(),
                    &root,
                    &rels,
                    &cache,
                    hashes,
                    stamps,
                ) {
                    Some(snapshot) => OcrRefreshResult::Loaded(snapshot),
                    None => OcrRefreshResult::Failed,
                };
                let _ = sender.send(result);
            });
        }
    }

    /// Open the note that embeds the hit, or the attachment itself.
    pub fn open_image_hit(&mut self, hit: &muninn_core::AttachmentHit) {
        if let Some(id) = hit.note_id {
            self.open_from_search(id);
            return;
        }
        let path = self.vault.root.join(&hit.rel);
        if self.is_saf_vault() {
            if crate::saf_vaults::view_attachment(&self.vault.root, &path) {
                return;
            }
            self.error = Some(t(TextKey::SettingsVaultsSafAttachmentFailed).to_owned());
            return;
        }
        #[cfg(feature = "native")]
        {
            let _ = self.open_externally(&path);
        }
    }

    /// Drop the previous vault's worker and index the vault just opened.
    pub(crate) fn ocr_on_vault_switch(&mut self) {
        self.cancel_ocr();
        self.ocr_text_hash = None;
        self.ocr_last_input = None;
        self.ocr_search_generation = self.ocr_search_generation.wrapping_add(1);
        self.ocr_refresh = None;
        self.ocr_search.clear();
        self.ocr_hashes.clear();
        self.ocr_hash_stamp.clear();
        self.ocr_search_ready = false;
        self.request_ocr_plan();
    }

    /// Remember a real edit. The first observation of the editor is the loaded
    /// note, not typing, so a focused editor does not pause OCR by itself.
    fn note_ocr_input(&mut self) {
        let hash = fnv_hash(self.editor.text.as_bytes());
        if self.ocr_text_hash != Some(hash) {
            if self.ocr_text_hash.is_some() {
                self.ocr_last_input = Some(self.now);
            }
            self.ocr_text_hash = Some(hash);
        }
    }

    fn ocr_paused_for_input(&self) -> bool {
        self.ocr_last_input
            .is_some_and(|at| self.now - at < OCR_INPUT_IDLE)
    }

    fn ocr_cache(&self) -> Result<DerivedCache, muninn_ocr::CacheError> {
        DerivedCache::open(
            &self.state_home,
            &vault_id(&self.vault.root),
            Some(&self.vault.root),
        )
    }
}

/// Image attachments that still need OCR, skipping locked-only files.
///
/// Bytes come from the vault store, so a SAF vault uses the same planner.
pub fn ocr_plan_jobs(vault: &Vault, cache: &DerivedCache) -> Vec<IndexJob> {
    plan_vault_jobs(vault, cache)
}

/// The search index snapshot built off the UI thread for a logical store.
pub(crate) struct OcrSearchSnapshot {
    hashes: BTreeMap<String, String>,
    stamps: BTreeMap<String, (u64, Option<SystemTime>)>,
    entries: Vec<muninn_core::DerivedAttachment>,
}

/// Outcome of one background search-hash refresh.
pub(crate) enum OcrRefreshResult {
    Loaded(OcrSearchSnapshot),
    Failed,
}

fn build_search_snapshot(
    store: &dyn VaultStore,
    root: &Path,
    rels: &[String],
    cache: &DerivedCache,
    mut hashes: BTreeMap<String, String>,
    mut stamps: BTreeMap<String, (u64, Option<SystemTime>)>,
) -> Option<OcrSearchSnapshot> {
    let reliable_mtime = store.capabilities().reliable_mtime;
    let mut live = BTreeSet::new();
    for rel in rels {
        live.insert(rel.clone());
        let path = root.join(rel);
        if !path_stays_in_vault(root, &path) {
            hashes.remove(rel);
            stamps.remove(rel);
            continue;
        }
        let Ok(meta) = store.metadata(&path) else {
            hashes.remove(rel);
            stamps.remove(rel);
            continue;
        };
        if meta.len > muninn_ocr::MAX_INPUT_BYTES as u64 {
            hashes.remove(rel);
            stamps.remove(rel);
            continue;
        }
        let stamp = (meta.len, meta.modified);
        if reliable_mtime
            && meta.modified.is_some()
            && stamps.get(rel) == Some(&stamp)
            && hashes.contains_key(rel)
        {
            continue;
        }
        match store.read_bytes(&path) {
            Ok(bytes) if bytes.len() <= muninn_ocr::MAX_INPUT_BYTES => {
                hashes.insert(rel.clone(), sha256_hex(&bytes));
                stamps.insert(rel.clone(), stamp);
            }
            _ => {
                hashes.remove(rel);
                stamps.remove(rel);
            }
        }
    }
    hashes.retain(|rel, _| live.contains(rel));
    stamps.retain(|rel, _| live.contains(rel));
    let entries = cache
        .try_load_all()
        .ok()?
        .into_iter()
        .map(|entry| muninn_core::DerivedAttachment {
            rel: entry.source_rel,
            sha256: entry.source_sha256,
            text: entry.text,
            lines: entry
                .lines
                .into_iter()
                .map(|line| muninn_core::AttachmentLine {
                    text: line.text,
                    quad: line.quad,
                })
                .collect(),
        })
        .collect();
    Some(OcrSearchSnapshot {
        hashes,
        stamps,
        entries,
    })
}

/// Image paths OCR may read. Metadata only: no file bytes and no hashes.
///
/// While any locked note is still closed, only a vault-relative path named by
/// a readable note is queued. A shared file name is not enough: `secret/orchid.png`
/// must not ride along because a readable note embeds `public/orchid.png`.
fn candidate_rels(vault: &Vault) -> Vec<String> {
    let allowed = readable_paths(vault);
    let hide_unknown = vault
        .notes
        .iter()
        .any(|note| note.is_locked() && note.readable_source().is_none());
    let mut rels = Vec::new();
    for file in vault.files() {
        if !is_image_attachment(&file.rel) {
            continue;
        }
        if hide_unknown && !allowed.contains(&file.rel) {
            continue;
        }
        rels.push(file.rel);
    }
    rels
}

thread_local! {
    static HELD_BYTES: Cell<usize> = const { Cell::new(0) };
    static PEAK_BYTES: Cell<usize> = const { Cell::new(0) };
}

fn hold_bytes(len: usize) {
    HELD_BYTES.with(|held| {
        let now = held.get() + len;
        held.set(now);
        PEAK_BYTES.with(|peak| peak.set(peak.get().max(now)));
    });
}

fn release_bytes(len: usize) {
    HELD_BYTES.with(|held| held.set(held.get().saturating_sub(len)));
}

/// Hash each image and drop its bytes before the next read.
///
/// `Err` reads are not treated as absence: the returned flag tells the caller
/// to skip cache pruning so a permission failure cannot wipe derived text.
fn scan_image_hashes(
    store: &dyn VaultStore,
    root: &Path,
    rels: &[String],
    control: &IndexControl,
) -> (Vec<AttachmentRef>, bool) {
    let mut refs = Vec::new();
    let mut incomplete = false;
    for rel in rels {
        if control.is_cancelled() {
            return (refs, true);
        }
        while control.is_paused() {
            if control.is_cancelled() {
                return (refs, true);
            }
            thread::sleep(Duration::from_millis(40));
        }
        let path = root.join(rel);
        if !path_stays_in_vault(root, &path) {
            incomplete = true;
            continue;
        }
        if let Ok(meta) = store.metadata(&path)
            && meta.len > muninn_ocr::MAX_INPUT_BYTES as u64
        {
            incomplete = true;
            continue;
        }
        let bytes = match store.read_bytes(&path) {
            Ok(bytes) => bytes,
            Err(_) => {
                incomplete = true;
                continue;
            }
        };
        hold_bytes(bytes.len());
        let sha256 = sha256_hex(&bytes);
        release_bytes(bytes.len());
        refs.push(AttachmentRef {
            rel: rel.clone(),
            sha256,
        });
    }
    (refs, incomplete)
}

/// Whether every directory in the vault could be listed. A best-effort walk
/// that skips an unreadable directory must not authorize cache pruning.
fn inventory_complete(store: &dyn VaultStore, root: &Path) -> bool {
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > 64 {
            return false;
        }
        let Ok(entries) = store.read_dir(&dir) else {
            return false;
        };
        for entry in entries {
            if !entry.symlink && entry.kind == EntryKind::Dir {
                stack.push((entry.path, depth + 1));
            }
        }
    }
    true
}

fn path_stays_in_vault(root: &Path, path: &Path) -> bool {
    // Desktop vaults resolve through the real filesystem so a symlink cannot
    // leave the tree. An Android SAF root is a synthetic `/android-saf/<hash>`
    // identity that does not exist on disk, so canonicalize fails; those paths
    // are checked lexically instead.
    if let Ok(real_root) = std::fs::canonicalize(root) {
        let Ok(real_path) = std::fs::canonicalize(path) else {
            return false;
        };
        return real_path == real_root || real_path.starts_with(real_root);
    }
    lexical_path_stays_in_vault(root, path)
}

fn lexical_path_stays_in_vault(root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    let mut depth = 0usize;
    for component in relative.components() {
        match component {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
            }
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    true
}

/// Read each candidate once, hash it once, and OCR only the hashes that are not current.
///
/// Bytes for one image are dropped before the next file is read.
fn index_rels(
    store: Arc<dyn VaultStore>,
    root: &Path,
    rels: &[String],
    cache: &DerivedCache,
    models: &Path,
    control: &IndexControl,
    sender: &mpsc::Sender<IndexEvent>,
) {
    let complete_inventory = inventory_complete(store.as_ref(), root);
    let (refs, read_failed) = scan_image_hashes(store.as_ref(), root, rels, control);
    if complete_inventory && !read_failed {
        let live: Vec<String> = refs.iter().map(|file| file.sha256.clone()).collect();
        let _ = cache.drop_missing(&live);
    }
    if rels.is_empty() {
        let _ = sender.send(IndexEvent::Finished { done: 0 });
        return;
    }
    let reader = match OcrsReader::from_model_dir(models) {
        Ok(reader) => reader,
        Err(error) => {
            let _ = sender.send(IndexEvent::Error(error.to_string()));
            return;
        }
    };
    let planned = plan_jobs(&refs, &cache.load_all(), &reader.id());
    let total = planned.len();
    let mut done = 0;
    let _ = sender.send(IndexEvent::Progress {
        done,
        total,
        rel: None,
    });
    for plan in planned {
        if control.is_cancelled() {
            let _ = sender.send(IndexEvent::Cancelled { done });
            return;
        }
        while control.is_paused() {
            let _ = sender.send(IndexEvent::Paused);
            if control.is_cancelled() {
                let _ = sender.send(IndexEvent::Cancelled { done });
                return;
            }
            thread::sleep(Duration::from_millis(40));
        }
        if control.is_cancelled() {
            let _ = sender.send(IndexEvent::Cancelled { done });
            return;
        }
        let Ok(bytes) = store.read_bytes(&root.join(&plan.rel)) else {
            let _ = sender.send(IndexEvent::Error(format!(
                "could not read {} for OCR",
                plan.rel
            )));
            return;
        };
        let len = bytes.len();
        hold_bytes(len);
        let result = {
            let _gate = control.publish_gate();
            if control.is_cancelled() {
                let _ = sender.send(IndexEvent::Cancelled { done });
                return;
            }
            write_indexed(
                &reader,
                cache,
                &IndexJob {
                    rel: plan.rel.clone(),
                    bytes,
                },
            )
        };
        release_bytes(len);
        if let Err(error) = result {
            let _ = sender.send(IndexEvent::Error(error.to_string()));
            return;
        }
        done += 1;
        let _ = sender.send(IndexEvent::Progress {
            done,
            total,
            rel: Some(plan.rel),
        });
    }
    let _ = sender.send(IndexEvent::Finished { done });
}

/// Image attachments that still need OCR, skipping locked-only files.
fn plan_vault_jobs(vault: &Vault, cache: &DerivedCache) -> Vec<IndexJob> {
    let store = vault.store();
    let mut files = Vec::new();
    let mut jobs = Vec::new();
    for rel in candidate_rels(vault) {
        let path = vault.root.join(&rel);
        let Ok(bytes) = store.read_bytes(&path) else {
            continue;
        };
        files.push((
            AttachmentRef {
                rel,
                sha256: sha256_hex(&bytes),
            },
            bytes,
        ));
    }
    let planned = plan_jobs(
        &files
            .iter()
            .map(|(file, _)| file.clone())
            .collect::<Vec<_>>(),
        &cache.load_all(),
        &muninn_ocr::EngineId::new("ocrs", "0.14.0", muninn_ocr::catalog_hashes()),
    );
    for plan in planned {
        if let Some((_, bytes)) = files.iter().find(|(file, _)| file.rel == plan.rel) {
            jobs.push(IndexJob {
                rel: plan.rel,
                bytes: bytes.clone(),
            });
        }
    }
    jobs
}

fn rel_under_root(root: &Path, path: &Path) -> Option<String> {
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    path.strip_prefix(&root)
        .ok()
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
}

fn readable_paths(vault: &Vault) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for note in &vault.notes {
        let Some(source) = note.readable_source() else {
            continue;
        };
        for attachment in vault.attachments(source, note.id) {
            if let Some(path) = attachment.path
                && let Some(rel) = rel_under_root(&vault.root, &path)
            {
                out.insert(rel);
            }
        }
    }
    out
}

fn download_models(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|error| error.to_string())?;
    for model in &MODELS {
        let bytes = client
            .get(model.url)
            .send()
            .and_then(|response| response.error_for_status())
            .and_then(|response| response.bytes())
            .map_err(|error| format!("{}: {error}", model.url))?;
        install_model(dir, model, &bytes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use muninn_core::lock;
    use muninn_core::testing::TempVault;

    #[test]
    fn a_closed_locked_note_keeps_its_unshared_image_out_of_the_queue() {
        let envelope = lock("# Secret\n\n![[secret.png]]\n", "pw", "Secret").expect("lock");
        let vault_dir = TempVault::new(&[
            ("Secret.md", envelope.as_str()),
            ("Open.md", "# Open\n\n![[open.png]]\n"),
        ]);
        let png = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../muninn-ocr/tests/fixtures/hello.png"),
        )
        .expect("fixture");
        std::fs::write(vault_dir.path().join("secret.png"), &png).expect("secret image");
        std::fs::write(vault_dir.path().join("open.png"), &png).expect("open image");
        let vault = Vault::load(vault_dir.path()).expect("open");
        let home = std::env::temp_dir().join(format!(
            "muninn-ocr-plan-{}-{}",
            std::process::id(),
            vault_dir.path().file_name().unwrap().to_string_lossy()
        ));
        let _ = std::fs::remove_dir_all(&home);
        let cache = DerivedCache::open(&home, "vault", Some(vault_dir.path())).expect("cache");
        let jobs = plan_vault_jobs(&vault, &cache);
        let rels: Vec<_> = jobs.iter().map(|job| job.rel.as_str()).collect();
        assert!(rels.contains(&"open.png"), "{rels:?}");
        assert!(!rels.contains(&"secret.png"), "{rels:?}");
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn a_shared_file_name_does_not_queue_a_locked_notes_image() {
        let envelope = lock("# Secret\n\n![[secret/orchid.png]]\n", "pw", "Secret").expect("lock");
        let vault_dir = TempVault::new(&[
            ("Secret.md", envelope.as_str()),
            ("Public.md", "# Public\n\n![[public/orchid.png]]\n"),
        ]);
        for folder in ["secret", "public"] {
            std::fs::create_dir(vault_dir.path().join(folder)).expect("folder");
        }
        let png = b"orchid-bytes";
        std::fs::write(vault_dir.path().join("secret/orchid.png"), png).expect("secret");
        std::fs::write(vault_dir.path().join("public/orchid.png"), png).expect("public");
        let vault = Vault::load(vault_dir.path()).expect("open");
        let home = std::env::temp_dir().join(format!("muninn-ocr-basename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let cache = DerivedCache::open(&home, "vault", Some(vault_dir.path())).expect("cache");
        let rels: Vec<_> = plan_vault_jobs(&vault, &cache)
            .iter()
            .map(|job| job.rel.clone())
            .collect();
        assert!(
            rels.iter().any(|rel| rel == "public/orchid.png"),
            "{rels:?}"
        );
        assert!(
            !rels.iter().any(|rel| rel == "secret/orchid.png"),
            "{rels:?}"
        );
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn idle_polls_do_not_plan_again() {
        let vault_dir = TempVault::new(&[("Home.md", "hi\n")]);
        let home = vault_dir.path().join("state");
        std::fs::create_dir_all(&home).expect("state");
        let mut state = crate::State::with_state_home(vault_dir.path().to_path_buf(), home);
        state.settings.recognize_text_in_images = true;
        state.ocr_plan_requested = true;
        assert!(state.poll_ocr() || !state.ocr_plan_requested);
        assert!(!state.ocr_plan_requested);
        for _ in 0..8 {
            state.poll_ocr();
        }
        assert!(!state.ocr_plan_requested);
    }

    #[test]
    fn a_focused_editor_pauses_ocr_only_after_an_edit() {
        let vault_dir = TempVault::new(&[("Home.md", "hi\n")]);
        let home = vault_dir.path().join("state");
        std::fs::create_dir_all(&home).expect("state");
        let mut state = crate::State::with_state_home(vault_dir.path().to_path_buf(), home);
        state.settings.recognize_text_in_images = true;
        state.ocr_plan_requested = false;
        let control = IndexControl::new();
        let (_tx, rx) = mpsc::channel();
        state.ocr_control = Some(control.clone());
        state.ocr_inbox = Some(rx);
        state.editor.focused = true;
        state.now = 10.0;
        state.poll_ocr();
        assert!(!control.is_paused());
        state.editor.text.push('x');
        state.poll_ocr();
        assert!(control.is_paused());
        state.now = 12.0;
        state.poll_ocr();
        assert!(!control.is_paused());
    }

    fn battery_state() -> crate::State {
        let vault_dir = TempVault::new(&[("Home.md", "hi\n")]);
        let home = vault_dir.path().join("state");
        std::fs::create_dir_all(&home).expect("state");
        let mut state = crate::State::with_state_home(vault_dir.path().to_path_buf(), home);
        state.settings.recognize_text_in_images = true;
        set_ocr_power(&mut state, true, false, 10);
        state.ocr_plan_requested = false;
        state.ocr_on_demand = false;
        state
    }

    #[test]
    fn recognize_now_does_not_keep_the_battery_gate_open() {
        let mut state = battery_state();
        state.recognize_ocr_now();
        state.set_recognize_text_in_images(false);
        state.set_recognize_text_in_images(true);
        set_ocr_power(&mut state, true, false, 10);
        assert!(!state.ocr_on_demand);
        assert!(state.ocr_waiting_for_power());
        state.recognize_ocr_now();
        state.cancel_ocr();
        assert!(!state.ocr_on_demand);
        assert!(state.ocr_waiting_for_power());
    }

    #[test]
    fn a_plan_made_on_battery_starts_after_charging_resumes() {
        let mut state = battery_state();
        state.request_ocr_plan();
        assert!(state.poll_ocr());
        assert!(state.ocr_plan_requested);
        assert!(state.ocr_status.paused);
        assert!(
            !state.poll_ocr(),
            "blocked plan must not report a change every poll"
        );
        assert!(state.ocr_plan_requested);
        assert!(state.ocr_waiting_for_power());
        set_ocr_power(&mut state, true, true, 50);
        assert!(state.ocr_plan_requested);
        assert!(!state.ocr_waiting_for_power());
    }

    #[test]
    fn android_without_a_power_report_stays_limited() {
        assert_eq!(ocr_power_limited_default(), cfg!(target_os = "android"));
        assert!(!ocr_may_run(true, false, 100, false));
        let vault_dir = TempVault::new(&[("Home.md", "hi\n")]);
        let home = vault_dir.path().join("state");
        std::fs::create_dir_all(&home).expect("state");
        let mut state = crate::State::with_state_home(vault_dir.path().to_path_buf(), home);
        assert!(!state.ocr_charging);
        assert_eq!(state.ocr_battery_percent, 0);
        state.ocr_status.paused = true;
        state.ocr_status.message = Some(t(TextKey::SettingsOcrBatteryPaused).to_owned());
        state.clear_power_paused();
        assert!(!state.ocr_status.paused);
        assert!(state.ocr_status.message.is_none());
    }

    #[test]
    fn scanning_hashes_holds_one_image_and_keeps_a_failed_read() {
        let vault_dir = TempVault::new(&[("Home.md", "hi\n")]);
        std::fs::write(vault_dir.path().join("a.png"), vec![1u8; 1000]).expect("a");
        std::fs::write(vault_dir.path().join("b.png"), vec![2u8; 3000]).expect("b");
        let store = muninn_core::FsStore::new(vault_dir.path());
        PEAK_BYTES.with(|peak| peak.set(0));
        HELD_BYTES.with(|held| held.set(0));
        let (refs, failed) = scan_image_hashes(
            &store,
            vault_dir.path(),
            &["a.png".to_owned(), "b.png".to_owned()],
            &IndexControl::new(),
        );
        assert!(!failed);
        assert_eq!(refs.len(), 2);
        let peak = PEAK_BYTES.with(|peak| peak.get());
        assert!(peak <= 3000, "peak held {peak}");

        let home = std::env::temp_dir().join(format!("muninn-ocr-hold-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("state");
        let cache = DerivedCache::open(&home, "vault", Some(vault_dir.path())).expect("cache");
        let sha = refs[0].sha256.clone();
        cache
            .write(&muninn_ocr::CacheEntry {
                schema: muninn_ocr::CACHE_SCHEMA,
                source_rel: "a.png".to_owned(),
                source_sha256: sha.clone(),
                producer: "test".to_owned(),
                page: None,
                text: "kept".to_owned(),
                lines: Vec::new(),
            })
            .expect("write");
        let deny = DenyRead {
            inner: store,
            deny: true,
        };
        let (_refs, failed) = scan_image_hashes(
            &deny,
            vault_dir.path(),
            &["a.png".to_owned()],
            &IndexControl::new(),
        );
        assert!(failed);
        assert_eq!(cache.load_all().len(), 1, "a failed read must not prune");
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn a_synthetic_saf_root_still_plans_and_hashes_its_images() {
        let root = PathBuf::from("/android-saf/0123456789abcdef");
        assert!(
            std::fs::canonicalize(&root).is_err(),
            "the SAF root must stay off disk"
        );
        let store = muninn_core::MemoryStore::new(&root);
        store.put_file("Home.md", b"# Home\n\n![[pic.png]]\n");
        store.put_file("pic.png", b"saf-image-bytes");
        let vault = Vault::open(std::sync::Arc::new(store)).expect("vault");
        let home = std::env::temp_dir().join(format!("muninn-ocr-saf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let cache = DerivedCache::open(&home, "saf", Some(&vault.root)).expect("cache");
        let jobs = plan_vault_jobs(&vault, &cache);
        assert_eq!(jobs.len(), 1, "{jobs:?}");
        assert_eq!(jobs[0].rel, "pic.png");

        let store = vault.store();
        let (refs, failed) = scan_image_hashes(
            store.as_ref(),
            &vault.root,
            &["pic.png".to_owned()],
            &IndexControl::new(),
        );
        assert!(!failed);
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].rel, "pic.png");

        let escape = vault.root.join("../escape.png");
        assert!(!path_stays_in_vault(&vault.root, &escape));
        let (escaped, failed) = scan_image_hashes(
            store.as_ref(),
            &vault.root,
            &["../escape.png".to_owned()],
            &IndexControl::new(),
        );
        assert!(failed);
        assert!(escaped.is_empty(), "{escaped:?}");
        let _ = std::fs::remove_dir_all(home);
    }

    struct DenyRead {
        inner: muninn_core::FsStore,
        deny: bool,
    }

    impl VaultStore for DenyRead {
        fn root(&self) -> &Path {
            self.inner.root()
        }
        fn read_to_string(&self, path: &Path) -> std::io::Result<String> {
            self.inner.read_to_string(path)
        }
        fn read_bytes(&self, path: &Path) -> std::io::Result<Vec<u8>> {
            if self.deny {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "denied",
                ));
            }
            self.inner.read_bytes(path)
        }
        fn write_atomic(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
            self.inner.write_atomic(path, bytes)
        }
        fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            self.inner.rename(from, to)
        }
        fn remove_file(&self, path: &Path) -> std::io::Result<()> {
            self.inner.remove_file(path)
        }
        fn create_dir(&self, path: &Path) -> std::io::Result<()> {
            self.inner.create_dir(path)
        }
        fn create_dir_all(&self, path: &Path) -> std::io::Result<()> {
            self.inner.create_dir_all(path)
        }
        fn remove_dir(&self, path: &Path) -> std::io::Result<()> {
            self.inner.remove_dir(path)
        }
        fn remove_dir_all(&self, path: &Path) -> std::io::Result<()> {
            self.inner.remove_dir_all(path)
        }
        fn read_dir(&self, path: &Path) -> std::io::Result<Vec<muninn_core::StoreEntry>> {
            self.inner.read_dir(path)
        }
        fn metadata(&self, path: &Path) -> std::io::Result<muninn_core::StoreMeta> {
            self.inner.metadata(path)
        }
        fn symlink_metadata(&self, path: &Path) -> std::io::Result<muninn_core::StoreMeta> {
            self.inner.symlink_metadata(path)
        }
        fn same_file(&self, a: &Path, b: &Path) -> bool {
            self.inner.same_file(a, b)
        }
        fn canonicalize(&self, path: &Path) -> std::io::Result<PathBuf> {
            self.inner.canonicalize(path)
        }
    }

    #[test]
    fn an_unreadable_subdirectory_makes_the_inventory_incomplete() {
        let vault_dir = TempVault::new(&[("Home.md", "hi\n"), ("sub/a.png", "image")]);
        let store = muninn_core::FsStore::new(vault_dir.path());
        assert!(inventory_complete(&store, vault_dir.path()));
        let denied = DenyReadDir {
            inner: store,
            deny_sub: "sub",
        };
        assert!(!inventory_complete(&denied, vault_dir.path()));
    }

    struct DenyReadDir {
        inner: muninn_core::FsStore,
        deny_sub: &'static str,
    }

    impl VaultStore for DenyReadDir {
        fn root(&self) -> &Path {
            self.inner.root()
        }
        fn read_to_string(&self, path: &Path) -> std::io::Result<String> {
            self.inner.read_to_string(path)
        }
        fn read_bytes(&self, path: &Path) -> std::io::Result<Vec<u8>> {
            self.inner.read_bytes(path)
        }
        fn write_atomic(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
            self.inner.write_atomic(path, bytes)
        }
        fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            self.inner.rename(from, to)
        }
        fn remove_file(&self, path: &Path) -> std::io::Result<()> {
            self.inner.remove_file(path)
        }
        fn create_dir(&self, path: &Path) -> std::io::Result<()> {
            self.inner.create_dir(path)
        }
        fn create_dir_all(&self, path: &Path) -> std::io::Result<()> {
            self.inner.create_dir_all(path)
        }
        fn remove_dir(&self, path: &Path) -> std::io::Result<()> {
            self.inner.remove_dir(path)
        }
        fn remove_dir_all(&self, path: &Path) -> std::io::Result<()> {
            self.inner.remove_dir_all(path)
        }
        fn read_dir(&self, path: &Path) -> std::io::Result<Vec<muninn_core::StoreEntry>> {
            if path.file_name().and_then(|n| n.to_str()) == Some(self.deny_sub) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "denied",
                ));
            }
            self.inner.read_dir(path)
        }
        fn metadata(&self, path: &Path) -> std::io::Result<muninn_core::StoreMeta> {
            self.inner.metadata(path)
        }
        fn symlink_metadata(&self, path: &Path) -> std::io::Result<muninn_core::StoreMeta> {
            self.inner.symlink_metadata(path)
        }
        fn same_file(&self, a: &Path, b: &Path) -> bool {
            self.inner.same_file(a, b)
        }
        fn canonicalize(&self, path: &Path) -> std::io::Result<PathBuf> {
            self.inner.canonicalize(path)
        }
    }

    #[test]
    fn relocking_cancels_and_waits_for_an_in_flight_cache_publisher() {
        let vault_dir = TempVault::new(&[("Home.md", "hi\n")]);
        let home = vault_dir
            .path()
            .with_extension(format!("state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("state");
        let mut state = crate::State::with_state_home(vault_dir.path().to_path_buf(), home.clone());
        state.settings.recognize_text_in_images = true;
        let id = state.vault.resolve("Home").expect("Home");
        let control = IndexControl::new();
        let held = control.clone();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let holder = std::thread::spawn(move || {
            let _gate = held.publish_gate();
            let _ = entered_tx.send(());
            let _ = release_rx.recv();
        });
        entered_rx.recv().expect("publisher entered");
        state.ocr_control = Some(control.clone());
        let (_tx, rx) = mpsc::channel();
        state.ocr_inbox = Some(rx);
        let (go_tx, go_rx) = mpsc::channel();
        let releaser = std::thread::spawn(move || {
            let _ = go_rx.recv();
            std::thread::sleep(Duration::from_millis(80));
            let _ = release_tx.send(());
        });
        let started = std::time::Instant::now();
        go_tx.send(()).expect("signal releaser");
        state.forget_unlocked_note(id);
        let waited = started.elapsed();
        holder.join().expect("publisher");
        releaser.join().expect("releaser");
        assert!(control.is_cancelled());
        assert!(waited >= Duration::from_millis(40), "waited {waited:?}");
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn reload_drops_hashes_for_missing_and_oversized_images() {
        let vault_dir = TempVault::new(&[("Home.md", "# Home\n")]);
        let home = vault_dir
            .path()
            .with_extension(format!("state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("state");
        std::fs::write(vault_dir.path().join("gone.png"), b"gone").expect("gone");
        let huge = std::fs::File::create(vault_dir.path().join("huge.png")).expect("huge");
        huge.set_len(muninn_ocr::MAX_INPUT_BYTES as u64 + 1)
            .expect("sparse huge");
        let mut state = crate::State::with_state_home(vault_dir.path().to_path_buf(), home.clone());
        state.settings.recognize_text_in_images = true;
        mark_models_ready(&mut state);
        state.ocr_hashes.insert("gone.png".into(), "old".into());
        state.ocr_hashes.insert("huge.png".into(), "old".into());
        state.ocr_hash_stamp.insert("gone.png".into(), (4, None));
        state.ocr_hash_stamp.insert("huge.png".into(), (4, None));
        std::fs::remove_file(vault_dir.path().join("gone.png")).expect("remove");
        // The vault still lists both files; metadata/limit checks must clear
        // their old hashes instead of retaining stale searchable entries.
        state.reload_ocr_search();
        assert!(!state.ocr_hashes.contains_key("gone.png"));
        assert!(!state.ocr_hashes.contains_key("huge.png"));
        assert!(!state.ocr_hash_stamp.contains_key("gone.png"));
        assert!(!state.ocr_hash_stamp.contains_key("huge.png"));
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn image_change_marks_search_index_dirty() {
        let vault_dir = TempVault::new(&[("Home.md", "# Home\n")]);
        let home = vault_dir.path().join("state");
        std::fs::create_dir_all(&home).expect("state");
        let mut state = crate::State::with_state_home(vault_dir.path().to_path_buf(), home);
        state.settings.recognize_text_in_images = true;
        state.ocr_search_ready = true;
        state.note_ocr_images_changed();
        assert!(state.ocr_plan_requested);
        assert!(!state.ocr_search_ready);
    }

    fn mark_models_ready(state: &mut crate::State) {
        let stamp = model_stamp(&model_dir(&state.state_home));
        *state.ocr_health.borrow_mut() = Some((stamp, ModelHealth::Ok));
    }

    #[test]
    fn reload_requires_ready_models_and_a_readable_cache() {
        let vault_dir = TempVault::new(&[("Home.md", "# Home\n\n![[pic.png]]\n")]);
        std::fs::write(vault_dir.path().join("pic.png"), b"image-bytes").expect("image");
        let home = std::env::temp_dir().join(format!(
            "muninn-ocr-search-{}-{}",
            std::process::id(),
            vault_dir.path().file_name().unwrap().to_string_lossy()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("state");
        let mut state = crate::State::with_state_home(vault_dir.path().to_path_buf(), home.clone());
        state.settings.recognize_text_in_images = true;
        state.reload_ocr_search();
        assert!(
            state.ocr_hashes.is_empty(),
            "models must be ready before hashing"
        );
        assert!(
            state.ocr_search_ready,
            "an unavailable model folder is still settled"
        );
        assert!(state.search_image_hits_for("orchard").is_empty());

        let cache = state.ocr_cache().expect("cache");
        cache
            .write(&muninn_ocr::CacheEntry {
                schema: muninn_ocr::CACHE_SCHEMA,
                source_rel: "pic.png".to_owned(),
                source_sha256: sha256_hex(b"image-bytes"),
                producer: "fake@1".to_owned(),
                page: None,
                text: "hidden orchard".to_owned(),
                lines: Vec::new(),
            })
            .expect("write");
        mark_models_ready(&mut state);
        state.reload_ocr_search();
        assert_eq!(state.search_image_hits_for("orchard").len(), 1);

        // A cache directory that cannot be read must not publish as ready.
        std::fs::remove_dir_all(cache.root()).expect("remove cache dir");
        std::fs::write(cache.root(), b"not a directory").expect("block cache path");
        state.reload_ocr_search();
        assert!(!state.ocr_search_ready);
        assert!(state.ocr_search.is_empty());
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn search_refresh_skips_images_only_referenced_by_closed_locked_notes() {
        let envelope = lock("# Secret\n\n![[secret.png]]\n", "pw", "Secret").expect("lock");
        let vault_dir = TempVault::new(&[
            ("Secret.md", envelope.as_str()),
            ("Open.md", "# Open\n\n![[open.png]]\n"),
        ]);
        std::fs::write(vault_dir.path().join("secret.png"), b"secret-bytes").expect("secret");
        std::fs::write(vault_dir.path().join("open.png"), b"open-bytes").expect("open");
        let home = std::env::temp_dir().join(format!(
            "muninn-ocr-locked-search-{}-{}",
            std::process::id(),
            vault_dir.path().file_name().unwrap().to_string_lossy()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("state");
        let mut state = crate::State::with_state_home(vault_dir.path().to_path_buf(), home.clone());
        state.settings.recognize_text_in_images = true;
        mark_models_ready(&mut state);
        state.reload_ocr_search();
        assert!(state.ocr_hashes.contains_key("open.png"));
        assert!(!state.ocr_hashes.contains_key("secret.png"));
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn partial_clear_failure_drops_matching_hits_from_memory() {
        let vault_dir = TempVault::new(&[("Home.md", "# Home\n\n![[pic.png]]\n")]);
        std::fs::write(vault_dir.path().join("pic.png"), b"image-bytes").expect("image");
        let home = std::env::temp_dir().join(format!(
            "muninn-ocr-clear-{}-{}",
            std::process::id(),
            vault_dir.path().file_name().unwrap().to_string_lossy()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("state");
        let mut state = crate::State::with_state_home(vault_dir.path().to_path_buf(), home.clone());
        state.settings.recognize_text_in_images = true;
        mark_models_ready(&mut state);
        let cache = state.ocr_cache().expect("cache");
        cache
            .write(&muninn_ocr::CacheEntry {
                schema: muninn_ocr::CACHE_SCHEMA,
                source_rel: "pic.png".to_owned(),
                source_sha256: sha256_hex(b"image-bytes"),
                producer: "fake@1".to_owned(),
                page: None,
                text: "orchard".to_owned(),
                lines: Vec::new(),
            })
            .expect("write");
        state.reload_ocr_search();
        assert_eq!(state.search_image_hits_for("orchard").len(), 1);

        // Break the cache root so clear fails. The in-memory snapshot must
        // still be discarded instead of continuing to match stale entries.
        let cache_root = cache.root().to_path_buf();
        std::fs::remove_dir_all(&cache_root).expect("remove cache dir");
        std::fs::write(&cache_root, b"not a directory").expect("block cache path");
        state.clear_ocr_cache();
        assert!(
            state.ocr_status.message.is_some(),
            "clear error is reported"
        );
        assert!(!state.ocr_search_ready);
        assert!(state.search_image_hits_for("orchard").is_empty());
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn sidebar_image_row_is_focusable_named_and_opens_from_the_keyboard() {
        use rune::{Env, Key, KeyEvent, Mods, Runtime};

        let vault_dir = TempVault::new(&[("Alpha.md", "# Alpha\n\n![[pic.png]]\n")]);
        std::fs::write(vault_dir.path().join("pic.png"), b"image-bytes").expect("image");
        let home = std::env::temp_dir().join(format!(
            "muninn-ocr-row-{}-{}",
            std::process::id(),
            vault_dir.path().file_name().unwrap().to_string_lossy()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("state");
        let mut state = crate::State::with_state_home(vault_dir.path().to_path_buf(), home.clone());
        state.settings.recognize_text_in_images = true;
        mark_models_ready(&mut state);
        state
            .ocr_cache()
            .expect("cache")
            .write(&muninn_ocr::CacheEntry {
                schema: muninn_ocr::CACHE_SCHEMA,
                source_rel: "pic.png".to_owned(),
                source_sha256: sha256_hex(b"image-bytes"),
                producer: "fake@1".to_owned(),
                page: None,
                text: "orchard".to_owned(),
                lines: Vec::new(),
            })
            .expect("write");
        state.reload_ocr_search();
        state.search.replace_text("orchard");
        state.editor.focused = false;
        state.search.focused = false;
        let alpha = state.vault.resolve("Alpha").expect("Alpha");
        let mut rt = Runtime::new(state, crate::view, (1180.0, 780.0), Env::new(true, 2.0));
        rt.poll = Some(crate::poll);
        rt.on_key = Some(crate::on_key);
        rt.frame(0.0);
        let row = rt
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some("search-image-0") && !element.exiting)
            .expect("image row");
        assert_eq!(row.role, "button");
        assert!(row.focusable, "image row is a Tab stop");
        assert!(
            row.label
                .as_deref()
                .is_some_and(|label| label.contains("pic.png")),
            "image row has a named action: {:?}",
            row.label
        );
        let key = |key: Key| KeyEvent {
            key,
            mods: Mods::default(),
        };
        let focused = |rt: &Runtime<crate::State>| {
            rt.elements()
                .into_iter()
                .find(|element| element.focused && !element.exiting)
                .and_then(|element| element.key)
        };
        for _ in 0..240 {
            if focused(&rt).as_deref() == Some("search-image-0") {
                break;
            }
            rt.key(key(Key::Tab));
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(focused(&rt).as_deref(), Some("search-image-0"));
        rt.key(key(Key::Enter));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.selected, Some(alpha));
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn set_ocr_power_reports_when_eligibility_changes() {
        let mut state = battery_state();
        assert!(!set_ocr_power(&mut state, true, false, 10));
        assert!(set_ocr_power(&mut state, true, true, 50));
        assert!(!set_ocr_power(&mut state, true, true, 50));
        assert!(set_ocr_power(&mut state, true, false, 50));
    }

    #[test]
    fn clear_cache_drops_recognize_now_and_pending_overrides() {
        let mut state = battery_state();
        state.ocr_on_demand = true;
        state.ocr_on_demand_pending = true;
        state.clear_ocr_cache();
        assert!(!state.ocr_on_demand);
        assert!(!state.ocr_on_demand_pending);
        assert!(state.ocr_waiting_for_power());
    }

    #[test]
    fn recognize_now_during_active_run_authorizes_the_follow_up_plan() {
        let vault_dir = TempVault::new(&[("Home.md", "hi\n")]);
        let home = std::env::temp_dir().join(format!(
            "muninn-ocr-followup-{}-{}",
            std::process::id(),
            vault_dir.path().file_name().unwrap().to_string_lossy()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("state");
        let mut state = crate::State::with_state_home(vault_dir.path().to_path_buf(), home.clone());
        state.settings.recognize_text_in_images = true;
        set_ocr_power(&mut state, true, false, 10);
        mark_models_ready(&mut state);
        let control = IndexControl::new();
        let (tx, rx) = mpsc::channel();
        state.ocr_control = Some(control);
        state.ocr_inbox = Some(rx);
        state.ocr_plan_requested = true;
        state.recognize_ocr_now();
        assert!(state.ocr_on_demand);
        assert!(state.ocr_on_demand_pending);
        tx.send(IndexEvent::Finished { done: 0 }).expect("finish");
        assert!(state.poll_ocr());
        assert!(
            state.ocr_on_demand,
            "override must carry into the pending follow-up queue"
        );
        assert!(state.ocr_inbox.is_some(), "follow-up worker started");
        assert!(!state.ocr_on_demand_pending);
        state.cancel_ocr();
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn background_boundary_pauses_the_worker() {
        let mut state = battery_state();
        let control = IndexControl::new();
        state.ocr_control = Some(control.clone());
        state.pause_ocr_for_background();
        assert!(control.is_paused());
    }

    fn install_ocr_models(state_home: &std::path::Path) -> bool {
        let source = std::env::var_os("MUNINN_OCR_MODELS")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from("/tmp/muninn-ocr-models"));
        if check_models(Some(&source)) != ModelHealth::Ok {
            return false;
        }
        let dest = model_dir(state_home);
        std::fs::create_dir_all(&dest).expect("model dir");
        for model in MODELS {
            std::fs::copy(source.join(model.name), dest.join(model.name)).expect("copy model");
        }
        check_models(Some(&dest)) == ModelHealth::Ok
    }

    #[test]
    fn cached_image_hits_stay_searchable_while_power_blocks_ocr() {
        let vault_dir = TempVault::new(&[("Home.md", "# Home\n\n![[pic.png]]\n")]);
        std::fs::write(vault_dir.path().join("pic.png"), b"image-bytes").expect("image");
        let home = std::env::temp_dir().join(format!(
            "muninn-ocr-power-search-{}-{}",
            std::process::id(),
            vault_dir.path().file_name().unwrap().to_string_lossy()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("state");
        let mut state = crate::State::with_state_home(vault_dir.path().to_path_buf(), home.clone());
        state.settings.recognize_text_in_images = true;
        let models_installed = install_ocr_models(&home);
        if !models_installed {
            mark_models_ready(&mut state);
        }
        let cached_bytes = if models_installed {
            let png = std::fs::read(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../muninn-ocr/tests/fixtures/hello.png"),
            )
            .expect("fixture");
            std::fs::write(vault_dir.path().join("pic.png"), &png).expect("image");
            state.reload(None);
            png
        } else {
            b"image-bytes".to_vec()
        };
        let producer = if models_installed {
            muninn_ocr::EngineId::new("ocrs", "0.14.0", muninn_ocr::catalog_hashes()).producer_id()
        } else {
            "fake@1".to_owned()
        };
        state
            .ocr_cache()
            .expect("cache")
            .write(&muninn_ocr::CacheEntry {
                schema: muninn_ocr::CACHE_SCHEMA,
                source_rel: "pic.png".to_owned(),
                source_sha256: sha256_hex(&cached_bytes),
                producer,
                page: None,
                text: "hidden orchard".to_owned(),
                lines: Vec::new(),
            })
            .expect("write");
        set_ocr_power(&mut state, true, false, 10);
        state.reload_ocr_search();
        assert!(state.ocr_waiting_for_power());
        assert!(state.ocr_search_ready);
        assert_eq!(state.search_image_hits_for("orchard").len(), 1);
        state.request_ocr_plan();
        state.poll_ocr();
        assert!(
            state.ocr_inbox.is_none(),
            "power must still block new recognition"
        );
        assert_eq!(state.search_image_hits_for("orchard").len(), 1);

        if models_installed {
            let png = std::fs::read(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../muninn-ocr/tests/fixtures/two-column.png"),
            )
            .expect("fixture");
            std::fs::write(vault_dir.path().join("columns.png"), &png).expect("new image");
            std::fs::write(
                vault_dir.path().join("Home.md"),
                "# Home\n\n![[pic.png]]\n\n![[columns.png]]\n",
            )
            .expect("note");
            state.reload(None);
            set_ocr_power(&mut state, true, false, 10);
            state.reload_ocr_search();
            assert_eq!(state.search_image_hits_for("orchard").len(), 1);
            assert!(
                state
                    .ocr_cache()
                    .expect("cache")
                    .read(&sha256_hex(&png))
                    .is_none(),
                "a power block must not index the new image"
            );

            set_ocr_power(&mut state, true, true, 50);
            state.request_ocr_plan();
            // Reload counted as editor input. Advance the clock past the idle
            // window so the allowed run is not held by the typing pause.
            state.now = 10.0;
            let deadline = std::time::Instant::now() + Duration::from_secs(60);
            loop {
                state.now += 0.05;
                state.poll_ocr();
                if state
                    .ocr_cache()
                    .expect("cache")
                    .read(&sha256_hex(&png))
                    .is_some()
                    && !state.ocr_busy()
                {
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "allowed OCR did not index the new image: {:?}",
                    state.ocr_status.message
                );
                std::thread::sleep(Duration::from_millis(20));
            }
            state.reload_ocr_search();
            assert_eq!(state.search_image_hits_for("orchard").len(), 1);
            let indexed = state
                .ocr_cache()
                .expect("cache")
                .read(&sha256_hex(&png))
                .expect("new image indexed");
            assert!(
                indexed.text.to_ascii_uppercase().contains("ALPHA")
                    || indexed.text.to_ascii_uppercase().contains("BETA"),
                "indexed text was {:?}",
                indexed.text
            );
        }
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn logical_store_search_refresh_runs_off_the_ui_thread() {
        let tmp = TempVault::new(&[("Home.md", "# Home\n")]);
        let home = std::env::temp_dir().join(format!(
            "muninn-ocr-logical-{}-{}",
            std::process::id(),
            tmp.path().file_name().unwrap().to_string_lossy()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("state");
        let mut state = crate::State::with_state_home(tmp.path().to_path_buf(), home.clone());
        let store = muninn_core::MemoryStore::new("/android-saf/logical-test");
        store.put_file("Home.md", b"# Home\n\n![[pic.png]]\n");
        let bytes = b"saf-image-bytes";
        store.put_file("pic.png", bytes);
        state
            .install_store(std::sync::Arc::new(store))
            .expect("store");
        state.settings.recognize_text_in_images = true;
        mark_models_ready(&mut state);
        let cache = state.ocr_cache().expect("cache");
        cache
            .write(&muninn_ocr::CacheEntry {
                schema: muninn_ocr::CACHE_SCHEMA,
                source_rel: "pic.png".to_owned(),
                source_sha256: sha256_hex(bytes),
                producer: "fake@1".to_owned(),
                page: None,
                text: "orchard".to_owned(),
                lines: Vec::new(),
            })
            .expect("write");
        state.reload_ocr_search();
        assert!(
            state.ocr_refresh.is_some(),
            "logical-store reads must move off the UI thread"
        );
        for _ in 0..200 {
            state.poll_ocr();
            if state.ocr_search_ready {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(state.ocr_search_ready);
        assert_eq!(state.search_image_hits_for("orchard").len(), 1);
        let _ = std::fs::remove_dir_all(home);
    }
}

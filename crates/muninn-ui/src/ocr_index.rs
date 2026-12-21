//! Background OCR of image attachments (#M3).
//!
//! One worker at a time, like document import: a `std::thread` sends progress
//! through `mpsc`, and [`crate::poll`] drains it. Bytes come from
//! [`muninn_core::VaultStore::read_bytes`], never from a raw path walk, so a
//! later Android SAF vault can use the same planner. The cache stays in the
//! state home. Locked notes never produce a vault sidecar, and an attachment
//! that is not referenced by any readable note is skipped while a locked note
//! is still closed.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use muninn_core::{Vault, VaultStore};
use muninn_i18n::{Key as TextKey, t};
use muninn_ocr::{
    AttachmentRef, DerivedCache, IndexControl, IndexEvent, IndexJob, MODELS, ModelHealth,
    OcrsReader, TextReader, check_models, install_model, is_image_attachment, model_dir, plan_jobs,
    sha256_hex,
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
pub fn set_ocr_power(state: &mut State, limited: bool, charging: bool, percent: u8) {
    state.ocr_power_limited = limited;
    state.ocr_charging = charging;
    state.ocr_battery_percent = percent.min(100);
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
            self.ocr_status = OcrStatus::default();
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
        self.cancel_ocr();
        if let Ok(cache) = self.ocr_cache() {
            let _ = cache.clear();
        }
        self.ocr_status = OcrStatus::default();
        self.ocr_status.message = Some(t(TextKey::SettingsOcrCacheCleared).to_owned());
        self.reload_ocr_search();
        self.request_ocr_plan();
    }

    /// Ask for one OCR pass. Idle polls do not plan; a vault open, a file
    /// change, the settings toggle, or a finished model download does.
    pub(crate) fn request_ocr_plan(&mut self) {
        if self.settings.recognize_text_in_images {
            self.ocr_plan_requested = true;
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

        if !self.settings.recognize_text_in_images {
            self.ocr_plan_requested = false;
            if self.ocr_inbox.is_some() {
                self.cancel_ocr();
                changed = true;
            }
            return changed;
        }
        if !self.ocr_search_ready && !self.loading() {
            self.reload_ocr_search();
        }

        let power_ok = ocr_may_run(
            self.ocr_power_limited,
            self.ocr_charging,
            self.ocr_battery_percent,
            self.ocr_on_demand,
        );
        if let Some(control) = self.ocr_control.as_ref() {
            if self.is_typing() || !power_ok {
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
                self.ocr_status.paused = false;
                changed = true;
            }
        }

        let mut finished = false;
        let mut refresh_search = false;
        if let Some(inbox) = self.ocr_inbox.as_ref() {
            loop {
                match inbox.try_recv() {
                    Ok(IndexEvent::Progress { done, total, .. }) => {
                        self.ocr_status.done = done;
                        self.ocr_status.total = total;
                        self.ocr_status.running = true;
                        refresh_search = true;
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
        if refresh_search || finished {
            self.reload_ocr_search();
        }
        if finished {
            self.ocr_inbox = None;
            self.ocr_control = None;
            self.ocr_on_demand = false;
        }
        if self.ocr_inbox.is_none() && self.ocr_plan_requested && !self.loading() {
            self.ocr_plan_requested = false;
            self.start_ocr_if_ready();
            changed = true;
        }
        changed
    }

    /// Stop the worker. The current item may still finish.
    pub(crate) fn cancel_ocr(&mut self) {
        if let Some(control) = self.ocr_control.as_ref() {
            control.cancel();
        }
        self.ocr_inbox = None;
        self.ocr_control = None;
        self.ocr_status.running = false;
        self.ocr_status.paused = false;
    }

    /// Run the current OCR queue even when the phone is on battery.
    pub fn recognize_ocr_now(&mut self) {
        self.ocr_on_demand = true;
        self.start_ocr_if_ready();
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
        if !self.settings.recognize_text_in_images || self.ocr_inbox.is_some() || self.loading() {
            self.ocr_plan_requested = true;
            return;
        }
        if !ocr_may_run(
            self.ocr_power_limited,
            self.ocr_charging,
            self.ocr_battery_percent,
            self.ocr_on_demand,
        ) {
            self.ocr_status.paused = true;
            self.ocr_status.message = Some(t(TextKey::SettingsOcrBatteryPaused).to_owned());
            return;
        }
        match self.ocr_model_health() {
            ModelHealth::Ok => {}
            other => {
                self.ocr_status.message = Some(other.describe());
                return;
            }
        }
        let Ok(cache) = self.ocr_cache() else {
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
        thread::spawn(move || {
            index_rels(store, &root, &rels, &cache, &models, &control, &sender);
        });
    }

    /// Load cache entries and current image hashes into memory.
    ///
    /// Search reads this index. It does not open the JSON files again on each
    /// keystroke. A stale entry stays in the list and is skipped when its hash
    /// no longer matches.
    pub(crate) fn reload_ocr_search(&mut self) {
        self.ocr_search.clear();
        self.ocr_hashes.clear();
        self.ocr_search_ready = true;
        if !self.settings.recognize_text_in_images {
            return;
        }
        let Ok(cache) = self.ocr_cache() else {
            return;
        };
        let store = self.vault.store();
        for file in self.vault.files() {
            if !is_image_attachment(&file.rel) {
                continue;
            }
            let path = self.vault.root.join(&file.rel);
            if let Ok(bytes) = store.read_bytes(&path) {
                self.ocr_hashes.insert(file.rel.clone(), sha256_hex(&bytes));
            }
        }
        for entry in cache.load_all() {
            self.ocr_search.push(muninn_core::DerivedAttachment {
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

/// Image paths OCR may read. Metadata only: no file bytes and no hashes.
fn candidate_rels(vault: &Vault) -> Vec<String> {
    let allowed = readable_attachments(vault);
    let hide_unknown = vault
        .notes
        .iter()
        .any(|note| note.is_locked() && note.readable_source().is_none());
    let mut rels = Vec::new();
    for file in vault.files() {
        if !is_image_attachment(&file.rel) {
            continue;
        }
        if hide_unknown && !allowed.contains(&file.rel) && !allowed_by_name(&allowed, &file) {
            continue;
        }
        rels.push(file.rel);
    }
    rels
}

/// Read each candidate once, hash it once, and OCR only the hashes that are not current.
fn index_rels(
    store: Arc<dyn VaultStore>,
    root: &Path,
    rels: &[String],
    cache: &DerivedCache,
    models: &Path,
    control: &IndexControl,
    sender: &mpsc::Sender<IndexEvent>,
) {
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
    let mut files = Vec::new();
    let mut live = Vec::new();
    for rel in rels {
        let Ok(bytes) = store.read_bytes(&root.join(rel)) else {
            continue;
        };
        let sha256 = sha256_hex(&bytes);
        live.push(sha256.clone());
        files.push((
            AttachmentRef {
                rel: rel.clone(),
                sha256,
            },
            bytes,
        ));
    }
    let _ = cache.drop_missing(&live);
    let planned = plan_jobs(
        &files
            .iter()
            .map(|(file, _)| file.clone())
            .collect::<Vec<_>>(),
        &cache.load_all(),
        &reader.id(),
    );
    let mut jobs = Vec::new();
    for plan in planned {
        if let Some((_, bytes)) = files.iter().find(|(file, _)| file.rel == plan.rel) {
            jobs.push(IndexJob {
                rel: plan.rel,
                bytes: bytes.clone(),
            });
        }
    }
    muninn_ocr::run_index(&reader, cache, &jobs, control, sender);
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

fn readable_attachments(vault: &Vault) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for note in &vault.notes {
        let Some(source) = note.readable_source() else {
            continue;
        };
        for attachment in vault.attachments(source, note.id) {
            if let Some(path) = attachment.path
                && let Ok(rel) = path.strip_prefix(&vault.root)
            {
                out.insert(rel.to_string_lossy().replace('\\', "/"));
            }
            out.insert(attachment.name);
        }
    }
    out
}

fn allowed_by_name(allowed: &BTreeSet<String>, file: &muninn_core::VaultFile) -> bool {
    allowed.contains(&file.rel) || allowed.contains(&file.name)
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
}

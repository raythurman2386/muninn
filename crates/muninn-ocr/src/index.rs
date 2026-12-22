//! One-at-a-time OCR jobs with pause and cancel.
//!
//! The UI builds the job list and owns the worker thread. This module runs
//! the jobs: decode in memory, read with a [`TextReader`], write the cache.
//! Pause waits between items; cancel stops before the next item.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::cache::{CACHE_SCHEMA, CacheEntry, CacheError, DerivedCache};
use crate::decode::decode_rgb;
use crate::engine::{OcrError, TextReader};

/// Shared pause and cancel flags for one indexing run.
#[derive(Clone, Debug, Default)]
pub struct IndexControl {
    pause: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    /// Held only around a cache write, so a clear can wait out the current publish.
    publish: Arc<Mutex<()>>,
}

impl IndexControl {
    /// A running control: not paused, not cancelled.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ask the worker to wait between items.
    pub fn pause(&self) {
        self.pause.store(true, Ordering::SeqCst);
    }

    /// Let a paused worker continue.
    pub fn resume(&self) {
        self.pause.store(false, Ordering::SeqCst);
    }

    /// Stop before the next item. The current item still finishes.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.pause.store(false, Ordering::SeqCst);
    }

    /// Whether pause is set.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.pause.load(Ordering::SeqCst)
    }

    /// Whether cancel is set.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// Lock out cache publishes. A clear holds this until the cache is deleted.
    pub fn publish_gate(&self) -> std::sync::MutexGuard<'_, ()> {
        self.publish
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }
}

/// One attachment ready to OCR.
#[derive(Clone, Debug)]
pub struct IndexJob {
    /// Vault-relative path.
    pub rel: String,
    /// File bytes read through the vault store.
    pub bytes: Vec<u8>,
}

/// Progress from the worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IndexEvent {
    /// A job started or finished.
    Progress {
        /// Items finished so far.
        done: usize,
        /// Items in this run.
        total: usize,
        /// Path of the item just finished, if any.
        rel: Option<String>,
    },
    /// The worker is waiting because pause is set.
    Paused,
    /// Every job finished.
    Finished {
        /// Items written to the cache.
        done: usize,
    },
    /// Cancel stopped the run.
    Cancelled {
        /// Items finished before cancel.
        done: usize,
    },
    /// The run could not start, for example because the models did not load.
    Error(String),
}

/// Why one indexed image could not be stored.
#[derive(Debug)]
pub enum IndexWriteError {
    /// The OCR engine failed on a valid image.
    Ocr(OcrError),
    /// The derived-text cache could not be written.
    Cache(CacheError),
}

impl std::fmt::Display for IndexWriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ocr(error) => write!(f, "{error}"),
            Self::Cache(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for IndexWriteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Ocr(error) => Some(error),
            Self::Cache(error) => Some(error),
        }
    }
}

/// Run `jobs` one at a time, writing cache entries as each succeeds.
pub fn run_index(
    reader: &dyn TextReader,
    cache: &DerivedCache,
    jobs: &[IndexJob],
    control: &IndexControl,
    events: &Sender<IndexEvent>,
) {
    let total = jobs.len();
    let mut done = 0;
    let _ = events.send(IndexEvent::Progress {
        done,
        total,
        rel: None,
    });
    for job in jobs {
        if control.is_cancelled() {
            let _ = events.send(IndexEvent::Cancelled { done });
            return;
        }
        while control.is_paused() {
            let _ = events.send(IndexEvent::Paused);
            if control.is_cancelled() {
                let _ = events.send(IndexEvent::Cancelled { done });
                return;
            }
            thread::sleep(Duration::from_millis(40));
        }
        if control.is_cancelled() {
            let _ = events.send(IndexEvent::Cancelled { done });
            return;
        }
        let result = {
            let _gate = control.publish_gate();
            if control.is_cancelled() {
                let _ = events.send(IndexEvent::Cancelled { done });
                return;
            }
            write_indexed(reader, cache, job)
        };
        if let Err(error) = result {
            let _ = events.send(IndexEvent::Error(error.to_string()));
            return;
        }
        done += 1;
        let _ = events.send(IndexEvent::Progress {
            done,
            total,
            rel: Some(job.rel.clone()),
        });
    }
    let _ = events.send(IndexEvent::Finished { done });
}

/// Decode one image and cache the text, or an empty entry when decode fails.
///
/// Engine and cache failures propagate so callers do not count the item as
/// written or persist a false "no text found" result.
///
/// # Errors
///
/// Returns [`IndexWriteError::Ocr`] when the engine fails on a decoded image,
/// and [`IndexWriteError::Cache`] when the entry cannot be persisted.
pub fn write_indexed(
    reader: &dyn TextReader,
    cache: &DerivedCache,
    job: &IndexJob,
) -> Result<(), IndexWriteError> {
    let hash = crate::cache::sha256_hex(&job.bytes);
    let (text, lines) = match decode_rgb(&job.bytes) {
        Ok(image) => match reader.read(&image) {
            Ok(output) => (output.joined_text(), output.lines),
            Err(error) => return Err(IndexWriteError::Ocr(error)),
        },
        // A failed decode is recorded under the file hash so the next plan
        // skips it until the bytes change.
        Err(_) => (String::new(), Vec::new()),
    };
    let entry = CacheEntry {
        schema: CACHE_SCHEMA,
        source_rel: job.rel.clone(),
        source_sha256: hash,
        producer: reader.id().producer_id(),
        page: None,
        text,
        lines,
    };
    cache.write(&entry).map_err(IndexWriteError::Cache)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::OcrLine;
    use crate::testing::FakeReader;
    use std::fs;
    use std::sync::atomic::AtomicU64;
    use std::sync::mpsc;

    static TEMP: AtomicU64 = AtomicU64::new(0);

    fn cache() -> (std::path::PathBuf, DerivedCache) {
        let dir = std::env::temp_dir().join(format!(
            "muninn-ocr-index-{}-{}",
            std::process::id(),
            TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("temp");
        let cache = DerivedCache::open(&dir, "v1", None).expect("cache");
        (dir, cache)
    }

    fn png() -> Vec<u8> {
        include_bytes!("../tests/fixtures/hello.png").to_vec()
    }

    fn reader() -> FakeReader {
        FakeReader::new(vec![OcrLine {
            text: "HELLO".to_owned(),
            quad: [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)],
            confidence: None,
        }])
    }

    #[test]
    fn worker_writes_cache_and_reports_progress() {
        let (dir, cache) = cache();
        let reader = reader();
        let jobs = [IndexJob {
            rel: "pic.png".to_owned(),
            bytes: png(),
        }];
        let (tx, rx) = mpsc::channel();
        run_index(&reader, &cache, &jobs, &IndexControl::new(), &tx);
        assert_eq!(reader.calls(), 1);
        assert_eq!(cache.load_all().len(), 1);
        let events: Vec<_> = rx.try_iter().collect();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, IndexEvent::Finished { done: 1 }))
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cancel_stops_before_the_next_item() {
        let (dir, cache) = cache();
        let reader = reader();
        let jobs = [
            IndexJob {
                rel: "a.png".to_owned(),
                bytes: png(),
            },
            IndexJob {
                rel: "b.png".to_owned(),
                bytes: png(),
            },
        ];
        let control = IndexControl::new();
        control.cancel();
        let (tx, rx) = mpsc::channel();
        run_index(&reader, &cache, &jobs, &control, &tx);
        assert_eq!(reader.calls(), 0);
        assert!(cache.load_all().is_empty());
        let events: Vec<_> = rx.try_iter().collect();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, IndexEvent::Cancelled { done: 0 }))
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn pause_then_resume_finishes_the_run() {
        let (dir, cache) = cache();
        let reader = Arc::new(reader());
        let jobs = vec![IndexJob {
            rel: "pic.png".to_owned(),
            bytes: png(),
        }];
        let control = IndexControl::new();
        control.pause();
        let worker_control = control.clone();
        let worker_cache = cache.clone();
        let worker_reader = Arc::clone(&reader);
        let (tx, rx) = mpsc::channel();
        let handle = thread::spawn(move || {
            run_index(
                worker_reader.as_ref(),
                &worker_cache,
                &jobs,
                &worker_control,
                &tx,
            );
        });
        let paused = rx.recv_timeout(Duration::from_secs(2)).expect("event");
        // First event is the initial progress; pause follows once the loop waits.
        let mut saw_pause = matches!(paused, IndexEvent::Paused);
        if !saw_pause {
            let next = rx.recv_timeout(Duration::from_secs(2)).expect("pause");
            saw_pause = matches!(next, IndexEvent::Paused);
        }
        assert!(saw_pause);
        assert_eq!(reader.calls(), 0);
        control.resume();
        handle.join().expect("worker");
        assert_eq!(reader.calls(), 1);
        assert_eq!(cache.load_all().len(), 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_failed_decode_is_cached_and_not_planned_again() {
        let (dir, cache) = cache();
        let reader = reader();
        let bytes = b"not-an-image".to_vec();
        let jobs = [IndexJob {
            rel: "broken.png".to_owned(),
            bytes: bytes.clone(),
        }];
        let (tx, _rx) = mpsc::channel();
        run_index(&reader, &cache, &jobs, &IndexControl::new(), &tx);
        assert_eq!(reader.calls(), 0);
        let stored = cache.load_all();
        assert_eq!(stored.len(), 1);
        assert!(stored[0].text.is_empty());
        let file = crate::queue::AttachmentRef::from_bytes("broken.png", &bytes);
        let again = crate::plan_jobs(&[file], &stored, &reader.id());
        assert!(again.is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    struct FailingReader {
        id: crate::engine::EngineId,
    }

    impl TextReader for FailingReader {
        fn id(&self) -> crate::engine::EngineId {
            self.id.clone()
        }

        fn read(
            &self,
            _image: &crate::engine::RgbImage,
        ) -> Result<crate::engine::OcrOutput, OcrError> {
            Err(OcrError::Failed("recognition failed".to_owned()))
        }
    }

    #[test]
    fn recognition_failures_are_not_cached_as_empty_results() {
        let (dir, cache) = cache();
        let reader = FailingReader {
            id: crate::engine::EngineId::new("fake", "1", Vec::new()),
        };
        let jobs = [IndexJob {
            rel: "pic.png".to_owned(),
            bytes: png(),
        }];
        let (tx, rx) = mpsc::channel();
        run_index(&reader, &cache, &jobs, &IndexControl::new(), &tx);
        assert!(cache.load_all().is_empty(), "engine failure was cached");
        let events: Vec<_> = rx.try_iter().collect();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, IndexEvent::Error(_)))
        );
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, IndexEvent::Finished { .. }))
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cache_write_failures_are_reported_not_counted() {
        let (dir, cache) = cache();
        let reader = reader();
        let jobs = [IndexJob {
            rel: "pic.png".to_owned(),
            bytes: png(),
        }];
        fs::remove_dir_all(cache.root()).expect("remove cache dir");
        fs::write(cache.root(), b"not a directory").expect("block cache path");
        let (tx, rx) = mpsc::channel();
        run_index(&reader, &cache, &jobs, &IndexControl::new(), &tx);
        let events: Vec<_> = rx.try_iter().collect();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, IndexEvent::Error(_)))
        );
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, IndexEvent::Finished { .. }))
        );
        let _ = fs::remove_dir_all(dir);
    }
}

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

use crate::cache::{CACHE_SCHEMA, CacheEntry, DerivedCache};
use crate::decode::decode_rgb;
use crate::engine::TextReader;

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
        {
            let _gate = control.publish_gate();
            if control.is_cancelled() {
                let _ = events.send(IndexEvent::Cancelled { done });
                return;
            }
            write_indexed(reader, cache, job);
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
pub fn write_indexed(reader: &dyn TextReader, cache: &DerivedCache, job: &IndexJob) {
    let hash = crate::cache::sha256_hex(&job.bytes);
    let read = decode_rgb(&job.bytes)
        .ok()
        .and_then(|image| reader.read(&image).ok());
    let (text, lines) = match read {
        Some(output) => (output.joined_text(), output.lines),
        // A failed decode is recorded under the file hash so the next plan
        // skips it until the bytes change.
        None => (String::new(), Vec::new()),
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
    let _ = cache.write(&entry);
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
}

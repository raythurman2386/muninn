//! M1 planning and cache behaviour: skip, re-queue, corrupt, missing, FakeReader.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use muninn_ocr::{
    AttachmentRef, DerivedCache, EngineId, FakeReader, OcrLine, RgbImage, TextReader, plan_jobs,
    sha256_hex,
};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_home(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "muninn-ocr-plan-{tag}-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).expect("temp state home");
    dir
}

fn line(text: &str) -> OcrLine {
    OcrLine {
        text: text.to_owned(),
        quad: [(0.0, 0.0), (8.0, 0.0), (8.0, 6.0), (0.0, 6.0)],
        confidence: Some(0.8),
    }
}

fn blank() -> RgbImage {
    RgbImage::from_rgb(1, 1, vec![255, 255, 255]).expect("1x1")
}

fn write_current(
    cache: &DerivedCache,
    file: &AttachmentRef,
    producer: &EngineId,
    reader: &FakeReader,
) {
    let output = reader.read(&blank()).expect("seed read");
    cache
        .write(&muninn_ocr::CacheEntry {
            schema: muninn_ocr::CACHE_SCHEMA,
            source_rel: file.rel.clone(),
            source_sha256: file.sha256.clone(),
            producer: producer.producer_id(),
            page: None,
            text: output.joined_text(),
            lines: output.lines,
        })
        .expect("seed cache");
}

fn run_jobs(reader: &FakeReader, jobs: &[muninn_ocr::PlannedJob]) {
    for _ in jobs {
        reader.read(&blank()).expect("planned read");
    }
}

#[test]
fn unchanged_source_is_skipped() {
    let home = temp_home("unchanged");
    let vault = home.join("vault");
    fs::create_dir_all(&vault).expect("vault");
    let cache = DerivedCache::open(&home, "vault-1", Some(&vault)).expect("cache");
    let state = fs::canonicalize(&home).unwrap_or(home.clone());
    let vault_real = fs::canonicalize(&vault).unwrap_or(vault.clone());
    assert!(
        cache.root().starts_with(&state.join("muninn")),
        "cache stays in the state home: {} vs {}",
        cache.root().display(),
        state.display()
    );
    assert!(
        !cache.root().starts_with(&vault_real),
        "cache is never written into the vault"
    );

    let producer = EngineId::new("fake", "1", Vec::new());
    let reader = FakeReader::with_id(producer.clone(), vec![line("hello")]);
    let file = AttachmentRef::from_bytes("pic.png", b"same-bytes");
    write_current(&cache, &file, &producer, &reader);
    assert_eq!(reader.calls(), 1, "seeding writes through the reader once");

    let jobs = plan_jobs(&[file], &cache.load_all(), &producer);
    assert!(jobs.is_empty(), "unchanged source must be skipped");
    run_jobs(&reader, &jobs);
    assert_eq!(reader.calls(), 1, "skipped source must not call FakeReader");

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn changed_bytes_requeue() {
    let home = temp_home("changed-bytes");
    let cache = DerivedCache::open(&home, "vault-1", None).expect("cache");
    let producer = EngineId::new("fake", "1", Vec::new());
    let reader = FakeReader::with_id(producer.clone(), vec![line("hello")]);
    let original = AttachmentRef::from_bytes("pic.png", b"old-bytes");
    write_current(&cache, &original, &producer, &reader);

    let changed = AttachmentRef::from_bytes("pic.png", b"new-bytes");
    assert_ne!(original.sha256, changed.sha256);
    let jobs = plan_jobs(std::slice::from_ref(&changed), &cache.load_all(), &producer);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].sha256, changed.sha256);
    run_jobs(&reader, &jobs);
    assert_eq!(reader.calls(), 2);

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn changed_producer_requeues() {
    let home = temp_home("changed-producer");
    let cache = DerivedCache::open(&home, "vault-1", None).expect("cache");
    let first = EngineId::new("fake", "1", Vec::new());
    let reader = FakeReader::with_id(first.clone(), vec![line("hello")]);
    let file = AttachmentRef::from_bytes("pic.png", b"same-bytes");
    write_current(&cache, &file, &first, &reader);

    let upgraded = EngineId::new("fake", "2", Vec::new());
    let jobs = plan_jobs(std::slice::from_ref(&file), &cache.load_all(), &upgraded);
    assert_eq!(jobs.len(), 1, "a new producer must re-queue");
    let upgraded_reader = FakeReader::with_id(upgraded, vec![line("hello")]);
    run_jobs(&upgraded_reader, &jobs);
    assert_eq!(upgraded_reader.calls(), 1);
    assert_eq!(reader.calls(), 1, "the old reader is not called again");

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn corrupt_cache_entry_is_ignored() {
    let home = temp_home("corrupt");
    let cache = DerivedCache::open(&home, "vault-1", None).expect("cache");
    let producer = EngineId::new("fake", "1", Vec::new());
    let reader = FakeReader::with_id(producer.clone(), vec![line("hello")]);
    let file = AttachmentRef::from_bytes("pic.png", b"same-bytes");
    fs::write(cache.entry_path(&file.sha256), b"{truncated").expect("corrupt");

    assert_eq!(cache.read(&file.sha256), None);
    let jobs = plan_jobs(std::slice::from_ref(&file), &cache.load_all(), &producer);
    assert_eq!(
        jobs.len(),
        1,
        "corrupt entry is ignored, so the source is queued"
    );
    run_jobs(&reader, &jobs);
    assert_eq!(reader.calls(), 1);

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn missing_source_drops_its_entry() {
    let home = temp_home("missing");
    let cache = DerivedCache::open(&home, "vault-1", None).expect("cache");
    let producer = EngineId::new("fake", "1", Vec::new());
    let reader = FakeReader::with_id(producer.clone(), vec![line("hello")]);
    let kept = AttachmentRef::from_bytes("keep.png", b"keep-bytes");
    let gone = AttachmentRef::from_bytes("gone.png", b"gone-bytes");
    write_current(&cache, &kept, &producer, &reader);
    write_current(&cache, &gone, &producer, &reader);
    assert!(cache.entry_path(&gone.sha256).exists());

    let dropped = cache
        .drop_missing(std::slice::from_ref(&kept.sha256))
        .expect("prune");
    assert_eq!(dropped, 1);
    assert!(cache.entry_path(&kept.sha256).exists());
    assert!(!cache.entry_path(&gone.sha256).exists());
    assert_eq!(cache.load_all().len(), 1);

    let jobs = plan_jobs(&[kept], &cache.load_all(), &producer);
    assert!(jobs.is_empty());

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn fake_reader_call_counts_follow_planned_jobs() {
    let reader = FakeReader::new(vec![line("alpha"), line("beta")]);
    assert_eq!(reader.calls(), 0);
    let output = reader.read(&blank()).expect("read");
    assert_eq!(output.joined_text(), "alpha\nbeta");
    assert_eq!(reader.calls(), 1);
    let _ = reader.read(&blank()).expect("read");
    assert_eq!(reader.calls(), 2);
    assert_eq!(sha256_hex(b"abc").len(), 64);
}

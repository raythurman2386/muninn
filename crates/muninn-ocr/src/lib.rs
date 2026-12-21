//! Local OCR traits, derived-text cache and job planning.
//!
//! This crate is a leaf: it never opens a vault, never talks to the UI, and
//! never makes a network call. Milestone M1 ships the engine seam, a
//! [`FakeReader`] test double, a content-hash cache under the app state home,
//! and [`plan_jobs`]. Real engines, model download and search land later.
//!
//! Derived text is host state, not a vault file. Cache entries live at
//! `<state home>/muninn/index/<vault-id>/ocr/<sha256>.json` and are never
//! written beside an attachment.
//!
//! The trait, line shape, hash invalidation and atomic writes follow the
//! modular OCR design in notecraft-ocr-lab (MIT or Apache-2.0). See
//! `NOTICE.md` in this crate.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod cache;
mod engine;
mod queue;
mod testing;

pub use cache::{
    CACHE_SCHEMA, CacheEntry, CacheError, DerivedCache, cache_dir, is_current, sha256_hex,
};
pub use engine::{EngineId, OcrError, OcrLine, OcrOutput, RgbImage, TextReader};
pub use queue::{AttachmentRef, PlannedJob, is_image_attachment, plan_jobs};
pub use testing::FakeReader;

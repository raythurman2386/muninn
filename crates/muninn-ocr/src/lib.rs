//! Local OCR traits, derived-text cache, model store and engines.
//!
//! This crate is a leaf: it never opens a vault, never talks to the UI, and
//! never makes a network call. Models are read from a local folder. Nothing
//! is downloaded unless a later explicit user action asks for it.
//!
//! Derived text is host state, not a vault file. Cache entries live at
//! `<state home>/muninn/index/<vault-id>/ocr/<sha256>.json`. Models live at
//! `<state home>/muninn/models/ocr/`. Neither is written into the vault.
//!
//! The trait, line shape, ocrs wrapper, model catalog and hash checks follow
//! the modular OCR design in notecraft-ocr-lab (MIT or Apache-2.0). The ocrs
//! model weights are CC BY-SA 4.0. See `NOTICE.md` in this crate.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod cache;
mod decode;
mod engine;
#[cfg(any(feature = "ocrs", feature = "paddle-onnx"))]
mod engines;
mod index;
mod models;
#[cfg(feature = "pdf-pages")]
mod pdf;
mod queue;
mod testing;

pub use cache::{
    CACHE_SCHEMA, CacheEntry, CacheError, DerivedCache, cache_dir, is_current, sha256_hex,
};
pub use decode::{MAX_DIMENSION, MAX_INPUT_BYTES, MAX_PIXELS, decode_rgb};
pub use engine::{EngineId, OcrError, OcrLine, OcrOutput, RgbImage, TextReader};
#[cfg(feature = "ocrs")]
pub use engines::OcrsReader;
#[cfg(feature = "paddle-onnx")]
pub use engines::PaddleReader;
pub use index::{IndexControl, IndexEvent, IndexJob, IndexWriteError, run_index, write_indexed};
pub use models::{
    MODELS, ModelFile, ModelHealth, WEIGHTS_CREATOR, WEIGHTS_LICENSE, WEIGHTS_LICENSE_NAME,
    WEIGHTS_LICENSE_URL, WEIGHTS_SOURCE, catalog_hashes, check_models, install_model, model_dir,
};
#[cfg(feature = "paddle-onnx")]
pub use models::{PADDLE_MODELS, check_paddle_models};
#[cfg(feature = "pdf-pages")]
pub use pdf::{
    MAX_PDF_BYTES, PageImage, PageSkip, PageSource, PdfOcrError, PdfText, ocr_pdf, page_image,
};
pub use queue::{AttachmentRef, PlannedJob, is_image_attachment, plan_jobs};
pub use testing::FakeReader;

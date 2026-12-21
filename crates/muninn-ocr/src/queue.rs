//! Pure job planning: which attachments still need derived text.
//!
//! No threads yet. A later milestone will feed [`plan_jobs`] from
//! `Vault::files()` and run one item at a time off the UI thread.

use crate::cache::{CacheEntry, is_current};
use crate::engine::EngineId;

/// One vault attachment the planner may queue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachmentRef {
    /// Vault-relative path, `/` separators.
    pub rel: String,
    /// SHA-256 hex of the current source bytes.
    pub sha256: String,
}

impl AttachmentRef {
    /// Hash `bytes` and record `rel`.
    #[must_use]
    pub fn from_bytes(rel: impl Into<String>, bytes: &[u8]) -> Self {
        Self {
            rel: rel.into(),
            sha256: crate::cache::sha256_hex(bytes),
        }
    }
}

/// One attachment that still needs a reader pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedJob {
    /// Vault-relative path of the source.
    pub rel: String,
    /// Content hash the worker should re-check before writing the cache.
    pub sha256: String,
}

/// Image extensions M1 treats as OCR candidates. PDFs wait for a later
/// milestone that can extract or render pages.
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff"];

/// True when `rel` names an image attachment this crate will plan work for.
#[must_use]
pub fn is_image_attachment(rel: &str) -> bool {
    let name = rel.rsplit(['/', '\\']).next().unwrap_or(rel);
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    IMAGE_EXTENSIONS
        .iter()
        .any(|known| ext.eq_ignore_ascii_case(known))
}

/// Attachments whose cache entry is missing, stale or for another producer.
///
/// Notes, boards and non-image files are skipped. Corrupt cache files never
/// appear in `cache`, so their sources are queued again. The result keeps
/// the input order of `files`.
#[must_use]
pub fn plan_jobs(
    files: &[AttachmentRef],
    cache: &[CacheEntry],
    producer: &EngineId,
) -> Vec<PlannedJob> {
    files
        .iter()
        .filter(|file| is_image_attachment(&file.rel))
        .filter(|file| {
            !cache.iter().any(|entry| {
                entry.source_sha256 == file.sha256 && is_current(entry, &file.sha256, producer)
            })
        })
        .map(|file| PlannedJob {
            rel: file.rel.clone(),
            sha256: file.sha256.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_and_pdfs_are_not_queued() {
        let producer = EngineId::new("fake", "1", Vec::new());
        let files = [
            AttachmentRef::from_bytes("note.md", b"note"),
            AttachmentRef::from_bytes("scan.pdf", b"%PDF"),
            AttachmentRef::from_bytes("pic.PNG", b"png"),
        ];
        let jobs = plan_jobs(&files, &[], &producer);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].rel, "pic.PNG");
    }
}

//! Title and body search over a vault, plus derived text from image attachments.

use std::collections::{BTreeMap, BTreeSet};

use crate::vault::Vault;

/// One recognized line, kept so a later view can highlight the image.
#[derive(Clone, Debug, PartialEq)]
pub struct AttachmentLine {
    /// Line text.
    pub text: String,
    /// Corner points in image pixels, clockwise from the top-left.
    pub quad: [(f32, f32); 4],
}

/// Derived text for one attachment, already loaded from the OCR cache.
#[derive(Clone, Debug, PartialEq)]
pub struct DerivedAttachment {
    /// Vault-relative path.
    pub rel: String,
    /// SHA-256 of the bytes that produced `text`.
    pub sha256: String,
    /// Joined recognized text.
    pub text: String,
    /// Lines with boxes.
    pub lines: Vec<AttachmentLine>,
}

/// One image-search hit.
#[derive(Clone, Debug, PartialEq)]
pub struct AttachmentHit {
    /// Vault-relative attachment path.
    pub rel: String,
    /// File name shown in the result row.
    pub name: String,
    /// Excerpt around the match.
    pub snippet: String,
    /// A readable note that embeds this attachment, if any.
    pub note_id: Option<usize>,
    /// Line boxes from the cache entry.
    pub lines: Vec<AttachmentLine>,
}

impl Vault {
    /// Notes matching `query` by title or body, alphabetically by title with
    /// a deterministic `rel` tie-break for duplicate titles (the sidebar
    /// re-groups these by folder). An empty query matches all.
    ///
    /// A locked note's title is always matched, but its body only when the
    /// session overlay makes it readable ([`crate::Note::readable_source`]).
    /// The envelope is never searched, so a query cannot hit base64 noise.
    #[must_use]
    pub fn search(&self, query: &str) -> Vec<usize> {
        let q = query.trim().to_lowercase();
        let mut ids: Vec<usize> = self
            .notes
            .iter()
            .filter(|n| {
                q.is_empty()
                    || n.title.to_lowercase().contains(&q)
                    || n.readable_source()
                        .is_some_and(|source| source.to_lowercase().contains(&q))
            })
            .map(|n| n.id)
            .collect();
        ids.sort_by(|&a, &b| {
            let (na, nb) = (&self.notes[a], &self.notes[b]);
            (!na.title.to_lowercase().contains(&q))
                .cmp(&!nb.title.to_lowercase().contains(&q))
                .then_with(|| na.title.to_lowercase().cmp(&nb.title.to_lowercase()))
                .then_with(|| na.rel.to_lowercase().cmp(&nb.rel.to_lowercase()))
                .then_with(|| na.rel.cmp(&nb.rel))
        });
        ids
    }

    /// Image attachments whose derived text matches `query`.
    ///
    /// `Vault::search` is unchanged. An empty query returns no image hits.
    /// An entry is skipped when `current_hashes` has no matching SHA-256 for
    /// its path, so a stale cache file cannot surface old text. An attachment
    /// embedded only by locked notes that are not unlocked in this session is
    /// omitted, and so is an unreferenced attachment while any locked note is
    /// still closed: that note's embeds cannot be read, so the image might
    /// belong only to it.
    #[must_use]
    pub fn search_attachments(
        &self,
        query: &str,
        derived: &[DerivedAttachment],
        current_hashes: &BTreeMap<String, String>,
    ) -> Vec<AttachmentHit> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let readable = self.readable_attachment_refs();
        let closed_lock = self
            .notes
            .iter()
            .any(|note| note.is_locked() && note.readable_source().is_none());
        let mut by_sha: BTreeMap<&str, &DerivedAttachment> = BTreeMap::new();
        for entry in derived {
            by_sha.entry(entry.sha256.as_str()).or_insert(entry);
        }
        let mut hits = Vec::new();
        for (rel, sha) in current_hashes {
            let Some(entry) = by_sha.get(sha.as_str()) else {
                continue;
            };
            if !entry.text.to_lowercase().contains(&q) {
                continue;
            }
            let name = rel.rsplit('/').next().unwrap_or(rel.as_str()).to_owned();
            if closed_lock && !readable.paths.contains(rel) {
                continue;
            }
            hits.push(AttachmentHit {
                rel: rel.clone(),
                name,
                snippet: snippet_around(&entry.text, &q),
                note_id: readable.note_for(rel),
                lines: entry.lines.clone(),
            });
        }
        hits.sort_by_key(|hit| hit.rel.to_lowercase());
        hits
    }

    fn readable_attachment_refs(&self) -> ReadableAttachments {
        let mut refs = ReadableAttachments::default();
        for note in &self.notes {
            let Some(source) = note.readable_source() else {
                continue;
            };
            for attachment in self.attachments(source, note.id) {
                if let Some(path) = attachment.path.as_ref()
                    && let Some(rel) = rel_under_root(&self.root, path)
                {
                    refs.paths.insert(rel.clone());
                    refs.notes.entry(rel).or_insert(note.id);
                }
            }
        }
        refs
    }
}

#[derive(Default)]
struct ReadableAttachments {
    paths: BTreeSet<String>,
    notes: BTreeMap<String, usize>,
}

impl ReadableAttachments {
    fn note_for(&self, rel: &str) -> Option<usize> {
        self.notes.get(rel).copied()
    }
}

/// Vault-relative path of `path`. The attachment path is canonical, and on
/// macOS the vault root often is not (`/var` vs `/private/var`).
fn rel_under_root(root: &std::path::Path, path: &std::path::Path) -> Option<String> {
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    path.strip_prefix(&root)
        .ok()
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
}

fn snippet_around(text: &str, query: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    if query.is_empty() {
        return chars.into_iter().take(80).collect();
    }
    let folded = text.to_lowercase();
    let mut char_at_byte = vec![0usize; folded.len()];
    let mut byte = 0usize;
    for (index, ch) in chars.iter().enumerate() {
        let lower_len: usize = ch.to_lowercase().map(char::len_utf8).sum();
        let end = (byte + lower_len).min(folded.len());
        if byte < end {
            char_at_byte[byte..end].fill(index);
        }
        byte = end;
    }
    let Some(at) = folded.find(query) else {
        return chars.into_iter().take(80).collect();
    };
    let char_at = char_at_byte.get(at).copied().unwrap_or(0);
    let start = char_at.saturating_sub(24);
    let snippet: String = chars.iter().skip(start).take(80).collect();
    if start > 0 {
        format!("…{snippet}")
    } else {
        snippet
    }
}

#[cfg(test)]
mod tests {
    use crate::note_lock;
    use crate::testing::TempVault;

    #[test]
    fn search_and_snippets_find_notes() {
        let tmp = TempVault::new(&[
            (
                "One.md",
                "the orchard is quiet\n\nsee [[Two|second]] for more",
            ),
            ("Two.md", "nothing here"),
            ("Three.md", "an orchard too"),
        ]);
        let v = tmp.load();
        let found = v.search("orchard");
        let titles: Vec<&str> = found.iter().map(|&id| v.note(id).title.as_str()).collect();
        assert_eq!(titles, ["One", "Three"]);
        let one = v.resolve("One").unwrap();
        let two = v.resolve("Two").unwrap();
        assert!(
            v.snippet(one, two).contains("see second"),
            "{}",
            v.snippet(one, two)
        );
    }

    #[test]
    fn a_locked_note_is_searched_by_title_and_not_by_body() {
        let body = "# Secret\n\nTOP SECRET BODY\n";
        let envelope = note_lock::lock(body, "pw", "Secret").expect("lock");
        let tmp = TempVault::new(&[("Secret.md", envelope.as_str())]);
        let v = tmp.load();
        let secret = v.resolve("Secret").expect("Secret");

        assert_eq!(v.search("secret"), vec![secret], "the title matches");
        assert!(
            v.search("top secret").is_empty(),
            "the body is an envelope, not searchable text"
        );
        assert_eq!(v.snippet(secret, secret), "", "no excerpt from ciphertext");
    }

    fn derived(rel: &str, sha: &str, text: &str) -> crate::search::DerivedAttachment {
        crate::search::DerivedAttachment {
            rel: rel.to_owned(),
            sha256: sha.to_owned(),
            text: text.to_owned(),
            lines: vec![crate::search::AttachmentLine {
                text: text.to_owned(),
                quad: [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)],
            }],
        }
    }

    #[test]
    fn attachment_hits_come_from_derived_text_and_keep_line_boxes() {
        let tmp = TempVault::new(&[("Home.md", "# Home\n\n![[pic.png]]\n")]);
        std::fs::write(tmp.path().join("pic.png"), b"png").expect("image");
        let v = tmp.load();
        let mut hashes = std::collections::BTreeMap::new();
        hashes.insert("pic.png".to_owned(), "abc".to_owned());
        let hits = v.search_attachments(
            "orchard",
            &[derived("pic.png", "abc", "the orchard gate")],
            &hashes,
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "pic.png");
        assert!(hits[0].snippet.contains("orchard"));
        assert_eq!(hits[0].lines.len(), 1);
        assert_eq!(hits[0].note_id, v.resolve("Home"));
        assert!(
            v.search("orchard").is_empty(),
            "note search stays unchanged"
        );
    }

    #[test]
    fn a_stale_attachment_entry_is_skipped() {
        let tmp = TempVault::new(&[("Home.md", "# Home\n")]);
        let v = tmp.load();
        let mut hashes = std::collections::BTreeMap::new();
        hashes.insert("pic.png".to_owned(), "new".to_owned());
        let hits =
            v.search_attachments("orchard", &[derived("pic.png", "old", "orchard")], &hashes);
        assert!(hits.is_empty());
    }

    #[test]
    fn a_locked_only_attachment_is_hidden_until_the_note_is_unlocked() {
        let body = "# Secret\n\n![[secret.png]]\n";
        let envelope = note_lock::lock(body, "pw", "Secret").expect("lock");
        let tmp = TempVault::new(&[("Secret.md", envelope.as_str())]);
        std::fs::write(tmp.path().join("secret.png"), b"png").expect("image");
        let mut v = tmp.load();
        let mut hashes = std::collections::BTreeMap::new();
        hashes.insert("secret.png".to_owned(), "abc".to_owned());
        let entries = [derived("secret.png", "abc", "hidden orchard")];
        assert!(
            v.search_attachments("orchard", &entries, &hashes)
                .is_empty()
        );
        let id = v.resolve("Secret").expect("Secret");
        v.set_unlocked_source(id, body.to_owned());
        let hits = v.search_attachments("orchard", &entries, &hashes);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].note_id, Some(id));
    }

    #[test]
    fn snippet_around_survives_case_folding_that_changes_length() {
        for text in ["İorchard", "ẞorchard", "Korchard"] {
            let snippet = super::snippet_around(text, "orchard");
            assert!(snippet.contains("orchard"), "{text} -> {snippet}");
        }
    }

    #[test]
    fn snippet_around_finds_greek_sigma_after_eighty_chars() {
        let text = format!("{} ΟΣ", "x".repeat(100));
        let query = "ος";
        assert!(text.to_lowercase().contains(query));
        let snippet = super::snippet_around(&text, query);
        assert!(snippet.contains("ΟΣ"), "{text} -> {snippet}");
    }

    #[test]
    fn an_orphan_attachment_does_not_inherit_a_same_named_notes_id() {
        let tmp = TempVault::new(&[(
            "Public.md",
            "# Public

![[public/orchid.png]]
",
        )]);
        std::fs::create_dir(tmp.path().join("public")).expect("public dir");
        std::fs::create_dir(tmp.path().join("orphan")).expect("orphan dir");
        std::fs::write(tmp.path().join("public/orchid.png"), b"public").expect("public");
        std::fs::write(tmp.path().join("orphan/orchid.png"), b"orphan").expect("orphan");
        let v = tmp.load();
        let mut hashes = std::collections::BTreeMap::new();
        hashes.insert("public/orchid.png".to_owned(), "public-sha".to_owned());
        hashes.insert("orphan/orchid.png".to_owned(), "orphan-sha".to_owned());
        let hits = v.search_attachments(
            "orchard",
            &[derived("orphan/orchid.png", "orphan-sha", "orphan orchard")],
            &hashes,
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rel, "orphan/orchid.png");
        assert_eq!(
            hits[0].note_id, None,
            "the unrelated note owns a different path"
        );
    }

    #[test]
    fn a_renamed_or_duplicated_image_is_found_by_content_hash() {
        let tmp = TempVault::new(&[("Home.md", "# Home\n\n![[copy.png]]\n")]);
        std::fs::write(tmp.path().join("copy.png"), b"png").expect("copy");
        std::fs::write(tmp.path().join("renamed.png"), b"png").expect("rename");
        let v = tmp.load();
        let mut hashes = std::collections::BTreeMap::new();
        hashes.insert("copy.png".to_owned(), "abc".to_owned());
        hashes.insert("renamed.png".to_owned(), "abc".to_owned());
        let hits = v.search_attachments(
            "orchard",
            &[derived("old.png", "abc", "the orchard")],
            &hashes,
        );
        let mut rels: Vec<_> = hits.iter().map(|hit| hit.rel.as_str()).collect();
        rels.sort_unstable();
        assert_eq!(rels, ["copy.png", "renamed.png"]);
        assert_eq!(
            hits.iter()
                .find(|hit| hit.rel == "copy.png")
                .unwrap()
                .note_id,
            v.resolve("Home")
        );
    }

    #[test]
    fn a_locked_image_is_not_found_through_another_files_basename() {
        let body = "# Secret\n\n![[secret/orchid.png]]\n";
        let envelope = note_lock::lock(body, "pw", "Secret").expect("lock");
        let tmp = TempVault::new(&[
            ("Secret.md", envelope.as_str()),
            ("Public.md", "# Public\n\n![[public/orchid.png]]\n"),
        ]);
        std::fs::create_dir(tmp.path().join("secret")).expect("secret dir");
        std::fs::create_dir(tmp.path().join("public")).expect("public dir");
        std::fs::write(tmp.path().join("secret/orchid.png"), b"secret").expect("secret image");
        std::fs::write(tmp.path().join("public/orchid.png"), b"public").expect("public image");
        let mut v = tmp.load();
        let mut hashes = std::collections::BTreeMap::new();
        hashes.insert("secret/orchid.png".to_owned(), "secret-sha".to_owned());
        hashes.insert("public/orchid.png".to_owned(), "public-sha".to_owned());
        let entries = [derived("secret/orchid.png", "secret-sha", "hidden orchard")];
        assert!(
            v.search_attachments("orchard", &entries, &hashes)
                .is_empty(),
            "a closed lock hides the secret path"
        );
        let id = v.resolve("Secret").expect("Secret");
        v.set_unlocked_source(id, body.to_owned());
        let hits = v.search_attachments("orchard", &entries, &hashes);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rel, "secret/orchid.png");
        assert_eq!(hits[0].note_id, Some(id));
        v.clear_unlocked_source(id);
        assert!(
            v.search_attachments("orchard", &entries, &hashes)
                .is_empty(),
            "relock hides the secret path again"
        );
    }
}

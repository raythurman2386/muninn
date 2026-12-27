//! Inline note images.
//!
//! Bytes come from [`muninn_core::VaultStore::read_bytes`]. Rune's image cache
//! decodes them off the UI thread and keeps one texture per content hash.
//! A missing, broken, or oversized file becomes a placeholder with the file
//! name, never the raw Markdown link.

use std::collections::HashMap;
use std::sync::Arc;

use muninn_core::{Frontmatter, Vault, is_inline_image};
use muninn_i18n::{Key, t};
use rune::{Image, ImageCache, ImageLimits};

use crate::State;

/// Largest encoded image the reader will decode.
pub const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
/// Largest side accepted, in pixels.
pub const MAX_IMAGE_SIDE: u32 = 8_192;
/// Largest pixel count accepted.
pub const MAX_IMAGE_PIXELS: u64 = 32_000_000;
/// Decoded pictures retained before least-recently-used eviction.
const READY_IMAGE_COUNT: usize = 24;
/// Approximate decoded RGBA budget retained for preview pictures.
const READY_IMAGE_BYTES: u64 = 128 * 1024 * 1024;

/// Why an image was not handed to the decoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageReject {
    /// Not a supported image name, or a web address.
    Unsupported,
    /// The file is missing from the vault.
    Missing,
    /// The encoded bytes exceed the cap.
    TooLarge,
}

/// Decode limits shared by the reader and the tests.
#[must_use]
pub fn image_limits() -> ImageLimits {
    ImageLimits::new()
        .with_max_side(MAX_IMAGE_SIDE)
        .with_max_pixels(MAX_IMAGE_PIXELS)
}

/// True when `bytes` are within the encoded-size cap.
#[must_use]
pub fn encoded_image_allowed(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes.len() <= MAX_IMAGE_BYTES
}

/// Resolve a Markdown image source to vault bytes.
///
/// `attachment:` sources and plain relative paths both resolve against the
/// open note. Web addresses are left alone.
pub fn image_bytes(vault: &Vault, current: usize, src: &str) -> Result<Vec<u8>, ImageReject> {
    if src.starts_with("http://") || src.starts_with("https://") || src.starts_with("data:") {
        return Err(ImageReject::Unsupported);
    }
    let target = src.strip_prefix("attachment:").unwrap_or(src);
    let name = target.rsplit(['/', '\\']).next().unwrap_or(target);
    if !is_inline_image(name) {
        return Err(ImageReject::Unsupported);
    }
    let Some(path) = vault.attachment_path(target, current) else {
        return Err(ImageReject::Missing);
    };
    let bytes = match vault.store().read_bytes_limited(&path, MAX_IMAGE_BYTES) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
            return Err(ImageReject::TooLarge);
        }
        Err(_) => return Err(ImageReject::Missing),
    };
    if !encoded_image_allowed(&bytes) {
        return Err(ImageReject::TooLarge);
    }
    Ok(bytes)
}

/// A tidy inline placeholder: an icon and the file name.
#[must_use]
pub fn image_placeholder(name: &str, broken: bool) -> String {
    let label = if broken {
        t(Key::PreviewImageBroken)
    } else {
        t(Key::PreviewImageMissing)
    };
    format!("▣ {name} — {label}")
}

/// One Markdown image found in reader source.
struct ImageRef {
    start: usize,
    end: usize,
    alt: String,
    src: String,
}

fn image_refs(source: &str) -> Vec<ImageRef> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut line_start = true;
    while i < bytes.len() {
        if line_start && let Some(next) = skip_fenced_code(source, i) {
            i = next;
            line_start = true;
            continue;
        }
        if bytes[i] == b'\\' {
            i += 1;
            if let Some(ch) = source.get(i..).and_then(|rest| rest.chars().next()) {
                i += ch.len_utf8();
            }
            line_start = false;
            continue;
        }
        if bytes[i] == b'`'
            && let Some(next) = skip_code_span(source, i)
        {
            i = next;
            line_start = false;
            continue;
        }
        if i + 1 < bytes.len()
            && bytes[i] == b'!'
            && bytes[i + 1] == b'['
            && let Some(found) = parse_image(source, i)
        {
            i = found.end;
            line_start = false;
            out.push(found);
            continue;
        }
        if bytes[i] == b'\n' {
            i += 1;
            line_start = true;
            continue;
        }
        if bytes[i] != b' ' && bytes[i] != b'\t' && bytes[i] != b'\r' {
            line_start = false;
        }
        i += 1;
    }
    out
}

fn skip_fenced_code(source: &str, start: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut i = start;
    let mut indent = 0usize;
    while i < bytes.len() && indent < 3 && bytes[i] == b' ' {
        i += 1;
        indent += 1;
    }
    let fence = *bytes.get(i)?;
    if fence != b'`' && fence != b'~' {
        return None;
    }
    let run_start = i;
    while i < bytes.len() && bytes[i] == fence {
        i += 1;
    }
    let run = i - run_start;
    if run < 3 {
        return None;
    }
    while i < bytes.len() && bytes[i] != b'\n' {
        if fence == b'`' && bytes[i] == b'`' {
            return None;
        }
        i += 1;
    }
    if i < bytes.len() {
        i += 1;
    }
    while i < bytes.len() {
        let mut j = i;
        let mut spaces = 0usize;
        while j < bytes.len() && spaces < 3 && bytes[j] == b' ' {
            j += 1;
            spaces += 1;
        }
        let mut k = j;
        while k < bytes.len() && bytes[k] == fence {
            k += 1;
        }
        if k - j >= run {
            while k < bytes.len() && matches!(bytes[k], b' ' | b'\t' | b'\r') {
                k += 1;
            }
            if k >= bytes.len() || bytes[k] == b'\n' {
                return Some(if k < bytes.len() { k + 1 } else { k });
            }
        }
        while j < bytes.len() && bytes[j] != b'\n' {
            j += 1;
        }
        if j < bytes.len() {
            j += 1;
        }
        i = j;
    }
    Some(bytes.len())
}

fn skip_code_span(source: &str, start: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut j = start;
    while j < bytes.len() && bytes[j] == b'`' {
        j += 1;
    }
    let run = j - start;
    while j < bytes.len() {
        if bytes[j] == b'`' {
            let tick_start = j;
            while j < bytes.len() && bytes[j] == b'`' {
                j += 1;
            }
            if j - tick_start == run {
                return Some(j);
            }
            continue;
        }
        j += 1;
    }
    None
}

fn unescape_markdown_dest(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                if next.is_ascii_punctuation() {
                    out.push(next);
                } else {
                    out.push('\\');
                    out.push(next);
                }
            } else {
                out.push('\\');
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn parse_image(source: &str, start: usize) -> Option<ImageRef> {
    let rest = source.get(start + 2..)?;
    let alt_end = rest.find(']')?;
    let alt = rest[..alt_end].to_owned();
    let after = rest.get(alt_end + 1..)?;
    let inner = after.strip_prefix('(')?;
    let (src, dest_len) = if let Some(body) = inner.strip_prefix('<') {
        let bytes = body.as_bytes();
        let mut end = 0usize;
        while end < bytes.len() {
            if bytes[end] == b'\\' && end + 1 < bytes.len() {
                end += 2;
                continue;
            }
            if bytes[end] == b'>' {
                break;
            }
            if bytes[end] == b'\n' || bytes[end] == b'\r' {
                return None;
            }
            end += 1;
        }
        if bytes.get(end) != Some(&b'>') || bytes.get(end + 1) != Some(&b')') {
            return None;
        }
        (unescape_markdown_dest(&body[..end]), end + 3)
    } else {
        let end = inner.find(')')?;
        let raw = inner[..end].trim();
        let token = raw.split_whitespace().next().unwrap_or(raw);
        (unescape_markdown_dest(token), end + 1)
    };
    if src.is_empty() {
        return None;
    }
    let end = start + 2 + alt_end + 1 + 1 + dest_len;
    Some(ImageRef {
        start,
        end,
        alt,
        src,
    })
}

fn file_name(src: &str, alt: &str) -> String {
    let target = src.strip_prefix("attachment:").unwrap_or(src);
    let name = target.rsplit(['/', '\\']).next().unwrap_or(target);
    if name.is_empty() {
        alt.to_owned()
    } else {
        name.to_owned()
    }
}

impl State {
    /// Install the window waker used by the image decoder.
    pub fn set_image_waker(&mut self, wake: rune::Waker) {
        self.image_cache = Arc::new(ImageCache::new(wake));
    }

    /// Reader source with unresolved images replaced by placeholders, plus the
    /// pictures that are ready to draw. Leading frontmatter is metadata and is
    /// kept verbatim: its image references are never decoded or replaced.
    pub fn prepare_preview_images(
        &self,
        source: &str,
        current: usize,
    ) -> (String, HashMap<String, Image>) {
        self.collect_finished_pending();
        let mut pictures = HashMap::new();
        let body_start = self.preview_body_start(source, current);
        let body = source.get(body_start..).unwrap_or_default();
        let refs = image_refs(body);
        if refs.is_empty() {
            return (source.to_owned(), pictures);
        }
        let mut out = String::with_capacity(source.len());
        out.push_str(&source[..body_start]);
        let mut last = body_start;
        for image in refs {
            let start = body_start + image.start;
            let end = body_start + image.end;
            out.push_str(&source[last..start]);
            let name = file_name(&image.src, &image.alt);
            match self.load_preview_image(current, &image.src) {
                Load::Ready(picture) => {
                    pictures.insert(image.src.clone(), picture);
                    out.push_str(&source[start..end]);
                }
                Load::Pending => {
                    out.push_str(&source[start..end]);
                }
                Load::Missing => out.push_str(&image_placeholder(&name, false)),
                Load::Broken => out.push_str(&image_placeholder(&name, true)),
                Load::Skip => out.push_str(&source[start..end]),
            }
            last = end;
        }
        out.push_str(&source[last..]);
        (out, pictures)
    }

    /// Body boundary of rewritten reader source. When `source` is the editor's
    /// text after `Vault::preview_note`, use the boundary from the original
    /// text: reparsing the rewritten Markdown can mistake a generated
    /// `](<attachment:...)` destination for a YAML `key: value` line.
    fn preview_body_start(&self, source: &str, current: usize) -> usize {
        if source == self.vault.preview_note(&self.editor.text, current) {
            return Frontmatter::parse(&self.editor.text).body_start();
        }
        Frontmatter::parse(source).body_start()
    }

    /// Drop decoded and failed images. A vault switch or reload reuses note
    /// ids, so a picture from the previous vault must not stay on screen.
    pub(crate) fn clear_preview_images(&self) {
        self.image_ready.borrow_mut().clear();
        self.image_ready_order.borrow_mut().clear();
        self.image_failed.borrow_mut().clear();
        self.image_pending.borrow_mut().clear();
        self.image_epoch.set(self.image_epoch.get().wrapping_add(1));
    }

    fn collect_finished_pending(&self) -> bool {
        let pending = std::mem::take(&mut *self.image_pending.borrow_mut());
        let mut still_pending = Vec::new();
        let mut finished = false;
        for (key, image) in pending {
            if image.is_ready() {
                finished = true;
                if image.error().is_some() || image.size().is_none() {
                    self.image_failed.borrow_mut().insert(key);
                } else {
                    self.insert_ready_image(key, image);
                }
            } else {
                still_pending.push((key, image));
            }
        }
        *self.image_pending.borrow_mut() = still_pending;
        if finished {
            self.image_epoch.set(self.image_epoch.get().wrapping_add(1));
        }
        finished
    }

    fn insert_ready_image(&self, key: String, image: Image) {
        let mut ready = self.image_ready.borrow_mut();
        let mut order = self.image_ready_order.borrow_mut();
        ready.insert(key.clone(), image);
        if let Some(pos) = order.iter().position(|seen| seen == &key) {
            order.remove(pos);
        }
        order.push_back(key);
        loop {
            let bytes: u64 = ready
                .values()
                .filter_map(Image::size)
                .map(|[w, h]| u64::from(w).saturating_mul(u64::from(h)).saturating_mul(4))
                .sum();
            let over =
                ready.len() > READY_IMAGE_COUNT || (ready.len() > 1 && bytes > READY_IMAGE_BYTES);
            if !over {
                break;
            }
            let Some(oldest) = order.pop_front() else {
                break;
            };
            ready.remove(&oldest);
        }
    }

    fn touch_ready(&self, key: &str) {
        let mut order = self.image_ready_order.borrow_mut();
        if let Some(pos) = order.iter().position(|seen| seen == key)
            && let Some(key) = order.remove(pos)
        {
            order.push_back(key);
        }
    }

    fn load_preview_image(&self, current: usize, src: &str) -> Load {
        let key = format!("{current}:{src}");
        if let Some(image) = self.image_ready.borrow().get(&key).cloned() {
            self.touch_ready(&key);
            return Load::Ready(image);
        }
        if self.image_failed.borrow().contains(&key) {
            return Load::Broken;
        }
        if self
            .image_pending
            .borrow()
            .iter()
            .any(|(pending, _)| pending == &key)
        {
            return Load::Pending;
        }
        let bytes = match image_bytes(&self.vault, current, src) {
            Ok(bytes) => bytes,
            Err(ImageReject::Unsupported) => return Load::Skip,
            Err(ImageReject::Missing) => return Load::Missing,
            Err(ImageReject::TooLarge) => return Load::Broken,
        };
        let image = self
            .image_cache
            .load_with_limits(Arc::<[u8]>::from(bytes), image_limits());
        if !image.is_ready() {
            self.image_pending.borrow_mut().push((key, image));
            return Load::Pending;
        }
        if image.error().is_some() || image.size().is_none() {
            self.image_failed.borrow_mut().insert(key);
            Load::Broken
        } else {
            self.insert_ready_image(key, image.clone());
            Load::Ready(image)
        }
    }

    /// Rebuild the reader when a decode finishes.
    pub fn image_tick(&self) -> bool {
        self.collect_finished_pending()
    }
}

enum Load {
    Ready(Image),
    Pending,
    Missing,
    Broken,
    Skip,
}

#[cfg(test)]
mod tests {
    use muninn_core::testing::TempVault;

    use super::image_refs;
    use crate::State;

    #[test]
    fn a_vault_switch_drops_decoded_images() {
        let first = TempVault::new(&[("Home.md", "hi\n")]);
        let home = first.path().join("state");
        std::fs::create_dir_all(&home).expect("state");
        let mut state = State::with_state_home(first.path().to_path_buf(), home);
        state
            .image_failed
            .borrow_mut()
            .insert("0:old.png".to_owned());
        let second = TempVault::new(&[("Home.md", "there\n")]);
        assert!(state.switch_vault(second.path().to_path_buf()));
        assert!(state.image_failed.borrow().is_empty());
        assert!(state.image_ready.borrow().is_empty());
        assert!(state.image_pending.borrow().is_empty());
    }

    #[test]
    fn frontmatter_image_references_are_never_decoded() {
        let source = "---\ncover: \"![[pic.png]]\"\n---\n\nBody.\n";
        let vault = TempVault::new(&[("Home.md", source)]);
        std::fs::write(vault.path().join("pic.png"), b"not an image").expect("pic");
        let home = vault.path().join("state");
        std::fs::create_dir_all(&home).expect("state");
        let state = State::with_state_home(vault.path().to_path_buf(), home);
        let id = state.vault.resolve("Home").expect("Home");
        let rewritten = state.vault.preview_note(&state.vault.note(id).source, id);
        let (out, pictures) = state.prepare_preview_images(&rewritten, id);
        assert_eq!(out, source);
        assert!(pictures.is_empty());
        assert!(state.image_pending.borrow().is_empty());
        assert!(state.image_failed.borrow().is_empty());
        assert!(state.image_ready.borrow().is_empty());
    }

    #[test]
    fn rewritten_thematic_break_keeps_its_body_boundary() {
        let source = "---\n![[body.png]]\n---\n";
        let vault = TempVault::new(&[("Home.md", source)]);
        let home = vault.path().join("state");
        std::fs::create_dir_all(&home).expect("state");
        let mut state = State::with_state_home(vault.path().to_path_buf(), home);
        let id = state.vault.resolve("Home").expect("Home");
        state.editor = rune::TextEdit::new(source);
        let rewritten = state.vault.preview_note(&state.editor.text, id);
        let body_start = state.preview_body_start(&rewritten, id);
        assert_eq!(body_start, 0, "a thematic break is not frontmatter");
        let refs = image_refs(&rewritten[body_start..]);
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].src, "attachment:body.png");
    }
}

#[cfg(test)]
mod source_tests {
    use super::*;

    #[test]
    fn image_syntax_inside_code_and_escapes_is_ignored() {
        let source = "text `![inline](missing.png)` and \\![escaped](gone.png)\n\n```\n![fenced](also.png)\n```\n\n![real](pic.png)\n";
        let refs = image_refs(source);
        assert_eq!(
            refs.len(),
            1,
            "{:?}",
            refs.iter().map(|r| &r.src).collect::<Vec<_>>()
        );
        assert_eq!(refs[0].src, "pic.png");
    }

    #[test]
    fn escaped_angle_destination_round_trips() {
        let source = "![shot](<attachment:a\\>b.png>)";
        let refs = image_refs(source);
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].src, "attachment:a>b.png");
    }
}

//! Inline note images.
//!
//! Bytes come from [`muninn_core::VaultStore::read_bytes`]. Rune's image cache
//! decodes them off the UI thread and keeps one texture per content hash.
//! A missing, broken, or oversized file becomes a placeholder with the file
//! name, never the raw Markdown link.

use std::collections::HashMap;
use std::sync::Arc;

use muninn_core::{Vault, is_inline_image};
use muninn_i18n::{Key, t};
use rune::{Image, ImageCache, ImageLimits};

use crate::State;

/// Largest encoded image the reader will decode.
pub const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
/// Largest side accepted, in pixels.
pub const MAX_IMAGE_SIDE: u32 = 8_192;
/// Largest pixel count accepted.
pub const MAX_IMAGE_PIXELS: u64 = 32_000_000;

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
    let bytes = vault
        .store()
        .read_bytes(&path)
        .map_err(|_| ImageReject::Missing)?;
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
    while i + 1 < bytes.len() {
        if bytes[i] == b'!'
            && bytes[i + 1] == b'['
            && let Some(found) = parse_image(source, i)
        {
            i = found.end;
            out.push(found);
            continue;
        }
        i += 1;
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
        let end = body.find('>')?;
        if body.as_bytes().get(end + 1) != Some(&b')') {
            return None;
        }
        (body[..end].to_owned(), end + 3)
    } else {
        let end = inner.find(')')?;
        let raw = inner[..end].trim();
        let src = raw.split_whitespace().next().unwrap_or(raw).to_owned();
        (src, end + 1)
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
    /// pictures that are ready to draw.
    pub fn prepare_preview_images(
        &self,
        source: &str,
        current: usize,
    ) -> (String, HashMap<String, Image>) {
        let mut pictures = HashMap::new();
        let refs = image_refs(source);
        if refs.is_empty() {
            return (source.to_owned(), pictures);
        }
        let mut out = String::with_capacity(source.len());
        let mut last = 0;
        for image in refs {
            out.push_str(&source[last..image.start]);
            let name = file_name(&image.src, &image.alt);
            match self.load_preview_image(current, &image.src) {
                Load::Ready(picture) => {
                    pictures.insert(image.src.clone(), picture);
                    out.push_str(&source[image.start..image.end]);
                }
                Load::Pending => {
                    out.push_str(&source[image.start..image.end]);
                }
                Load::Missing => out.push_str(&image_placeholder(&name, false)),
                Load::Broken => out.push_str(&image_placeholder(&name, true)),
                Load::Skip => out.push_str(&source[image.start..image.end]),
            }
            last = image.end;
        }
        out.push_str(&source[last..]);
        self.image_pending
            .borrow_mut()
            .retain(|image| !image.is_ready());
        (out, pictures)
    }

    /// Drop decoded and failed images. A vault switch or reload reuses note
    /// ids, so a picture from the previous vault must not stay on screen.
    pub(crate) fn clear_preview_images(&self) {
        self.image_ready.borrow_mut().clear();
        self.image_failed.borrow_mut().clear();
        self.image_pending.borrow_mut().clear();
        self.image_epoch.set(self.image_epoch.get().wrapping_add(1));
    }

    fn load_preview_image(&self, current: usize, src: &str) -> Load {
        let key = format!("{current}:{src}");
        if let Some(image) = self.image_ready.borrow().get(&key).cloned() {
            return Load::Ready(image);
        }
        if self.image_failed.borrow().contains(&key) {
            return Load::Broken;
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
            self.image_pending.borrow_mut().push(image);
            return Load::Pending;
        }
        if image.error().is_some() || image.size().is_none() {
            self.image_failed.borrow_mut().insert(key);
            Load::Broken
        } else {
            self.image_ready.borrow_mut().insert(key, image.clone());
            Load::Ready(image)
        }
    }

    /// Rebuild the reader when a decode finishes.
    pub fn image_tick(&self) -> bool {
        let finished = self
            .image_pending
            .borrow()
            .iter()
            .any(rune::Image::is_ready);
        if finished {
            // Keep the handles until the next prepare stores the result. The
            // cache only holds weak references.
            self.image_epoch.set(self.image_epoch.get().wrapping_add(1));
            true
        } else {
            false
        }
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
}

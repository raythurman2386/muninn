//! Inline note images: vault reads, size limits, and missing or broken placeholders.

use std::path::Path;
use std::time::{Duration, Instant};

use muninn_core::testing::TempVault;
use muninn_ui::{
    ImageReject, MAX_IMAGE_BYTES, Mode, State, encoded_image_allowed, image_bytes,
    image_placeholder,
};

fn png(width: u32, height: u32) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(width, height, image::Rgb([20, 80, 160]));
    let mut bytes = Vec::new();
    image
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .expect("png");
    bytes
}

fn state(vault: &TempVault) -> State {
    let home = vault.path().join(".muninn-state");
    std::fs::create_dir_all(&home).expect("state");
    let mut state = State::with_state_home(vault.path().to_path_buf(), home);
    state.mode = Mode::Preview;
    let id = state.vault.resolve("Home").expect("Home");
    state.selected = Some(id);
    state.editor = rune::TextEdit::new(&state.vault.note(id).source);
    state
}

fn wait_until(state: &mut State, done: impl Fn(&str, usize) -> bool) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        let _ = state.image_tick();
        let id = state.selected.expect("note");
        let rewritten = state.vault.preview_note(&state.editor.text, id);
        let (source, pictures) = state.prepare_preview_images(&rewritten, id);
        if done(&source, pictures.len()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("image decode did not finish");
}

#[test]
fn image_bytes_read_through_the_vault_store() {
    let vault = TempVault::new(&[("Home.md", "![[pic.png]]\n")]);
    std::fs::write(vault.path().join("pic.png"), png(8, 4)).expect("png");
    let state = state(&vault);
    let id = state.selected.expect("note");
    let bytes = image_bytes(&state.vault, id, "attachment:pic.png").expect("bytes");
    assert!(bytes.starts_with(b"\x89PNG"));
    assert_eq!(
        image_bytes(&state.vault, id, "attachment:gone.png"),
        Err(ImageReject::Missing)
    );
    assert_eq!(
        image_bytes(&state.vault, id, "https://example.com/pic.png"),
        Err(ImageReject::Unsupported)
    );
}

#[test]
fn oversized_encoded_images_are_rejected() {
    assert!(!encoded_image_allowed(&[]));
    assert!(encoded_image_allowed(&[1, 2, 3]));
    assert!(!encoded_image_allowed(&vec![0; MAX_IMAGE_BYTES + 1]));
}

#[test]
fn missing_and_broken_images_become_placeholders() {
    let vault = TempVault::new(&[("Home.md", "See ![[gone.png]] and ![[bad.png]].\n")]);
    std::fs::write(vault.path().join("bad.png"), b"not an image").expect("bad");
    let mut state = state(&vault);
    wait_until(&mut state, |source, _| {
        source.contains(&image_placeholder("bad.png", true))
    });
    let id = state.selected.expect("note");
    let rewritten = state.vault.preview_note(&state.editor.text, id);
    let (source, pictures) = state.prepare_preview_images(&rewritten, id);
    assert!(pictures.is_empty(), "{source}");
    assert!(
        source.contains(&image_placeholder("gone.png", false)),
        "{source}"
    );
    assert!(
        source.contains(&image_placeholder("bad.png", true)),
        "{source}"
    );
    assert!(!source.contains("![gone.png]"), "{source}");
    assert!(!source.contains("attachment:gone.png"), "{source}");
}

#[test]
fn a_ready_image_stays_inline() {
    let vault = TempVault::new(&[("Home.md", "Photo\n\n![[pic.png]]\n")]);
    std::fs::write(vault.path().join("pic.png"), png(12, 6)).expect("png");
    let mut state = state(&vault);
    wait_until(&mut state, |_, pictures| pictures == 1);
    let id = state.selected.expect("note");
    let rewritten = state.vault.preview_note(&state.editor.text, id);
    let (source, pictures) = state.prepare_preview_images(&rewritten, id);
    assert!(
        source.contains("![pic.png](<attachment:pic.png>)"),
        "{source}"
    );
    let picture = pictures.get("attachment:pic.png").expect("picture");
    assert_eq!(picture.size(), Some([12, 6]));
}

#[test]
fn opening_an_image_stays_the_system_fallback() {
    let vault = TempVault::new(&[("Home.md", "![[pic.png]]\n")]);
    std::fs::write(vault.path().join("pic.png"), png(4, 4)).expect("png");
    let state = state(&vault);
    let id = state.selected.expect("note");
    let attachments = state.vault.attachments(&state.editor.text, id);
    assert_eq!(attachments.len(), 1);
    assert!(attachments[0].path.is_some());
    let _ = Path::new("pic.png");
}

#[test]
fn an_oversized_attachment_file_is_rejected_without_reading_it_all() {
    let vault = TempVault::new(&[("Home.md", "![[huge.png]]\n")]);
    let path = vault.path().join("huge.png");
    let file = std::fs::File::create(&path).expect("huge");
    file.set_len(MAX_IMAGE_BYTES as u64 + 1).expect("sparse");
    let state = state(&vault);
    let id = state.selected.expect("note");
    assert_eq!(
        image_bytes(&state.vault, id, "attachment:huge.png"),
        Err(ImageReject::TooLarge)
    );
}

#[test]
fn image_syntax_in_code_is_not_replaced() {
    let vault = TempVault::new(&[(
        "Home.md",
        "Inline `![sample](missing.png)` stays literal.\n\n```\n![fenced](missing.png)\n```\n",
    )]);
    let state = state(&vault);
    let id = state.selected.expect("note");
    let rewritten = state.vault.preview_note(&state.editor.text, id);
    let (source, pictures) = state.prepare_preview_images(&rewritten, id);
    assert!(pictures.is_empty());
    assert!(source.contains("`![sample](missing.png)`"), "{source}");
    assert!(source.contains("![fenced](missing.png)"), "{source}");
    assert!(!source.contains("Missing image"), "{source}");
}

#[test]
fn frontmatter_images_are_not_loaded_or_replaced() {
    let missing = "---\ncover: \"![[gone.png]]\"\n---\n\nBody.\n";
    let vault = TempVault::new(&[("Home.md", missing)]);
    let s = state(&vault);
    let id = s.selected.expect("note");
    let rewritten = s.vault.preview_note(&s.editor.text, id);
    let (out, pictures) = s.prepare_preview_images(&rewritten, id);
    assert_eq!(
        (rewritten.as_str(), out.as_str(), pictures.is_empty()),
        (missing, missing, true)
    );
    assert!(!out.contains(&image_placeholder("gone.png", false)));

    let source = "---\ncover: \"![[front.png]]\"\n---\n\n![[body.png]]\n";
    let vault = TempVault::new(&[("Home.md", source)]);
    std::fs::write(vault.path().join("front.png"), png(8, 4)).expect("front");
    std::fs::write(vault.path().join("body.png"), png(6, 3)).expect("body");
    let mut state = state(&vault);
    wait_until(&mut state, |_, pictures| pictures == 1);
    let id = state.selected.expect("note");
    let rewritten = state.vault.preview_note(&state.editor.text, id);
    let (out, pictures) = state.prepare_preview_images(&rewritten, id);
    assert!(pictures.contains_key("attachment:body.png"), "{out}");
    assert!(!pictures.contains_key("attachment:front.png"), "{out}");
    assert!(out.starts_with("---\ncover: \"![[front.png]]\"\n---\n"));
}

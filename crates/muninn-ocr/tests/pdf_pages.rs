//! Synthetic scanned PDFs. Fixtures are built in the test, not stored as blobs.

use std::sync::atomic::AtomicBool;

#[cfg(feature = "ocrs")]
use muninn_ocr::OcrsReader;
use muninn_ocr::{FakeReader, OcrLine, PageSource, ocr_pdf, page_image};

fn jpeg_from_png(png: &[u8]) -> Vec<u8> {
    let image = image::load_from_memory(png).expect("png").to_rgb8();
    let mut jpeg = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut jpeg);
    image
        .write_to(&mut cursor, image::ImageFormat::Jpeg)
        .expect("jpeg");
    jpeg
}

fn hello_jpeg() -> (Vec<u8>, u32, u32) {
    let png = include_bytes!("fixtures/hello.png");
    let image = image::load_from_memory(png).expect("png");
    (jpeg_from_png(png), image.width(), image.height())
}

/// Minimal PDF writer. Objects are numbered from 1 in the order given.
fn pdf(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        out.extend_from_slice(object);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream");
    out
}

fn image_page_pdf(jpeg: &[u8], width: u32, height: u32) -> Vec<u8> {
    let content = format!("q {width} 0 0 {height} 0 0 cm /Im0 Do Q");
    pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>"
        )
        .into_bytes(),
        stream(
            &format!(
                "/Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode"
            ),
            jpeg,
        ),
        stream("", content.as_bytes()),
    ])
}

fn vector_page_pdf() -> Vec<u8> {
    let content = b"0 0 0 rg 20 20 160 40 re f";
    pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R >>".to_vec(),
        stream("", content),
    ])
}

fn oversize_page_pdf() -> Vec<u8> {
    let content = b"0 0 0 rg 0 0 10 10 re f";
    pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 20000 20000] /Contents 4 0 R >>".to_vec(),
        stream("", content),
    ])
}

fn mixed_pdf(jpeg: &[u8], width: u32, height: u32) -> Vec<u8> {
    let text = b"BT /F1 18 Tf 72 720 Td (Text page orchard) Tj ET";
    let image = format!("q {width} 0 0 {height} 0 0 cm /Im0 Do Q");
    pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 8 0 R >> >> /Contents 4 0 R >>".to_vec(),
        stream("", text),
        stream(
            &format!(
                "/Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode"
            ),
            jpeg,
        ),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Resources << /XObject << /Im0 5 0 R >> >> /Contents 7 0 R >>"
        )
        .into_bytes(),
        stream("", image.as_bytes()),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
    ])
}

fn fake() -> FakeReader {
    FakeReader::new(vec![OcrLine {
        text: "SCANNED LINE".to_owned(),
        quad: [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)],
        confidence: None,
    }])
}

#[test]
fn a_single_image_page_is_extracted_with_lopdf() {
    let (jpeg, width, height) = hello_jpeg();
    let pdf = image_page_pdf(&jpeg, width, height);
    let page = page_image(&pdf, 1).expect("page");
    assert_eq!(page.source, PageSource::Extracted);
    assert_eq!(page.image.width, width);
    assert_eq!(page.image.height, height);
}

#[test]
fn a_vector_page_is_rendered_with_hayro() {
    let page = page_image(&vector_page_pdf(), 1).expect("page");
    assert_eq!(page.source, PageSource::Rendered);
    assert!(page.image.width > 0 && page.image.height > 0);
}

#[test]
fn mixed_pages_keep_text_and_ocr_the_scan_in_order() {
    let (jpeg, width, height) = hello_jpeg();
    let pdf = mixed_pdf(&jpeg, width, height);
    let reader = fake();
    let text = ocr_pdf(&pdf, &[2], 2, &reader, &AtomicBool::new(false), |_, _| {}).expect("ocr");
    let orchard = text.markdown.find("orchard").expect("text page");
    let scanned = text.markdown.find("SCANNED LINE").expect("ocr page");
    assert!(orchard < scanned, "{}", text.markdown);
    assert_eq!(reader.calls(), 1);
}

#[test]
fn an_oversize_page_is_skipped_with_a_note() {
    let reader = fake();
    let text = ocr_pdf(
        &oversize_page_pdf(),
        &[1],
        1,
        &reader,
        &AtomicBool::new(false),
        |_, _| {},
    )
    .expect("ocr");
    assert_eq!(text.skipped, vec![1]);
    assert!(text.markdown.contains("too large"), "{}", text.markdown);
    assert_eq!(reader.calls(), 0);
}

#[cfg(feature = "ocrs")]
#[test]
fn real_models_read_a_scanned_page_when_provided() {
    let Some(dir) = std::env::var_os("MUNINN_OCR_MODELS") else {
        eprintln!("skipping real PDF OCR: MUNINN_OCR_MODELS is not set");
        return;
    };
    let reader = OcrsReader::from_model_dir(std::path::Path::new(&dir)).expect("models");
    let (jpeg, width, height) = hello_jpeg();
    let text = ocr_pdf(
        &image_page_pdf(&jpeg, width, height),
        &[1],
        1,
        &reader,
        &AtomicBool::new(false),
        |_, _| {},
    )
    .expect("ocr");
    let upper = text.markdown.to_ascii_uppercase();
    assert!(
        upper.contains("HELLO") && upper.contains("MUNINN"),
        "{}",
        text.markdown
    );
}

fn image_and_vector_page_pdf(jpeg: &[u8], width: u32, height: u32) -> Vec<u8> {
    let content = format!("q {width} 0 0 {height} 0 0 cm /Im0 Do Q 0 0 1 rg 5 5 10 10 re f");
    pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>"
        )
        .into_bytes(),
        stream(
            &format!(
                "/Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode"
            ),
            jpeg,
        ),
        stream("", content.as_bytes()),
    ])
}

#[test]
fn a_page_with_vector_marks_beside_its_image_is_rendered_not_extracted() {
    let (jpeg, width, height) = hello_jpeg();
    let pdf = image_and_vector_page_pdf(&jpeg, width, height);
    let page = page_image(&pdf, 1).expect("page");
    assert_eq!(page.source, PageSource::Rendered);
}

struct CancelOnRead<'a> {
    inner: FakeReader,
    cancel: &'a AtomicBool,
}

impl muninn_ocr::TextReader for CancelOnRead<'_> {
    fn id(&self) -> muninn_ocr::EngineId {
        self.inner.id()
    }

    fn read(
        &self,
        image: &muninn_ocr::RgbImage,
    ) -> Result<muninn_ocr::OcrOutput, muninn_ocr::OcrError> {
        self.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        self.inner.read(image)
    }
}

#[test]
fn cancellation_during_the_final_page_is_not_reported_as_success() {
    let (jpeg, width, height) = hello_jpeg();
    let pdf = image_page_pdf(&jpeg, width, height);
    let cancel = AtomicBool::new(false);
    let reader = CancelOnRead {
        inner: fake(),
        cancel: &cancel,
    };
    let result = ocr_pdf(&pdf, &[1], 1, &reader, &cancel, |_, _| {});
    assert_eq!(result, Err(muninn_ocr::PdfOcrError::Cancelled));
}

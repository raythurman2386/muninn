//! Scanned PDF pages: pull out a single embedded image, or render the page.
//!
//! lopdf extracts a page that is one image XObject. hayro renders every other
//! page. Both stay in memory. Oversize pages are skipped instead of rendered.
//! pdf-inspector supplies text for pages that do not need OCR, so a mixed PDF
//! can keep those pages in order. No network call is made.

use std::sync::atomic::{AtomicBool, Ordering};

use lopdf::{Dictionary, Document, Object};

use crate::decode::{MAX_DIMENSION, MAX_PIXELS, decode_rgb};
use crate::engine::{RgbImage, TextReader};

/// Largest PDF accepted for page OCR, matching the import cap.
pub const MAX_PDF_BYTES: usize = 50 * 1024 * 1024;

/// Render scale used when the page fits the pixel limits.
const RENDER_SCALE: f32 = 2.0;

/// Largest decoded page content stream inspected for page composition.
const MAX_PAGE_CONTENT_BYTES: usize = 4 * 1024 * 1024;

/// How a page image was produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageSource {
    /// The page's single embedded image, decoded by lopdf.
    Extracted,
    /// The page rasterized by hayro.
    Rendered,
}

/// One page image ready for OCR.
#[derive(Clone, Debug)]
pub struct PageImage {
    /// 1-indexed page number.
    pub page: u32,
    /// Pixels.
    pub image: RgbImage,
    /// Extracted or rendered.
    pub source: PageSource,
}

/// Why a page was not turned into text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageSkip {
    /// The page is larger than the OCR size limits.
    Oversize,
    /// The page could not be extracted or rendered.
    Unreadable,
}

/// Text assembled from a PDF, in page order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PdfText {
    /// Markdown body, one section per page.
    pub markdown: String,
    /// 1-indexed pages that were skipped.
    pub skipped: Vec<u32>,
}

/// Why PDF OCR stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PdfOcrError {
    /// The PDF is larger than [`MAX_PDF_BYTES`].
    TooLarge,
    /// The PDF could not be read.
    Unreadable(String),
    /// Cancel was requested between pages.
    Cancelled,
}

/// Build one page image. `page` is 1-indexed.
///
/// # Errors
///
/// Returns [`PageSkip`] when the page is oversize or cannot be read.
pub fn page_image(pdf: &[u8], page: u32) -> Result<PageImage, PageSkip> {
    match extract_single_image(pdf, page) {
        Ok(image) => {
            check_size(&image)?;
            return Ok(PageImage {
                page,
                image,
                source: PageSource::Extracted,
            });
        }
        Err(PageSkip::Oversize) => return Err(PageSkip::Oversize),
        Err(PageSkip::Unreadable) => {}
    }
    let image = render_page(pdf, page)?;
    check_size(&image)?;
    Ok(PageImage {
        page,
        image,
        source: PageSource::Rendered,
    })
}

/// OCR the listed pages and keep extracted text for the others, in page order.
///
/// `ocr_pages` and the returned skip list are 1-indexed. `cancel` is checked
/// between pages. `progress` receives `(pages_done, page_count)`.
///
/// # Errors
///
/// Returns [`PdfOcrError`] when the PDF is too large, unreadable, or cancelled.
pub fn ocr_pdf(
    pdf: &[u8],
    ocr_pages: &[u32],
    page_count: u32,
    reader: &dyn TextReader,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u32, u32),
) -> Result<PdfText, PdfOcrError> {
    if pdf.len() > MAX_PDF_BYTES {
        return Err(PdfOcrError::TooLarge);
    }
    let extracted = pdf_inspector::extract_pages_markdown_mem(pdf, None)
        .map_err(|error| PdfOcrError::Unreadable(error.to_string()))?;
    let mut sections = Vec::new();
    let mut skipped = Vec::new();
    for page in 1..=page_count {
        if cancel.load(Ordering::SeqCst) {
            return Err(PdfOcrError::Cancelled);
        }
        if ocr_pages.contains(&page) {
            match page_image(pdf, page) {
                Ok(image) => match reader.read(&image.image) {
                    Ok(output) => {
                        let text = output.joined_text();
                        if !text.trim().is_empty() {
                            sections.push(text);
                        }
                    }
                    Err(_) => {
                        skipped.push(page);
                        sections.push(format!(
                            "Page {page} was skipped because OCR could not read it."
                        ));
                    }
                },
                Err(PageSkip::Oversize) => {
                    skipped.push(page);
                    sections.push(format!(
                        "Page {page} was skipped because it is too large to OCR."
                    ));
                }
                Err(PageSkip::Unreadable) => {
                    skipped.push(page);
                    sections.push(format!(
                        "Page {page} was skipped because it could not be read."
                    ));
                }
            }
        } else if let Some(text) = extracted
            .pages
            .iter()
            .find(|item| item.page + 1 == page)
            .map(|item| item.markdown.trim().to_owned())
            .filter(|text| !text.is_empty())
        {
            sections.push(text);
        }
        progress(page, page_count);
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(PdfOcrError::Cancelled);
    }
    Ok(PdfText {
        markdown: sections.join("\n\n"),
        skipped,
    })
}

fn check_size(image: &RgbImage) -> Result<(), PageSkip> {
    let pixels = u64::from(image.width) * u64::from(image.height);
    if image.width > MAX_DIMENSION || image.height > MAX_DIMENSION || pixels > MAX_PIXELS {
        Err(PageSkip::Oversize)
    } else {
        Ok(())
    }
}

fn extract_single_image(pdf: &[u8], page: u32) -> Result<RgbImage, PageSkip> {
    let doc = Document::load_mem(pdf).map_err(|_| PageSkip::Unreadable)?;
    let pages = doc.get_pages();
    let page_id = *pages.get(&page).ok_or(PageSkip::Unreadable)?;
    let images = doc
        .get_page_images(page_id)
        .map_err(|_| PageSkip::Unreadable)?;
    if images.len() != 1 {
        return Err(PageSkip::Unreadable);
    }
    let image = &images[0];
    if !page_is_single_image(&doc, page_id, image.id) {
        return Err(PageSkip::Unreadable);
    }
    let width = u32::try_from(image.width).map_err(|_| PageSkip::Unreadable)?;
    let height = u32::try_from(image.height).map_err(|_| PageSkip::Unreadable)?;
    let pixels = u64::from(width)
        .checked_mul(u64::from(height))
        .ok_or(PageSkip::Oversize)?;
    if width > MAX_DIMENSION || height > MAX_DIMENSION || pixels > MAX_PIXELS {
        return Err(PageSkip::Oversize);
    }
    let filters = image.filters.clone().unwrap_or_default();
    if filters.iter().any(|filter| filter == "DCTDecode") {
        return decode_rgb(image.content).map_err(|_| PageSkip::Unreadable);
    }
    let channels: u64 = match image.color_space.as_deref() {
        Some("DeviceGray") => 1,
        Some("DeviceRGB") | None => 3,
        _ => return Err(PageSkip::Unreadable),
    };
    if image.bits_per_component.unwrap_or(8) != 8 {
        return Err(PageSkip::Unreadable);
    }
    let base_bytes = usize::try_from(pixels.checked_mul(channels).ok_or(PageSkip::Oversize)?)
        .map_err(|_| PageSkip::Oversize)?;
    let max_bytes = base_bytes
        .checked_add(predictor_overhead(
            image.origin_dict,
            width,
            height,
            channels,
        )?)
        .ok_or(PageSkip::Oversize)?;
    let object = doc.get_object(image.id).map_err(|_| PageSkip::Unreadable)?;
    let stream = object.as_stream().map_err(|_| PageSkip::Unreadable)?;
    let raw = match stream.decompressed_content_with_limit(max_bytes) {
        Ok(raw) => raw,
        Err(lopdf::Error::Decompress(lopdf::DecompressError::MemoryLimitExceeded { .. })) => {
            return Err(PageSkip::Oversize);
        }
        Err(_) => return Err(PageSkip::Unreadable),
    };
    raw_to_rgb(width, height, image.color_space.as_deref(), &raw)
}

/// Bytes a Flate/LZW stream may occupy before PNG predictor reversal.
/// lopdf bounds the decoded buffer before applying the predictor, so a valid
/// image needs one filter byte per row; otherwise the bounded decode rejects
/// the image before the predictor removes that overhead.
fn predictor_overhead(
    dict: &Dictionary,
    width: u32,
    height: u32,
    channels: u64,
) -> Result<usize, PageSkip> {
    let Some(params) = dict.get(b"DecodeParms").ok() else {
        return Ok(0);
    };
    let mut overhead = 0usize;
    let mut check = |params: &Dictionary| -> Result<(), PageSkip> {
        let predictor = params
            .get(b"Predictor")
            .and_then(Object::as_i64)
            .unwrap_or(1);
        match predictor {
            1 | 2 => Ok(()),
            10..=15 => {
                let columns = params.get(b"Columns").and_then(Object::as_i64).unwrap_or(1);
                let colors = params.get(b"Colors").and_then(Object::as_i64).unwrap_or(1);
                let bits = params
                    .get(b"BitsPerComponent")
                    .and_then(Object::as_i64)
                    .unwrap_or(8);
                if columns != i64::from(width) || colors != channels as i64 || bits != 8 {
                    return Err(PageSkip::Unreadable);
                }
                overhead = overhead
                    .checked_add(height as usize)
                    .ok_or(PageSkip::Oversize)?;
                Ok(())
            }
            _ => Err(PageSkip::Unreadable),
        }
    };
    match params {
        Object::Dictionary(params) => check(params)?,
        Object::Array(params) => {
            for params in params {
                if let Ok(params) = params.as_dict() {
                    check(params)?;
                } else if !matches!(params, Object::Null) {
                    return Err(PageSkip::Unreadable);
                }
            }
        }
        Object::Null => {}
        _ => return Err(PageSkip::Unreadable),
    }
    Ok(overhead)
}

/// The fast path is valid only when the page displays just this one image:
/// no rotation/crop/annotations, and its content stream only sets graphics
/// state and paints this image with `Do`.
fn page_is_single_image(
    doc: &Document,
    page_id: lopdf::ObjectId,
    image_id: lopdf::ObjectId,
) -> bool {
    let Ok(page) = doc.get_dictionary(page_id) else {
        return false;
    };
    let mut current = Some(page_id);
    let mut depth = 0usize;
    while let Some(id) = current {
        let Ok(dict) = doc.get_dictionary(id) else {
            return false;
        };
        if let Ok(rotate) = dict.get(b"Rotate") {
            match rotate.as_i64() {
                Ok(value) if value % 360 == 0 => {}
                _ => return false,
            }
        }
        if dict.has(b"CropBox") || dict.has(b"Annots") {
            return false;
        }
        depth += 1;
        if depth > 32 {
            return false;
        }
        current = dict.get(b"Parent").and_then(Object::as_reference).ok();
    }
    let Ok((resource_dict, resource_ids)) = doc.get_page_resources(page_id) else {
        return false;
    };
    let mut xobjects: Vec<&Dictionary> = Vec::new();
    if let Some(resources) = resource_dict
        && let Ok(xobject) = doc.get_dict_in_dict(resources, b"XObject")
    {
        xobjects.push(xobject);
    }
    for id in &resource_ids {
        if let Ok(resources) = doc.get_dictionary(*id)
            && let Ok(xobject) = doc.get_dict_in_dict(resources, b"XObject")
        {
            xobjects.push(xobject);
        }
    }
    let Some(image_name) = xobjects.iter().flat_map(|xobject| xobject.iter()).find_map(
        |(name, object)| match object {
            Object::Reference(id) if *id == image_id => Some(name.clone()),
            _ => None,
        },
    ) else {
        return false;
    };
    let Ok(content_bytes) = doc.get_page_content_with_limit(page_id, MAX_PAGE_CONTENT_BYTES) else {
        return false;
    };
    let Ok(content) = lopdf::content::Content::decode(&content_bytes) else {
        return false;
    };
    let mut painted = false;
    for operation in &content.operations {
        match operation.operator.as_str() {
            "q" | "Q" | "cm" | "gs" => {}
            "Do" => {
                if painted {
                    return false;
                }
                let Some(Object::Name(name)) = operation.operands.first() else {
                    return false;
                };
                if name != &image_name {
                    return false;
                }
                painted = true;
            }
            _ => return false,
        }
    }
    let _ = page;
    painted
}

fn raw_to_rgb(
    width: u32,
    height: u32,
    color_space: Option<&str>,
    raw: &[u8],
) -> Result<RgbImage, PageSkip> {
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or(PageSkip::Oversize)?;
    let rgb = match color_space {
        Some("DeviceGray") if raw.len() == pixels => {
            raw.iter().flat_map(|v| [*v, *v, *v]).collect()
        }
        Some("DeviceRGB") | None if raw.len() == pixels * 3 => raw.to_vec(),
        _ => return Err(PageSkip::Unreadable),
    };
    RgbImage::from_rgb(width, height, rgb).map_err(|_| PageSkip::Unreadable)
}

fn render_page(pdf: &[u8], page: u32) -> Result<RgbImage, PageSkip> {
    let document = hayro::hayro_syntax::Pdf::new(pdf.to_vec()).map_err(|_| PageSkip::Unreadable)?;
    let pages = document.pages();
    let page_ref = pages
        .get(page.saturating_sub(1) as usize)
        .ok_or(PageSkip::Unreadable)?;
    let (width, height) = page_ref.render_dimensions();
    let mut scale = RENDER_SCALE;
    let scaled_w = width * scale;
    let scaled_h = height * scale;
    if scaled_w > MAX_DIMENSION as f32
        || scaled_h > MAX_DIMENSION as f32
        || (scaled_w * scaled_h) > MAX_PIXELS as f32
    {
        scale = 1.0;
    }
    let out_w = width * scale;
    let out_h = height * scale;
    if out_w > MAX_DIMENSION as f32
        || out_h > MAX_DIMENSION as f32
        || (out_w * out_h) > MAX_PIXELS as f32
        || out_w < 1.0
        || out_h < 1.0
    {
        return Err(PageSkip::Oversize);
    }
    let cache = hayro::RenderCache::new();
    let settings = hayro::hayro_interpret::InterpreterSettings::default();
    let pixmap = hayro::render(
        page_ref,
        &cache,
        &settings,
        &hayro::RenderSettings::default(),
        &hayro::PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: hayro::vello_cpu::color::palette::css::WHITE,
        },
    );
    let width = u32::from(pixmap.width());
    let height = u32::from(pixmap.height());
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for pixel in pixmap.data_as_u8_slice().as_chunks::<4>().0 {
        rgb.extend_from_slice(&pixel[..3]);
    }
    RgbImage::from_rgb(width, height, rgb).map_err(|_| PageSkip::Unreadable)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn flate_page(width: u32, height: u32, payload: &[u8]) -> Vec<u8> {
        let content = format!("q {width} 0 0 {height} 0 0 cm /Im0 Do Q");
        let header = format!(
            "<< /Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
            payload.len()
        );
        let mut image = header.into_bytes();
        image.extend_from_slice(payload);
        image.extend_from_slice(b"\nendstream");
        let mut contents = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        contents.extend_from_slice(content.as_bytes());
        contents.extend_from_slice(b"\nendstream");
        pdf(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>"
            )
            .into_bytes(),
            image,
            contents,
        ])
    }

    #[test]
    fn a_flate_image_is_rejected_before_a_decompression_bomb_expands() {
        let huge = flate_page(
            100_000,
            100_000,
            &[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
        );
        assert!(matches!(page_image(&huge, 1), Err(PageSkip::Oversize)));

        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        use std::io::Write;
        encoder.write_all(&[0u8; 2_000_000]).expect("compress");
        let payload = encoder.finish().expect("finish");
        let bomb = flate_page(8, 8, &payload);
        assert!(matches!(
            extract_single_image(&bomb, 1),
            Err(PageSkip::Oversize)
        ));
        assert!(matches!(page_image(&bomb, 1), Err(PageSkip::Oversize)));
    }

    #[test]
    fn png_predictor_overhead_is_allowed_before_the_decompression_limit() {
        let width = 100u32;
        let height = 100u32;
        let mut raw = Vec::with_capacity(301 * 100);
        for _ in 0..height {
            raw.push(0);
            raw.extend(std::iter::repeat_n(0x7f, 300));
        }
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        use std::io::Write;
        encoder.write_all(&raw).expect("compress");
        let payload = encoder.finish().expect("finish");
        let content = format!("q {width} 0 0 {height} 0 0 cm /Im0 Do Q");
        let header = format!(
            "<< /Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceRGB /BitsPerComponent 8 /DecodeParms << /Predictor 15 /Columns {width} /Colors 3 /BitsPerComponent 8 >> /Filter /FlateDecode /Length {} >>\nstream\n",
            payload.len()
        );
        let mut image = header.into_bytes();
        image.extend_from_slice(&payload);
        image.extend_from_slice(b"\nendstream");
        let mut contents = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        contents.extend_from_slice(content.as_bytes());
        contents.extend_from_slice(b"\nendstream");
        let pdf = pdf(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>"
            )
            .into_bytes(),
            image,
            contents,
        ]);
        let page = page_image(&pdf, 1).expect("predictor page");
        assert_eq!(page.source, PageSource::Extracted);
        assert_eq!((page.image.width, page.image.height), (width, height));
    }
}

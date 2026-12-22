// SPDX-License-Identifier: MIT
//! PDF page rendering and its glyph text layer.

use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

use reader_core::{CancelToken, Document, ErrorKind, PixelRect, RenderRequest, TextPage};

use crate::sandbox::PdfRenderSize;

/// reader-core refuses a render scale above 64 pixels per point; this stays clear of rounding.
const MAX_RENDER_SCALE: f64 = 63.0;

pub(super) fn render_pdf_thumbnail(path: &Path, size: i32) -> Result<Vec<u8>, String> {
    let document = Document::open(path).map_err(|error| error.to_string())?;
    if document.page_count() == 0 {
        return Err("This PDF has no pages".to_owned());
    }
    let size = f64::from(size);
    render_pdf_surface(&document, 0, (size, size, size * size)).map(|(png, ..)| png)
}

type PdfPageRender = (Vec<u8>, i32, i32, Option<Vec<u8>>);

fn render_pdf_page(
    document: &Document,
    requested_page: i32,
    size: PdfRenderSize,
) -> Result<PdfPageRender, String> {
    let pages = i32::try_from(document.page_count()).unwrap_or(i32::MAX);
    if pages <= 0 {
        return Err("This PDF has no pages".to_owned());
    }
    let page_index = requested_page.clamp(0, pages - 1);
    let page = usize::try_from(page_index).unwrap_or(0);
    let size = PdfRenderSize::new(size.width, size.height);
    let (_, _, max_pixels) = size.image_limits();
    let bounds = (
        f64::from(size.width),
        f64::from(size.height),
        max_pixels as f64,
    );
    let (png, width, height, scale) = render_pdf_surface(document, page, bounds)?;
    let text_layer = document
        .text_page(page)
        .ok()
        .and_then(|text| pdf_text_layer(&text, width, height, scale));
    Ok((png, page_index, pages, text_layer))
}

/// The page's characters in reading order, one box per character in pixels, joined as
/// [`TextPage::text`] joins them so selection and search read the same text: a word split by a
/// line-ending hyphen loses the hyphen and runs on, and other lines are joined by a `\n` whose box
/// is the zero-width right edge of the line before.
fn page_glyphs(text: &TextPage, scale: f32) -> (String, Vec<[f32; 4]>) {
    let mut chars = String::new();
    let mut glyphs: Vec<[f32; 4]> = Vec::with_capacity(text.chars.len() + text.lines.len());
    let mut join = false;
    for line in &text.lines {
        let Some(line_chars) = text
            .chars
            .get(line.chars.clone())
            .filter(|line_chars| !line_chars.is_empty())
        else {
            continue;
        };
        if join {
            if chars.ends_with('-') {
                chars.pop();
                glyphs.pop();
            }
        } else if let Some(&[_, top, right, bottom]) = glyphs.last() {
            chars.push('\n');
            glyphs.push([right, top, right, bottom]);
        }
        join = line.hyphenated;
        for glyph in line_chars {
            let bounds = glyph.quad.bbox();
            chars.push(glyph.c);
            glyphs.push([
                bounds.x0 * scale,
                bounds.y0 * scale,
                bounds.x1 * scale,
                bounds.y1 * scale,
            ]);
        }
    }
    (chars, glyphs)
}

fn pdf_text_layer(text: &TextPage, width: i32, height: i32, scale: f64) -> Option<Vec<u8>> {
    let (text, glyphs) = page_glyphs(text, scale as f32);
    if text.is_empty() {
        return None;
    }
    let layer = crate::services::PdfTextLayer {
        width: width as f32,
        height: height as f32,
        text,
        glyphs,
    };
    serde_json::to_vec(&layer)
        .ok()
        .filter(|bytes| bytes.len() as u64 <= crate::sandbox::MAX_TEXT_LAYER_BYTES)
}

/// Renders `page` on white within `(max_width, max_height, max_pixels)`, as a PNG with its pixel
/// size and the scale used.
fn render_pdf_surface(
    document: &Document,
    page: usize,
    (max_width, max_height, max_pixels): (f64, f64, f64),
) -> Result<(Vec<u8>, i32, i32, f64), String> {
    let page_size = document
        .page_size(page)
        .map_err(|error| error.to_string())?;
    let (page_width, page_height) = (f64::from(page_size.w), f64::from(page_size.h));
    if !(page_width > 0.0 && page_height > 0.0) {
        return Err("The PDF page has invalid dimensions".to_owned());
    }
    let (max_width, max_height) = (
        max_width.min(page_width * MAX_RENDER_SCALE),
        max_height.min(page_height * MAX_RENDER_SCALE),
    );
    let (width, height, scale) =
        bounded_surface_dimensions(page_width, page_height, max_width, max_height, max_pixels);
    let (pixel_width, pixel_height) = (width.unsigned_abs(), height.unsigned_abs());
    // The region keeps a scale that rounds up a pixel inside the surface the caller sized.
    let request = RenderRequest::page(page, scale as f32).region(PixelRect::new(
        0,
        0,
        pixel_width,
        pixel_height,
    ));
    let bitmap = document
        .render(&request, &CancelToken::default())
        .map_err(|error| error.to_string())?;
    // reader-core stops a page past its drawing budget and returns what it drew so far.
    if bitmap.truncated {
        return Err("The PDF page is too complex to render completely".to_owned());
    }
    let image = image::RgbaImage::from_raw(bitmap.width, bitmap.height, bitmap.data)
        .ok_or_else(|| "The PDF renderer returned a short bitmap".to_owned())?;
    let mut png = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|error| error.to_string())?;
    let (width, height) = (
        i32::try_from(bitmap.width).unwrap_or(width),
        i32::try_from(bitmap.height).unwrap_or(height),
    );
    Ok((png.into_inner(), width, height, scale))
}

pub(super) fn bounded_surface_dimensions(
    source_width: f64,
    source_height: f64,
    max_width: f64,
    max_height: f64,
    max_pixels: f64,
) -> (i32, i32, f64) {
    let requested_scale = (max_width / source_width)
        .min(max_height / source_height)
        .min((max_pixels / (source_width * source_height)).sqrt());
    // Rounding both dimensions up can push the result beyond max_pixels, causing the parent to
    // reject an otherwise valid render. Round down and derive the final scale from the integer
    // surface so the page still fits without clipping.
    let width = (source_width * requested_scale).floor().max(1.0) as i32;
    let height = (source_height * requested_scale).floor().max(1.0) as i32;
    let scale = (f64::from(width) / source_width).min(f64::from(height) / source_height);
    (width, height, scale)
}

pub(super) fn pdf_render_request(value: &str) -> Result<(i32, PdfRenderSize), String> {
    let (page, dimensions) = value
        .split_once(':')
        .ok_or_else(|| "Invalid PDF preview request".to_owned())?;
    let page = page
        .parse::<i32>()
        .map_err(|_| "Invalid PDF preview page".to_owned())?;
    let (width, height) = dimensions
        .split_once('x')
        .ok_or_else(|| "Invalid PDF preview dimensions".to_owned())?;
    let parse = |dimension: &str| {
        dimension
            .parse::<i32>()
            .map_err(|_| "Invalid PDF preview dimensions".to_owned())
    };
    Ok((page, PdfRenderSize::new(parse(width)?, parse(height)?)))
}

fn open_preview_document(input: &Path, output: &Path) -> Result<Document, String> {
    Document::open(input).map_err(|error| {
        if error.kind == ErrorKind::Encrypted
            && let Ok(bytes) =
                serde_json::to_vec(&crate::sandbox::PdfPreviewError::PasswordProtected)
        {
            let _ = fs::write(output.with_file_name("result.error"), bytes);
        }
        error.to_string()
    })
}

/// The page PNG, its `page pages` metadata and its optional text layer.
type PdfPreview = (Vec<u8>, String, Option<Vec<u8>>);

/// Renders the requested page of `page:WxH`, with its `page pages` metadata and text layer.
pub(super) fn preview(input: &Path, output: &Path, value: &str) -> Result<PdfPreview, String> {
    let (page, size) = pdf_render_request(value)?;
    let document = open_preview_document(input, output)?;
    let (png, page, pages, text_layer) = render_pdf_page(&document, page, size)?;
    Ok((png, format!("{page} {pages}"), text_layer))
}

/// Upper bound matching `PdfDocument`'s page cap (`MAX_PAGES`).
const MAX_INDEX_PAGES: usize = 10_000;

/// Reserves headroom for the JSON envelope (`{"pages":[...],"truncated":true}`).
const JSON_ENVELOPE_RESERVE: usize = 1024;

/// Elapsed-time budget for single-pass PDF text extraction, leaving headroom before the sandbox's
/// 10 s CPU (`prlimit --cpu=10`) and 12 s wall caps so partial results serialize and flush cleanly
/// instead of terminating with a failed index.
const MAX_INDEX_DURATION: Duration = Duration::from_secs(7);

struct TextIndexBudget {
    max_raw_bytes: usize,
    max_json_bytes: usize,
    started: Instant,
    max_duration: Duration,
}

/// Exact UTF-8 byte length of `text` once serialized as a JSON string (quotes included).
fn json_string_bytes(text: &str) -> usize {
    let mut len = 2;
    for byte in text.bytes() {
        len += match byte {
            b'"' | b'\\' | 0x08 | 0x0c | b'\n' | b'\r' | b'\t' => 2,
            0x00..=0x1f => 6,
            _ => 1,
        };
    }
    len
}

fn extract_text_from_document(
    document: &Document,
    budget: TextIndexBudget,
) -> Result<crate::services::PdfTextIndex, String> {
    let total_usize = document.page_count();
    if total_usize == 0 {
        return Err("This PDF has no pages".to_owned());
    }
    let page_limit = total_usize.min(MAX_INDEX_PAGES);
    let mut pages = Vec::with_capacity(page_limit.min(1024));
    let mut raw_used = 0usize;
    let mut json_used = JSON_ENVELOPE_RESERVE;
    let mut truncated = total_usize > MAX_INDEX_PAGES;

    for index in 0..page_limit {
        if index > 0 && budget.started.elapsed() >= budget.max_duration {
            truncated = true;
            break;
        }
        let text = document
            .text_page(index)
            .ok()
            .map(|page| page.text())
            .filter(|text| !text.is_empty());
        let Some(text) = text else {
            let entry_bytes = 5; // `null,`
            if json_used.saturating_add(entry_bytes) > budget.max_json_bytes {
                truncated = true;
                break;
            }
            json_used += entry_bytes;
            pages.push(None);
            continue;
        };
        let next_raw = raw_used.saturating_add(text.len());
        let entry_json = json_string_bytes(&text).saturating_add(1);
        let next_json = json_used.saturating_add(entry_json);
        if next_raw > budget.max_raw_bytes || next_json > budget.max_json_bytes {
            truncated = true;
            break;
        }
        raw_used = next_raw;
        json_used = next_json;
        pages.push(Some(text));
    }

    Ok(crate::services::PdfTextIndex { pages, truncated })
}

/// Opens the PDF once and extracts plain text from every page without rendering PNG images or glyph boxes.
pub(super) fn extract_text(
    input: &Path,
    output: &Path,
) -> Result<crate::services::PdfTextIndex, String> {
    let started = Instant::now();
    let document = open_preview_document(input, output)?;
    extract_text_from_document(
        &document,
        TextIndexBudget {
            max_raw_bytes: crate::services::MAX_PDF_INDEX_BYTES,
            max_json_bytes: crate::sandbox::MAX_OUTPUT_BYTES as usize,
            started,
            max_duration: MAX_INDEX_DURATION,
        },
    )
}

#[cfg(test)]
pub(super) fn extract_text_with_limit(
    input: &Path,
    output: &Path,
    max_raw_bytes: usize,
) -> Result<crate::services::PdfTextIndex, String> {
    let started = Instant::now();
    let document = open_preview_document(input, output)?;
    extract_text_from_document(
        &document,
        TextIndexBudget {
            max_raw_bytes,
            max_json_bytes: crate::sandbox::MAX_OUTPUT_BYTES as usize,
            started,
            max_duration: MAX_INDEX_DURATION,
        },
    )
}

#[cfg(test)]
pub(super) fn extract_text_with_duration_limit(
    input: &Path,
    output: &Path,
    max_duration: Duration,
) -> Result<crate::services::PdfTextIndex, String> {
    let started = Instant::now();
    let document = open_preview_document(input, output)?;
    extract_text_from_document(
        &document,
        TextIndexBudget {
            max_raw_bytes: crate::services::MAX_PDF_INDEX_BYTES,
            max_json_bytes: crate::sandbox::MAX_OUTPUT_BYTES as usize,
            started,
            max_duration,
        },
    )
}

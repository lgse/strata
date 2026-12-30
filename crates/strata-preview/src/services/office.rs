// SPDX-License-Identifier: MIT
//! Legacy Word documents and PowerPoint presentations, read through `office_oxide`.

use std::{ffi::OsStr, fmt::Write as _, fs::File, path::Path};

use office_oxide::{
    Document,
    format::DocumentFormat as SourceFormat,
    ir::{Element, Image, ImageFormat, InlineContent, List, Section, Table, TableRow, TextSpan},
    limits::Limits,
    options::ParseOptions,
};

use crate::sandbox::DocumentFormat;

use super::{
    document::has_web_scheme,
    document_media::IMAGE_INPUT_LIMIT,
    rich_text::{
        EmbeddedMedia, EmbeddedMediaKind, HTML_LIMIT, RichTextData, escape_attribute, escape_char,
        push_media,
    },
    table::TABLE_COLUMN_LIMIT,
};

pub const OFFICE_BYTE_LIMIT: u64 = 100 * 1024 * 1024;
pub const SLIDE_TITLE_LEVEL: u8 = 2;
const LIST_DEPTH_LIMIT: usize = 8;
const NESTING_LIMIT: usize = 16;

/// `.dot` and `.pot` also name Graphviz and gettext files, so only their content type counts.
pub fn document_format(content_type: &str, name: &OsStr) -> Option<DocumentFormat> {
    let extension = Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "doc" => return Some(DocumentFormat::Doc),
        "ppt" | "pps" => return Some(DocumentFormat::Ppt),
        "pptx" | "pptm" | "ppsx" | "ppsm" | "potx" | "potm" => return Some(DocumentFormat::Pptx),
        _ => {}
    }
    match content_type {
        "application/msword" | "application/msword-template" => Some(DocumentFormat::Doc),
        "application/vnd.ms-powerpoint" => Some(DocumentFormat::Ppt),
        "application/vnd.openxmlformats-officedocument.presentationml.presentation"
        | "application/vnd.openxmlformats-officedocument.presentationml.slideshow"
        | "application/vnd.openxmlformats-officedocument.presentationml.template"
        | "application/vnd.ms-powerpoint.presentation.macroEnabled.12"
        | "application/vnd.ms-powerpoint.slideshow.macroEnabled.12"
        | "application/vnd.ms-powerpoint.template.macroEnabled.12" => Some(DocumentFormat::Pptx),
        _ => None,
    }
}

// Called only by the resource-limited sandbox helper: the reader holds the whole file and
// its pictures in memory before any output budget applies.
pub fn read_document(path: &Path, format: DocumentFormat) -> Result<RichTextData, String> {
    Ok(convert(&read_sections(path, format)?, format).finish())
}

/// Extracts one picture inside the helper for the document-media renderer.
pub fn read_image(
    path: &Path,
    format: DocumentFormat,
    index: usize,
) -> Result<(Vec<u8>, String), String> {
    let sections = read_sections(path, format)?;
    let image = *convert(&sections, format)
        .images
        .get(index)
        .ok_or("Document image is missing")?;
    let bytes = image.bytes().ok_or("Document image is missing")?;
    if bytes.len() as u64 > IMAGE_INPUT_LIMIT {
        return Err("Image exceeds the 8 MB preview limit".into());
    }
    let suffix = image_suffix(image).ok_or("Unsupported image format")?;
    Ok((bytes.to_vec(), suffix.to_owned()))
}

fn read_sections(path: &Path, format: DocumentFormat) -> Result<Vec<Section>, String> {
    let source = match format {
        DocumentFormat::Doc => SourceFormat::Doc,
        DocumentFormat::Ppt => SourceFormat::Ppt,
        DocumentFormat::Pptx => SourceFormat::Pptx,
        _ => return Err("Unsupported document format".into()),
    };
    let file = File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > OFFICE_BYTE_LIMIT {
        return Err("Document is too large to preview safely".into());
    }
    let mut options = ParseOptions::default();
    options.limits = Limits::strict();
    options.lazy_pictures = true;
    let document = Document::from_reader_with(file, source, &options).map_err(|e| e.to_string())?;
    Ok(document.to_ir().sections)
}

fn convert(sections: &[Section], format: DocumentFormat) -> Body<'_> {
    let mut body = Body {
        slides: format != DocumentFormat::Doc,
        ..Body::default()
    };
    for section in sections {
        body.slide_break = body.slides;
        body.elements(&section.elements, 0);
        if body.truncated {
            break;
        }
    }
    body
}

fn image_suffix(image: &Image) -> Option<&'static str> {
    match image.format.as_ref()? {
        ImageFormat::Png => Some(".png"),
        ImageFormat::Jpeg => Some(".jpg"),
        ImageFormat::Gif => Some(".gif"),
        ImageFormat::Bmp => Some(".bmp"),
        ImageFormat::Tiff => Some(".tiff"),
        _ => None,
    }
}

#[derive(Default)]
struct Body<'a> {
    html: String,
    media: Vec<EmbeddedMedia>,
    images: Vec<&'a Image>,
    slides: bool,
    slide_break: bool,
    truncated: bool,
}

impl<'a> Body<'a> {
    fn elements(&mut self, elements: &'a [Element], depth: usize) {
        for element in elements {
            if self.truncated {
                return;
            }
            self.element(element, depth);
        }
    }

    fn element(&mut self, element: &'a Element, depth: usize) {
        match element {
            Element::Heading(heading) => {
                let level = if self.slides {
                    SLIDE_TITLE_LEVEL
                } else {
                    heading.clamped_level()
                };
                self.block(&format!("h{level}"), &inline_markup(&heading.content));
            }
            Element::Paragraph(paragraph) => {
                if !is_slide_furniture(paragraph.placeholder_role.as_deref()) {
                    self.block("p", &inline_markup(&paragraph.content));
                }
            }
            Element::CodeBlock(code) => {
                let mut markup = String::new();
                code.content
                    .chars()
                    .filter(|character| !is_dropped(*character))
                    .for_each(|character| escape_char(character, &mut markup));
                self.block("pre", &markup);
            }
            Element::List(list) => self.list(list, 0),
            Element::Table(table) => self.table(table),
            Element::Image(image) => self.image(image),
            Element::TextBox(text_box) if depth < NESTING_LIMIT => {
                self.elements(&text_box.content, depth + 1);
            }
            Element::ThematicBreak => {
                self.push("<hr>");
            }
            _ => {}
        }
    }

    fn block(&mut self, tag: &str, markup: &str) {
        if !is_blank(markup) {
            self.push(&format!("<{tag}>{markup}</{tag}>"));
        }
    }

    fn push(&mut self, markup: &str) -> bool {
        // Rules off the previous slide once the next one shows something.
        let rule = if std::mem::take(&mut self.slide_break) && !self.html.is_empty() {
            "<hr>"
        } else {
            ""
        };
        if self.truncated || self.html.len() + rule.len() + markup.len() > HTML_LIMIT {
            self.truncated = true;
            return false;
        }
        self.html.push_str(rule);
        self.html.push_str(markup);
        true
    }

    fn list(&mut self, list: &'a List, depth: usize) {
        let nested = depth < LIST_DEPTH_LIMIT;
        // The reader reports every Word list as numbered, so a number could be made up.
        let tag = if list.ordered && self.slides {
            "ol"
        } else {
            "ul"
        };
        if nested && !self.push(&format!("<{tag}>")) {
            return;
        }
        for item in &list.items {
            let mut markup = String::new();
            flat_markup(&item.content, &mut markup, 0);
            self.block("li", &markup);
            if let Some(nested) = &item.nested
                && depth < NESTING_LIMIT
            {
                self.list(nested, depth + 1);
            }
            if self.truncated {
                break;
            }
        }
        if nested {
            let _ = write!(self.html, "</{tag}>");
        }
    }

    fn table(&mut self, table: &Table) {
        if table.rows.is_empty() || !self.push("<table>") {
            return;
        }
        let mut merged = Vec::new();
        for (index, row) in table.rows.iter().enumerate() {
            // Like DOCX: without titles of its own, the sorted table would mix the first row in.
            let tag = if index == 0 { "th" } else { "td" };
            let (markup, clipped) = row_markup(row, tag, &mut merged);
            if !self.push(&markup) {
                break;
            }
            if clipped {
                self.truncated = true;
                break;
            }
        }
        self.html.push_str("</table>");
    }

    fn image(&mut self, image: &'a Image) {
        if !image.has_bytes() || image_suffix(image).is_none() || !self.push("") {
            return;
        }
        let index = self.images.len();
        self.images.push(image);
        self.truncated |= !push_media(
            &mut self.html,
            &mut self.media,
            EmbeddedMedia::new(
                EmbeddedMediaKind::Image,
                index,
                image.alt_text.as_deref().unwrap_or_default().trim(),
            ),
        );
    }

    fn finish(self) -> RichTextData {
        RichTextData {
            html: self.html,
            truncated: self.truncated,
            media: self.media,
        }
    }
}

fn is_slide_furniture(role: Option<&str>) -> bool {
    matches!(role, Some("dt" | "ftr" | "hdr" | "sldNum"))
}

/// The reader leaves out the cells a merge covers; `merged` counts, for each column, the rows
/// still under one, so that later cells keep their column. Returns whether columns were dropped.
fn row_markup(row: &TableRow, tag: &str, merged: &mut Vec<u32>) -> (String, bool) {
    let mut markup = String::from("<tr>");
    let mut column = 0;
    for cell in &row.cells {
        column = skip_merged(merged, column, tag, &mut markup);
        let span = cell.col_span.max(1) as usize;
        if column + span > TABLE_COLUMN_LIMIT {
            markup.push_str("</tr>");
            return (markup, true);
        }
        let mut content = String::new();
        flat_markup(&cell.content, &mut content, 0);
        let _ = write!(markup, "<{tag}>{content}</{tag}>");
        for _ in 1..span {
            let _ = write!(markup, "<{tag}></{tag}>");
        }
        if merged.len() < column + span {
            merged.resize(column + span, 0);
        }
        merged[column..column + span].fill(cell.row_span.saturating_sub(1));
        column += span;
    }
    skip_merged(merged, column, tag, &mut markup);
    markup.push_str("</tr>");
    (markup, false)
}

fn skip_merged(merged: &mut [u32], mut column: usize, tag: &str, markup: &mut String) -> usize {
    while let Some(rows @ 1..) = merged.get_mut(column) {
        *rows -= 1;
        let _ = write!(markup, "<{tag}></{tag}>");
        column += 1;
    }
    column
}

/// The text of `elements` on one line, for the list items and table cells that hold one value.
fn flat_markup(elements: &[Element], markup: &mut String, depth: usize) {
    if depth > NESTING_LIMIT {
        return;
    }
    for element in elements {
        let content = match element {
            Element::Heading(heading) => inline_markup(&heading.content),
            Element::Paragraph(paragraph) => inline_markup(&paragraph.content),
            Element::TextBox(text_box) => {
                flat_markup(&text_box.content, markup, depth + 1);
                continue;
            }
            Element::List(list) => {
                flat_list(list, markup, depth + 1);
                continue;
            }
            Element::Table(table) => {
                for cell in table.rows.iter().flat_map(|row| &row.cells) {
                    flat_markup(&cell.content, markup, depth + 1);
                }
                continue;
            }
            _ => continue,
        };
        if !is_blank(&content) {
            if !markup.is_empty() {
                markup.push(' ');
            }
            markup.push_str(&content);
        }
    }
}

fn flat_list(list: &List, markup: &mut String, depth: usize) {
    for item in &list.items {
        flat_markup(&item.content, markup, depth);
        if let Some(nested) = &item.nested
            && depth < NESTING_LIMIT
        {
            flat_list(nested, markup, depth + 1);
        }
    }
}

fn is_blank(markup: &str) -> bool {
    markup.replace("<br>", "").trim().is_empty()
}

fn inline_markup(content: &[InlineContent]) -> String {
    let mut markup = String::new();
    for inline in content {
        match inline {
            InlineContent::Text(span) => span_markup(span, &mut markup),
            InlineContent::LineBreak => markup.push_str("<br>"),
            _ => {}
        }
    }
    markup
}

fn span_markup(span: &TextSpan, markup: &mut String) {
    let mut text = String::new();
    for character in span.text.chars() {
        match character {
            '\n' | '\u{b}' => text.push_str("<br>"),
            '\t' => text.push(' '),
            character if is_dropped(character) => {}
            character => escape_char(character, &mut text),
        }
    }
    if text.trim().is_empty() {
        markup.push_str(&text);
        return;
    }
    let link = span.hyperlink.as_deref().filter(|uri| has_web_scheme(uri));
    if let Some(uri) = link {
        markup.push_str("<a href=\"");
        escape_attribute(uri, markup);
        markup.push_str("\">");
    }
    let tags = [
        (span.bold, "b"),
        (span.italic, "i"),
        (span.underline.is_some(), "u"),
        (span.strikethrough, "s"),
    ];
    let applied = || tags.iter().filter(|(applies, _)| *applies);
    for (_, tag) in applied() {
        let _ = write!(markup, "<{tag}>");
    }
    markup.push_str(&text);
    for (_, tag) in applied().rev() {
        let _ = write!(markup, "</{tag}>");
    }
    if link.is_some() {
        markup.push_str("</a>");
    }
}

/// Characters the rendered parser rejects or that have no glyph.
fn is_dropped(character: char) -> bool {
    character.is_control() && !matches!(character, '\n' | '\t')
}

#[cfg(test)]
mod tests;

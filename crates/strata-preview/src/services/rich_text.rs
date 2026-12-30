// SPDX-License-Identifier: MIT
//! The payload a sandboxed document reader returns, and its embedded images.

use serde::{Deserialize, Serialize};

use crate::sandbox::{Cancellation, DocumentFormat};

use super::document::{
    DOCUMENT_INPUT_LIMIT, Document, DocumentBlock, DocumentLayout, DocumentMedia, DocumentUnitKind,
    ParsedDocument, layout_document, parse_extracted_html,
};

/// Leaves room for closing tags within the payload limit.
pub const HTML_LIMIT: usize = DOCUMENT_INPUT_LIMIT - 4096;
pub const EMBEDDED_MEDIA_LIMIT: usize = 64;
pub const EMBEDDED_ALT_LIMIT: usize = 1024;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmbeddedMediaKind {
    Cover,
    Image,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct EmbeddedMedia {
    pub kind: EmbeddedMediaKind,
    pub index: usize,
    pub alt: String,
}

impl EmbeddedMedia {
    pub fn new(kind: EmbeddedMediaKind, index: usize, alt: &str) -> Self {
        Self {
            kind,
            index,
            alt: bounded_alt(alt).to_owned(),
        }
    }
}

/// A document the helper reduced to the rendered HTML subset, with the images it refers to.
#[derive(Debug, Serialize, Deserialize)]
pub struct RichTextData {
    pub html: String,
    pub truncated: bool,
    #[serde(default)]
    pub media: Vec<EmbeddedMedia>,
}

impl RichTextData {
    pub fn into_document(self, cancellation: &Cancellation) -> Result<ParsedDocument, String> {
        parse_extracted_html(&self.html, self.truncated, cancellation)
    }

    /// Lays the document out with its embedded images, and returns the warnings to show.
    pub fn into_layout(
        self,
        format: DocumentFormat,
        cancellation: &Cancellation,
    ) -> Result<(DocumentLayout, Vec<String>), String> {
        let media = self.media.clone();
        let parsed = parse_rich_text(self, cancellation)?;
        layout_rich_document(parsed.document, &media, format, cancellation)
            .map(|layout| (layout, parsed.warnings))
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self, String> {
        let data: Self = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        if data.html.len() > DOCUMENT_INPUT_LIMIT
            || data.media.len() > EMBEDDED_MEDIA_LIMIT
            || data
                .media
                .iter()
                .any(|media| media.alt.len() > EMBEDDED_ALT_LIMIT)
        {
            return Err("Document preview budget exceeded".into());
        }
        Ok(data)
    }
}

/// Appends a paragraph that [`parse_rich_text`] turns into `embedded`.
/// Returns whether the markup fitted.
pub fn push_media(
    html: &mut String,
    media: &mut Vec<EmbeddedMedia>,
    embedded: EmbeddedMedia,
) -> bool {
    if media.len() >= EMBEDDED_MEDIA_LIMIT {
        return true;
    }
    let markup = format!("<p>{}</p>", media_marker(media.len()));
    if html.len() + markup.len() > HTML_LIMIT {
        return false;
    }
    html.push_str(&markup);
    media.push(embedded);
    true
}

pub fn bounded_alt(alt: &str) -> &str {
    &alt[..alt.floor_char_boundary(EMBEDDED_ALT_LIMIT)]
}

pub fn escape(text: &str, out: &mut String) {
    for character in text.chars() {
        escape_char(character, out);
    }
}

pub fn escape_char(character: char, out: &mut String) {
    match character {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        _ => out.push(character),
    }
}

pub fn escape_attribute(value: &str, out: &mut String) {
    for character in value.chars() {
        if character == '"' {
            out.push_str("&quot;");
        } else {
            escape_char(character, out);
        }
    }
}

fn media_marker(position: usize) -> String {
    format!("\u{e000}strata-media-{position}\u{e001}")
}

fn media_position(markup: &str) -> Option<usize> {
    markup
        .strip_prefix('\u{e000}')
        .and_then(|text| text.strip_prefix("strata-media-"))
        .and_then(|text| text.strip_suffix('\u{e001}'))
        .and_then(|index| index.parse().ok())
}

pub(super) fn parse_rich_text(
    data: RichTextData,
    cancellation: &Cancellation,
) -> Result<ParsedDocument, String> {
    let media = data.media;
    let mut parsed = parse_extracted_html(&data.html, data.truncated, cancellation)?;
    for block in &mut parsed.document.blocks {
        let (markup, depth) = match block {
            DocumentBlock::Paragraph(markup) => (&*markup, None),
            DocumentBlock::ListItem { markup, depth, .. }
            | DocumentBlock::ListChild { markup, depth, .. } => (&*markup, Some(*depth)),
            _ => continue,
        };
        let Some(position) = media_position(markup) else {
            continue;
        };
        let Some(embedded) = media.get(position) else {
            continue;
        };
        *block = DocumentBlock::Image {
            destination: position.to_string(),
            alt: embedded.alt.clone(),
            list_depth: depth,
        };
    }
    Ok(parsed)
}

pub(super) fn layout_rich_document(
    document: Document,
    media: &[EmbeddedMedia],
    format: DocumentFormat,
    cancellation: &Cancellation,
) -> Result<DocumentLayout, String> {
    let mut layout = layout_document(document, cancellation)?;
    for unit in &mut layout.units {
        let DocumentUnitKind::Media {
            source: DocumentMedia::Image(destination),
            list_depth,
        } = &unit.kind
        else {
            continue;
        };
        let list_depth = *list_depth;
        let Some(embedded) = destination
            .parse::<usize>()
            .ok()
            .and_then(|position| media.get(position))
        else {
            continue;
        };
        unit.kind = DocumentUnitKind::Media {
            source: DocumentMedia::EmbeddedImage {
                format,
                cover: embedded.kind == EmbeddedMediaKind::Cover,
                index: embedded.index,
            },
            list_depth,
        };
    }
    Ok(layout)
}

// SPDX-License-Identifier: MIT

use std::{
    borrow::Cow, collections::HashMap, ffi::OsStr, fmt::Write as _, fs::File, io::Read, path::Path,
};

use quick_xml::{
    Reader,
    escape::resolve_predefined_entity,
    events::{BytesEnd, BytesRef, BytesStart, Event},
};
use zip::ZipArchive;

use crate::sandbox::Cancellation;

use super::{
    document::{
        DOCUMENT_INPUT_LIMIT, Document, DocumentBlock, DocumentKind, DocumentLayout, DocumentMedia,
        DocumentUnitKind, ParsedDocument, has_web_scheme, layout_document, parse_document,
    },
    docx::{EmbeddedMedia, EmbeddedMediaKind, RichTextData},
};

pub const EPUB_BYTE_LIMIT: u64 = 20 * 1024 * 1024;
const XML_LIMIT: u64 = 64 * 1024 * 1024;
const HTML_LIMIT: usize = DOCUMENT_INPUT_LIMIT - 4096;
const METADATA_LIMIT: usize = 4096;

/// Markup elements the rendered parser treats as accepting inline text.
const TEXT_BLOCKS: &[&str] = &[
    "a",
    "b",
    "blockquote",
    "code",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "i",
    "li",
    "p",
    "pre",
    "s",
    "td",
    "th",
    "u",
];

/// Inline markup that must not interrupt a paragraph.
const INLINE_TAGS: &[&str] = &["a", "b", "code", "i", "s", "u"];

pub fn is_document(content_type: &str, name: &OsStr) -> bool {
    content_type == "application/epub+zip"
        || Path::new(name)
            .extension()
            .and_then(OsStr::to_str)
            .is_some_and(|extension| extension.eq_ignore_ascii_case("epub"))
}

// Called only by the resource-limited sandbox helper: reading an EPUB
// decompresses each spine part into memory before any output budget applies.
pub fn read_document(path: &Path) -> Result<RichTextData, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > EPUB_BYTE_LIMIT {
        return Err("Document is too large to preview safely".into());
    }
    let mut archive = ZipArchive::new(file).map_err(|e| e.to_string())?;
    let container = read_part(&mut archive, "META-INF/container.xml")?;
    let package_path = rootfile(&container)?;
    let package = Package::parse(&read_part(&mut archive, &package_path)?)?;
    let base = package_path.rsplit_once('/').map_or("", |(base, _)| base);
    let image_index: HashMap<String, usize> = package
        .images
        .iter()
        .enumerate()
        .filter_map(|(index, href)| normalize_path(base, href).map(|path| (path, index)))
        .collect();
    let mut body = Body::default();
    if crate::sandbox_helper::archive_cover::epub_cover(&mut archive).is_ok() {
        body.push_media(
            EmbeddedMediaKind::Cover,
            0,
            package.title.clone().unwrap_or_default(),
        );
    }
    if let Some(title) = &package.title {
        let title: String = title.chars().take(METADATA_LIMIT).collect();
        body.html.push_str("<h1>");
        escape(&title, &mut body.html);
        body.html.push_str("</h1>");
    }
    if !package.creators.is_empty() {
        let creators: String = package
            .creators
            .join(", ")
            .chars()
            .take(METADATA_LIMIT)
            .collect();
        body.html.push_str("<p>");
        escape(&creators, &mut body.html);
        body.html.push_str("</p>");
    }
    for href in package.spine.iter().filter_map(|id| package.items.get(id)) {
        let Some(part) = normalize_path(base, href) else {
            continue;
        };
        let Ok(chapter) = read_part(&mut archive, &part) else {
            continue;
        };
        let chapter_base = part.rsplit_once('/').map_or("", |(base, _)| base);
        body.chapter(&chapter, chapter_base, &image_index);
        if body.truncated {
            break;
        }
    }
    Ok(body.finish())
}

fn read_part(archive: &mut ZipArchive<File>, name: &str) -> Result<Vec<u8>, String> {
    read_part_limited(archive, name, XML_LIMIT)
}

fn read_part_limited(
    archive: &mut ZipArchive<File>,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, String> {
    let part = archive.by_name(name).map_err(|e| e.to_string())?;
    if part.size() > limit {
        return Err("Document is too large to preview safely".into());
    }
    let mut bytes = Vec::new();
    part.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err("Document is too large to preview safely".into());
    }
    Ok(bytes)
}

#[derive(Default)]
struct Package {
    title: Option<String>,
    creators: Vec<String>,
    items: HashMap<String, String>,
    images: Vec<String>,
    spine: Vec<String>,
}

impl Package {
    fn parse(xml: &[u8]) -> Result<Self, String> {
        let mut package = Self::default();
        let mut reader = Reader::from_reader(xml);
        reader.config_mut().expand_empty_elements = true;
        let mut field = Field::None;
        loop {
            match reader.read_event().map_err(|e| e.to_string())? {
                Event::Start(element) => match element.local_name().as_ref() {
                    b"item" => package.item(&element),
                    b"itemref" => package.itemref(&element),
                    b"title" => field = Field::Title(String::new()),
                    b"creator" => field = Field::Creator(String::new()),
                    _ => {}
                },
                Event::End(element) => package.end_field(&element, &mut field),
                Event::Text(text) => field.push(&text.xml10_content().map_err(|e| e.to_string())?),
                Event::CData(text) => field.push(&text.decode().map_err(|e| e.to_string())?),
                Event::GeneralRef(reference) => {
                    if let Some(text) = reference_text(&reference) {
                        field.push(&text);
                    }
                }
                Event::Eof => break,
                _ => {}
            }
        }
        if package.spine.is_empty() {
            return Err("EPUB has no reading order".into());
        }
        Ok(package)
    }

    fn item(&mut self, element: &BytesStart<'_>) {
        let (Some(id), Some(href)) = (attribute(element, b"id"), attribute(element, b"href"))
        else {
            return;
        };
        let xhtml = attribute(element, b"media-type")
            .is_some_and(|media| matches!(media.as_str(), "application/xhtml+xml" | "text/html"))
            || href.rsplit('.').next().is_some_and(|extension| {
                matches!(
                    extension.to_ascii_lowercase().as_str(),
                    "xhtml" | "html" | "htm"
                )
            });
        if xhtml {
            self.items.insert(id, href.clone());
        } else if supported_image(&href, attribute(element, b"media-type").as_deref()) {
            self.images.push(href);
        }
    }

    fn itemref(&mut self, element: &BytesStart<'_>) {
        if attribute(element, b"linear").as_deref() != Some("no")
            && let Some(idref) = attribute(element, b"idref")
        {
            self.spine.push(idref);
        }
    }

    fn end_field(&mut self, element: &BytesEnd<'_>, field: &mut Field) {
        let (closed, value) = match std::mem::replace(field, Field::None) {
            Field::Title(value) => (b"title".as_slice(), value),
            Field::Creator(value) => (b"creator".as_slice(), value),
            Field::None => return,
        };
        if element.local_name().as_ref() != closed {
            *field = if closed == b"title" {
                Field::Title(value)
            } else {
                Field::Creator(value)
            };
            return;
        }
        let value = value.trim();
        if value.is_empty() {
            return;
        }
        if closed == b"title" {
            if self.title.is_none() {
                self.title = Some(value.to_owned());
            }
        } else {
            self.creators.push(value.to_owned());
        }
    }
}

#[derive(Default)]
enum Field {
    #[default]
    None,
    Title(String),
    Creator(String),
}

impl Field {
    fn push(&mut self, text: &str) {
        match self {
            Self::Title(value) | Self::Creator(value) => {
                if value.len() < METADATA_LIMIT {
                    value.push_str(text);
                }
            }
            Self::None => {}
        }
    }
}

fn rootfile(xml: &[u8]) -> Result<String, String> {
    let mut reader = Reader::from_reader(xml);
    loop {
        match reader.read_event().map_err(|e| e.to_string())? {
            Event::Start(element) | Event::Empty(element)
                if element.local_name().as_ref() == b"rootfile" =>
            {
                let path = attribute(&element, b"full-path").ok_or("EPUB has no rootfile")?;
                return normalize_path("", &path).ok_or("Invalid EPUB package path".into());
            }
            Event::Eof => return Err("EPUB has no rootfile".into()),
            _ => {}
        }
    }
}

fn attribute(element: &BytesStart<'_>, key: &[u8]) -> Option<String> {
    element
        .attributes()
        .flatten()
        .find(|attribute| attribute.key.local_name().as_ref() == key)
        .and_then(|attribute| {
            attribute
                .decoded_and_normalized_value(quick_xml::XmlVersion::Implicit1_0, element.decoder())
                .ok()
                .map(|value| value.into_owned())
        })
}

/// Resolves a manifest href against the package directory without leaving the archive.
fn normalize_path(base: &str, href: &str) -> Option<String> {
    let href = glib::uri_unescape_string(href.split(['?', '#']).next()?, None::<&str>)?;
    let href = href.as_str();
    if href.starts_with('/') || href.contains('\\') {
        return None;
    }
    let mut parts: Vec<&str> = base.split('/').filter(|part| !part.is_empty()).collect();
    for part in href.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn supported_image(href: &str, media: Option<&str>) -> bool {
    let extension = href
        .split(['?', '#'])
        .next()
        .and_then(|path| path.rsplit('.').next())
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        extension.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg"
    ) || matches!(
        media,
        Some(
            "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/bmp" | "image/svg+xml"
        )
    )
}

fn media_marker(position: usize) -> String {
    format!("\u{e000}strata-epub-media-{position}\u{e001}")
}

fn media_position(markup: &str) -> Option<usize> {
    markup
        .strip_prefix('\u{e000}')
        .and_then(|text| text.strip_prefix("strata-epub-media-"))
        .and_then(|text| text.strip_suffix('\u{e001}'))
        .and_then(|index| index.parse().ok())
}

pub fn parse_rich_text(
    data: RichTextData,
    cancellation: &Cancellation,
) -> Result<ParsedDocument, String> {
    let media = data.media;
    let mut parsed = parse_document(DocumentKind::Html, &data.html, cancellation)?;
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
    if data.truncated {
        parsed.warnings.push(
            "Document preview reached its size budget; open the file to see all content."
                .to_owned(),
        );
    }
    Ok(parsed)
}

pub fn layout_rich_document(
    document: Document,
    media: &[EmbeddedMedia],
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
                cover: embedded.kind == EmbeddedMediaKind::Cover,
                index: embedded.index,
            },
            list_depth,
        };
    }
    Ok(layout)
}

/// Extracts one manifest image inside the helper for the document-media renderer.
pub fn read_image(path: &Path, index: usize) -> Result<(Vec<u8>, String), String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > EPUB_BYTE_LIMIT {
        return Err("Document is too large to preview safely".into());
    }
    let mut archive = ZipArchive::new(file).map_err(|e| e.to_string())?;
    if archive.len() > 4096 {
        return Err("Document is too large to preview safely".into());
    }
    let container = read_part(&mut archive, "META-INF/container.xml")?;
    let package_path = rootfile(&container)?;
    let package = Package::parse(&read_part(&mut archive, &package_path)?)?;
    let base = package_path.rsplit_once('/').map_or("", |(base, _)| base);
    let href = package
        .images
        .get(index)
        .ok_or_else(|| "EPUB image is missing".to_owned())?;
    let part = normalize_path(base, href).ok_or("Invalid EPUB image path")?;
    let bytes = read_part_limited(
        &mut archive,
        &part,
        super::document_media::IMAGE_INPUT_LIMIT,
    )?;
    let extension = part
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !supported_image(&part, None) {
        return Err("Unsupported image format".into());
    }
    Ok((bytes, format!(".{extension}")))
}

#[derive(Default)]
struct Body {
    html: String,
    media: Vec<EmbeddedMedia>,
    open: Vec<&'static str>,
    skipped: usize,
    truncated: bool,
}

impl Body {
    fn chapter(&mut self, xhtml: &[u8], base: &str, images: &HashMap<String, usize>) {
        let before = self.html.len();
        if before > 0 {
            self.html.push_str("<hr>");
        }
        let mut reader = Reader::from_reader(xhtml);
        reader.config_mut().expand_empty_elements = true;
        loop {
            match reader.read_event() {
                Ok(Event::Start(element)) => self.start(&element, base, images),
                Ok(Event::End(element)) => self.end(element.local_name().as_ref()),
                Ok(Event::Text(text)) => self.text_result(text.xml10_content()),
                Ok(Event::CData(text)) => self.text_result(text.decode()),
                Ok(Event::GeneralRef(reference)) => {
                    if let Some(text) = reference_text(&reference) {
                        self.text(&text);
                    }
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
            if self.truncated || self.html.len() > HTML_LIMIT {
                self.truncated = true;
                break;
            }
        }
        // Parsing state is per chapter: an unclosed skipped element must not
        // swallow the next spine item's text.
        self.skipped = 0;
        self.close_all();
        if self.html.len() == before + "<hr>".len() {
            self.html.truncate(before);
        }
    }

    fn start(&mut self, element: &BytesStart<'_>, base: &str, images: &HashMap<String, usize>) {
        if self.skipped > 0 {
            self.skipped += 1;
            return;
        }
        let name = element.local_name();
        let name = name.as_ref();
        if name == b"img" {
            self.image(element, base, images);
            return;
        }
        if is_skipped(name) {
            self.skipped = 1;
            return;
        }
        match name {
            b"br" => self.html.push_str("<br>"),
            b"hr" => {
                self.boundary();
                self.html.push_str("<hr>");
            }
            b"a" => {
                if let Some(href) = attribute(element, b"href").filter(|href| has_web_scheme(href))
                {
                    self.html.push_str("<a href=\"");
                    escape_attribute(&href, &mut self.html);
                    self.html.push_str("\">");
                    self.open.push("a");
                }
            }
            _ if is_boundary(name) => self.boundary(),
            _ => {
                if let Some(tag) = mirrored(name) {
                    if !INLINE_TAGS.contains(&tag) {
                        self.boundary();
                    }
                    let _ = write!(self.html, "<{tag}>");
                    self.open.push(tag);
                }
            }
        }
    }

    fn end(&mut self, name: &[u8]) {
        if self.skipped > 0 {
            self.skipped -= 1;
            return;
        }
        if is_boundary(name) {
            self.boundary();
            return;
        }
        let Some(tag) = mirrored(name) else {
            return;
        };
        let Some(position) = self.open.iter().rposition(|open| *open == tag) else {
            return;
        };
        while self.open.len() > position {
            let Some(tag) = self.open.pop() else {
                break;
            };
            let _ = write!(self.html, "</{tag}>");
        }
    }

    fn image(&mut self, element: &BytesStart<'_>, base: &str, images: &HashMap<String, usize>) {
        if self.truncated {
            return;
        }
        let Some(src) = attribute(element, b"src") else {
            return;
        };
        if src.contains(':') || src.starts_with('/') {
            return;
        }
        let Some(path) = normalize_path(base, &src) else {
            return;
        };
        let Some(index) = images.get(&path).copied() else {
            return;
        };
        let alt = attribute(element, b"alt")
            .unwrap_or_default()
            .chars()
            .take(512)
            .collect();
        self.push_media(EmbeddedMediaKind::Image, index, alt);
    }

    fn push_media(&mut self, kind: EmbeddedMediaKind, index: usize, alt: String) {
        let position = self.media.len();
        let marker = media_marker(position);
        let cost = marker.len() + "<p></p>".len();
        if self.html.len() + cost > HTML_LIMIT {
            self.truncated = true;
            return;
        }
        self.boundary();
        self.html.push_str("<p>");
        self.html.push_str(&marker);
        self.html.push_str("</p>");
        self.media.push(EmbeddedMedia { kind, index, alt });
    }

    /// Ends a paragraph the way HTML closes `p` before a block-level element.
    fn boundary(&mut self) {
        if self.open.last() == Some(&"p") {
            self.open.pop();
            self.html.push_str("</p>");
        }
    }

    fn text_result<E>(&mut self, text: Result<Cow<'_, str>, E>) {
        if let Ok(text) = text {
            self.text(&text);
        }
    }

    fn text(&mut self, text: &str) {
        if self.skipped > 0 || self.truncated {
            return;
        }
        if text.bytes().all(|byte| byte.is_ascii_whitespace()) {
            if self.open.contains(&"pre") {
                escape(text, &mut self.html);
            } else if !self.open.is_empty() {
                self.html.push(' ');
            }
            return;
        }
        if !self
            .open
            .last()
            .is_some_and(|tag| TEXT_BLOCKS.contains(tag))
        {
            self.boundary();
            self.html.push_str("<p>");
            self.open.push("p");
        }
        // Unlike ODT's pending-buffer parser, text appends directly: cap each
        // event at the remaining budget so output always fits the JSON limit.
        let mut remaining = HTML_LIMIT.saturating_sub(self.html.len());
        for character in text.chars() {
            let cost = match character {
                '&' | '<' | '>' => 5,
                _ => character.len_utf8(),
            };
            if cost > remaining {
                self.truncated = true;
                return;
            }
            remaining -= cost;
            match character {
                '&' => self.html.push_str("&amp;"),
                '<' => self.html.push_str("&lt;"),
                '>' => self.html.push_str("&gt;"),
                _ => self.html.push(character),
            }
        }
    }

    fn close_all(&mut self) {
        while let Some(tag) = self.open.pop() {
            let _ = write!(self.html, "</{tag}>");
        }
    }

    fn finish(mut self) -> RichTextData {
        self.close_all();
        RichTextData {
            html: self.html,
            truncated: self.truncated,
            media: self.media,
        }
    }
}

/// The preview's document markup mirrored from chapter XHTML (`a` only escapes
/// through `start` so a safe `href` is attached).
fn mirrored(name: &[u8]) -> Option<&'static str> {
    Some(match name {
        b"p" | b"dt" | b"dd" => "p",
        b"h1" => "h1",
        b"h2" => "h2",
        b"h3" => "h3",
        b"h4" => "h4",
        b"h5" => "h5",
        b"h6" => "h6",
        b"blockquote" => "blockquote",
        b"pre" => "pre",
        b"ul" => "ul",
        b"ol" => "ol",
        b"li" => "li",
        b"table" => "table",
        b"tr" => "tr",
        b"th" => "th",
        b"td" => "td",
        b"em" | b"i" => "i",
        b"strong" | b"b" => "b",
        b"s" | b"del" | b"strike" => "s",
        b"u" | b"ins" => "u",
        b"code" | b"kbd" | b"samp" | b"tt" => "code",
        b"a" => "a",
        _ => return None,
    })
}

fn is_skipped(name: &[u8]) -> bool {
    matches!(
        name,
        b"head"
            | b"title"
            | b"script"
            | b"style"
            | b"form"
            | b"input"
            | b"button"
            | b"select"
            | b"option"
            | b"textarea"
            | b"iframe"
            | b"frame"
            | b"frameset"
            | b"object"
            | b"embed"
            | b"img"
            | b"picture"
            | b"audio"
            | b"video"
            | b"source"
            | b"track"
            | b"canvas"
            | b"svg"
            | b"math"
            | b"link"
            | b"meta"
            | b"base"
    )
}

fn is_boundary(name: &[u8]) -> bool {
    matches!(
        name,
        b"div"
            | b"section"
            | b"article"
            | b"main"
            | b"header"
            | b"footer"
            | b"nav"
            | b"aside"
            | b"figure"
            | b"figcaption"
            | b"dl"
            | b"fieldset"
            | b"caption"
            | b"hgroup"
            | b"address"
    )
}

fn reference_text(reference: &BytesRef<'_>) -> Option<String> {
    if let Ok(Some(character)) = reference.resolve_char_ref() {
        Some(character.to_string())
    } else {
        reference
            .decode()
            .ok()
            .and_then(|name| named_entity(&name).map(str::to_owned))
    }
}

fn named_entity(name: &str) -> Option<&'static str> {
    resolve_predefined_entity(name).or(match name {
        "nbsp" => Some("\u{a0}"),
        "ndash" => Some("–"),
        "mdash" => Some("—"),
        "lsquo" => Some("‘"),
        "rsquo" => Some("’"),
        "ldquo" => Some("“"),
        "rdquo" => Some("”"),
        "hellip" => Some("…"),
        _ => None,
    })
}

fn escape(text: &str, out: &mut String) {
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(character),
        }
    }
}

fn escape_attribute(value: &str, out: &mut String) {
    for character in value.chars() {
        match character {
            '"' => out.push_str("&quot;"),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(character),
        }
    }
}

#[cfg(test)]
mod tests;

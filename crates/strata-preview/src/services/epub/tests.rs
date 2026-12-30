// SPDX-License-Identifier: MIT

use std::{
    io::Write,
    path::{Path, PathBuf},
};

use zip::{ZipWriter, write::SimpleFileOptions};

use super::*;
use crate::{
    sandbox::{Cancellation, DocumentFormat},
    services::{
        DocumentBlock, DocumentMedia, DocumentUnitKind,
        document::DOCUMENT_INPUT_LIMIT,
        rich_text::{EMBEDDED_ALT_LIMIT, parse_rich_text},
    },
};

const CONTAINER: &str = r#"<?xml version="1.0"?><container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles><rootfile full-path="OEBPS/package.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;

const CHAPTER_ONE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Hidden chapter title</title><style>p { color: red }</style></head>
<body><h1>Chapter One</h1><p>Hello <em>world</em> &amp; friends.</p><script>alert(1)</script></body></html>"#;

const CHAPTER_TWO: &str = r#"<html><body><h2>Chapter Two</h2><p>Second <strong>chapter</strong>.</p><img src="x.png"/></body></html>"#;

fn pkg(dir: &Path, parts: &[(&str, &[u8])]) -> PathBuf {
    let path = dir.join("book.epub");
    let mut archive = ZipWriter::new(File::create(&path).expect("zip"));
    for (name, bytes) in parts {
        archive
            .start_file(*name, SimpleFileOptions::default())
            .expect("member");
        archive.write_all(bytes).expect("write");
    }
    archive.finish().expect("finish");
    path
}

fn book(dir: &Path, package: &str, chapters: &[(&str, &str)]) -> PathBuf {
    let mut parts: Vec<(&str, &[u8])> = vec![
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/package.opf", package.as_bytes()),
    ];
    parts.extend(
        chapters
            .iter()
            .map(|(name, source)| (*name, source.as_bytes())),
    );
    pkg(dir, &parts)
}

#[test]
fn epub_routing_spine_order_metadata_and_safe_markup() {
    assert_eq!(
        DocumentFormat::for_file("application/octet-stream", OsStr::new("novel.EPUB")),
        Some(DocumentFormat::Epub)
    );
    assert_eq!(
        DocumentFormat::for_file("application/epub+zip", OsStr::new("novel.bin")),
        Some(DocumentFormat::Epub)
    );
    assert_eq!(
        DocumentFormat::for_file("application/zip", OsStr::new("novel.zip")),
        None
    );
    assert_eq!(
        DocumentFormat::from_argument(DocumentFormat::Epub.argument()),
        Some(DocumentFormat::Epub)
    );

    let package = r#"<?xml version="1.0"?>
<!DOCTYPE package>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>A &amp; B</dc:title><dc:creator>Jane Doe</dc:creator></metadata>
<manifest>
<item id="two" href="text/two.xhtml" media-type="application/xhtml+xml"/>
<item id="one" href="text/one.xhtml" media-type="application/xhtml+xml"/>
<item id="cover" href="cover.png" media-type="image/png"/>
</manifest>
<spine><itemref idref="one"/><itemref idref="two"/></spine>
</package>"#;
    let dir = tempfile::tempdir().expect("dir");
    let path = book(
        dir.path(),
        package,
        &[
            ("OEBPS/text/one.xhtml", CHAPTER_ONE),
            ("OEBPS/text/two.xhtml", CHAPTER_TWO),
        ],
    );
    let data = read_document(&path).expect("epub");
    assert!(!data.truncated);
    assert!(data.html.starts_with("<h1>A &amp; B</h1><p>Jane Doe</p>"));
    assert!(data.html.contains("<h1>Chapter One</h1>"));
    assert!(
        data.html
            .contains("<p>Hello <i>world</i> &amp; friends.</p>")
    );
    assert!(data.html.contains("<h2>Chapter Two</h2>"));
    assert!(data.html.find("Chapter One") < data.html.find("Chapter Two"));
    for omitted in ["Hidden chapter title", "alert(1)", "color: red"] {
        assert!(!data.html.contains(omitted), "kept {omitted}");
    }

    let parsed = data.into_document(&Cancellation::default()).expect("doc");
    assert!(matches!(
        parsed.document.blocks.first(),
        Some(DocumentBlock::Heading { level: 1, markup }) if markup == "A &amp; B"
    ));
    assert!(parsed.document.blocks.iter().any(|block| matches!(
        block,
        DocumentBlock::Paragraph(markup) if markup.contains("Second <b>chapter</b>.")
    )));
    assert!(parsed.warnings.is_empty());
}

#[test]
fn epub_budget_missing_chapters_and_invalid_packages() {
    const COUNT: usize = 24;
    let filler = "x".repeat(64 * 1024);
    let manifest: String = (0..COUNT)
        .map(|index| {
            format!(
                r#"<item id="c{index}" href="c{index}.xhtml" media-type="application/xhtml+xml"/>"#
            )
        })
        .collect();
    let spine: String = (0..COUNT)
        .map(|index| format!(r#"<itemref idref="c{index}"/>"#))
        .collect();
    let package = format!(
        r#"<package><metadata/><manifest>{manifest}</manifest><spine>{spine}</spine></package>"#
    );
    let chapters: Vec<(String, String)> = (0..COUNT)
        .map(|index| {
            (
                format!("OEBPS/c{index}.xhtml"),
                format!("<html><body><p>{filler}</p></body></html>"),
            )
        })
        .collect();
    let chapters: Vec<(&str, &str)> = chapters
        .iter()
        .map(|(name, source)| (name.as_str(), source.as_str()))
        .collect();
    let dir = tempfile::tempdir().expect("dir");
    let data = read_document(&book(dir.path(), &package, &chapters)).expect("budget");
    assert!(data.truncated && data.html.len() <= DOCUMENT_INPUT_LIMIT);

    let missing = r#"<package><manifest><item id="gone" href="gone.xhtml" media-type="application/xhtml+xml"/><item id="kept" href="kept.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="gone"/><itemref idref="kept"/></spine></package>"#;
    let data = read_document(&book(
        dir.path(),
        missing,
        &[("OEBPS/kept.xhtml", "<html><body><p>Kept</p></body></html>")],
    ))
    .expect("missing");
    assert!(!data.truncated && data.html.contains("<p>Kept</p>"));

    let bad = dir.path().join("bad.epub");
    std::fs::write(&bad, b"not a zip").expect("write");
    assert!(read_document(&bad).is_err());
    let no_spine = r#"<package><manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/></manifest></package>"#;
    let escape = r#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="../package.opf"/></rootfiles></container>"#;
    for parts in [
        vec![("META-INF/container.xml", CONTAINER.as_bytes())],
        vec![("META-INF/container.xml", escape.as_bytes())],
        vec![
            ("META-INF/container.xml", CONTAINER.as_bytes()),
            ("OEBPS/package.opf", no_spine.as_bytes()),
        ],
    ] {
        assert!(read_document(&pkg(dir.path(), &parts)).is_err());
    }
}

#[test]
fn epub_dense_markup_past_the_event_budget_previews_its_opening() {
    // Well under the byte budget, but every move line costs several parser
    // events, so the whole book overruns the event budget.
    let moves: String = (0..8_000)
        .map(|index| format!("<p><b>{index}.</b> e4 e5</p>"))
        .collect();
    let chapter = format!("<html><body>{moves}</body></html>");
    let package = r#"<package><metadata><dc:title>Games</dc:title></metadata><manifest><item id="c" href="c.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c"/></spine></package>"#;
    let dir = tempfile::tempdir().expect("dir");
    let path = book(dir.path(), package, &[("OEBPS/c.xhtml", &chapter)]);
    let data = read_document(&path).expect("extracted");
    assert!(!data.truncated, "byte budget is not the limit here");

    let parsed = parse_rich_text(data, &Cancellation::default()).expect("opening previews");
    let text: Vec<&str> = parsed
        .document
        .blocks
        .iter()
        .filter_map(|block| match block {
            DocumentBlock::Paragraph(markup) => Some(markup.as_str()),
            _ => None,
        })
        .collect();
    assert!(text.first().is_some_and(|first| first.contains("0.")));
    assert!(!text.iter().any(|line| line.contains("7999.")));
    assert_eq!(
        parsed
            .warnings
            .iter()
            .filter(|warning| warning.contains("size budget"))
            .count(),
        1
    );

    // DOCX and ODT share this path; a document cut at both budgets says so once.
    let mut both = read_document(&path).expect("extracted");
    both.truncated = true;
    let office = both
        .into_document(&Cancellation::default())
        .expect("office documents keep their opening too");
    assert_eq!(
        office
            .warnings
            .iter()
            .filter(|warning| warning.contains("size budget"))
            .count(),
        1
    );
}

#[test]
fn epub_cover_and_chapter_images_become_embedded_media() {
    let images: String = (0..EMBEDDED_MEDIA_LIMIT + 4)
        .map(|index| {
            format!(r#"<item id="i{index}" href="img/{index}.png" media-type="image/png"/>"#)
        })
        .collect();
    let package = format!(
        r#"<package><metadata><dc:title>Atlas</dc:title></metadata><manifest>
<item id="cover" href="img/cover.png" media-type="image/png" properties="cover-image"/>
<item id="page" href="cover.xhtml" media-type="application/xhtml+xml"/>
<item id="text" href="text.xhtml" media-type="application/xhtml+xml"/>
{images}</manifest><spine><itemref idref="page"/><itemref idref="text"/></spine></package>"#
    );
    let long_alt = "地".repeat(EMBEDDED_ALT_LIMIT);
    let inline: String = (0..EMBEDDED_MEDIA_LIMIT + 4)
        .map(|index| format!(r#"<p><img src="img/{index}.png" alt="{long_alt}"/></p>"#))
        .collect();
    let text = format!(
        r#"<html><body><table><tr><td>Cell<img src="img/0.png"/></td></tr></table><blockquote><img src="img/1.png"/></blockquote><p>Before</p><p><img src="img/2.png" alt="Map"/></p>{inline}</body></html>"#
    );
    let cover_page = r#"<html><body><img src="img/cover.png"/></body></html>"#;
    let dir = tempfile::tempdir().expect("dir");
    let path = book(
        dir.path(),
        &package,
        &[
            ("OEBPS/img/cover.png", "png"),
            ("OEBPS/img/2.png", "map"),
            ("OEBPS/cover.xhtml", cover_page),
            ("OEBPS/text.xhtml", &text),
        ],
    );

    let data = RichTextData::from_json(
        &serde_json::to_vec(&read_document(&path).expect("epub")).expect("json"),
    )
    .expect("media within the payload budget");
    assert_eq!(data.media.len(), EMBEDDED_MEDIA_LIMIT);
    assert_eq!(
        data.media[..2],
        [
            EmbeddedMedia {
                kind: EmbeddedMediaKind::Cover,
                index: 0,
                alt: "Atlas".into(),
            },
            EmbeddedMedia {
                kind: EmbeddedMediaKind::Image,
                index: 3,
                alt: "Map".into(),
            },
        ]
    );

    let (layout, _) = data
        .into_layout(DocumentFormat::Epub, &Cancellation::default())
        .expect("layout");
    let sources: Vec<_> = layout
        .units
        .iter()
        .filter_map(|unit| match &unit.kind {
            DocumentUnitKind::Media { source, .. } => Some(source.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(sources.len(), EMBEDDED_MEDIA_LIMIT);
    assert_eq!(
        sources[..2],
        [
            DocumentMedia::EmbeddedImage {
                format: DocumentFormat::Epub,
                cover: true,
                index: 0,
            },
            DocumentMedia::EmbeddedImage {
                format: DocumentFormat::Epub,
                cover: false,
                index: 3,
            },
        ]
    );
    assert!(
        layout
            .units
            .iter()
            .all(|unit| !unit.text.contains("strata-media"))
    );
    assert_eq!(
        read_image(&path, 3).expect("chapter image"),
        (b"map".to_vec(), ".png".to_owned())
    );
}

#[test]
fn epub_nested_tags_keep_context_until_the_outermost_closes() {
    let package = r#"<package><manifest><item id="c" href="c.xhtml" media-type="application/xhtml+xml"/><item id="i" href="i.png" media-type="image/png"/></manifest><spine><itemref idref="c"/></spine></package>"#;
    let chapter = "<html><body><pre><b>a</b>  <b>b</b></pre><p><b>a</b>  <b>b</b></p>\
        <blockquote><blockquote>x</blockquote><img src=\"i.png\" alt=\"quoted\"/></blockquote>\
        <img src=\"i.png\" alt=\"shown\"/></body></html>";
    let dir = tempfile::tempdir().expect("dir");
    let data = read_document(&book(dir.path(), package, &[("OEBPS/c.xhtml", chapter)]))
        .expect("nested epub");
    assert!(
        data.html
            .contains("<pre><b>a</b>  <b>b</b></pre><p><b>a</b> <b>b</b></p>"),
        "{}",
        data.html
    );
    let alts: Vec<_> = data.media.iter().map(|media| media.alt.as_str()).collect();
    assert_eq!(alts, ["shown"]);
}

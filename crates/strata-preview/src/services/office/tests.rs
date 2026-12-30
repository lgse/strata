// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use office_oxide::ir::{ListItem, Paragraph, TableCell};

use super::*;
use crate::{
    sandbox::Cancellation,
    services::{DocumentMedia, DocumentUnitKind},
};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/documents")
        .join(name)
}

fn paragraph(text: &str) -> Element {
    Element::Paragraph(Paragraph {
        content: vec![InlineContent::Text(TextSpan::plain(text))],
        ..Paragraph::default()
    })
}

fn section(elements: Vec<Element>) -> Section {
    Section {
        elements,
        ..Section::default()
    }
}

fn html(elements: Vec<Element>) -> String {
    convert(&[section(elements)], DocumentFormat::Pptx)
        .finish()
        .html
}

#[test]
fn office_files_are_recognized_by_name_or_content_type() {
    for (content_type, name, expected) in [
        (
            "application/octet-stream",
            "Letter.DOC",
            Some(DocumentFormat::Doc),
        ),
        (
            "application/octet-stream",
            "show.pps",
            Some(DocumentFormat::Ppt),
        ),
        (
            "application/octet-stream",
            "deck.pptm",
            Some(DocumentFormat::Pptx),
        ),
        ("application/msword", "letter", Some(DocumentFormat::Doc)),
        (
            "application/vnd.ms-powerpoint",
            "deck",
            Some(DocumentFormat::Ppt),
        ),
        (
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            "deck",
            Some(DocumentFormat::Pptx),
        ),
        (
            "application/msword-template",
            "letter.dot",
            Some(DocumentFormat::Doc),
        ),
        ("text/vnd.graphviz", "graph.dot", None),
        ("text/x-gettext-translation-template", "strata.pot", None),
    ] {
        assert_eq!(
            DocumentFormat::for_file(content_type, OsStr::new(name)),
            expected,
            "{content_type} {name}"
        );
    }
}

#[test]
fn word_and_powerpoint_files_keep_their_structure() {
    let cases: [(&str, DocumentFormat, &[&str], &[&str]); 3] = [
        (
            "report.doc",
            DocumentFormat::Doc,
            &[
                "<h1>Quarterly Report</h1><h2>Regional summary</h2>",
                "<b>bold</b> <i>italic</i> <u>underlined</u> <s>struck</s> and A &amp; B &lt; C.",
                "<ul><li>First bullet</li><ul><li>Nested bullet</li></ul>",
                "<tr><th>Region</th><th>Total</th></tr><tr><td>North</td><td>42</td></tr>",
                "Line one<br>line two",
            ],
            &["<ol>"],
        ),
        (
            "slides.ppt",
            DocumentFormat::Ppt,
            &[
                "<h2>Quarterly Review</h2><p>Results &amp; outlook</p><hr><h2>Highlights</h2>",
                "<p>Mostly in the north</p>",
                "<p>Best quarter yet</p>",
            ],
            &[],
        ),
        (
            "slides.pptx",
            DocumentFormat::Pptx,
            &[
                "<h2>Quarterly Review</h2><p>Results &amp; outlook</p><hr><h2>Highlights</h2>",
                "<ul><li>Revenue <b>grew</b> by 12%</li><ul><li>Mostly in the north</li></ul>",
                "<a href=\"https://example.com/report\">the full report</a>",
                "<tr><td></td><td>Q2</td><td>47</td></tr><tr><td>All regions</td><td></td><td>89</td></tr>",
            ],
            &["Private speaker note", "Internal footer"],
        ),
    ];
    for (name, format, kept, omitted) in cases {
        let data = read_document(&fixture(name), format).expect(name);
        assert!(!data.truncated, "{name}");
        for needle in kept {
            assert!(data.html.contains(needle), "{name}: missing {needle}");
        }
        for needle in omitted {
            assert!(!data.html.contains(needle), "{name}: kept {needle}");
        }
    }
}

#[test]
fn slide_pictures_are_read_back_by_the_index_the_layout_carries() {
    for (name, format) in [
        ("slides.ppt", DocumentFormat::Ppt),
        ("slides.pptx", DocumentFormat::Pptx),
    ] {
        let path = fixture(name);
        let (layout, warnings) = read_document(&path, format)
            .expect(name)
            .into_layout(format, &Cancellation::default())
            .expect(name);
        assert!(warnings.is_empty(), "{name}: {warnings:?}");
        let sources: Vec<_> = layout
            .units
            .iter()
            .filter_map(|unit| match &unit.kind {
                DocumentUnitKind::Media { source, .. } => Some(source.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            sources,
            [DocumentMedia::EmbeddedImage {
                format,
                cover: false,
                index: 0,
            }],
            "{name}"
        );
        let (bytes, suffix) = read_image(&path, format, 0).expect(name);
        assert!(bytes.starts_with(b"\x89PNG"), "{name}");
        assert_eq!(suffix, ".png", "{name}");
        assert!(read_image(&path, format, 1).is_err(), "{name}");
    }
}

#[test]
fn merged_cells_leave_empty_cells_so_columns_stay_aligned() {
    let cell = |text: &str, col_span, row_span| TableCell {
        content: vec![paragraph(text)],
        col_span,
        row_span,
        ..TableCell::default()
    };
    let row = |cells| TableRow {
        cells,
        ..TableRow::default()
    };
    let table = |rows| {
        Element::Table(Table {
            rows,
            ..Table::default()
        })
    };

    assert_eq!(
        html(vec![table(vec![
            row(vec![cell("a", 2, 2), cell("b", 1, 1)]),
            row(vec![cell("c", 1, 1)]),
            row(vec![cell("d", 1, 1), cell("e", 1, 1), cell("f", 1, 1)]),
        ])]),
        "<table><tr><th>a</th><th></th><th>b</th></tr><tr><td></td><td></td><td>c</td></tr><tr><td>d</td><td>e</td><td>f</td></tr></table>"
    );

    let wide = [section(vec![table(vec![row(vec![cell(
        "wide",
        u32::MAX,
        1,
    )])])])];
    assert!(convert(&wide, DocumentFormat::Pptx).finish().truncated);
}

#[test]
fn unsafe_links_control_characters_and_deep_lists_stay_readable() {
    let linked = |uri: &str| {
        Element::Paragraph(Paragraph {
            content: vec![InlineContent::Text(TextSpan {
                hyperlink: Some(uri.into()),
                ..TextSpan::plain("a\u{1}<b>\u{b}c")
            })],
            ..Paragraph::default()
        })
    };
    assert_eq!(
        html(vec![linked("file:///etc/passwd")]),
        "<p>a&lt;b&gt;<br>c</p>"
    );
    assert_eq!(
        html(vec![linked("https://example.com/?a=\"&b")]),
        "<p><a href=\"https://example.com/?a=&quot;&amp;b\">a&lt;b&gt;<br>c</a></p>"
    );

    let mut list = List::default();
    for depth in (0..12).rev() {
        list = List {
            items: vec![ListItem {
                content: vec![paragraph(&format!("level {depth}"))],
                nested: Some(list),
            }],
            ..List::default()
        };
    }
    let markup = html(vec![Element::List(list)]);
    assert!(markup.contains("<li>level 11</li>"), "{markup}");
    assert_eq!(markup.matches("<ul>").count(), LIST_DEPTH_LIMIT);
    assert_eq!(markup.matches("</ul>").count(), LIST_DEPTH_LIMIT);
}

#[test]
fn oversized_and_damaged_files_are_bounded() {
    let filler = paragraph(&"x".repeat(64 * 1024));
    let long = [section(vec![filler; 24])];
    let data = convert(&long, DocumentFormat::Doc).finish();
    assert!(data.truncated && data.html.len() <= HTML_LIMIT);

    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("deck");
    for format in [
        DocumentFormat::Doc,
        DocumentFormat::Ppt,
        DocumentFormat::Pptx,
    ] {
        std::fs::write(&path, b"not an office file").expect("write");
        assert!(read_document(&path, format).is_err(), "{format:?}");
        File::create(&path)
            .and_then(|file| file.set_len(OFFICE_BYTE_LIMIT + 1))
            .expect("sparse file");
        assert_eq!(
            read_document(&path, format).err().as_deref(),
            Some("Document is too large to preview safely")
        );
    }
}

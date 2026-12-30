// SPDX-License-Identifier: MIT

use std::{io::Write, path::PathBuf};

use zip::{ZipWriter, write::SimpleFileOptions};

use super::*;
use crate::{
    sandbox::{Cancellation, DocumentFormat},
    services::DocumentBlock,
};

fn pkg(dir: &Path, parts: &[(&str, &str)]) -> PathBuf {
    let p = dir.join("doc.odt");
    let mut w = ZipWriter::new(File::create(&p).expect("zip"));
    for (n, c) in parts {
        w.start_file(*n, SimpleFileOptions::default()).expect("p");
        w.write_all(c.as_bytes()).expect("b");
    }
    w.finish().expect("f");
    p
}

fn xml(body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"><office:body><office:text>{body}</office:text></office:body></office:document-content>"#
    )
}

fn read_body(body: &str) -> RichTextData {
    let dir = tempfile::tempdir().expect("dir");
    read_document(
        &pkg(dir.path(), &[("content.xml", &xml(body))]),
        DocumentFormat::Odt,
    )
    .expect("odt")
}

#[test]
fn odt_routing_extraction_budgets_tables_and_invalid_packages() {
    assert_eq!(
        DocumentFormat::for_file("application/octet-stream", OsStr::new("letter.Ott")),
        Some(DocumentFormat::Odt)
    );
    assert_eq!(
        DocumentFormat::for_file(
            "application/vnd.oasis.opendocument.spreadsheet",
            OsStr::new("b.ods")
        ),
        None
    );

    let fix =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/documents/report.odt");
    let d = read_document(&fix, DocumentFormat::Odt).expect("fix");
    assert!(
        !d.truncated
            && d.html
                .starts_with("<h1>Quarterly Report</h1><h2>Regional summary</h2>")
    );
    for k in [
        "<b>bold</b>, <i>italic</i>, <u>underlined</u>, <s>struck</s>",
        "<blockquote>Growth held steady.</blockquote>",
        "<ul><li><p>First bullet</p><ul><li><p>Nested bullet</p></li></ul></li></ul>",
        "<table><tr><th>Region</th><th>Total</th></tr><tr><td>North</td><td>42</td></tr>",
        "<pre>fn main() {\n    run();\n}</pre>",
        "<a href=\"https://example.com/report\">the full report</a>",
    ] {
        assert!(d.html.contains(k), "missing {k}");
    }
    for o in [
        "Deleted draft",
        "Footnote body",
        "Reviewer comment",
        "Running header",
    ] {
        assert!(!d.html.contains(o), "omitted {o}");
    }
    assert!(
        d.into_document(&Cancellation::default())
            .expect("doc")
            .warnings
            .is_empty()
    );

    for (c, body) in [
        (
            "bytes",
            format!("<text:p>{}</text:p>", "x".repeat(64 * 1024)).repeat(24),
        ),
        ("events", "<text:p>x</text:p>".repeat(12_000)),
    ] {
        let d = read_body(&body);
        assert!(
            d.truncated
                && d.into_document(&Cancellation::default())
                    .expect(c)
                    .warnings
                    .iter()
                    .any(|w| w.contains("size budget"))
        );
    }

    let deep = format!(
        "{}<text:p>Deepest item</text:p>{}",
        "<text:list><text:list-item>".repeat(20),
        "</text:list-item></text:list>".repeat(20)
    );
    let pd = read_body(&deep)
        .into_document(&Cancellation::default())
        .expect("deep");
    assert!(pd.document.blocks.iter().any(|b| matches!(b, DocumentBlock::ListItem { markup, .. } | DocumentBlock::ListChild { markup, .. } if markup == "Deepest item")));

    let merged = read_body("<table:table><table:table-row><table:table-cell table:number-columns-spanned=\"2\"><text:p>Wide</text:p></table:table-cell><table:covered-table-cell/><table:table-cell><text:p>Outer</text:p><table:table><table:table-row><table:table-cell><text:p>Inner</text:p></table:table-cell><table:table-cell><text:list><text:list-item><text:p>Listed</text:p></text:list-item></text:list></table:table-cell></table:table-row></table:table></table:table-cell></table:table-row></table:table>").html;
    assert_eq!(
        merged,
        "<table><tr><td>Wide</td><td></td><td>Outer Inner Listed</td></tr></table>"
    );

    let dir = tempfile::tempdir().expect("dir");
    let bad = dir.path().join("bad.odt");
    std::fs::write(&bad, b"not a zip").expect("w");
    assert!(read_document(&bad, DocumentFormat::Odt).is_err());
    let unclosed =
        xml("<text:p>Open").replace("</office:text></office:body></office:document-content>", "");
    for parts in [
        [("mimetype", "application/vnd.oasis.opendocument.text")],
        [(
            "content.xml",
            "<?xml version=\"1.0\"?><!DOCTYPE x [<!ENTITY a \"b\">]><x>&a;</x>",
        )],
        [("content.xml", unclosed.as_str())],
    ] {
        assert!(read_document(&pkg(dir.path(), &parts), DocumentFormat::Odt).is_err());
    }
}

fn slides(body: &str) -> String {
    xml(body)
        .replace(
            "<office:body>",
            r#"<office:body xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:xlink="http://www.w3.org/1999/xlink">"#,
        )
        .replace("office:text>", "office:presentation>")
}

#[test]
fn odp_slides_keep_their_text_and_leave_out_notes_and_repeated_furniture() {
    for name in ["Deck.ODP", "template.otp"] {
        assert_eq!(
            DocumentFormat::for_file("application/octet-stream", OsStr::new(name)),
            Some(DocumentFormat::Odp),
            "{name}"
        );
    }

    let fix =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/documents/slides.odp");
    let deck = read_document(&fix, DocumentFormat::Odp).expect("deck");
    assert!(!deck.truncated);
    let html = &deck.html;
    assert!(html.starts_with("<h2>Quarterly Review</h2><p>Results &amp; outlook</p><hr>"));
    assert_eq!(html.matches("<hr>").count(), 2);
    for kept in [
        "<h2>Highlights</h2><ul><li><p>Revenue <b>grew</b> by 12%</p><ul>",
        "<a href=\"https://example.com/report\">the full report</a>",
        "<p>Best quarter yet</p>",
        "<tr><th>Region</th><th>Quarter</th><th>Total</th></tr><tr><td>North</td>",
        "<tr><td></td><td>Q2</td><td>47</td></tr><tr><td>All regions</td><td></td><td>89</td></tr>",
    ] {
        assert!(html.contains(kept), "missing {kept}");
    }
    for omitted in [
        "Private speaker note",
        "footer",
        "Click to add text",
        "Revenue by quarter",
    ] {
        assert!(!html.contains(omitted), "kept {omitted}");
    }
    assert_eq!(
        deck.media,
        [EmbeddedMedia {
            kind: EmbeddedMediaKind::Image,
            index: 0,
            alt: "Revenue by quarter".into(),
        }]
    );
}

#[test]
fn odp_shows_one_picture_per_frame_and_reads_it_from_the_package() {
    let body = slides(
        r#"<draw:page><draw:frame><draw:image xlink:href="Pictures/chart.emf"/><draw:image xlink:href="./Pictures/chart.png"/><draw:image xlink:href="Pictures/copy.png"/></draw:frame></draw:page><draw:page/><draw:page><draw:frame><table:table><table:table-row><table:table-cell><text:p>Cell</text:p></table:table-cell></table:table-row></table:table><draw:image xlink:href="Pictures/table.png"/></draw:frame><draw:frame><draw:image xlink:href="https://example.com/tracker.png"/></draw:frame><draw:frame><draw:image xlink:href="Pictures/gone.png"/></draw:frame></draw:page>"#,
    );
    let dir = tempfile::tempdir().expect("dir");
    let path = pkg(
        dir.path(),
        &[("content.xml", &body), ("Pictures/chart.png", "chart")],
    );

    let deck = read_document(&path, DocumentFormat::Odp).expect("deck");
    assert_eq!(deck.media.len(), 2, "{:?}", deck.media);
    assert_eq!(deck.html.matches("<hr>").count(), 1, "{}", deck.html);
    assert_eq!(
        read_image(&path, 0).expect("picture"),
        (b"chart".to_vec(), ".png".to_owned())
    );
    assert!(read_image(&path, 1).is_err(), "not in the package");
    assert!(read_image(&path, 2).is_err(), "not in the document");
}

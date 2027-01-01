// SPDX-License-Identifier: MIT

use super::*;
use crate::{
    sandbox::Cancellation,
    services::{DocumentBlock, document::DOCUMENT_INPUT_LIMIT},
};

#[test]
fn docx_detection_parsing_rendering_and_budget_limits() {
    assert!(is_document(
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        OsStr::new("r.bin")
    ));
    assert!(is_document(
        "application/octet-stream",
        OsStr::new("a.DOCX")
    ));
    assert!(!is_document("application/msword", OsStr::new("legacy.doc")));

    let fix =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/documents/report.docx");
    let d = read_document(&fix).expect("fix");
    assert!(!d.truncated);
    for needle in [
        "<h1>Quarterly Report</h1>",
        "<h2>Regional summary</h2>",
        "<b>bold</b>",
        "<i>italic</i>",
        "<u>underlined</u>",
        "<s>struck</s>",
        "A &amp; B &lt; C.",
        "<blockquote>Growth held steady.</blockquote>",
        "<ul><li>First bullet</li><ul><li>Nested bullet</li>",
        "<ol><li>First step</li><li>Second step</li></ol>",
        "<tr><th>Region</th><th>Total</th></tr>",
        "<tr><td>North</td><td>42</td></tr>",
        "Line one<br>line two",
    ] {
        assert!(d.html.contains(needle), "missing {needle}");
    }

    let p = RichTextData {
        html: d.html,
        truncated: true,
        media: Vec::new(),
    }
    .into_document(&Cancellation::default())
    .expect("doc");
    assert!(matches!(
        p.document.blocks.first(),
        Some(DocumentBlock::Heading { level: 1, .. })
    ));
    assert!(
        p.document
            .blocks
            .iter()
            .any(|b| matches!(b, DocumentBlock::TableRow { .. }))
    );
    assert!(
        p.document
            .blocks
            .iter()
            .any(|b| matches!(b, DocumentBlock::ListItem { .. }))
    );

    let filler = "x".repeat(64 * 1024);
    let mut docx = docx_rs::Docx::new();
    for _ in 0..24 {
        docx = docx.add_paragraph(
            docx_rs::Paragraph::new().add_run(docx_rs::Run::new().add_text(&filler)),
        );
    }
    let cap = to_html(&docx);
    assert!(cap.truncated && cap.html.len() <= DOCUMENT_INPUT_LIMIT);

    let dir = tempfile::tempdir().expect("dir");
    let bad = dir.path().join("bad.docx");
    std::fs::write(&bad, b"not a zip").expect("w");
    assert!(read_document(&bad).is_err() && RichTextData::from_json(b"{}").is_err());
    let big = serde_json::to_vec(&RichTextData {
        html: "x".repeat(DOCUMENT_INPUT_LIMIT + 1),
        truncated: false,
        media: Vec::new(),
    })
    .expect("j");
    assert!(RichTextData::from_json(&big).is_err());
}

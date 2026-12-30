// SPDX-License-Identifier: MIT

use super::*;
use docx_rs::FromXML;

const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

#[test]
fn namespace_normalization_preserves_aliases_blocks_scoped_rebinding_and_enforces_budgets() {
    let fix = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/documents/report.docx"),
    )
    .expect("fix");
    let expected = super::super::to_html(&docx_rs::read_docx(&fix).expect("doc")).html;
    let dir = tempfile::tempdir().expect("dir");
    for pfx in ["ns0", "word", ""] {
        let mut inp = ZipArchive::new(Cursor::new(&fix)).expect("zip");
        let mut out = ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..inp.len() {
            let mut part = inp.by_index(i).expect("p");
            let name = part.name().expect("n").into_owned();
            if name != "word/document.xml" {
                out.raw_copy_file(part).expect("cp");
                continue;
            }
            let mut xml = String::new();
            part.read_to_string(&mut xml).expect("r");
            let (decl, qual) = if pfx.is_empty() {
                (format!("xmlns=\"{WORD}\""), String::new())
            } else {
                (format!("xmlns:{pfx}=\"{WORD}\""), format!("{pfx}:"))
            };
            xml = xml
                .replace("xmlns:w=", "xmlns:attr=")
                .replace(" w:", " attr:")
                .replace("<w:document ", &format!("<w:document {decl} "))
                .replace("<w:", &format!("<{qual}"))
                .replace("</w:", &format!("</{qual}"));
            out.start_file(name, SimpleFileOptions::default())
                .expect("s");
            out.write_all(xml.as_bytes()).expect("w");
        }
        let p = dir.path().join("aliases.docx");
        std::fs::write(&p, out.finish().expect("f").into_inner()).expect("w");
        assert_eq!(
            super::super::read_document(&p).expect("a").html,
            expected,
            "{pfx:?}"
        );
    }

    let scoped = format!(
        r#"<w:document xmlns:w="{WORD}"><w:body><w:p><w:r><w:t>before</w:t><w:t xmlns:w="urn:foreign">hidden</w:t><x:t xmlns:x="{WORD}">after &amp; &lt;literal&gt;</x:t></w:r></w:p></w:body></w:document>"#
    );
    let doc = docx_rs::Document::from_xml(normalize_xml(scoped.as_bytes()).expect("n").as_slice())
        .expect("d");
    let html = super::super::to_html(&docx_rs::Docx {
        document: doc,
        ..docx_rs::Docx::new()
    })
    .html;
    assert!(html.contains("beforeafter &amp; &lt;literal&gt;") && !html.contains("hidden"));

    for bad in [
        "<unbound:p/>",
        "<p><r></p>",
        "<p>",
        "<!DOCTYPE p [<!ENTITY x 'text'>]><p>&x;</p>",
    ] {
        assert!(normalize_xml(bad.as_bytes()).is_err(), "{bad}");
    }

    let mut pkg = ZipWriter::new(Cursor::new(Vec::new()));
    for (n, b) in [
        ("first.xml", b"<p>text</p>".as_slice()),
        ("second.xml", b"<p>text</p>"),
        ("media/image.bin", &[0, 255, 1, 128]),
    ] {
        pkg.start_file(n, SimpleFileOptions::default()).expect("s");
        pkg.write_all(b).expect("w");
    }
    let bytes = pkg.finish().expect("f").into_inner();
    assert!(normalize_package_with_limit(&bytes, 21).is_err());
    let mut out = ZipArchive::new(Cursor::new(
        normalize_package_with_limit(&bytes, 22).expect("ok"),
    ))
    .expect("z");
    assert!(out.by_name("media/image.bin").is_err());
}

#[test]
fn oversized_media_part_is_dropped_not_copied() {
    let mut pkg = ZipWriter::new(Cursor::new(Vec::new()));
    pkg.start_file(
        "word/media/big.bin",
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
    )
    .expect("s");
    pkg.write_all(&vec![0u8; 1024]).expect("w");
    pkg.start_file("word/document.xml", SimpleFileOptions::default())
        .expect("s");
    pkg.write_all(b"<p>text</p>").expect("w");
    let bytes = pkg.finish().expect("f").into_inner();
    let normalized = normalize_package_with_limit(&bytes, 11).expect("ok");
    let mut out = ZipArchive::new(Cursor::new(normalized)).expect("z");
    assert!(out.by_name("word/media/big.bin").is_err());
    assert!(out.by_name("word/document.xml").is_ok());
}

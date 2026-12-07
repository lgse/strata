// SPDX-License-Identifier: MIT

use super::*;
use crate::services::document::{document_kind, parse_markdown};

#[test]
fn html_and_markdown_parsing_preserve_semantics_strip_active_content_and_reject_malformed() {
    let p = parse(
        DocumentKind::Html,
        "<!doctype html><html><body><h2>Title &amp; more</h2><p><strong>Bold</strong><br><em>line</em> <u>under</u></p><ol><li>one</li></ol><blockquote>quote</blockquote><pre><code>x &lt; y</code></pre><hr><table><thead><tr><th>A</th></tr></thead><tbody><tr><td>B</td></tr></tbody></table></body></html>",
    );
    let dbg = format!("{:?}", p.document.blocks);
    for k in [
        "Title &amp; more",
        "<b>Bold</b>\\n<i>line</i> <u>under</u>",
        "marker: \"1.\"",
        "Quote(\"quote\")",
        "header: true",
        "header: false",
    ] {
        assert!(dbg.contains(k), "missing {k}");
    }
    assert!(
        p.warnings.is_empty()
            && p.document
                .blocks
                .iter()
                .any(|b| matches!(b, DocumentBlock::Code { markup, .. } if markup == "x &lt; y"))
    );
    assert_eq!(
        blocks(
            DocumentKind::Html,
            "<a href=\"https://e\">lead<h2>T</h2>tail</a>"
        ),
        vec![
            para("<a href=\"https://e\">lead</a>"),
            head(2, "<a href=\"https://e\">T</a>"),
            para("<a href=\"https://e\">tail</a>")
        ]
    );

    let safe = parse(
        DocumentKind::Html,
        "<html><body><p onclick=\"x()\"><a href=\"https://e\">ok</a> <a href=\"javascript:x()\">no</a></p><script><img src=\"https://t\"></script><form action=\"https://s\"><input></form><img src=\"file:///x\"><custom>kept</custom></body></html>",
    );
    let sdbg = format!("{:?}", safe.document.blocks);
    assert!(
        safe.warnings.len() == 1
            && sdbg.contains("href=\\\"https://e\\\"")
            && sdbg.contains("<u>no</u>")
            && sdbg.contains("kept")
    );
    for omit in [
        "javascript:",
        "https://t",
        "https://s",
        "file:///",
        "onclick",
    ] {
        assert!(!sdbg.contains(omit));
    }

    let empty_tbls = "<table><tr></tr></table>".repeat(513);
    for (s, e) in [
        (
            "<html><body><script>1</script></body></html>",
            "no supported document content",
        ),
        (empty_tbls.as_str(), "no supported document content"),
        ("<p>x</span>", "malformed"),
        ("<?php 1; ?><p>x</p>", "malformed"),
        ("<em>a<h2>T</h2>b</em>", "unsupported document structure"),
    ] {
        assert!(parse_err(DocumentKind::Html, s).contains(e));
    }

    for (src, exp) in [
        (
            "## C\n\n- **Fast** `safe`\n- [D](https://e)",
            vec![
                head(2, "C"),
                bullet(0, "<b>Fast</b> <tt>safe</tt>"),
                bullet(0, "<a href=\"https://e\">D</a>"),
            ],
        ),
        ("[Run](javascript:x())", vec![para("<u>Run</u>")]),
        ("<!--\nmulti\n-->\n\nAfter", vec![para("After")]),
        ("<!-- never closed\n## Hidden", Vec::new()),
        ("<b>x</b>", vec![para("&lt;b&gt;x&lt;/b&gt;")]),
    ] {
        assert_eq!(parse_markdown(src).blocks, exp, "{src:?}");
    }
    let rich = parse(
        DocumentKind::Markdown,
        "> q\n\n- [x] ~~done~~\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n![alt](file:///secret)",
    );
    let rdbg = format!("{:?}", rich.document.blocks);
    assert!(
        matches!(rich.document.blocks[0], DocumentBlock::Quote(_))
            && rdbg.contains("☑ <s>done</s>")
            && rdbg.contains("[Image: alt]")
            && !rdbg.contains("file:///secret")
    );
    assert_eq!(
        parse(DocumentKind::Markdown, "a <b onclick=\"x()\">b</b>")
            .warnings
            .len(),
        1
    );
    assert!(
        document_kind("text/plain", std::ffi::OsStr::new("README.md"), true).is_some()
            && document_kind("text/plain", std::ffi::OsStr::new("a.md"), false).is_none()
    );
    assert_eq!(
        blocks(
            DocumentKind::Markdown,
            "```luau\nexport type Id = number\n```",
        ),
        vec![DocumentBlock::Code {
            markup: "export type Id = number\n".into(),
            language: Some("luau"),
        }]
    );

    let lrow = |c| DocumentBlock::ListTableRow { depth: 0, cells: c };
    for (md, html, exp) in [
        (
            "- outer\n  - inner\n\n  tail",
            "<ul><li><p>outer</p><ul><li>inner</li></ul><p>tail</p></li></ul>",
            vec![
                bullet(0, "outer"),
                bullet(1, "inner"),
                child(DocumentListChildKind::Paragraph, "tail"),
            ],
        ),
        (
            "- o\n\n  ---\n\n  | A |\n  |---|\n  | B |\n\n  t",
            "<ul><li>o<hr><table><tr><th>A</th></tr><tr><td>B</td></tr></table><p>t</p></li></ul>",
            vec![
                bullet(0, "o"),
                DocumentBlock::ListRule { depth: 0 },
                lrow(vec![cell(true, "A")]),
                lrow(vec![cell(false, "B")]),
                child(DocumentListChildKind::Paragraph, "t"),
            ],
        ),
    ] {
        assert!(
            blocks(DocumentKind::Markdown, md) == exp && blocks(DocumentKind::Html, html) == exp
        );
    }
    let shape = |b: &[DocumentBlock]| -> String {
        b.iter()
            .map(|x| match x {
                DocumentBlock::ListItem { .. } => 'I',
                DocumentBlock::TableRow { .. } => 'T',
                DocumentBlock::ContainerBoundary => '|',
                _ => '?',
            })
            .collect()
    };
    assert_eq!(shape(&blocks(DocumentKind::Markdown, "- 1\n\n1. 2")), "I|I");
    assert_eq!(
        shape(&blocks(
            DocumentKind::Html,
            "<table><tr><td>A</table><table><tr><td>B</table>"
        )),
        "T|T"
    );
}

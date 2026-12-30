// SPDX-License-Identifier: MIT

use std::time::Duration;

use super::*;
use crate::services::document::{
    DOCUMENT_BUDGET_WARNING, DOCUMENT_INPUT_LIMIT, DOCUMENT_TABLE_COLUMN_LIMIT, Document,
    DocumentMedia, DocumentSpan, DocumentUnitKind, LayoutBudget, ParseLimits, append_styled_text,
    layout_document, parse_document_with_limits,
};

fn lay_out(b: Vec<DocumentBlock>) -> DocumentLayout {
    layout_document(Document { blocks: b }, &Cancellation::default()).expect("layout")
}

fn lim_err(k: DocumentKind, s: &str, l: ParseLimits, needle: &str) {
    let e = parse_document_with_limits(k, s, &Cancellation::default(), l).expect_err(needle);
    assert!(e.contains(needle), "{e}");
}

#[test]
fn layout_and_media_preserve_languages_tables_word_splits_images_diagrams_and_math() {
    let md = parse(
        DocumentKind::Markdown,
        "```rs title=x\nfn main() {}\n```\n\n```made-up\nplain\n```",
    );
    assert!(matches!(
        &md.document.blocks[0],
        DocumentBlock::Code {
            language: Some("rust"),
            ..
        }
    ));
    assert!(matches!(
        &md.document.blocks[1],
        DocumentBlock::Code { language: None, .. }
    ));
    assert!(matches!(
        lay_out(md.document.blocks).units[0].kind,
        DocumentUnitKind::Code {
            language: Some("rust"),
            ..
        }
    ));

    let tbl = lay_out(vec![
        row(vec![cell(true, "<b>N</b>"), cell(true, "V")]),
        row(vec![cell(false, "A &amp; B"), cell(false, "1")]),
    ]);
    assert!(tbl.units.len() == 1 && tbl.units[0].copy_text == "N\tV\nA & B\t1\n");

    let huge = lay_out(vec![para(&format!(
        "<b>first</b>\n<a href=\"https://e/big\">{}</a>\nlast",
        "x".repeat(40 * 1024)
    ))]);
    assert!(
        huge.units.len() > 3
            && fits(&huge.units)
            && huge.units[0].wrap
            && huge.units[1..huge.units.len() - 1].iter().all(|u| !u.wrap)
    );
    assert_eq!(
        copied(&huge),
        format!("first\n{}\nlast\n", "x".repeat(40 * 1024))
    );

    for (m, p, sep) in [
        (
            "alpha <b>word</b> ".repeat(500),
            "alpha word ".repeat(500),
            ' ',
        ),
        (
            "日本語の文章\u{3000}".repeat(500),
            "日本語の文章\u{3000}".repeat(500),
            '\u{3000}',
        ),
    ] {
        let wl = lay_out(vec![para(&m)]);
        assert!(
            wl.units.len() > 2
                && fits(&wl.units)
                && wl.units.iter().all(|u| u.text.ends_with(sep))
                && copied(&wl) == format!("{p}\n")
        );
    }

    let links: String = (0..31)
        .map(|i| format!("<a href=\"https://e/{i}\">"))
        .collect();
    let nested = parse(
        DocumentKind::Html,
        &format!("{links}{}{}", "<b>x</b>".repeat(1_900), "</a>".repeat(31)),
    );
    assert_eq!(
        nested.warnings,
        ["Unsupported or active HTML content was omitted."]
    );
    assert!(
        lay_out(nested.document.blocks)
            .units
            .iter()
            .map(|u| u.spans.len())
            .sum::<usize>()
            <= 1_900 * 2
    );

    let ml = lay_out(blocks(
        DocumentKind::Markdown,
        "Before\n\n![bars](img/b.png)\n\nAfter\n\n- Item ![n](n.svg)\n\n```mermaid\nflowchart LR\nA-->B\n```",
    ));
    assert_eq!(
        ml.units[..3]
            .iter()
            .map(|u| u.text.as_str())
            .collect::<Vec<_>>(),
        ["Before", "bars", "After"]
    );
    assert!(
        matches!(&ml.units[1].kind, DocumentUnitKind::Media { source: DocumentMedia::Image(p), list_depth: None } if p == "img/b.png")
    );
    assert!(ml.units.iter().any(|u| matches!(&u.kind, DocumentUnitKind::Media { source: DocumentMedia::Image(p), list_depth: Some(0) } if p == "n.svg")));
    assert!(ml.units.iter().any(|u| matches!(&u.kind, DocumentUnitKind::Media { source: DocumentMedia::Mermaid(s), .. } if s == "flowchart LR\nA-->B\n")));

    let big_mmd = lay_out(blocks(
        DocumentKind::Markdown,
        &format!("```mermaid\nflowchart LR\n{}```", "A-->B\n".repeat(300)),
    ));
    assert!(
        big_mmd
            .units
            .iter()
            .all(|u| matches!(u.kind, DocumentUnitKind::Code { .. }))
    );

    let math = lay_out(blocks(
        DocumentKind::Markdown,
        "Before $E=mc^2$ after.\n\n$$\\frac{a}{b}$$\n\n```latex\n\\sqrt{x}\n```\n\n`$not$` and \\$5",
    ));
    assert!(
        math.units[0].text == "Before \u{fffc} after."
            && math.units[0].copy_range(7..8) == "$E=mc^2$"
    );
    let eqs: Vec<_> = math
        .units
        .iter()
        .filter_map(|u| match &u.kind {
            DocumentUnitKind::Media {
                source:
                    DocumentMedia::Math {
                        source,
                        display: true,
                    },
                ..
            } => Some(source.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        eqs == ["\\frac{a}{b}\n", "\\sqrt{x}\n"]
            && math.units.iter().any(|u| u.text == "$not$ and $5")
    );
}

#[test]
fn copy_range_restores_each_math_span_in_a_unit() {
    let doc = lay_out(blocks(DocumentKind::Markdown, "$a$ and $b$"));
    assert_eq!(doc.units[0].copy_range(0..7), "$a$ and $b$");
    assert_eq!(doc.units[0].copy_range(6..7), "$b$");
    assert_eq!(doc.units[0].copy_range(2..6), "and ");
    assert_eq!(doc.units[0].copy_range(3..3), "");
    assert_eq!(doc.units[0].copy_range(6..99), "$b$");

    let adjacent = lay_out(blocks(DocumentKind::Markdown, "$a$**$b$**"));
    assert_eq!(adjacent.units[0].copy_range(0..2), "$a$$b$");
}

#[test]
fn parser_and_layout_enforce_all_resource_nul_cancellation_and_time_limits() {
    let cancel = Cancellation::default();
    let over = "x".repeat(1024 * 1024 + 1);
    let evs = "x\n\n".repeat(7_000);
    let html_evs = "<p><b>x</b></p>".repeat(5_000);
    let deep = format!("{}x{}", "<div>".repeat(33), "</div>".repeat(33));
    let wide = format!(
        "<table><tr>{}</tr></table>",
        "<td>x</td>".repeat(DOCUMENT_TABLE_COLUMN_LIMIT + 1)
    );
    let amp = "&".repeat(1024 * 1024);
    for (k, s, e) in [
        (DocumentKind::Markdown, over.as_str(), "1 MB"),
        (DocumentKind::Markdown, evs.as_str(), "parser-event"),
        (DocumentKind::Html, html_evs.as_str(), "parser-event"),
        (DocumentKind::Html, deep.as_str(), "nesting-depth"),
        (DocumentKind::Html, wide.as_str(), "one table"),
        (DocumentKind::Markdown, amp.as_str(), "markup"),
        (DocumentKind::Markdown, "a\0b", "NUL"),
        (DocumentKind::Html, "<p>a\0b</p>", "NUL"),
    ] {
        assert!(parse_err(k, s).contains(e), "{e}");
    }

    let max_l = lay_out(blocks(
        DocumentKind::Markdown,
        &"x".repeat(DOCUMENT_INPUT_LIMIT),
    ));
    assert!(max_l.units.len() == 512 && fits(&max_l.units) && max_l.units.iter().all(|u| !u.wrap));

    lim_err(
        DocumentKind::Markdown,
        "t",
        ParseLimits {
            time: Duration::ZERO,
            ..ParseLimits::default()
        },
        "500 ms",
    );
    lim_err(
        DocumentKind::Html,
        &format!(
            "<a href=\"https://e/{}\">{}</a>",
            "x".repeat(64),
            "<p>x</p>".repeat(100)
        ),
        ParseLimits {
            events: 2,
            markup: 128,
            ..ParseLimits::default()
        },
        "markup limit",
    );

    let stopped = Cancellation::default();
    stopped.cancel();
    assert!(
        parse_document(DocumentKind::Markdown, "t", &stopped)
            .expect_err("mc")
            .contains("cancelled")
    );
    assert!(
        layout_document(
            Document {
                blocks: vec![para("t")]
            },
            &stopped
        )
        .expect_err("lc")
        .contains("cancelled")
    );

    let budget = LayoutBudget::new(&cancel, Duration::from_millis(1));
    budget.check().expect("live");
    let (mut out, mut spans, mut chars) = (String::new(), Vec::<DocumentSpan>::new(), 0);
    assert!(
        append_styled_text(
            &mut out,
            &mut spans,
            &[],
            &"x".repeat(1024 * 1024),
            &mut chars,
            &budget
        )
        .expect_err("dl")
        .contains("500 ms")
    );

    let budget = LayoutBudget::new(&cancel, Duration::from_secs(60));
    for (escaped, decoded) in [
        ("a &amp; &lt;b&gt; &quot;&apos;", Some("a & <b> \"'")),
        ("&#x1;&#233;\r\nx\ry&#13;", Some("\u{1}\u{e9}\nx\ny\r")),
        ("&nbsp;", None),
        ("a & b", None),
        ("&#0;", None),
    ] {
        let (mut out, mut spans, mut chars) = (String::new(), Vec::<DocumentSpan>::new(), 0);
        let result = append_styled_text(&mut out, &mut spans, &[], escaped, &mut chars, &budget);
        assert_eq!(result.ok().map(|()| out.as_str()), decoded, "{escaped:?}");
    }
}

#[test]
fn extracted_html_cut_at_any_event_keeps_a_prefix_that_lays_out() {
    let html = concat!(
        "<html><head><title>t</title><style>a{}</style></head><body>",
        "<h1>T <i>x</i></h1><p>a <a href=\"https://e/\">l <b>b <i>i</i></b> m</a> z<br/>n</p>",
        "<ul><li>one<ol><li>in <code>c</code></li><li><p>p1</p><p>p2</p></li></ol></li>",
        "<li>two<table><tr><td>q</td></tr></table></li></ul>",
        "<blockquote><p>q <s>s</s></p></blockquote>",
        "<pre><code class=\"language-rust\">fn x() {}</code></pre>",
        "<table><thead><tr><th>h <u>u</u></th><th>i</th></tr></thead><tbody>",
        "<tr><td><a href=\"https://e/\">c</a></td><td>d</td></tr><tr><td>e<td>f</table>",
        "<svg><g><path/></g></svg><div><span>s</span> t</div><hr/><p>end</p></body></html>",
    );
    let cancel = Cancellation::default();
    let whole = parse(DocumentKind::Html, html).document;
    let mut cuts = 0;
    for events in 0.. {
        let limits = ParseLimits {
            events,
            keep_prefix: true,
            ..ParseLimits::default()
        };
        let parsed = match parse_document_with_limits(DocumentKind::Html, html, &cancel, limits) {
            Ok(parsed) => parsed,
            // A cut before the first visible block leaves nothing to show.
            Err(error) => {
                assert!(error.contains("no supported document content"), "{error}");
                continue;
            }
        };
        if !parsed.warnings.iter().any(|w| w == DOCUMENT_BUDGET_WARNING) {
            assert_eq!(parsed.document, whole);
            break;
        }
        cuts += 1;
        layout_document(parsed.document, &cancel)
            .unwrap_or_else(|error| panic!("cut after {events} events: {error}"));
    }
    assert!(cuts > 100, "{cuts}");
}

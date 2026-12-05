// SPDX-License-Identifier: MIT

use super::*;
use crate::services::document::{DocumentBlock, DocumentKind, parse_document};

const SAMPLE: &str = r"{\rtf1\ansi\deff0{\fonttbl{\f0\fnil Helvetica;}}{\*\generator Strata 1.0;}
\pard Plain \b bold\b0  \i italic\i0  \ul underlined\ulnone  \strike struck\strike0  and A & B < C.\par
\pard \'93Smart\'94 quotes\u8212?dashes\line second line\par}";

#[test]
fn rtf_parses_styles_escapes_surrogates_binary_payloads_and_errors() {
    let cancel = Cancellation::default();
    let html = to_html(SAMPLE, &cancel).expect("sample");
    for k in [
        "<b>bold</b>",
        "<i>italic</i>",
        "<u>underlined</u>",
        "<s>struck</s>",
        "A &amp; B &lt; C.",
        "\u{201c}Smart\u{201d} quotes\u{2014}dashes",
    ] {
        assert!(html.contains(k), "missing {k}");
    }
    for o in ["Helvetica", "Strata 1.0", "?"] {
        assert!(!html.contains(o), "unexpected {o}");
    }
    assert!(
        to_html(r"{\rtf1\ansi \uc2 \u233??e\par}", &cancel)
            .expect("uc2")
            .contains("<p>\u{e9}e</p>")
    );

    let p = parse_document(DocumentKind::Rtf, SAMPLE, &cancel).expect("doc");
    assert!(
        p.document.blocks.len() == 2
            && matches!(&p.document.blocks[1], DocumentBlock::Paragraph(m) if m.contains("\nsecond line"))
    );
    assert_eq!(
        to_html(r"{\rtf1\ansi\bin1 ékept\par}", &cancel).expect("bin"),
        "<p>kept</p>"
    );
    assert_eq!(
        to_html(r"{\rtf1\ansi\bin9999 é\par after\par}", &cancel).expect("wb"),
        ""
    );

    for (src, exp) in [
        (r"{\rtf1 A [\u-10179?\u-8704?] B}", "<p>A [😀] B</p>"),
        (r"{\rtf1 \u55357?\u56832?}", "<p>😀</p>"),
        (r"{\rtf1\uc0 \u-10179\u-8704}", "<p>😀</p>"),
        (r"{\rtf1\uc2 \u-10179??\u-8704??}", "<p>😀</p>"),
        (r"{\rtf1 \u-10179\'3f\u-8704\'3f}", "<p>😀</p>"),
        (r"{\rtf1 {\b\u-10179?}{\u-8704?}}", "<p><b>😀</b></p>"),
        (r"{\rtf1 \u-10179?}", "<p>\u{fffd}</p>"),
        (r"{\rtf1 \u-8704?}", "<p>\u{fffd}</p>"),
        (r"{\rtf1 \u-10179?x\u-8704?}", "<p>\u{fffd}x\u{fffd}</p>"),
        (r"{\rtf1 \u-10179?\u65?}", "<p>\u{fffd}A</p>"),
        (r"{\rtf1 \u-10179?\u-10179?\u-8704?}", "<p>\u{fffd}😀</p>"),
        (
            r"{\rtf1 \u-10179?\line\u-8704?}",
            "<p>\u{fffd}<br>\u{fffd}</p>",
        ),
        (
            r"{\rtf1 \u-10179?\par\u-8704?}",
            "<p>\u{fffd}</p><p>\u{fffd}</p>",
        ),
        (r"{\rtf1 {\*\unknown\u-10179?\u-8704?}kept}", "<p>kept</p>"),
        (
            "{\\rtf1 \\u-10179?{\\*\\unknown\\\nignored}\\u-8704?}",
            "<p>😀</p>",
        ),
        (r"{\rtf1 \u65536?\u-32769?}", "<p>\u{fffd}\u{fffd}</p>"),
    ] {
        assert_eq!(to_html(src, &cancel).expect("s"), exp, "{src}");
    }

    assert!(to_html("plain text", &cancel).is_err());
    cancel.cancel();
    assert!(to_html(SAMPLE, &cancel).is_err());
}

// SPDX-License-Identifier: MIT

use strata_desktop::services::{BuildKind, ReleaseMetadata};

use super::{
    InlineSpan, InlineStyle, decode_markup, release_date, release_summary, resolve_note_blocks,
};

fn release_with_notes(notes: &str, published_at: Option<&str>) -> ReleaseMetadata {
    let mut release = ReleaseMetadata {
        version: "1.2.3".into(),
        url: "https://github.com/lgse/strata/releases/tag/v1.2.3".into(),
        notes: notes.into(),
        note_blocks: Vec::new(),
        kind: BuildKind::Stable,
        tag: "v1.2.3".into(),
        published_at: published_at.map(str::to_owned),
        commit: None,
    };
    resolve_note_blocks(&mut release);
    release
}

#[test]
fn decode_markup_handles_inline_styles_utf8_offsets_and_downgrades_non_web_href() {
    let decoded = decode_markup(
        "Café <b>bold &amp; <a href=\"https://example.test/a?x=1&amp;y=2\">link &lt;1&gt;</a></b> and <tt>x &gt; 0</tt> <i>it</i> <s>old</s>",
    );
    assert_eq!(decoded.plain, "Café bold & link <1> and x > 0 it old");
    let slice_for = |pred: fn(&InlineStyle) -> bool| {
        let span = decoded.spans.iter().find(|s| pred(&s.style)).expect("span");
        (&decoded.plain[span.range.clone()], &span.style)
    };
    assert_eq!(
        slice_for(|s| matches!(s, InlineStyle::Link(_))),
        (
            "link <1>",
            &InlineStyle::Link("https://example.test/a?x=1&y=2".into())
        )
    );
    assert_eq!(slice_for(|s| *s == InlineStyle::Mono).0, "x > 0");
    assert_eq!(slice_for(|s| *s == InlineStyle::Bold).0, "bold & link <1>");

    let unsafe_link = decode_markup("<a href=\"javascript:alert(1)\">click</a>");
    assert_eq!(unsafe_link.plain, "click");
    assert_eq!(
        unsafe_link.spans,
        vec![InlineSpan {
            range: 0..5,
            style: InlineStyle::Underline
        }]
    );
}

#[test]
fn resolve_note_blocks_and_release_summary_strip_comments_and_format_dates() {
    assert!(
        release_with_notes("<!-- one -->\n\n<!-- two\nlines -->", None)
            .note_blocks
            .is_empty()
    );
    let mixed = release_with_notes(
        "<!-- gen -->\n\n## Highlights\n\n- First\n- Second",
        Some("2026-09-07T12:00:00Z"),
    );
    assert_eq!(mixed.note_blocks.len(), 3);
    assert!(!format!("{:?}", mixed.note_blocks).contains("gen"));

    let date = release_date("2026-09-07T12:00:00Z");
    assert_eq!(release_date("not-isoTignored"), "not-iso");
    for (notes, published, expected) in [
        ("", None, "Release notes".to_owned()),
        (
            "<!-- comment -->",
            Some("2026-09-07T12:00:00Z"),
            format!("Published {date}"),
        ),
        ("- One\n- Two", None, "2 changes".to_owned()),
        (
            "- One",
            Some("2026-09-07T12:00:00Z"),
            format!("1 change · published {date}"),
        ),
    ] {
        assert_eq!(
            release_summary(&release_with_notes(notes, published)),
            expected
        );
    }
}

// SPDX-License-Identifier: MIT

use strata_desktop::services::{BuildKind, ReleaseMetadata};

use super::{
    InlineSpan, InlineStyle, decode_markup, release_date, release_summary, resolve_note_blocks,
};

fn release_with_notes(notes: &str, published_at: Option<&str>) -> ReleaseMetadata {
    let mut release = ReleaseMetadata {
        version: "1.2.3".to_owned(),
        url: "https://github.com/lgse/strata/releases/tag/v1.2.3".to_owned(),
        notes: notes.to_owned(),
        note_blocks: Vec::new(),
        kind: BuildKind::Stable,
        tag: "v1.2.3".to_owned(),
        published_at: published_at.map(str::to_owned),
        commit: None,
    };
    resolve_note_blocks(&mut release);
    release
}

#[test]
fn decode_markup_handles_inline_styles_links_entities_and_utf8_byte_offsets() {
    let decoded = decode_markup(
        "Café <b>bold &amp; <a href=\"https://example.test/a?x=1&amp;y=2\">link &lt;1&gt;</a></b> and <tt>x &gt; 0</tt> <i>it</i> <s>old</s>",
    );
    assert_eq!(decoded.plain, "Café bold & link <1> and x > 0 it old");

    let link_span = decoded
        .spans
        .iter()
        .find(|s| matches!(s.style, InlineStyle::Link(_)))
        .expect("link span");
    assert_eq!(&decoded.plain[link_span.range.clone()], "link <1>");
    assert_eq!(
        link_span.style,
        InlineStyle::Link("https://example.test/a?x=1&y=2".to_owned())
    );

    let code_span = decoded
        .spans
        .iter()
        .find(|s| s.style == InlineStyle::Mono)
        .expect("mono span");
    assert_eq!(&decoded.plain[code_span.range.clone()], "x > 0");

    let bold_span = decoded
        .spans
        .iter()
        .find(|s| s.style == InlineStyle::Bold)
        .expect("bold span");
    assert_eq!(&decoded.plain[bold_span.range.clone()], "bold & link <1>");
}

#[test]
fn decode_markup_downgrades_non_web_href_to_underline() {
    let decoded = decode_markup("<a href=\"javascript:alert(1)\">click</a>");
    assert_eq!(decoded.plain, "click");
    assert_eq!(
        decoded.spans,
        vec![InlineSpan {
            range: 0..5,
            style: InlineStyle::Underline,
        }]
    );
}

#[test]
fn resolve_note_blocks_strips_html_comments_and_treats_comment_only_as_empty() {
    let comment_only = release_with_notes(
        "<!-- Release notes generated using configuration in .github/release.yml -->\n\n<!-- second\ncomment -->",
        None,
    );
    assert!(comment_only.note_blocks.is_empty());

    let mixed = release_with_notes(
        "<!-- generated -->\n\n## Highlights\n\n- First change\n- Second change",
        Some("2026-09-07T12:00:00Z"),
    );
    assert_eq!(mixed.note_blocks.len(), 3);
    assert!(!format!("{:?}", mixed.note_blocks).contains("generated"));
}

#[test]
fn release_summary_combines_change_count_and_publication_date() {
    let empty_undated = release_with_notes("", None);
    assert_eq!(release_summary(&empty_undated), "Release notes");

    let empty_dated = release_with_notes("<!-- comment -->", Some("2026-09-07T12:00:00Z"));
    let formatted_date = release_date("2026-09-07T12:00:00Z");
    assert_eq!(
        release_summary(&empty_dated),
        format!("Published {formatted_date}")
    );

    let two_changes_undated = release_with_notes("- One\n- Two", None);
    assert_eq!(release_summary(&two_changes_undated), "2 changes");

    let one_change_dated = release_with_notes("- One", Some("2026-09-07T12:00:00Z"));
    assert_eq!(
        release_summary(&one_change_dated),
        format!("1 change · published {formatted_date}")
    );

    assert_eq!(release_date("not-isoTignored"), "not-iso");
}

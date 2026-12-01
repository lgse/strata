// SPDX-License-Identifier: MIT

use std::borrow::Cow;

use rune::{AppSpec, Cx, El, Env, Runtime, col, el};
use strata_kit::fonts::{FAMILIES, FONTS};
use strata_kit::look::Look;

use super::{ZWSP, wrappable};

const UNBROKEN_240: &str = "zzzz_extremely_long_240_char_filename_with_many_underscore_segments_and_numbers_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_0123456789_END.txt";

fn strip_zwsp(text: &str) -> String {
    text.chars().filter(|&ch| ch != ZWSP).collect()
}

fn render_tooltip(tip: &str, viewport: (f32, f32)) -> (String, [f32; 4]) {
    struct Host {
        look: Look,
        tip: String,
        viewport: (f32, f32),
    }

    fn view(s: &Host, cx: &mut Cx<Host>) -> El {
        cx.help_look(s.look.help_look_in(s.viewport.0));
        col()
            .size(s.viewport.0, s.viewport.1)
            .child(el().key("target").size(80.0, 28.0).help(s.tip.clone()))
    }

    let tip_owned = tip.to_owned();
    let mut rt: Runtime<Host> = rune::App::new(AppSpec {
        fonts: FONTS,
        families: FAMILIES,
        ..AppSpec::new("TooltipTest", viewport, || unreachable!(), view)
    })
    .init(move || Host {
        look: Look::fallback(true),
        tip: tip_owned,
        viewport,
    })
    .headless_runtime(viewport, Env::new(true, 1.0));
    rt.frame(0.0);
    rt.pointer_move(40.0, 14.0);
    rt.frame(1.0 / 60.0);
    rt.frame(rt.help_delay + 0.1);
    let (shown, rect) = rt.help_tooltip().expect("tooltip should open");
    (shown.to_owned(), rect)
}

#[test]
fn short_spaced_and_hyphenated_names_stay_untouched() {
    for unchanged in [
        "",
        "a.txt",
        "report.pdf",
        "report.pdf\n2026-11-12 09:00",
        "Quarterly Financial Summary Report 2026 Final Draft.pdf",
        "extremely-long-filename-that-will-certainly-truncate-in-the-list-name-column.txt",
        "2026-10-07-release-candidate-build-final-v3-with-a-very-long-tail.tar.gz",
    ] {
        let out = wrappable(unchanged);
        assert!(
            matches!(out, Cow::Borrowed(_)),
            "expected Borrowed for {unchanged:?}, got {out:?}"
        );
        assert_eq!(out.as_ref(), unchanged);
    }
}

#[test]
fn long_unbroken_names_insert_clean_break_opportunities_and_are_idempotent() {
    let wrapped = wrappable(UNBROKEN_240);
    assert!(matches!(wrapped, Cow::Owned(_)));
    assert_eq!(strip_zwsp(&wrapped), UNBROKEN_240);
    assert!(
        wrapped.contains("_\u{200B}"),
        "underscore runs should prefer breaks after '_'"
    );
    assert!(
        !wrapped.contains("\u{200B}\u{200B}")
            && !wrapped.starts_with(ZWSP)
            && !wrapped.ends_with(ZWSP),
        "no leading, trailing, or consecutive ZWSP: {wrapped:?}"
    );
    // Calling wrappable again is a zero-allocation no-op.
    assert!(matches!(wrappable(&wrapped), Cow::Borrowed(_)));
    assert_eq!(wrappable(&wrapped).as_ref(), wrapped.as_ref());

    // Pure unbroken token without punctuation falls back to grapheme-level breaks.
    let solid = format!("{}_END.txt", "a".repeat(80));
    let wrapped_solid = wrappable(&solid);
    assert_eq!(strip_zwsp(&wrapped_solid), solid);
    assert!(wrapped_solid.contains("a\u{200B}a"));
    assert!(matches!(wrappable(&wrapped_solid), Cow::Borrowed(_)));

    // Multi-line tooltips preserve metadata lines cleanly.
    let with_date = format!("{UNBROKEN_240}\n2026-11-12 09:00");
    let wrapped_multi = wrappable(&with_date);
    let mut lines = wrapped_multi.split('\n');
    let first = lines.next().expect("first line");
    let second = lines.next().expect("date line");
    assert_eq!(lines.next(), None);
    assert_eq!(strip_zwsp(first), UNBROKEN_240);
    assert_eq!(second, "2026-11-12 09:00");
}

#[test]
fn unicode_combining_marks_cjk_and_emoji_zwj_never_split_grapheme_clusters() {
    let accented = format!("{}.txt", "e\u{0301}".repeat(40));
    let emoji = format!("{}.txt", "👨\u{200D}👩\u{200D}👧\u{200D}👦".repeat(30));
    let cjk = format!("{}_END.txt", "漢字かなカナ".repeat(20));

    for case in [&accented, &emoji, &cjk] {
        let out = wrappable(case);
        assert_eq!(strip_zwsp(&out), *case);
        assert!(
            !out.contains("e\u{200B}\u{0301}"),
            "must not split combining mark from base letter"
        );
        assert!(
            !out.contains("\u{200D}\u{200B}") && !out.contains("\u{200B}\u{200D}"),
            "must not split emoji ZWJ sequence"
        );
    }
}

#[test]
fn rune_renders_zwsp_with_zero_advance_and_wraps_240_char_tooltip_inside_viewport() {
    let look = Look::fallback(true);
    let font = look.kit.ty.ui_compact;

    // Zero-width space adds zero horizontal advance (no missing-glyph tofu box).
    let plain = "alpha_beta_gamma";
    let with_zwsp = "alpha_\u{200B}beta_\u{200B}gamma";
    assert_eq!(
        rune::text::advance(plain, font),
        rune::text::advance(with_zwsp, font),
        "ZWSP must add zero advance"
    );
    let (_, plain_rect) = render_tooltip(plain, (1200.0, 760.0));
    let (_, zwsp_rect) = render_tooltip(with_zwsp, (1200.0, 760.0));
    assert_eq!(
        plain_rect, zwsp_rect,
        "single-line tooltip with ZWSP should match plain tooltip dimensions"
    );

    // Without wrappable(), Rune's word-boundary tooltip overflows the 1200px viewport.
    let (_, raw_rect) = render_tooltip(UNBROKEN_240, (1200.0, 760.0));
    assert!(
        raw_rect[2] > 1200.0,
        "baseline check: raw 240-char unbroken name overflows 1200px viewport: {raw_rect:?}"
    );

    // With wrappable(), the 240-char filename wraps cleanly inside max_width and viewport bounds.
    let wrapped = wrappable(UNBROKEN_240);
    let (shown, rect) = render_tooltip(&wrapped, (1200.0, 760.0));
    assert_eq!(strip_zwsp(&shown), UNBROKEN_240);
    assert!(
        rect[0] >= 4.0 && rect[0] + rect[2] <= 1200.0 - 4.0 + 0.5,
        "wrapped 240-char tooltip escaped 1200px viewport: {rect:?}"
    );
    assert!(
        rect[2] <= 440.0 + 1.0,
        "wrapped 240-char tooltip exceeded max box width: {rect:?}"
    );
    assert!(
        rect[3] > plain_rect[3] * 2.0,
        "wrapped 240-char tooltip should span multiple lines: {rect:?} vs single line {plain_rect:?}"
    );

    // Narrow 400x300 window clamps inside [4.0, 396.0] even for a punctuation-free 240-char name.
    let solid_240 = format!("{}_END.txt", "w".repeat(232));
    let wrapped_solid = wrappable(&solid_240);
    let (narrow_shown, narrow_rect) = render_tooltip(&wrapped_solid, (400.0, 300.0));
    assert_eq!(strip_zwsp(&narrow_shown), solid_240);
    assert!(
        narrow_rect[0] >= 4.0 && narrow_rect[0] + narrow_rect[2] <= 400.0 - 4.0 + 0.5,
        "narrow tooltip escaped 400px viewport: {narrow_rect:?}"
    );
    assert!(
        narrow_rect[3] > plain_rect[3] * 2.0,
        "narrow tooltip should wrap across multiple lines: {narrow_rect:?}"
    );

    // Space-separated and hyphen-separated long filenames also stay inside viewport bounds.
    let spaced = "Quarterly Financial Summary Report 2026 ".repeat(6);
    let (_, spaced_rect) = render_tooltip(wrappable(spaced.trim()).as_ref(), (400.0, 300.0));
    assert!(
        spaced_rect[0] >= 4.0 && spaced_rect[0] + spaced_rect[2] <= 400.0 - 4.0 + 0.5,
        "spaced tooltip escaped 400px viewport: {spaced_rect:?}"
    );

    let digit_hyphens = "0123456789-".repeat(22);
    let (_, digit_rect) = render_tooltip(wrappable(&digit_hyphens).as_ref(), (400.0, 300.0));
    assert!(
        digit_rect[0] >= 4.0 && digit_rect[0] + digit_rect[2] <= 400.0 - 4.0 + 0.5,
        "digit-hyphen tooltip escaped 400px viewport: {digit_rect:?}"
    );
}

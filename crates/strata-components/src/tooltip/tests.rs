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

fn render_tooltip(tip: &str, vp: (f32, f32)) -> (String, [f32; 4]) {
    struct Host {
        look: Look,
        tip: String,
        vp: (f32, f32),
    }
    fn view(s: &Host, cx: &mut Cx<Host>) -> El {
        cx.help_look(s.look.help_look_in(s.vp.0));
        col()
            .size(s.vp.0, s.vp.1)
            .child(el().key("target").size(80.0, 28.0).help(s.tip.clone()))
    }
    let tip = tip.to_owned();
    let mut rt: Runtime<Host> = rune::App::new(AppSpec {
        fonts: FONTS,
        families: FAMILIES,
        ..AppSpec::new("TooltipTest", vp, || unreachable!(), view)
    })
    .init(move || Host {
        look: Look::fallback(true),
        tip,
        vp,
    })
    .headless_runtime(vp, Env::new(true, 1.0));
    rt.frame(0.0);
    rt.pointer_move(40.0, 14.0);
    rt.frame(1.0 / 60.0);
    rt.frame(rt.help_delay + 0.1);
    let (shown, rect) = rt.help_tooltip().expect("tooltip");
    (shown.to_owned(), rect)
}

#[test]
fn wrappable_breaks_long_text_safely_and_clamps_rendered_tooltips() {
    for unchanged in [
        "",
        "a.txt",
        "report.pdf\n2026-11-12 09:00",
        "Quarterly Financial Summary.pdf",
        "long-hyphen-name-that-wraps.txt",
    ] {
        assert!(matches!(wrappable(unchanged), Cow::Borrowed(s) if s == unchanged));
    }

    let wrapped = wrappable(UNBROKEN_240);
    assert!(matches!(wrapped, Cow::Owned(_)) && strip_zwsp(&wrapped) == UNBROKEN_240);
    assert!(wrapped.contains("_\u{200B}") && !wrapped.contains("\u{200B}\u{200B}"));
    assert!(matches!(wrappable(&wrapped), Cow::Borrowed(_)));

    let solid = format!("{}_END.txt", "a".repeat(80));
    let ws = wrappable(&solid);
    assert!(
        strip_zwsp(&ws) == solid
            && ws.contains("a\u{200B}a")
            && matches!(wrappable(&ws), Cow::Borrowed(_))
    );

    let with_date = format!("{UNBROKEN_240}\n2026-11-12 09:00");
    let lines: Vec<_> = wrappable(&with_date)
        .split('\n')
        .map(str::to_owned)
        .collect();
    assert!(
        lines.len() == 2 && strip_zwsp(&lines[0]) == UNBROKEN_240 && lines[1] == "2026-11-12 09:00"
    );

    for case in [
        format!("{}.txt", "e\u{0301}".repeat(40)),
        format!("{}.txt", "👨\u{200D}👩\u{200D}👧\u{200D}👦".repeat(30)),
        format!("{}_END.txt", "漢字かなカナ".repeat(20)),
    ] {
        let out = wrappable(&case);
        assert!(
            strip_zwsp(&out) == case
                && !out.contains("e\u{200B}\u{0301}")
                && !out.contains("\u{200D}\u{200B}")
                && !out.contains("\u{200B}\u{200D}")
        );
    }

    // Rendered tooltips: ZWSP has zero advance; wrapped long text stays inside viewport.
    let font = Look::fallback(true).kit.ty.ui_compact;
    let (plain, with_zwsp) = ("alpha_beta_gamma", "alpha_\u{200B}beta_\u{200B}gamma");
    assert_eq!(
        rune::text::advance(plain, font),
        rune::text::advance(with_zwsp, font)
    );
    let (_, plain_r) = render_tooltip(plain, (1200.0, 760.0));
    assert_eq!(plain_r, render_tooltip(with_zwsp, (1200.0, 760.0)).1);
    assert!(render_tooltip(UNBROKEN_240, (1200.0, 760.0)).1[2] > 1200.0);

    let (shown, rect) = render_tooltip(&wrappable(UNBROKEN_240), (1200.0, 760.0));
    assert!(
        strip_zwsp(&shown) == UNBROKEN_240
            && rect[0] >= 4.0
            && rect[0] + rect[2] <= 1196.5
            && rect[2] <= 441.0
            && rect[3] > plain_r[3] * 2.0
    );

    let solid2 = format!("{}_END.txt", "w".repeat(232));
    let (shown, r) = render_tooltip(&wrappable(&solid2), (400.0, 300.0));
    assert!(
        strip_zwsp(&shown) == solid2
            && r[0] >= 4.0
            && r[0] + r[2] <= 396.5
            && r[3] > plain_r[3] * 2.0
    );
}

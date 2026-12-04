// SPDX-License-Identifier: MIT

mod runtime;
mod tooltip;

use strata_kit::look::Look;
use unicode_segmentation::UnicodeSegmentation;

use super::caption::{CaptionCache, Cut, cut, cut_drawn};
use super::metrics::TileMetrics;

const LONG: &str = "2026-10-07-release-candidate-build-final-v3-with-a-very-long-tail.tar.gz";

fn wrapped_lines(text: &str, font: rune::TextStyle, width: f32) -> Vec<String> {
    let mut ts = rune::text::TextSystem::default();
    ts.layout_rich_with(
        text,
        &[],
        font,
        1.0,
        Some(width),
        rune::text::RichLayoutOptions::new().wrap_anywhere(),
    )
    .lines()
    .map(|l| text[l.text_range()].replace('\u{200B}', ""))
    .collect()
}

#[test]
fn tile_metrics_caption_cache_graphemes_and_wrapping() {
    let _guard = rune::text::with_fonts(&[], ("Inter", "ui-monospace"));
    let look = Look::fallback(false);
    let font = look.kit.ty.ui_compact;
    let max_h = 2.0 * strata_kit::typography::line_of(font) + 0.5;

    assert_eq!(TileMetrics::new(&look, 8.0, 2, true).slot, 32.0);
    assert_eq!(TileMetrics::new(&look, 999.0, 2, true).slot, 256.0);
    assert_eq!(TileMetrics::new(&look, f32::NAN, 2, true).slot, 64.0);

    let short = cut("notes.md", font, 100.0, 2);
    let long = cut(LONG, font, 100.0, 2);
    assert!(!short.cut && &*short.text == "notes.md");
    assert!(
        long.cut
            && long.text.starts_with("2026")
            && long.text.ends_with(".tar.gz")
            && long.size.1 <= max_h
    );
    assert!(cut(LONG, font, 100.0, 1).text.chars().count() < long.text.chars().count());

    // Cache parity & bounded eviction.
    let cache = CaptionCache::default();
    for name in [
        "short.txt",
        "file with   multiple spaces (copy).txt",
        "🚀🌟_photo_2026.webp",
    ] {
        assert_eq!(cache.get(name, font, 88.0, 2), cut(name, font, 88.0, 2));
    }
    for i in 0..9_000 {
        cache.get(&format!("file-{i}.txt"), font, 100.0, 2);
    }
    assert!(cache.len() <= 2 * 4096);

    // Never splits grapheme clusters; trims whitespace adjacent to ellipsis.
    let family = "\u{1F469}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";
    let name = format!(
        "{}{family}{family}{}.txt",
        "e\u{301}".repeat(20),
        "e\u{301}".repeat(20)
    );
    let whole: Vec<&str> = name.graphemes(true).collect();
    for width in [60.0, 100.0, 140.0] {
        let c = cut(&name, font, width, 2);
        assert!(c.cut);
        let (h, t) = c.text.split_once('…').unwrap();
        let (hg, tg): (Vec<_>, Vec<_>) = (h.graphemes(true).collect(), t.graphemes(true).collect());
        assert!(hg == whole[..hg.len()] && tg == whole[whole.len() - tg.len()..]);
    }
    let spaced = cut("file with   multiple spaces (copy) [v2].txt", font, 80.0, 2);
    let (h, t) = spaced.text.split_once('…').unwrap();
    assert!(
        !h.chars().last().is_some_and(char::is_whitespace)
            && !t.chars().next().is_some_and(char::is_whitespace)
    );

    // Extension preservation, dotfiles, archives, unbroken strings, and match highlights across ZWSP.
    for (sample, exp_tail) in [
        ("photograph.svg", ".svg"),
        (".eslintrc.json", ".json"),
        ("archive.tar.gz", ".gz"),
    ] {
        let d = cut_drawn(sample, font, rune::text::advance(sample, font) - 8.0, 2);
        let lines = wrapped_lines(&d.display, font, d.cut.size.0);
        assert!(
            lines.len() == 2 && lines[1].ends_with(exp_tail),
            "{sample}: {lines:?}"
        );
    }
    let dot = cut_drawn(".gitignore", font, 48.0, 2);
    assert!(!dot.display.starts_with('\u{200B}') && dot.cut.size.1 <= max_h);
    let unbroken = cut_drawn(&"a".repeat(60), font, 88.0, 2);
    assert!(unbroken.cut.cut && unbroken.cut.size.0 <= 88.5 && unbroken.cut.size.1 <= max_h);

    let sample = "sample_icon.svg";
    let d = cut_drawn(sample, font, rune::text::advance(sample, font) - 10.0, 2);
    let spans = d.spans(
        sample,
        crate::collection::element::NameMatches::new([7..11, 11..15]),
        &look,
    );
    assert_eq!(spans.len(), 1);
    assert_eq!(
        &d.display[spans[0].start as usize..spans[0].end as usize],
        "icon.svg"
    );
}

#[test]
fn tile_hit_regions_hover_and_autoscroll_background() {
    use crate::collection::element::{
        Ctx, Hit, PointerInput, PointerPhase, Region, RowCx, RowState,
    };
    use crate::collection::selection::Selection;
    use crate::contract::{Entry, EntryId, EntryKind, Point, Rect, UniformRows};
    use crate::scroll::AutoscrollSettings;
    use rune::PointerButton;

    let src = crate::contract::ListSource::new(Vec::new());
    let geo = UniformRows::new(0, 20.0, 100.0);
    let mut sel = Selection::new();
    let cx = Ctx::new(&src, &geo, Rect::default(), 0.0, &mut sel);
    let s = AutoscrollSettings::default();
    let bg = |index, region| {
        let i = PointerInput::new(
            PointerPhase::Down,
            PointerButton::Middle,
            Point::default(),
            Hit { index, region },
        );
        super::autoscroll_background(&i, &cx, &s)
    };
    assert!(bg(None, Region::Gutter) && bg(Some(3), Region::Gutter));
    assert!(!bg(Some(3), Region::Content) && !bg(Some(3), Region::Name));

    let look = Look::fallback(false);
    let entry = Entry::new(EntryId::new(1), "a.txt", EntryKind::File, "");
    let rcx = |hover_live, selected| RowCx {
        index: 0,
        entry,
        state: RowState {
            selected,
            ..RowState::default()
        },
        look: &look,
        scope: "grid",
        hover_live,
    };
    for selected in [false, true] {
        assert!(super::tile::frame_look(&rcx(true, selected)).2.is_some());
        assert!(super::tile::frame_look(&rcx(false, selected)).2.is_none());
    }
    assert!(super::tile::name_look(&rcx(true, false)).2.is_some());
    assert!(super::tile::name_look(&rcx(false, false)).2.is_none());

    let m = TileMetrics::new(&look, 64.0, 2, true);
    let c = Cut {
        text: "a".into(),
        cut: false,
        size: (8.0, m.name_line),
    };
    let y = m.details_top_for(&c) + m.details_line / 2.0;
    let wide = 10.0 * m.min_cell;
    assert_eq!(
        super::regions::region(&m, m.min_cell, &c, wide, Point::new(m.min_cell / 2.0, y)),
        Region::Content
    );
    assert_eq!(
        super::regions::region(&m, m.min_cell, &c, wide, Point::new(m.margin / 2.0, y)),
        Region::Gutter
    );
    assert_eq!(
        super::regions::region(
            &m,
            m.min_cell,
            &c,
            wide,
            Point::new(m.min_cell / 2.0, m.details_top() + m.details_line / 2.0)
        ),
        Region::Gutter
    );
}

// SPDX-License-Identifier: MIT

//! Tile metrics and the caption cut, measured in Rune's own fonts.

mod perf;
mod runtime;
mod tooltip;

use strata_kit::look::Look;

use super::caption::{CaptionCache, cut, cut_drawn};
use super::metrics::TileMetrics;

const LONG: &str = "2026-10-07-release-candidate-build-final-v3-with-a-very-long-tail.tar.gz";

#[test]
fn sizes_off_the_ladder_are_held_to_its_ends() {
    let look = Look::fallback(false);
    assert_eq!(TileMetrics::new(&look, 8.0, 2, true).slot, 32.0);
    assert_eq!(TileMetrics::new(&look, 999.0, 2, true).slot, 256.0);
    assert_eq!(TileMetrics::new(&look, f32::NAN, 2, true).slot, 64.0);
}

#[test]
fn a_name_that_fits_is_whole_and_a_long_one_keeps_both_ends() {
    let font = Look::fallback(false).kit.ty.ui_compact;
    let short = cut("notes.md", font, 100.0, 2);
    assert!(!short.cut);
    assert_eq!(&*short.text, "notes.md");
    let long = cut(LONG, font, 100.0, 2);
    assert!(long.cut);
    assert!(long.text.contains('…'));
    assert!(long.text.starts_with("2026"));
    assert!(
        long.text.ends_with(".tar.gz"),
        "the end that tells names apart stays"
    );
    let line = strata_kit::typography::line_of(font);
    assert!(long.size.1 <= 2.0 * line + 0.5, "it fits its two lines");
    // One line holds less of it.
    let one = cut(LONG, font, 100.0, 1);
    assert!(one.text.chars().count() < long.text.chars().count());
}

#[test]
fn the_caption_cache_stays_bounded() {
    let cache = CaptionCache::default();
    let font = Look::fallback(false).kit.ty.ui_compact;
    for i in 0..10_000 {
        cache.get(&format!("file-{i}.txt"), font, 100.0, 2);
    }
    assert!(cache.len() <= 2 * 4096);
    let a = cache.get("file-9999.txt", font, 100.0, 2);
    assert_eq!(&*a.text, "file-9999.txt", "a recent cut is still there");
}

#[test]
fn a_middle_press_autoscrolls_from_no_tile_or_a_tiles_blank_space_only() {
    use crate::collection::element::{Ctx, Hit, PointerInput, PointerPhase, Region};
    use crate::collection::selection::Selection;
    use crate::contract::{Point, Rect, UniformRows};
    use crate::scroll::AutoscrollSettings;
    use rune::{Mods, PointerButton};

    let src = crate::contract::ListSource::new(Vec::new());
    let geometry = UniformRows::new(0, 20.0, 100.0);
    let mut sel = Selection::new();
    let cx = Ctx::new(&src, &geometry, Rect::default(), 0.0, &mut sel);
    let press = |index, region| PointerInput {
        phase: PointerPhase::Down,
        button: PointerButton::Middle,
        point: Point::default(),
        window: Point::default(),
        travel: Point::default(),
        hit: Hit { index, region },
        mods: Mods::default(),
        clicks: 1,
        cancelled: false,
        now: 0.0,
    };
    let s = AutoscrollSettings::default();
    let bg = |index, region| super::autoscroll_background(&press(index, region), &cx, &s);
    assert!(bg(None, Region::Gutter), "no tile");
    assert!(bg(Some(3), Region::Gutter), "a tile's blank space");
    assert!(!bg(Some(3), Region::Content), "its thumbnail");
    assert!(!bg(Some(3), Region::Name), "its name");
}

#[test]
fn a_tile_shows_no_hover_in_keyboard_mode() {
    use crate::collection::element::{RowCx, RowState};
    use crate::contract::{Entry, EntryId, EntryKind};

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
        assert!(
            super::tile::frame_look(&rcx(true, selected)).2.is_some(),
            "{selected}"
        );
        assert!(
            super::tile::frame_look(&rcx(false, selected)).2.is_none(),
            "{selected}"
        );
    }
    assert!(super::tile::name_look(&rcx(true, false)).2.is_some());
    assert!(super::tile::name_look(&rcx(false, false)).2.is_none());
}

#[test]
fn a_cut_never_splits_a_grapheme_cluster() {
    use unicode_segmentation::UnicodeSegmentation;

    let font = Look::fallback(false).kit.ty.ui_compact;
    let combining = "e\u{301}".repeat(30);
    let family = "\u{1F469}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";
    let name = format!("{combining}{family}{family}{family}{combining}.txt");
    let whole: Vec<&str> = name.graphemes(true).collect();
    let mut cuts = 0;
    for width in (40..240).step_by(3) {
        let c = cut(&name, font, width as f32, 2);
        if !c.cut {
            continue;
        }
        cuts += 1;
        let (head, tail) = c.text.split_once('…').expect("an ellipsis");
        let head: Vec<&str> = head.graphemes(true).collect();
        let tail: Vec<&str> = tail.graphemes(true).collect();
        assert_eq!(head, whole[..head.len()], "the head at {width}: {}", c.text);
        assert_eq!(
            tail,
            whole[whole.len() - tail.len()..],
            "the tail at {width}: {}",
            c.text
        );
    }
    assert!(cuts > 10, "the name was cut at most widths");
}

#[test]
fn a_long_details_line_hits_only_inside_the_card() {
    use super::caption::Cut;
    use crate::collection::element::Region;
    use crate::contract::Point;

    let look = Look::fallback(false);
    let m = TileMetrics::new(&look, 64.0, 2, true);
    let cell_w = m.min_cell;
    let cut = Cut {
        text: "a".into(),
        cut: false,
        size: (8.0, m.name_line),
    };
    let y = m.details_top_for(&cut) + m.details_line / 2.0;
    let wide = 10.0 * cell_w;
    assert_eq!(
        super::regions::region(&m, cell_w, &cut, wide, Point::new(cell_w / 2.0, y)),
        Region::Content
    );
    assert_eq!(
        super::regions::region(&m, cell_w, &cut, wide, Point::new(m.margin / 2.0, y)),
        Region::Gutter,
        "the tile's margin"
    );
    assert_eq!(
        super::regions::region(
            &m,
            cell_w,
            &cut,
            wide,
            Point::new(cell_w / 2.0, m.details_top() + m.details_line / 2.0)
        ),
        Region::Gutter,
        "the unused second-line slack below a one-line tile's details"
    );
}

#[test]
fn caption_cache_with_hint_matches_unseeded_cut() {
    let look = Look::fallback(false);
    let font = look.kit.ty.ui_compact;
    let width = 88.0;
    let cache = super::caption::CaptionCache::default();
    let names = [
        "short.txt",
        "img_000c1kfnxj_031226.jpeg",
        "img_0020s0d7fp6v_079870.jpg",
        "very_long_filename_with_many_segments_0123456789_archive.tar.gz",
        "file with   multiple spaces (copy) [v2].txt",
        "sample_icon.svg",
        "WWWWWWWWWWWWWWWWWWWWWWWWWW.png",
        "iiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiiii.png",
        "🚀🌟🔥🎉_photoshoot_final_version_2026_11_22.webp",
    ];
    for name in names {
        let cached = cache.get(name, font, width, 2);
        let exact = super::caption::cut(name, font, width, 2);
        assert_eq!(cached, exact, "hinted cut differed for {name:?}");
    }
}

fn wrapped_lines(text: &str, font: rune::TextStyle, width: f32) -> Vec<String> {
    let mut ts = rune::text::TextSystem::default();
    let layout = ts.layout_rich_with(
        text,
        &[],
        font,
        1.0,
        Some(width),
        rune::text::RichLayoutOptions::new().wrap_anywhere(),
    );
    layout
        .lines()
        .map(|line| {
            let r = line.text_range();
            text[r].replace('\u{200B}', "")
        })
        .collect()
}

#[test]
fn two_line_captions_keep_short_extensions_intact_instead_of_splitting_mid_extension() {
    let _guard = rune::text::with_fonts(&[], ("Inter", "ui-monospace"));
    let look = Look::fallback(false);
    let font = look.kit.ty.ui_compact;
    let m = TileMetrics::new(&look, 64.0, 2, false);
    let full_w = rune::text::advance("sample_icon.svg", font);

    // Across widths where `sample_icon.svg` wraps onto 2 lines (including the 64px tile width
    // and widths just below its single-line advance), `.svg` must never be split as `.s` / `vg`.
    let tile_w = m.caption_width(m.min_cell);
    let widths = [
        tile_w,
        (full_w - 4.0).max(40.0),
        (full_w - 10.0).max(40.0),
        (full_w - 20.0).max(40.0),
        60.0,
    ];
    let mut saw_two_lines = false;
    for width in widths {
        let drawn = cut_drawn("sample_icon.svg", font, width, 2);
        let lines_at_w = wrapped_lines(&drawn.display, font, width);
        let lines_at_box = wrapped_lines(&drawn.display, font, drawn.cut.size.0);
        assert_eq!(
            lines_at_w, lines_at_box,
            "tile box width must wrap identically to caption_w at {width}"
        );
        assert!(lines_at_w.len() <= 2, "at {width}: {lines_at_w:?}");
        if lines_at_w.len() == 2 {
            saw_two_lines = true;
            assert!(
                lines_at_w[1].ends_with(".svg"),
                "`.svg` must stay intact on line 2 at {width}, got {lines_at_w:?}"
            );
        }
    }
    assert!(
        saw_two_lines,
        "expected `sample_icon.svg` to wrap onto 2 lines at narrower widths"
    );

    // Even without an underscore or space, a stem + short extension breaks before `.svg` rather
    // than splitting `.svg` across lines.
    let single_word = "photograph.svg";
    let sw_w = rune::text::advance(single_word, font);
    let drawn = cut_drawn(single_word, font, sw_w - 6.0, 2);
    let lines = wrapped_lines(&drawn.display, font, drawn.cut.size.0);
    assert_eq!(lines, vec!["photograph", ".svg"]);
}

#[test]
fn middle_truncation_trims_whitespace_adjacent_to_ellipsis() {
    let _guard = rune::text::with_fonts(&[], ("Inter", "ui-monospace"));
    let font = Look::fallback(false).kit.ty.ui_compact;
    let names = [
        "file with   multiple spaces (copy) [v2].txt",
        "alpha     beta     gamma     delta     epsilon.txt",
        "leading   spaces   middle   spaces   trailing   spaces.md",
    ];
    for name in names {
        let mut saw_cut = false;
        for width in (50..160).step_by(4) {
            let c = cut(name, font, width as f32, 2);
            if !c.cut {
                continue;
            }
            saw_cut = true;
            let (head, tail) = c.text.split_once('…').expect("ellipsis in cut caption");
            assert!(
                !head.chars().last().is_some_and(char::is_whitespace),
                "trailing whitespace before ellipsis in {name:?} at {width}: {:?}",
                c.text
            );
            assert!(
                !tail.chars().next().is_some_and(char::is_whitespace),
                "leading whitespace after ellipsis in {name:?} at {width}: {:?}",
                c.text
            );
        }
        assert!(saw_cut, "expected {name:?} to truncate at tested widths");
    }
}

#[test]
fn caption_wrapping_handles_dotfiles_multidots_unbroken_unicode_and_spaces() {
    let _guard = rune::text::with_fonts(&[], ("Inter", "ui-monospace"));
    let look = Look::fallback(false);
    let font = look.kit.ty.ui_compact;
    let line = strata_kit::typography::line_of(font);

    // Dotfiles never break before their leading `.`.
    let dot = cut_drawn(".gitignore", font, 48.0, 2);
    assert!(!dot.display.starts_with('\u{200B}'));
    assert!(dot.cut.size.1 <= 2.0 * line + 0.5);

    // Multi-dot dotfiles break before the extension dot, never before the leading dot.
    let eslint = ".eslintrc.json";
    let eslint_w = rune::text::advance(eslint, font);
    let eslint_drawn = cut_drawn(eslint, font, eslint_w - 8.0, 2);
    let eslint_lines = wrapped_lines(&eslint_drawn.display, font, eslint_drawn.cut.size.0);
    assert_eq!(eslint_lines, vec![".eslintrc", ".json"]);

    // Multi-dot archive breaks cleanly before `.tar` or `.gz`.
    let archive = "archive.tar.gz";
    let archive_w = rune::text::advance(archive, font);
    let archive_drawn = cut_drawn(archive, font, archive_w - 8.0, 2);
    let archive_lines = wrapped_lines(&archive_drawn.display, font, archive_drawn.cut.size.0);
    assert!(archive_lines.len() == 2);
    assert!(
        archive_lines[1] == ".gz" || archive_lines[1] == ".tar.gz",
        "expected clean multi-dot wrap, got {archive_lines:?}"
    );

    // Long unbroken token without separators still wraps cleanly across 2 lines without overflow.
    let unbroken = "a".repeat(60);
    let unbroken_drawn = cut_drawn(&unbroken, font, 88.0, 2);
    assert!(unbroken_drawn.cut.cut);
    assert!(unbroken_drawn.cut.size.0 <= 88.5);
    assert!(unbroken_drawn.cut.size.1 <= 2.0 * line + 0.5);

    // Pure-space and punctuation edge cases never panic or leave whitespace hugging `…`.
    for weird in [
        " ".repeat(40),
        format!("{}tail.txt", " ".repeat(30)),
        format!("head{}", " ".repeat(30)),
        "foo..bar".into(),
        "foo.".into(),
    ] {
        let drawn = cut_drawn(&weird, font, 60.0, 2);
        assert!(drawn.cut.size.1 <= 2.0 * line + 0.5, "for {weird:?}");
        if let Some((head, tail)) = drawn.cut.text.split_once('…') {
            assert!(!head.chars().last().is_some_and(char::is_whitespace));
            assert!(!tail.chars().next().is_some_and(char::is_whitespace));
        }
    }

    // Multi-byte UTF-8 and combining-mark filenames wrap cleanly across 2 lines without splitting
    // grapheme clusters or the `.svg` extension.
    let accented = "cafe\u{0301}_u\u{0308}ber_icon.svg";
    let accented_w = rune::text::advance(accented, font);
    let accented_drawn = cut_drawn(accented, font, accented_w - 8.0, 2);
    let accented_lines = wrapped_lines(&accented_drawn.display, font, accented_drawn.cut.size.0);
    assert_eq!(accented_lines.len(), 2, "got {accented_lines:?}");
    assert!(
        accented_lines[1].ends_with(".svg"),
        "expected `.svg` intact in Unicode filename, got {accented_lines:?}"
    );

    // Emoji filename truncates cleanly within 2 lines without splitting grapheme clusters or `.svg`.
    let emoji = "🚀🌟_photoshoot_final.svg";
    let emoji_w = rune::text::advance(emoji, font);
    let emoji_drawn = cut_drawn(emoji, font, emoji_w - 12.0, 2);
    assert!(emoji_drawn.cut.size.1 <= 2.0 * line + 0.5);
    assert!(
        emoji_drawn.cut.text.ends_with(".svg"),
        "expected `.svg` intact in emoji filename, got {:?}",
        emoji_drawn.cut.text
    );

    // Match highlights map accurately across inserted zero-width break opportunities.
    let name = "sample_icon.svg";
    let full_w = rune::text::advance(name, font);
    let drawn = cut_drawn(name, font, full_w - 10.0, 2);
    let matches = crate::collection::element::NameMatches::new([7..11, 11..15]);
    let spans = drawn.spans(name, matches, &look);
    assert_eq!(spans.len(), 1, "adjacent ranges merge on display text");
    assert_eq!(
        &drawn.display[spans[0].start as usize..spans[0].end as usize],
        "icon.svg"
    );
}

#[test]
fn flush_thumbs_returns_false_when_visible_entries_have_no_thumbnails() {
    use super::{IconsGrid, IconsGridState, IconsParts};
    use crate::collection::element::{Collection, CollectionState};
    use crate::contract::{EntryId, EntryKind, ListEntry, ListSource};
    use crate::thumbnails::{Settings, ThumbnailStore, ViewerId};

    struct Host {
        source: ListSource,
        collection: CollectionState,
        grid: IconsGridState,
        look: Look,
        store: ThumbnailStore,
        viewer: ViewerId,
    }

    let entries = (1..=20)
        .map(|i| ListEntry::new(EntryId::new(i), format!("dir-{i}"), EntryKind::Folder, ""))
        .collect();
    let mut store = ThumbnailStore::new(Settings::default());
    let viewer = store.viewer();
    let mut host = Host {
        source: ListSource::new(entries),
        collection: CollectionState::new(),
        grid: IconsGridState::new(),
        look: Look::fallback(false),
        store,
        viewer,
    };
    host.grid.size.set(Some(64.0));
    host.grid.pending_thumbs = Some(0..20);

    let grid = IconsGrid::new(
        "grid",
        |_s: &Host| {
            Collection::new(
                "grid",
                |s: &Host| (&s.source, &s.collection),
                |s: &mut Host| (&s.source, &mut s.collection),
                |s: &Host| &s.look,
                |_s: &Host| 1,
            )
        },
        |s: &Host| IconsParts {
            source: &s.source,
            collection: &s.collection,
            grid: &s.grid,
            size: 64.0,
            listing: 1,
            look: &s.look,
            thumbs: Some((&s.store, s.viewer)),
        },
        |s: &mut Host| &mut s.grid,
    )
    .thumbs_mut(|s: &mut Host| Some((&mut s.store, s.viewer, &s.source)));

    let mut tx = rune::Tx::default();
    assert!(
        !grid.poll(&mut host, &mut tx),
        "flushing deferred thumbs for folders with no thumbnails should not force a view rebuild"
    );
    assert!(host.grid.pending_thumbs.is_none());
}

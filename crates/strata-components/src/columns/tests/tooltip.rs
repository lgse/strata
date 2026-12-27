// SPDX-License-Identifier: MIT

use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;

use rune::{Cx, Env, Runtime, Tx, col, el};
use strata_kit::look::Look;

use super::super::keys::BADGE;
use super::super::*;
use crate::collection::element::{
    Ctx, Flow, ICON, LABEL, NameMatches, PointerController, PointerInput, PointerPhase, Region,
    RowMarks, Slot,
};
use crate::collection::selection::Listing;
use crate::contract::{EntryId, EntryKind, EntrySource, ListEntry, ListSource};
use crate::scroll::Autoscroll;

const LONG_NAME: &str = "extremely-long-column-filename-that-must-truncate-in-standard-width.txt";
const LONG_FOLDER: &str = "extremely-long-column-folder-name-that-must-truncate-in-standard-width";
const LONG_UNBROKEN: &str = "averylongunbrokenfilenamethatmusttruncateandwrapinstandardwidth.txt";

struct Sources {
    list: ListSource,
    date: Option<String>,
    badge: Option<String>,
    version: u64,
}

impl ColumnSources for Sources {
    fn len(&self) -> usize {
        1
    }
    fn source(&self, _: usize) -> &dyn EntrySource {
        &self.list
    }
    fn version(&self, _: usize) -> u64 {
        1
    }
    fn title(&self, _: usize) -> &str {
        "Folder"
    }
    fn open_child(&self, _: usize) -> Option<EntryId> {
        None
    }
    fn badge(&self, _: usize, _: usize) -> Option<Cow<'_, str>> {
        self.badge.as_deref().map(Cow::Borrowed)
    }
    fn tooltip_version(&self, _: usize, _: usize) -> u64 {
        self.version
    }
    fn tooltip(&self, _: usize, index: usize) -> Option<Cow<'_, str>> {
        let date = self.date.as_deref()?;
        Some(Cow::Owned(format!(
            "{}\n{date}",
            self.list.entry(index).name
        )))
    }
}

struct Host {
    sources: Sources,
    columns: ColumnsState,
    look: Look,
    marks: RowMarks,
    renaming: Option<EntryId>,
    icon: Option<f32>,
}

fn view_of(s: &Host) -> ColumnsView<Host> {
    let mut cv = ColumnsView::new(
        |s: &Host| ColumnsParts {
            sources: &s.sources,
            state: &s.columns,
            look: &s.look,
        },
        |s: &mut Host| ColumnsPartsMut {
            sources: &s.sources,
            state: &mut s.columns,
            look: &s.look,
        },
    )
    .marks(|s: &Host, _, _| s.marks)
    .collection(|_, _, c| {
        c.rename(
            |s: &Host| s.renaming,
            Slot::pure(|_, _| el().key("rename-editor").w(120.0).h(20.0)),
        )
    });
    if let Some(px) = s.icon {
        cv = cv.row_icon_size(move |_, _| px);
    }
    cv
}

fn runtime(entries: Vec<ListEntry>, date: Option<&str>, badge: Option<&str>) -> Runtime<Host> {
    let look = Look::fallback(false);
    let list = ListSource::new(entries);
    let mut columns = ColumnsState::new("t", Autoscroll::new());
    columns.push(
        Opening::new(&list, Listing::Complete),
        Focus::No,
        &look,
        &mut Tx::default(),
    );
    let host = Host {
        sources: Sources {
            list,
            date: date.map(str::to_owned),
            badge: badge.map(str::to_owned),
            version: 1,
        },
        columns,
        look,
        marks: RowMarks::default(),
        renaming: None,
        icon: None,
    };
    let mut rt = Runtime::new(
        host,
        |s: &Host, cx: &mut Cx<Host>| col().size(340.0, 300.0).child(view_of(s).build(s, cx)),
        (340.0, 300.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    rt
}

fn hover_at(rt: &mut Runtime<Host>, x: f32, y: f32) -> Option<String> {
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    rt.frame(crate::tooltip::ENTRY_DELAY_SECS + 0.1);
    rt.help_tooltip().map(|(text, _)| text.to_owned())
}

fn rect_of(rt: &Runtime<Host>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap()
        .rect
}

fn part_mid(rt: &Runtime<Host>, row: &str, part: &str) -> (f32, f32) {
    let needle = format!("/{row}/");
    let r = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(part) && e.path.contains(&needle))
        .unwrap()
        .rect;
    (r[0] + r[2] * 0.5, r[1] + r[3] * 0.5)
}

fn hover_row(rt: &mut Runtime<Host>, row: &str) -> Option<String> {
    let r = rect_of(rt, row);
    hover_at(rt, r[0] + r[2] * 0.5, r[1] + r[3] * 0.5)
}

#[test]
fn columns_tooltips_updates_regions_widening_and_suppression() {
    // Dated tooltip: live version updates, drag/peek/rename/keyboard/wheel suppression.
    let mut rt = runtime(
        vec![
            ListEntry::new(EntryId::new(1), "short.txt", EntryKind::File, ""),
            ListEntry::new(EntryId::new(2), LONG_NAME, EntryKind::File, ""),
        ],
        Some("2026-11-12 09:00"),
        None,
    );
    let r1 = rect_of(&rt, "row-1");
    rt.pointer_move(r1[0] + r1[2] * 0.5, r1[1] + r1[3] * 0.5);
    rt.frame(1.0 / 60.0);
    rt.frame(rt.help_delay + 0.1);
    assert_eq!(
        rt.help_tooltip(),
        None,
        "columns row waits 900 ms before opening"
    );
    rt.frame(crate::tooltip::ENTRY_DELAY_SECS);
    assert_eq!(
        rt.help_tooltip().map(|(t, _)| t),
        Some("short.txt\n2026-11-12 09:00")
    );
    rt.state.sources.date = Some("Nov 12, 2026".into());
    rt.state.sources.version = 2;
    rt.frame(1.0 / 60.0);
    assert_eq!(
        hover_row(&mut rt, "row-1").as_deref(),
        Some("short.txt\nNov 12, 2026")
    );

    for apply in [
        (|h: &mut Host| h.marks.dragging = true) as fn(&mut Host),
        |h| {
            h.marks.dragging = false;
            h.marks.peek_anchor = true;
        },
        |h| {
            h.marks.peek_anchor = false;
            h.renaming = Some(EntryId::new(1));
        },
    ] {
        apply(&mut rt.state);
        rt.frame(1.0 / 60.0);
        assert_eq!(hover_row(&mut rt, "row-1"), None);
    }
    rt.state.renaming = None;
    rt.frame(1.0 / 60.0);
    assert_eq!(
        hover_row(&mut rt, "row-1").as_deref(),
        Some("short.txt\nNov 12, 2026")
    );

    rt.update(|s, _| s.columns.column_mut(0).unwrap().collection.keyboard_moved());
    rt.frame(1.0 / 60.0);
    rt.frame(crate::tooltip::ENTRY_DELAY_SECS + 0.1);
    assert_eq!(rt.help_tooltip(), None);
    assert_eq!(
        hover_row(&mut rt, "row-2").as_deref(),
        Some(format!("{LONG_NAME}\nNov 12, 2026")).as_deref()
    );
    let r = rect_of(&rt, "row-2");
    rt.wheel_event(rune::WheelEvent::new(0.0, -60.0).at(r[0] + r[2] * 0.5, r[1] + r[3] * 0.5));
    rt.frame(1.0 / 60.0);
    rt.frame(crate::tooltip::ENTRY_DELAY_SECS + 0.1);
    assert_eq!(rt.help_tooltip(), None);

    // Dateless: truncated file covers icon+badge; truncated folder covers chevron; unbroken wraps; short none; widening clears.
    let mut rt = runtime(
        vec![
            ListEntry::new(EntryId::new(1), "short.txt", EntryKind::File, ""),
            ListEntry::new(EntryId::new(2), LONG_NAME, EntryKind::File, ""),
            ListEntry::new(EntryId::new(3), LONG_FOLDER, EntryKind::Folder, ""),
            ListEntry::new(EntryId::new(4), LONG_UNBROKEN, EntryKind::File, ""),
        ],
        None,
        Some("42 KB"),
    );
    assert_eq!(hover_row(&mut rt, "row-1"), None);
    let (icon_x, icon_y) = part_mid(&rt, "row-2", ICON);
    let (bx, by) = part_mid(&rt, "row-2", BADGE);
    assert_eq!(
        hover_at(&mut rt, icon_x, icon_y).as_deref(),
        Some(LONG_NAME)
    );
    assert_eq!(hover_at(&mut rt, bx, by).as_deref(), Some(LONG_NAME));
    let r3 = rect_of(&rt, "row-3");
    let inset = strata_kit::slots::collection::row_inset(&rt.state.look) + rt.state.look.space.xs;
    let (cx, cy) = (
        r3[0] + r3[2] - inset - rt.state.look.icon_size.sm * 0.5,
        r3[1] + r3[3] * 0.5,
    );
    assert_eq!(hover_at(&mut rt, cx, cy).as_deref(), Some(LONG_FOLDER));
    let (ux, uy) = part_mid(&rt, "row-4", ICON);
    assert_eq!(
        hover_at(&mut rt, ux, uy),
        Some(crate::tooltip::wrappable(LONG_UNBROKEN).into_owned())
    );

    rt.update(|s, _| s.columns.set_column_width(0, 800.0));
    rt.frame(1.0 / 60.0);
    let (wi, wy) = part_mid(&rt, "row-2", ICON);
    assert_eq!(hover_at(&mut rt, wi, wy), None);
}

/// Notes the part of the row each press lands on.
struct RegionSpy(Rc<Cell<Option<Region>>>);

impl PointerController for RegionSpy {
    fn pointer(&mut self, input: &PointerInput, _: &mut Ctx<'_>) -> Flow {
        if input.phase == PointerPhase::Down {
            self.0.set(Some(input.hit.region));
        }
        Flow::Handled
    }
}

#[test]
fn zoomed_icons_move_name_fit_truncation_tooltips_and_hit_regions() {
    let look = Look::fallback(false);
    let mut name = String::from("report");
    // Leaves room for a 16 point icon in the 300 point column, not for a 64 point one.
    while rune::text::advance(&name, look.kit.ty.ui_compact) < 225.0 {
        name.push('a');
    }
    let entry = ListEntry::new(EntryId::new(1), name.clone(), EntryKind::File, "");
    let mut rt = runtime(vec![entry], None, None);
    let fit = |s: &Host| {
        let parts = ColumnsParts {
            sources: &s.sources,
            state: &s.columns,
            look: &s.look,
        };
        let icon = view_of(s).sh.row_size(s).icon;
        super::super::fit::content_width(&parts, 0, icon)
    };
    let pressed = Rc::new(Cell::new(None));
    rt.state
        .columns
        .column_mut(0)
        .unwrap()
        .collection
        .controllers
        .pointer = Some(Box::new(RegionSpy(pressed.clone())));
    let press = |rt: &mut Runtime<Host>, x: f32| {
        let y = part_mid(rt, "row-1", ICON).1;
        rt.pointer_down(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        pressed.take()
    };
    let normal = fit(&rt.state);
    assert_eq!(hover_row(&mut rt, "row-1"), None);
    assert_eq!(press(&mut rt, 60.0), Some(Region::Name));

    // The icon alone changes: the row's memo must see it.
    rt.update(|s, _| s.icon = Some(64.0));
    rt.frame(1.0 / 60.0);
    assert_eq!(
        hover_row(&mut rt, "row-1"),
        Some(crate::tooltip::wrappable(&name).into_owned())
    );
    assert!((fit(&rt.state) - normal - (64.0 - look.icon_size.md)).abs() < 0.01);
    assert_eq!(press(&mut rt, 60.0), Some(Region::Content));
    assert_eq!(press(&mut rt, 120.0), Some(Region::Name));
}

fn sampled_text_offsets(rt: &Runtime<Host>, row: &str) -> (bool, Vec<usize>) {
    let needle = format!("/{row}/");
    let info = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(LABEL) && e.path.contains(&needle))
        .expect("row label element");
    let [x0, y0, w, h] = info.rect;
    let y = y0 + h * 0.5;
    let offsets = (1..32)
        .filter_map(|i| {
            let x = x0 + w * (i as f32 / 32.0);
            rt.text_offset_at(&info.path, x, y)
        })
        .collect();
    (info.text_cut, offsets)
}

#[test]
fn columns_row_labels_middle_ellipsize_keeping_extensions() {
    let mut rt = runtime(
        vec![
            ListEntry::new(EntryId::new(1), LONG_NAME, EntryKind::File, ""),
            ListEntry::new(EntryId::new(2), LONG_FOLDER, EntryKind::Folder, ""),
        ],
        None,
        None,
    );
    // Also exercise match highlight spans across middle-elided labels.
    rt.state.marks.name_matches = NameMatches::new([0..9, LONG_NAME.len() - 4..LONG_NAME.len()]);
    rt.frame(1.0 / 60.0);

    for (row, name, suffix_len) in [("row-1", LONG_NAME, 4), ("row-2", LONG_FOLDER, 5)] {
        let (cut, offsets) = sampled_text_offsets(&rt, row);
        assert!(cut, "{row} should truncate in standard column width");
        let has_prefix = offsets.iter().any(|&o| o > 0 && o < 16);
        let tail_start = name.len() - suffix_len;
        let has_suffix = offsets.iter().any(|&o| o >= tail_start && o < name.len());
        assert!(
            has_prefix && has_suffix,
            "{row} must middle-ellipsize to keep both prefix and suffix visible; offsets={offsets:?}"
        );
    }
}

#[test]
fn columns_subtle_badge_name_color_dimming_and_truncation_tooltip_math() {
    use strata_kit::icons::IconName;

    struct AnnHost {
        sources: Sources,
        columns: ColumnsState,
        look: Look,
        renaming: Option<EntryId>,
        subtle_ver: u64,
        show_subtle: bool,
        subtle_dot: bool,
        dimmed: Vec<u64>,
        tint_ver: u64,
        tint_active: bool,
    }

    let look = Look::fallback(false);
    let mut columns = ColumnsState::new("t", Autoscroll::new());
    let seed = ListSource::new(Vec::new());
    columns.push(
        Opening::new(&seed, Listing::Complete),
        Focus::No,
        &look,
        &mut Tx::default(),
    );
    columns.set_column_width(0, 220.0);
    let col_w = columns.drawn_width(
        0,
        columns.column(0).unwrap(),
        super::super::width::scale(&look),
    );
    let trailing = crate::collection::element::row_trailing_inset(
        &look,
        Some(crate::scroll::BarLook::column(&look)),
        false,
    );
    let row_chrome = strata_kit::slots::collection::row_inset(&look)
        + trailing
        + 2.0 * look.space.xs
        + look.icon_size.md
        + look.space.sm;
    let chevron = look.space.sm + look.icon_size.sm;
    let room_plain = col_w - row_chrome - chevron;
    let room_with_subtle = room_plain - (look.icon_size.sm + look.space.xs);
    // Construct a folder name whose advance falls strictly between room_with_subtle and room_plain.
    let mut border_name = String::from("repo");
    while rune::text::advance(&border_name, look.kit.ty.ui_compact) <= room_with_subtle + 2.0 {
        border_name.push('a');
    }
    assert!(
        rune::text::advance(&border_name, look.kit.ty.ui_compact) < room_plain - 1.0,
        "border name must fit without subtle badge and truncate with it"
    );

    let entries = vec![
        ListEntry::new(EntryId::new(1), border_name.clone(), EntryKind::Folder, ""),
        {
            let mut e = ListEntry::new(EntryId::new(2), ".hidden_repo", EntryKind::Folder, "");
            e.hidden = true;
            e
        },
        ListEntry::new(EntryId::new(3), "selected_repo", EntryKind::Folder, ""),
    ];
    let list = ListSource::new(entries);
    columns
        .column_mut(0)
        .unwrap()
        .collection
        .selection
        .select_only(&list, 2);

    let host = AnnHost {
        sources: Sources {
            list,
            date: None,
            badge: None,
            version: 1,
        },
        columns,
        look,
        renaming: None,
        subtle_ver: 1,
        show_subtle: false,
        subtle_dot: false,
        dimmed: vec![2],
        tint_ver: 1,
        tint_active: true,
    };
    let mut rt = Runtime::new(
        host,
        |s: &AnnHost, cx: &mut Cx<AnnHost>| {
            let cv = ColumnsView::new(
                |s: &AnnHost| ColumnsParts {
                    sources: &s.sources,
                    state: &s.columns,
                    look: &s.look,
                },
                |s: &mut AnnHost| ColumnsPartsMut {
                    sources: &s.sources,
                    state: &mut s.columns,
                    look: &s.look,
                },
            )
            .marks(|s: &AnnHost, _, id| RowMarks {
                dimmed: s.dimmed.contains(&id.get()),
                ..RowMarks::default()
            })
            .name_color(
                |s: &AnnHost, depth, _| {
                    if depth == 0 { s.tint_ver } else { 0 }
                },
                |s: &AnnHost, depth, rcx| {
                    (s.tint_active && depth == 0 && matches!(rcx.entry.id.get(), 1 | 3))
                        .then_some(rcx.look.kit.c.warning.fg)
                },
            )
            .subtle_badge(
                |s: &AnnHost, _, _| s.subtle_ver,
                |s: &AnnHost, _, rcx| {
                    s.show_subtle.then(|| SubtleBadge {
                        icon: Some(rcx.look.icon(IconName::GitBranch)),
                        dot: s.subtle_dot,
                        color: None,
                    })
                },
            )
            .collection(|_, _, c| {
                c.rename(
                    |s: &AnnHost| s.renaming,
                    Slot::pure(|_, _| el().key("rename-editor").w(120.0).h(20.0)),
                )
            });
            col().size(340.0, 300.0).child(cv.build(s, cx))
        },
        (340.0, 300.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);

    let find_in = |rt: &Runtime<AnnHost>, row_id: u64, key: &str| {
        let needle = format!("/row-{row_id}/");
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.path.contains(&needle) && e.key.as_deref() == Some(key))
    };
    let hover = |rt: &mut Runtime<AnnHost>, row_key: &str| {
        let r = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(row_key))
            .expect(row_key)
            .rect;
        rt.pointer_move(r[0] + r[2] * 0.5, r[1] + r[3] * 0.5);
        rt.frame(1.0 / 60.0);
        rt.frame(crate::tooltip::ENTRY_DELAY_SECS + 0.1);
        rt.help_tooltip().map(|(t, _)| t.to_owned())
    };

    assert!(find_in(&rt, 1, super::super::keys::SUBTLE_BADGE).is_none());
    assert_eq!(hover(&mut rt, "row-1"), None);

    rt.pointer_move(0.0, 0.0);
    rt.update(|s, _| {
        s.show_subtle = true;
        s.subtle_ver += 1;
    });
    rt.frame(1.0 / 60.0);
    assert!(find_in(&rt, 1, super::super::keys::SUBTLE_BADGE).is_some());
    assert_eq!(
        hover(&mut rt, "row-1"),
        Some(crate::tooltip::wrappable(&border_name).into_owned())
    );

    let hidden = strata_kit::slots::collection::hidden_opacity(&rt.state.look);
    let dimmed = strata_kit::slots::collection::dimmed_opacity(&rt.state.look);
    let both = hidden.min(dimmed).max(0.45);
    assert!(
        (find_in(&rt, 2, "chevron").unwrap().opacity - 0.55 * both).abs() < 1e-4,
        "hidden+dimmed chevron must use entry_dim_opacity without multiplying hidden*dimmed"
    );
    assert!(
        (find_in(&rt, 2, super::super::keys::SUBTLE_BADGE)
            .unwrap()
            .opacity
            - both)
            .abs()
            < 1e-4
    );
    assert!(
        (find_in(&rt, 3, super::super::keys::SUBTLE_BADGE)
            .unwrap()
            .opacity
            - 0.75)
            .abs()
            < 1e-4
    );

    rt.update(|s, _| s.renaming = Some(EntryId::new(1)));
    rt.frame(1.0 / 60.0);
    assert!(find_in(&rt, 1, super::super::keys::SUBTLE_BADGE).is_none());
    assert!(find_in(&rt, 2, super::super::keys::SUBTLE_BADGE).is_some());

    rt.update(|s, _| {
        s.renaming = None;
        s.subtle_dot = true;
        s.subtle_ver += 1;
    });
    rt.frame(1.0 / 60.0);
    assert!(find_in(&rt, 1, super::super::keys::SUBTLE_BADGE).is_some());

    let to_srgb = |c: f32| {
        if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        }
    };
    let matches_color = |got: [f32; 4], want: rune::Color| {
        (got[0] - to_srgb(want.r)).abs() < 0.02
            && (got[1] - to_srgb(want.g)).abs() < 0.02
            && (got[2] - to_srgb(want.b)).abs() < 0.02
    };
    let glyph_colors_in = |rt: &Runtime<AnnHost>, row_id: u64| -> Vec<[f32; 4]> {
        let [x, y, w, h] = find_in(rt, row_id, LABEL).expect("label").rect;
        crate::test_paint::drawn(rt)
            .iter()
            .filter(|i| {
                i.params[1] == rune::render::KIND_GLYPH
                    && i.rect[0] >= x - 1.0
                    && i.rect[0] <= x + w + 1.0
                    && i.rect[1] >= y - 1.0
                    && i.rect[1] <= y + h + 1.0
            })
            .map(|i| i.fill)
            .collect()
    };
    let warn = rt.state.look.kit.c.warning.fg;
    let base = rt.state.look.kit.c.text_base;

    let row1_tinted = glyph_colors_in(&rt, 1);
    assert!(
        !row1_tinted.is_empty() && row1_tinted.iter().all(|&c| matches_color(c, warn)),
        "unselected row 1 must render with ColumnsView::name_color tint"
    );
    let row3_selected = glyph_colors_in(&rt, 3);
    assert!(
        !row3_selected.is_empty() && row3_selected.iter().all(|&c| matches_color(c, warn)),
        "selected row 3 must preserve semantic ColumnsView::name_color tint"
    );

    rt.update(|s, tx| {
        tx.instant();
        s.tint_active = false;
        s.tint_ver += 1;
    });
    rt.frame(1.0 / 60.0);
    let row1_cleared = glyph_colors_in(&rt, 1);
    assert!(
        !row1_cleared.is_empty()
            && row1_cleared.iter().all(|&c| matches_color(c, base))
            && !row1_cleared.iter().any(|&c| matches_color(c, warn)),
        "bumping tint_ver must invalidate row memo and restore text_base"
    );
}

// SPDX-License-Identifier: MIT

use std::borrow::Cow;

use rune::{Cx, El, Env, Runtime, Tx, col, el};
use strata_kit::look::Look;

use super::super::keys::BADGE;
use super::super::*;
use crate::collection::element::{ICON, LABEL, RowMarks, Slot};
use crate::collection::selection::Listing;
use crate::contract::{EntryId, EntryKind, EntrySource, ListEntry, ListSource};
use crate::scroll::Autoscroll;

const W: f32 = 340.0;
const H: f32 = 300.0;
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

    fn source(&self, _depth: usize) -> &dyn EntrySource {
        &self.list
    }

    fn version(&self, _depth: usize) -> u64 {
        1
    }

    fn title(&self, _depth: usize) -> &str {
        "Folder"
    }

    fn open_child(&self, _depth: usize) -> Option<EntryId> {
        None
    }

    fn badge(&self, _depth: usize, _index: usize) -> Option<Cow<'_, str>> {
        self.badge.as_deref().map(Cow::Borrowed)
    }

    fn tooltip_version(&self, _depth: usize, _index: usize) -> u64 {
        self.version
    }

    fn tooltip(&self, _depth: usize, index: usize) -> Option<Cow<'_, str>> {
        let date = self.date.as_deref()?;
        let name = self.list.entry(index).name;
        Some(Cow::Owned(format!("{name}\n{date}")))
    }
}

struct Host {
    sources: Sources,
    columns: ColumnsState,
    look: Look,
    marks: RowMarks,
    renaming: Option<EntryId>,
}

fn view_of() -> ColumnsView<Host> {
    ColumnsView::new(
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
    })
}

fn view(s: &Host, cx: &mut Cx<Host>) -> El {
    col().size(W, H).child(view_of().build(s, cx))
}

fn runtime_with(entries: Vec<ListEntry>, date: Option<&str>, badge: Option<&str>) -> Runtime<Host> {
    let look = Look::fallback(false);
    let list = ListSource::new(entries);
    let mut columns = ColumnsState::new("t", Autoscroll::new());
    let mut tx = Tx::default();
    columns.push(
        Opening::new(&list, Listing::Complete),
        Focus::No,
        &look,
        &mut tx,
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
    };
    let mut rt = Runtime::new(host, view, (W, H), Env::new(false, 1.0));
    rt.frame(0.0);
    rt
}

fn runtime(date: Option<&str>) -> Runtime<Host> {
    runtime_with(
        vec![
            ListEntry::new(EntryId::new(1), "short.txt", EntryKind::File, ""),
            ListEntry::new(EntryId::new(2), LONG_NAME, EntryKind::File, ""),
        ],
        date,
        None,
    )
}

fn hover_at(rt: &mut Runtime<Host>, x: f32, y: f32) -> Option<String> {
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    rt.frame(rt.help_delay + 0.1);
    rt.help_tooltip().map(|(text, _)| text.to_owned())
}

fn rect_of(rt: &Runtime<Host>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("mounted element {key}"))
        .rect
}

fn part_rect(rt: &Runtime<Host>, row_key: &str, part_key: &str) -> [f32; 4] {
    let needle = format!("/{row_key}/");
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(part_key) && e.path.contains(&needle))
        .unwrap_or_else(|| panic!("mounted part {part_key} under {row_key}"))
        .rect
}

fn hover_row(rt: &mut Runtime<Host>, row_key: &str) -> Option<String> {
    let rect = rect_of(rt, row_key);
    hover_at(rt, rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5)
}

fn chevron_point(rt: &Runtime<Host>, row_key: &str) -> (f32, f32) {
    let rect = rect_of(rt, row_key);
    let inset = strata_kit::slots::collection::row_inset(&rt.state.look) + rt.state.look.space.xs;
    let x = rect[0] + rect[2] - inset - rt.state.look.icon_size.sm * 0.5;
    (x, rect[1] + rect[3] * 0.5)
}

#[test]
fn columns_row_shows_host_tooltip_updates_live_and_suppresses_during_rename_drag_or_peek() {
    let mut rt = runtime(Some("2026-11-12 09:00"));
    assert_eq!(
        hover_row(&mut rt, "row-1").as_deref(),
        Some("short.txt\n2026-11-12 09:00")
    );

    // Updating tooltip_version refreshes the tooltip live.
    rt.state.sources.date = Some("Nov 12, 2026".into());
    rt.state.sources.version = 2;
    rt.frame(1.0 / 60.0);
    assert_eq!(
        hover_row(&mut rt, "row-1").as_deref(),
        Some("short.txt\nNov 12, 2026")
    );

    // Suppressed while dragging, peek-anchored, or renaming.
    rt.state.marks.dragging = true;
    rt.frame(1.0 / 60.0);
    assert_eq!(hover_row(&mut rt, "row-1"), None);

    rt.state.marks.dragging = false;
    rt.state.marks.peek_anchor = true;
    rt.frame(1.0 / 60.0);
    assert_eq!(hover_row(&mut rt, "row-1"), None);

    rt.state.marks.peek_anchor = false;
    rt.state.renaming = Some(EntryId::new(1));
    rt.frame(1.0 / 60.0);
    assert_eq!(hover_row(&mut rt, "row-1"), None);
}

#[test]
fn columns_row_without_date_shows_tooltip_only_when_name_is_truncated() {
    let mut rt = runtime(None);
    assert_eq!(hover_row(&mut rt, "row-1"), None);
    assert_eq!(hover_row(&mut rt, "row-2").as_deref(), Some(LONG_NAME));
}

#[test]
fn columns_row_suppresses_tooltip_on_keyboard_and_wheel_until_pointer_moves() {
    let mut rt = runtime(Some("2026-11-12 09:00"));
    assert_eq!(
        hover_row(&mut rt, "row-1").as_deref(),
        Some("short.txt\n2026-11-12 09:00")
    );

    // Keyboard navigation suppresses row tooltips without moving the pointer.
    rt.update(|s, tx| {
        s.columns
            .column_mut(0)
            .expect("col 0")
            .collection
            .keyboard_moved();
        let _ = tx;
    });
    rt.frame(1.0 / 60.0);
    rt.frame(rt.help_delay + 0.1);
    assert_eq!(rt.help_tooltip(), None);

    // Moving the pointer onto a row re-enables its tooltip.
    assert_eq!(
        hover_row(&mut rt, "row-2").as_deref(),
        Some(format!("{LONG_NAME}\n2026-11-12 09:00")).as_deref()
    );

    // Wheel scroll suppresses row tooltips until the pointer moves again.
    let rect = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("row-2"))
        .expect("row-2")
        .rect;
    rt.wheel_event(
        rune::WheelEvent::new(0.0, -60.0).at(rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5),
    );
    rt.frame(1.0 / 60.0);
    rt.frame(rt.help_delay + 0.1);
    assert_eq!(rt.help_tooltip(), None);

    // Pointer movement recovers tooltips.
    assert_eq!(
        hover_row(&mut rt, "row-1").as_deref(),
        Some("short.txt\n2026-11-12 09:00")
    );
}

#[test]
fn columns_dateless_truncated_tooltip_covers_full_row_and_skips_short_names() {
    let mut rt = runtime_with(
        vec![
            ListEntry::new(EntryId::new(1), "short.txt", EntryKind::File, ""),
            ListEntry::new(EntryId::new(2), "short-dir", EntryKind::Folder, ""),
            ListEntry::new(EntryId::new(3), LONG_NAME, EntryKind::File, ""),
            ListEntry::new(EntryId::new(4), LONG_FOLDER, EntryKind::Folder, ""),
            ListEntry::new(EntryId::new(5), LONG_UNBROKEN, EntryKind::File, ""),
        ],
        None,
        Some("42 KB"),
    );

    // Truncated dateless file: hovering its icon (strictly left of the label) and its size badge
    // both show the full filename tooltip.
    let file_icon = part_rect(&rt, "row-3", ICON);
    let file_label = part_rect(&rt, "row-3", LABEL);
    let file_badge = part_rect(&rt, "row-3", BADGE);
    let icon_x = file_icon[0] + file_icon[2] * 0.5;
    assert!(
        icon_x < file_label[0],
        "icon hover point ({icon_x}) must lie outside filename label ({file_label:?})"
    );
    assert_eq!(
        hover_at(&mut rt, icon_x, file_icon[1] + file_icon[3] * 0.5).as_deref(),
        Some(LONG_NAME)
    );
    assert_eq!(
        hover_at(
            &mut rt,
            file_badge[0] + file_badge[2] * 0.5,
            file_badge[1] + file_badge[3] * 0.5
        )
        .as_deref(),
        Some(LONG_NAME)
    );

    // Truncated dateless folder: hovering its icon OR its disclosure chevron (strictly right of
    // the label) shows the full folder name tooltip.
    let dir_icon = part_rect(&rt, "row-4", ICON);
    let dir_label = part_rect(&rt, "row-4", LABEL);
    let (chev_x, chev_y) = chevron_point(&rt, "row-4");
    assert!(
        chev_x > dir_label[0] + dir_label[2],
        "chevron hover point ({chev_x}) must lie right of filename label ({dir_label:?})"
    );
    assert_eq!(
        hover_at(
            &mut rt,
            dir_icon[0] + dir_icon[2] * 0.5,
            dir_icon[1] + dir_icon[3] * 0.5
        )
        .as_deref(),
        Some(LONG_FOLDER)
    );
    assert_eq!(
        hover_at(&mut rt, chev_x, chev_y).as_deref(),
        Some(LONG_FOLDER)
    );

    // Unbroken long dateless filename still passes through `tooltip::wrappable`.
    let unbroken_icon = part_rect(&rt, "row-5", ICON);
    assert_eq!(
        hover_at(
            &mut rt,
            unbroken_icon[0] + unbroken_icon[2] * 0.5,
            unbroken_icon[1] + unbroken_icon[3] * 0.5
        ),
        Some(crate::tooltip::wrappable(LONG_UNBROKEN).into_owned())
    );

    // Non-truncated dateless entries show no tooltip anywhere on the row (icon, label, or chevron).
    let short_icon = part_rect(&rt, "row-1", ICON);
    assert_eq!(
        hover_at(
            &mut rt,
            short_icon[0] + short_icon[2] * 0.5,
            short_icon[1] + short_icon[3] * 0.5
        ),
        None
    );
    assert_eq!(hover_row(&mut rt, "row-1"), None);
    let (short_chev_x, short_chev_y) = chevron_point(&rt, "row-2");
    assert_eq!(hover_at(&mut rt, short_chev_x, short_chev_y), None);
    assert_eq!(hover_row(&mut rt, "row-2"), None);

    // Widening the column so the long filename fits removes its tooltip live.
    rt.update(|s, _tx| {
        s.columns.set_column_width(0, 800.0);
    });
    rt.frame(1.0 / 60.0);
    let widened_icon = part_rect(&rt, "row-3", ICON);
    assert_eq!(
        hover_at(
            &mut rt,
            widened_icon[0] + widened_icon[2] * 0.5,
            widened_icon[1] + widened_icon[3] * 0.5
        ),
        None
    );
}

#[test]
fn columns_dateless_truncated_tooltip_respects_hover_live_on_keyboard_navigation() {
    let mut rt = runtime_with(
        vec![
            ListEntry::new(EntryId::new(1), LONG_NAME, EntryKind::File, ""),
            ListEntry::new(EntryId::new(2), LONG_FOLDER, EntryKind::Folder, ""),
        ],
        None,
        None,
    );

    let icon = part_rect(&rt, "row-1", ICON);
    assert_eq!(
        hover_at(&mut rt, icon[0] + icon[2] * 0.5, icon[1] + icon[3] * 0.5).as_deref(),
        Some(LONG_NAME)
    );

    // Keyboard navigation sets `hover_live == false` and suppresses the dateless row tooltip
    // without moving the pointer.
    rt.update(|s, tx| {
        s.columns
            .column_mut(0)
            .expect("col 0")
            .collection
            .keyboard_moved();
        let _ = tx;
    });
    rt.frame(1.0 / 60.0);
    rt.frame(rt.help_delay + 0.1);
    assert_eq!(rt.help_tooltip(), None);

    // Moving the pointer onto the truncated folder's chevron restores hover and shows its tooltip.
    let (chev_x, chev_y) = chevron_point(&rt, "row-2");
    assert_eq!(
        hover_at(&mut rt, chev_x, chev_y).as_deref(),
        Some(LONG_FOLDER)
    );
}

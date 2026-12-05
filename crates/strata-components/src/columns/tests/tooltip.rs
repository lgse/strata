// SPDX-License-Identifier: MIT

use std::borrow::Cow;

use rune::{Cx, Env, Runtime, Tx, col, el};
use strata_kit::look::Look;

use super::super::keys::BADGE;
use super::super::*;
use crate::collection::element::{ICON, LABEL, NameMatches, RowMarks, Slot};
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
    };
    let mut rt = Runtime::new(
        host,
        |s: &Host, cx: &mut Cx<Host>| {
            let cv = ColumnsView::new(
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
            col().size(340.0, 300.0).child(cv.build(s, cx))
        },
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

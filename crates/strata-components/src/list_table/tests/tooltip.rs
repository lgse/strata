// SPDX-License-Identifier: MIT

use std::cell::Cell as StdCell;
use std::rc::Rc;
use std::sync::Arc;

use rune::{Cx, El, Env, Runtime, col, el};
use strata_kit::look::Look;

use super::super::*;
use crate::collection::element::{Collection, CollectionState, LABEL, RowMarks, Slot};
use crate::contract::{EntryId, EntryKind, ListEntry, ListSource};

const LONG_NAME: &str = "very-long-list-filename-that-must-be-middle-truncated-in-name-column.txt";

struct Host {
    listing: ListSource,
    coll: CollectionState,
    table: ListTableState,
    layout: ColumnLayout,
    widths: ColumnWidths,
    look: Look,
    marks: RowMarks,
    renaming: Option<EntryId>,
    date_version: u64,
    date_text: String,
    probes: Rc<StdCell<usize>>,
    icon: Option<f32>,
}

fn table(s: &Host) -> ListTable<Host> {
    let probes = s.probes.clone();
    let cols = vec![
        Column::primary("name", "Name").width(180.0).min(140.0),
        Column::new("modified", "Modified", |s: &Host, _| {
            Cell::text(s.date_text.clone())
        })
        .width(150.0)
        .min(110.0),
    ];
    let mut table = ListTable::new(
        "list",
        cols,
        |s: &Host| ListParts {
            source: &s.listing,
            collection: &s.coll,
            table: &s.table,
            layout: &s.layout,
            widths: &s.widths,
            sort: None,
            look: &s.look,
        },
        |s: &mut Host| &mut s.table,
    )
    .cells_version(|s: &Host, _| s.date_version)
    .tooltip(move |s: &Host, rcx, truncated| {
        if !s.layout.is_visible(&ColumnId::new("modified")) {
            return Some(format!("{}\n{}", rcx.entry.name, s.date_text));
        }
        probes.set(probes.get() + 1);
        truncated().then(|| rcx.entry.name.to_owned())
    });
    if let Some(px) = s.icon {
        table = table.row_icon_size(move |_, _| px);
    }
    table
}

fn view(s: &Host, _: &mut Cx<Host>) -> El {
    let base = Collection::new(
        "list",
        |s: &Host| (&s.listing, &s.coll),
        |s: &mut Host| (&s.listing, &mut s.coll),
        |s: &Host| &s.look,
        |_: &Host| 1,
    )
    .marks(|s: &Host, _| s.marks)
    .rename(
        |s: &Host| s.renaming,
        Slot::pure(|_, _| el().key("rename-editor").w(120.0).h(20.0)),
    );
    let mut layer = Vec::new();
    col()
        .size(640.0, 300.0)
        .child(table(s).build(s, base, &mut layer))
}

fn hover_el(rt: &mut Runtime<Host>, pred: impl Fn(&rune::ElementInfo) -> bool) -> Option<String> {
    let r = rt.elements().into_iter().find(pred).unwrap().rect;
    rt.pointer_move(r[0] + r[2] * 0.5, r[1] + r[3] * 0.5);
    rt.frame(1.0 / 60.0);
    rt.frame(crate::tooltip::ENTRY_DELAY_SECS + 0.1);
    rt.help_tooltip().map(|(text, _)| text.to_owned())
}

fn hover_name(rt: &mut Runtime<Host>, row: &str) -> Option<String> {
    hover_el(rt, |e| {
        e.key.as_deref() == Some("cell-name") && e.path.contains(row)
    })
}

fn runtime(names: [&str; 2]) -> Runtime<Host> {
    let mut coll = CollectionState::new();
    coll.set_groups(groups_from_runs(2, |_| (1, Arc::from("Files"))));
    let entry = |id, name| ListEntry::new(EntryId::new(id), name, EntryKind::File, "");
    let host = Host {
        listing: ListSource::new(vec![entry(1, names[0]), entry(2, names[1])]),
        coll,
        table: ListTableState::new(),
        layout: ColumnLayout::new([ColumnId::new("name"), ColumnId::new("modified")]),
        widths: ColumnWidths::new().with(&ColumnId::new("name"), 180.0),
        look: Look::fallback(false),
        marks: RowMarks::default(),
        renaming: None,
        date_version: 1,
        date_text: "2026-11-12 09:00".into(),
        probes: Rc::default(),
        icon: None,
    };
    let mut rt = Runtime::new(host, view, (640.0, 300.0), Env::new(false, 1.0));
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt
}

#[test]
fn zoomed_icons_move_name_fit_and_truncation_tooltips() {
    // Fits the 180 point Name column after an 18 point icon, not after a 64 point one.
    let name = "quarterly-report.txt";
    let mut rt = runtime(["a.txt", name]);
    let fit = |s: &Host| table(s).fit_width(s, &ColumnId::new("name")).unwrap();
    rt.update(|s, _| s.widths = ColumnWidths::new().with(&ColumnId::new("name"), 180.0));
    let normal_fit = fit(&rt.state);
    assert!(normal_fit < 180.0);
    assert_eq!(hover_name(&mut rt, "row-2"), None);

    // The icon alone changes, under a resting pointer: the row's memo must see it.
    let normal_icon = strata_kit::slots::list::icon_size(&rt.state.look);
    rt.update(|s, _| s.icon = Some(64.0));
    rt.frame(1.0 / 60.0);
    assert_eq!(
        hover_name(&mut rt, "row-2"),
        Some(crate::tooltip::wrappable(name).into_owned())
    );
    let fitted = fit(&rt.state);
    assert!(fitted > 180.0 && (fitted - normal_fit - (64.0 - normal_icon)).abs() <= 1.0);

    rt.update(|s, tx| {
        tx.instant();
        s.widths = ColumnWidths::new().with(&ColumnId::new("name"), fitted);
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(hover_name(&mut rt, "row-2"), None);
}

#[test]
fn list_tooltip_visibility_updates_and_suppression() {
    let mut rt = runtime(["short.txt", LONG_NAME]);

    // Primary column inherits Collection's middle-ellipsized default label.
    let label = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(LABEL) && e.path.contains("/row-2/"))
        .expect("list row label");
    assert!(label.text_cut);
    let [lx, ly, lw, lh] = label.rect;
    let offsets: Vec<usize> = (1..32)
        .filter_map(|i| rt.text_offset_at(&label.path, lx + lw * (i as f32 / 32.0), ly + lh * 0.5))
        .collect();
    assert!(offsets.iter().any(|&o| o > 0 && o < 16));
    assert!(
        offsets
            .iter()
            .any(|&o| o >= LONG_NAME.len() - 4 && o < LONG_NAME.len())
    );

    // Modified visible -> only truncated names show tooltip, waiting 900 ms (resetting on drift).
    assert_eq!(hover_name(&mut rt, "row-1"), None);
    let r2 = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("cell-name") && e.path.contains("row-2"))
        .unwrap()
        .rect;
    let y2 = r2[1] + r2[3] * 0.5;
    rt.pointer_move(r2[0] + 20.0, y2);
    rt.frame(1.0 / 60.0);
    rt.frame(rt.help_delay + 0.1);
    assert_eq!(
        rt.help_tooltip(),
        None,
        "must wait past default delay for 900 ms rest"
    );
    rt.pointer_move(r2[0] + 40.0, y2);
    rt.frame(1.0 / 60.0);
    rt.frame(0.6);
    assert_eq!(
        rt.help_tooltip(),
        None,
        "intra-row drift resets 900 ms rest timer"
    );
    rt.frame(0.4);
    assert_eq!(rt.help_tooltip().map(|(t, _)| t), Some(LONG_NAME));
    assert_eq!(
        hover_el(&mut rt, |e| e.key.as_deref() == Some("head-1")),
        None
    );

    // Hiding Modified formats date without truncation probes; cells_version updates live.
    rt.state.probes.set(0);
    rt.state.layout = rt
        .state
        .layout
        .with_visible(&ColumnId::new("modified"), false);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.probes.get(), 0);
    assert_eq!(
        hover_name(&mut rt, "row-1").as_deref(),
        Some("short.txt\n2026-11-12 09:00")
    );

    rt.state.date_text = "Nov 12, 2026".into();
    rt.state.date_version = 2;
    rt.frame(1.0 / 60.0);
    assert_eq!(
        hover_name(&mut rt, "row-1").as_deref(),
        Some("short.txt\nNov 12, 2026")
    );

    // Suppressed during drag or rename, restored after.
    rt.state.marks.dragging = true;
    rt.frame(1.0 / 60.0);
    assert_eq!(hover_name(&mut rt, "row-1"), None);
    rt.state.marks.dragging = false;
    rt.state.renaming = Some(EntryId::new(1));
    rt.frame(1.0 / 60.0);
    assert_eq!(hover_name(&mut rt, "row-1"), None);
    rt.state.renaming = None;
    rt.frame(1.0 / 60.0);
    assert_eq!(
        hover_name(&mut rt, "row-1").as_deref(),
        Some("short.txt\nNov 12, 2026")
    );

    // Keyboard & wheel suppress tooltip until pointer moves again.
    rt.update(|s, _| s.coll.keyboard_moved());
    rt.frame(1.0 / 60.0);
    rt.frame(crate::tooltip::ENTRY_DELAY_SECS + 0.1);
    assert_eq!(rt.help_tooltip(), None);
    assert_eq!(
        hover_name(&mut rt, "row-2").as_deref(),
        Some(format!("{LONG_NAME}\nNov 12, 2026")).as_deref()
    );
    let r = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("cell-name") && e.path.contains("row-2"))
        .unwrap()
        .rect;
    rt.wheel_event(rune::WheelEvent::new(0.0, -60.0).at(r[0] + r[2] * 0.5, r[1] + r[3] * 0.5));
    rt.frame(1.0 / 60.0);
    rt.frame(crate::tooltip::ENTRY_DELAY_SECS + 0.1);
    assert_eq!(rt.help_tooltip(), None);
    assert_eq!(
        hover_name(&mut rt, "row-1").as_deref(),
        Some("short.txt\nNov 12, 2026")
    );
}

// SPDX-License-Identifier: MIT

use std::cell::Cell;
use std::rc::Rc;

use rune::{Cx, Env, Runtime, Tx, WheelEvent, col};
use strata_kit::look::Look;

use super::super::*;
use crate::collection::element::{row_key, viewport_path};
use crate::collection::selection::Listing;
use crate::contract::{EntryId, EntryKind, EntrySource, ListEntry, ListSource};
use crate::scroll::{Autoscroll, BarMode};

const W: f32 = 500.0;
const H: f32 = 300.0;
const DT: f64 = 1.0 / 60.0;

struct Sources(Vec<ListSource>);
impl ColumnSources for Sources {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn source(&self, d: usize) -> &dyn EntrySource {
        &self.0[d]
    }
    fn version(&self, _: usize) -> u64 {
        1
    }
    fn title(&self, _: usize) -> &str {
        "Folder"
    }
    fn open_child(&self, d: usize) -> Option<EntryId> {
        (d + 1 < self.0.len()).then(|| self.0[d].id_at(0))
    }
}

struct Host {
    sources: Sources,
    columns: ColumnsState,
    look: Look,
    width: f32,
    views: Rc<Cell<usize>>,
}

fn listing(depth: u64, count: u64) -> ListSource {
    let entries = (0..count)
        .map(|i| {
            ListEntry::new(
                EntryId::new(depth * 1_000 + i + 1),
                format!("item-{i:02}.txt"),
                EntryKind::File,
                "",
            )
        })
        .collect();
    ListSource::new(entries)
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
}

fn runtime(width: f32, cols: usize, entries: u64, animations: bool) -> Runtime<Host> {
    let mut look = Look::fallback(false);
    look.animations = animations;
    let mut columns = ColumnsState::new("t", Autoscroll::new());
    columns.set_bar_mode(BarMode::Always);
    let mut host = Host {
        sources: Sources(Vec::new()),
        columns,
        look,
        width,
        views: Rc::default(),
    };
    let mut tx = Tx::default();
    for d in 0..cols {
        host.sources.0.push(listing(d as u64, entries));
        host.columns.push(
            Opening::new(&host.sources.0[d], Listing::Complete),
            Focus::No,
            &host.look,
            &mut tx,
        );
    }
    let mut rt = Runtime::new(
        host,
        |s: &Host, cx: &mut Cx<Host>| {
            s.views.set(s.views.get() + 1);
            rune::row()
                .size(800.0, H)
                .child(col().w(s.width).h_full().child(view_of().build(s, cx)))
        },
        (width.max(800.0), H),
        Env::new(false, 1.0),
    );
    rt.set_system_reduced_motion(false);
    rt.poll = Some(|s, t, tx| view_of().tick(s, t, tx));
    rt.frame(0.0);
    settle(&mut rt);
    rt
}

fn settle(rt: &mut Runtime<Host>) {
    for _ in 0..24 {
        rt.frame(DT);
    }
}

fn find_rect(rt: &Runtime<Host>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap()
        .rect
}

fn tap(rt: &mut Runtime<Host>, x: f32, y: f32) {
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_up(x, y);
    settle(rt);
}

#[test]
fn strip_overflow_tracking_scroll_stability_and_truncate() {
    let mut rt = runtime(W, 1, 30, false);
    assert!(!rt.state.columns.strip_overflows());
    rt.update(|s, tx| {
        s.sources.0.push(listing(1, 30));
        s.columns.push(
            Opening::new(&s.sources.0[1], Listing::Complete),
            Focus::No,
            &s.look,
            tx,
        );
    });
    settle(&mut rt);
    assert!(rt.state.columns.strip_overflows());

    // Vertical & horizontal scroll run zero view rebuilds and keep overflow steady.
    let v0 = rt.state.views.get();
    for _ in 0..8 {
        rt.wheel(150.0, 150.0, -48.0);
        rt.frame(DT);
    }
    assert_eq!(rt.state.views.get(), v0);
    assert!(!rt.state.columns.sync_strip_overflow(&rt.state.look));
    rt.wheel_event(WheelEvent::new(-40.0, 0.0).at(250.0, 150.0));
    rt.frame(DT);
    assert!(
        rt.state.columns.strip_offset() > 0.0
            && !rt.state.columns.sync_strip_overflow(&rt.state.look)
    );

    // Resize and animated truncate clear strip_overflows.
    rt.update(|s, _| s.width = 700.0);
    settle(&mut rt);
    assert!(!rt.state.columns.strip_overflows());
    rt.update(|s, _| s.width = W);
    settle(&mut rt);
    assert!(rt.state.columns.strip_overflows());

    let mut rt = runtime(W, 2, 10, true);
    rt.update(|s, tx| {
        let look = s.look.clone();
        s.columns.truncate(1, &look, tx);
        s.sources.0.truncate(1);
    });
    for _ in 0..40 {
        rt.frame(DT);
    }
    assert!(!rt.state.columns.strip_overflows());
}

#[test]
fn overflowing_strip_shells_dividers_and_bottom_row_hit_targets() {
    let count = 40u64;
    let last_id = EntryId::new(count);

    // Always mode: bottom row & vertical bar clear strip bar; strip bar still scrolls.
    let mut rt = runtime(W, 3, count, false);
    let col_key = rt.state.columns.column_key(0).unwrap();
    let max_y = rt.state.columns.column(0).unwrap().feed.get().max[1];
    rt.update(|_, tx| tx.scroll_to_instant(viewport_path(&col_key), 0.0, max_y));
    settle(&mut rt);
    let last_rect = find_rect(&rt, &row_key(last_id));
    let before = rt.state.columns.strip_offset();
    tap(
        &mut rt,
        last_rect[0] + last_rect[2] / 2.0,
        last_rect[1] + last_rect[3] - 2.0,
    );
    assert!(
        rt.state
            .columns
            .column(0)
            .unwrap()
            .collection
            .selection
            .contains(&rt.state.sources.0[0], last_id)
    );
    assert_eq!(rt.state.columns.strip_offset(), before);
    let vbar = find_rect(&rt, &format!("{col_key}-bar"));
    tap(&mut rt, vbar[0] + vbar[2] / 2.0, vbar[1] + vbar[3] - 2.0);
    assert_eq!(rt.state.columns.strip_offset(), before);
    let sbar = find_rect(&rt, &format!("{}-bar", keys::strip("t")));
    tap(&mut rt, sbar[0] + sbar[2] - 20.0, sbar[1] + sbar[3] / 2.0);
    assert!(rt.state.columns.strip_offset() > before);

    // Overlay mode: shells/dividers/handles span full strip height while last row clears bar band.
    let mut rt = runtime(W, 4, count, false);
    rt.update(|s, tx| {
        s.columns.set_bar_mode(BarMode::Overlay);
        s.sources.0.push(listing(4, 0));
        s.columns.push(
            Opening::new(&s.sources.0[4], Listing::Complete),
            Focus::No,
            &s.look,
            tx,
        );
    });
    settle(&mut rt);
    let strip = find_rect(&rt, &keys::strip("t"));
    for d in 0..rt.state.columns.columns.len() {
        let ck = rt.state.columns.column_key(d).unwrap();
        for key in [
            keys::slot("t", rt.state.columns.columns[d].slot),
            keys::edge_line(&ck),
            keys::edge(&ck),
        ] {
            let r = find_rect(&rt, &key);
            assert!(
                (r[1] + r[3] - (strip[1] + strip[3])).abs() < 0.5 && (r[3] - strip[3]).abs() < 0.5,
                "{key}"
            );
        }
    }
    let ck = rt.state.columns.column_key(0).unwrap();
    let max_y = rt.state.columns.column(0).unwrap().feed.get().max[1];
    rt.update(|_, tx| tx.scroll_to_instant(viewport_path(&ck), 0.0, max_y));
    settle(&mut rt);
    let last_rect = find_rect(&rt, &row_key(last_id));
    let bar = crate::scroll::BarLook::strip(&rt.state.look);
    assert!(last_rect[1] + last_rect[3] <= strip[1] + strip[3] - (bar.edge + bar.band()) + 0.5);
}

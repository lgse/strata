// SPDX-License-Identifier: MIT

use std::cell::Cell;
use std::rc::Rc;

use rune::{Cx, Env, Key, KeyEvent, Mods, Runtime, Spring, Tx, col};
use strata_kit::look::Look;
use strata_kit::slots::collection::{
    active_parent_fill, active_path_fill, active_path_unfocused_fill,
};

use super::super::*;
use crate::collection::element::{DropOver, Slot};
use crate::collection::pointer::{ClickCount, ClickModes, PointerSelection, PointerSettings};
use crate::collection::selection::Listing;
use crate::contract::{EntryId, EntryKind, EntrySource, ListEntry, ListSource, Point};
use crate::scroll::Autoscroll;

const W: f32 = 900.0;
const H: f32 = 400.0;
const DT: f64 = 1.0 / 60.0;
const SPRING: Spring = Spring::new(0.22, 0.0);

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
    built: Rc<Cell<usize>>,
    takes_keys: bool,
    with_sibling: bool,
    width: f32,
    height: f32,
    on_other_press: Option<fn(&mut Host, &mut Tx)>,
    pointer: PointerSettings,
    focus_depth: Option<usize>,
}

fn listing(depth: u64) -> ListSource {
    let entries = (0..5)
        .map(|i| {
            ListEntry::new(
                EntryId::new(depth * 100 + i + 1),
                format!("folder {i}"),
                EntryKind::Folder,
                "",
            )
        })
        .collect();
    ListSource::new(entries)
}

fn view_of(built: Rc<Cell<usize>>) -> ColumnsView<Host> {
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
    .pointer_for(|s, depth| {
        if s.focus_depth == Some(depth) {
            s.pointer.selection(PointerSelection::Focus)
        } else {
            s.pointer
        }
    })
    .collection(move |_, _, c| {
        let built = built.clone();
        c.before_keys(|s: &mut Host, _, _| s.takes_keys)
            .label(Slot::pure(move |_, rcx| {
                built.set(built.get() + 1);
                rune::text(rcx.entry.name.to_owned())
            }))
    })
}

fn make_rt(
    cols: usize,
    width: f32,
    look: Look,
    active: Option<usize>,
    sibling: bool,
) -> Runtime<Host> {
    let mut host = Host {
        sources: Sources((0..cols as u64).map(listing).collect()),
        columns: ColumnsState::new("t", Autoscroll::new()),
        look,
        built: Rc::new(Cell::new(0)),
        takes_keys: false,
        with_sibling: sibling,
        width,
        height: H,
        on_other_press: None,
        pointer: PointerSettings::default(),
        focus_depth: None,
    };
    let mut tx = Tx::default();
    for d in 0..cols {
        host.columns.push(
            Opening::new(&host.sources.0[d], Listing::Complete),
            Focus::No,
            &host.look,
            &mut tx,
        );
    }
    if let Some(a) = active {
        host.columns.set_active(a, &host.look, &mut tx);
        host.columns.set_focused(true);
    }
    let mut rt = Runtime::new(
        host,
        |s: &Host, cx: &mut Cx<Host>| {
            let body = view_of(s.built.clone()).build(s, cx);
            if s.with_sibling {
                let mut other = rune::el().key("other").size(s.width, 24.0).focusable(true);
                if let Some(f) = s.on_other_press {
                    other = other.on_press_tx(move |s: &mut Host, tx: &mut Tx| f(s, tx));
                }
                col()
                    .w_full()
                    .h_full()
                    .child(other)
                    .child(col().w(s.width).h(s.height - 24.0).child(body))
            } else {
                rune::row()
                    .w_full()
                    .h_full()
                    .child(col().w(s.width).h(s.height).child(body))
            }
        },
        (width, H),
        Env::new(false, 1.0),
    );
    rt.set_system_reduced_motion(false);
    rt.poll = Some(|s, t, tx| view_of(s.built.clone()).tick(s, t, tx));
    rt.frame(0.0);
    for _ in 0..30 {
        rt.frame(DT);
    }
    rt
}

fn settle(rt: &mut Runtime<Host>) {
    for _ in 0..30 {
        rt.frame(DT);
    }
}

fn rect_of(rt: &Runtime<Host>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap()
        .rect
}

fn row_in_col(
    rt: &Runtime<Host>,
    col_key: &str,
    id: EntryId,
) -> Option<rune::runtime::ElementInfo> {
    let rk = crate::collection::element::row_key(id);
    let prefix = format!("{col_key}/");
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(rk.as_str()) && e.path.contains(&prefix))
}

fn row_fill(rt: &Runtime<Host>, col_key: &str, id: EntryId) -> Option<rune::Color> {
    let prefix = format!("{}/", row_in_col(rt, col_key, id)?.path);
    rt.elements()
        .into_iter()
        .find(|e| e.path.starts_with(&prefix) && e.fill != rune::Color::TRANSPARENT)
        .map(|e| e.fill)
}

fn pulse_in_col(
    rt: &Runtime<Host>,
    col_key: &str,
    id: EntryId,
) -> Option<rune::runtime::ElementInfo> {
    let prefix = format!("{}/", row_in_col(rt, col_key, id)?.path);
    rt.elements().into_iter().find(|e| {
        !e.exiting
            && e.path.starts_with(&prefix)
            && e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("active-path-pulse-"))
    })
}

fn paints_focus_ring(rt: &Runtime<Host>, row_key: &str) -> bool {
    let [rx, ry, rw, rh] = rect_of(rt, row_key);
    rt.instances.iter().any(|i| {
        i.params[1] == rune::render::KIND_RECT
            && i.fill[3] == 0.0
            && i.border[3] > 0.5
            && i.rect[0] >= rx - 1.0
            && i.rect[1] >= ry - 1.0
            && i.rect[0] + i.rect[2] <= rx + rw + 1.0
            && i.rect[1] + i.rect[3] <= ry + rh + 1.0
    })
}

fn click_empty(rt: &mut Runtime<Host>, depth: usize) {
    let vp = rt
        .state
        .columns
        .column(depth)
        .unwrap()
        .collection
        .viewport();
    let (x, y) = (vp.x + vp.w * 0.5, vp.y + vp.h - 24.0);
    rt.pointer_move(x, y);
    rt.frame(DT);
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_up(x, y);
    rt.frame(DT);
}

/// Drags `column`'s edge by `dx` and returns the strip's offset while it is held.
/// `release_width` narrows the strip in the release's frame, as a host fitting the new widths does.
fn drag_column_edge(
    rt: &mut Runtime<Host>,
    column: &str,
    dx: f32,
    release_width: Option<f32>,
) -> f32 {
    let r = rect_of(rt, &keys::edge_line(column));
    let (x, y) = (r[0] + r[2] * 0.5, r[1] + r[3] * 0.5);
    rt.pointer_move(x, y);
    rt.frame(DT);
    rt.pointer_down(x, y);
    rt.frame(DT);
    for step in 1..=5 {
        rt.pointer_move(x + dx * step as f32 / 5.0, y);
        rt.frame(DT);
    }
    let held = rt.state.columns.strip_offset();
    rt.pointer_up(x + dx, y);
    if let Some(width) = release_width {
        rt.update(move |s, tx| {
            tx.instant();
            s.width = width;
        });
    }
    rt.frame(DT);
    settle(rt);
    held
}

#[test]
fn drop_targets_reveal_and_host_key_hook() {
    // Drop target follows drawn width spring & highlights only Background drop.
    let mut rt = make_rt(2, W, Look::fallback(false), None, false);
    let v = view_of(rt.state.built.clone());
    let (c0, c1) = (EntryId::new(1), EntryId::new(101));
    let (at_350, at_420) = (Point::new(350.0, 50.0), Point::new(420.0, 50.0));
    assert_eq!(v.drop_target_at(&rt.state, at_350), Some((1, Some(c1))));
    rt.update(|s, tx| {
        s.columns.set_column_width(0, 500.0);
        tx.animated();
        tx.motion(SPRING);
    });
    rt.frame(DT);
    assert_eq!(v.drop_target_at(&rt.state, at_350), Some((1, Some(c1))));

    for (over, expected_col) in [
        (None, None),
        (Some(DropOver::Row(c1)), None),
        (Some(DropOver::Background), Some(1)),
    ] {
        rt.update(|s, tx| {
            s.columns
                .column_mut(1)
                .unwrap()
                .collection
                .set_drop_over(over);
            super::super::view::drag_over(&v.sh, s, Some(at_350), tx);
        });
        assert_eq!(rt.state.columns.drop_column(), expected_col);
    }
    rt.update(|s, tx| {
        s.columns
            .column_mut(1)
            .unwrap()
            .collection
            .set_drop_over(None);
        super::super::view::drag_over(&v.sh, s, None, tx);
    });
    for _ in 0..30 {
        rt.frame(DT);
    }
    assert_eq!(v.drop_target_at(&rt.state, at_420), Some((0, Some(c0))));

    // Refused URI drag near strip right edge autoscrolls without highlighting a column.
    let mut rt = make_rt(4, W, Look::fallback(false), None, false);
    let v = view_of(rt.state.built.clone());
    rt.update(|s, tx| {
        super::super::view::drag_over(&v.sh, s, Some(Point::new(W - 8.0, H / 2.0)), tx);
    });
    for _ in 0..15 {
        rt.frame(DT);
        assert_eq!(rt.state.columns.drop_column(), None);
    }
    assert!(rt.state.columns.strip_offset() > 0.0);

    // Reveal respects animations setting; before_keys hook intercepts strip keys.
    for animations in [false, true] {
        let mut look = Look::fallback(false);
        look.animations = animations;
        let mut rt = make_rt(3, 500.0, look, None, false);
        rt.update(|s, tx| {
            let look = s.look.clone();
            s.columns.set_active(2, &look, tx);
        });
        rt.frame(DT);
        let at = rt.state.columns.strip_offset();
        assert!(if animations {
            at > 0.0 && at < 400.0
        } else {
            at == 400.0
        });
    }
    for takes_keys in [false, true] {
        let mut look = Look::fallback(false);
        look.animations = false;
        let mut rt = make_rt(3, 500.0, look, None, false);
        rt.update(|s, tx| {
            s.takes_keys = takes_keys;
            s.columns.set_active_quiet(2);
            tx.focus("t", false);
        });
        rt.frame(DT);
        rt.key(KeyEvent {
            key: Key::Down,
            mods: Mods::default(),
        });
        rt.frame(DT);
        rt.frame(DT);
        let cur = rt
            .state
            .columns
            .column(2)
            .and_then(|c| c.collection.selection.cursor());
        assert_eq!(cur.is_some(), !takes_keys);
        assert_eq!(
            rt.state.columns.strip_offset(),
            if takes_keys { 0.0 } else { 400.0 }
        );
    }
}

#[test]
fn cursor_ring_resize_caption_and_parent_pulse() {
    // Focus ring follows strip focus and active column push.
    let mut rt = make_rt(1, W, Look::fallback(false), None, true);
    rt.update(|s, tx| {
        let col0 = s.columns.column_mut(0).unwrap();
        col0.collection.selection.move_cursor(
            &s.sources.0[0],
            0,
            crate::collection::selection::AnchorRule::Keep,
        );
        col0.collection.keyboard_moved();
        tx.focus("t", true);
    });
    rt.frame(DT);
    assert!(rt.state.columns.focused() && paints_focus_ring(&rt, "row-1"));
    rt.update(|s, tx| {
        s.sources.0.push(listing(1));
        s.columns.push(
            Opening::new(&s.sources.0[1], Listing::Complete),
            Focus::FirstEntry,
            &s.look,
            tx,
        );
    });
    rt.frame(DT);
    assert!(paints_focus_ring(&rt, "row-101") && !paints_focus_ring(&rt, "row-1"));
    rt.update(|_, tx| tx.focus("other", true));
    rt.frame(DT);
    assert!(!rt.state.columns.focused() && !paints_focus_ring(&rt, "row-101"));

    // Resize caption stays inside header band & above row 1 at large text size.
    let look = Look::fallback(false).with_params(&strata_kit::look::LookParams {
        text_size: 28,
        ..Default::default()
    });
    let mut rt = make_rt(2, W, look, None, false);
    let col0 = rt.state.columns.column_key(0).unwrap();
    let edge = rect_of(&rt, &keys::edge(&col0));
    let (ex, ey) = (edge[0] + edge[2] * 0.5, edge[1] + edge[3] * 0.5);
    rt.pointer_move(ex, ey);
    rt.frame(DT);
    rt.frame(0.45);
    let (hdr, cap, r1) = (
        rect_of(&rt, &keys::header(&col0)),
        rect_of(&rt, &keys::caption(&col0)),
        rect_of(&rt, "row-1"),
    );
    assert!(cap[2] > 0.0 && cap[0] >= hdr[0] && cap[0] + cap[2] <= hdr[0] + hdr[2]);
    assert!(
        cap[1] >= hdr[1] && cap[1] + cap[3] <= hdr[1] + hdr[3] + 0.5 && cap[1] + cap[3] <= r1[1]
    );

    // Parent pulse: 1 row rebuilt on start/expiry, 0 mid-cycle, clears on truncate & reduced motion.
    let mut rt = make_rt(3, W, Look::fallback(false), Some(2), false);
    let (col0, col1) = (
        rt.state.columns.column_key(0).unwrap(),
        rt.state.columns.column_key(1).unwrap(),
    );
    let vp = rt.state.columns.column(2).unwrap().collection.viewport();
    rt.pointer_move(vp.x + vp.w * 0.5, vp.y + vp.h - 24.0);
    rt.frame(DT);
    let b0 = rt.state.built.get();
    click_empty(&mut rt, 2);
    assert_eq!(rt.state.built.get() - b0, 1);
    let start = pulse_in_col(&rt, &col1, EntryId::new(101)).expect("pulse");
    assert!(pulse_in_col(&rt, &col0, EntryId::new(1)).is_none() && rt.wake_deadline().is_some());

    let b1 = rt.state.built.get();
    for _ in 0..10 {
        rt.frame(DT);
    }
    assert!(
        rt.state.built.get() == b1
            && pulse_in_col(&rt, &col1, EntryId::new(101)).unwrap().opacity < start.opacity
    );

    let b2 = rt.state.built.get();
    rt.frame(0.35);
    rt.frame(DT);
    assert!(
        rt.state.built.get() - b2 == 1
            && pulse_in_col(&rt, &col1, EntryId::new(101)).is_none()
            && rt.wake_deadline().is_none()
    );

    click_empty(&mut rt, 2);
    rt.set_system_reduced_motion(true);
    rt.frame(DT);
    assert!(
        pulse_in_col(&rt, &col1, EntryId::new(101)).is_none()
            && rt.state.columns.parent_pulse.get().is_none()
    );
    rt.set_system_reduced_motion(false);
    rt.frame(DT);
    click_empty(&mut rt, 2);
    rt.update(|s, tx| s.columns.truncate(2, &s.look, tx));
    rt.frame(DT);
    assert!(rt.state.columns.parent_pulse.get().is_none());
}

#[test]
fn open_path_and_parent_row_fills_hover_and_context_menu() {
    let look = strata_kit::theme::bundled_theme("tokyo-night")
        .unwrap()
        .look();
    let mut rt = make_rt(3, W, look, Some(2), false);
    let (col0, col1) = (
        rt.state.columns.column_key(0).unwrap(),
        rt.state.columns.column_key(1).unwrap(),
    );
    let (generic, parent, unfocused) = (
        active_path_fill(&rt.state.look),
        active_parent_fill(&rt.state.look),
        active_path_unfocused_fill(&rt.state.look),
    );
    assert_eq!(row_fill(&rt, &col0, EntryId::new(1)), Some(generic));
    assert_eq!(row_fill(&rt, &col0, EntryId::new(2)), None);
    assert_eq!(row_fill(&rt, &col1, EntryId::new(101)), Some(parent));

    rt.update(|s, _| {
        let src0 = &s.sources.0[0];
        let c = s.columns.column_mut(0).unwrap();
        c.collection.selection.select_only(src0, 0);
        c.collection.note_selection(src0);
    });
    settle(&mut rt);
    assert_eq!(row_fill(&rt, &col0, EntryId::new(1)), Some(unfocused));

    let r0 = row_in_col(&rt, &col0, EntryId::new(1)).unwrap().rect;
    let painted_alpha = |rt: &Runtime<Host>| {
        rt.instances
            .iter()
            .find(|i| {
                i.params[1] == rune::render::KIND_RECT
                    && i.fill[3] > 0.0
                    && i.rect[0] >= r0[0] - 1.0
                    && i.rect[1] >= r0[1] - 1.0
                    && i.rect[0] + i.rect[2] <= r0[0] + r0[2] + 1.0
                    && i.rect[1] + i.rect[3] <= r0[1] + r0[3] + 1.0
            })
            .map(|i| i.fill[3])
            .unwrap()
    };
    rt.pointer_move(r0[0] + r0[2] * 0.5, r0[1] + r0[3] * 0.5);
    settle(&mut rt);
    assert!((painted_alpha(&rt) - rt.state.look.kit.c.hover.a).abs() < 1e-3);
    rt.update(|s, _| s.columns.column_mut(0).unwrap().collection.keyboard_moved());
    settle(&mut rt);
    assert!((painted_alpha(&rt) - unfocused.a).abs() < 1e-3);
    rt.update(|s, _| {
        s.columns.set_context_selection(Some(0));
    });
    rt.pointer_move(r0[0] + r0[2] * 0.5 + 2.0, r0[1] + r0[3] * 0.5);
    settle(&mut rt);
    assert!((painted_alpha(&rt) - generic.a).abs() < 1e-3);
}

#[test]
fn edge_drag_holds_the_strip_offset() {
    let mut look = Look::fallback(false);
    look.animations = false;
    let mut rt = make_rt(2, 760.0, look, Some(1), false);
    let col0 = rt.state.columns.column_key(0).unwrap();
    let state = |rt: &Runtime<Host>| {
        let columns = &rt.state.columns;
        (columns.column(1).unwrap().width(), columns.strip_offset())
    };

    // Widening the columns past the strip does not scroll to the active one on release.
    assert_eq!(drag_column_edge(&mut rt, &col0, 200.0, None), 0.0);
    assert_eq!(state(&rt), (500.0, 0.0));

    // At the strip's end, the columns narrow to less than the offset needs, and the host
    // narrows the strip on release.
    rt.update(|_, tx| tx.scroll_to_instant(keys::strip("t"), 10_000.0, 0.0));
    rt.frame(DT);
    assert_eq!(state(&rt), (500.0, 240.0));
    assert_eq!(drag_column_edge(&mut rt, &col0, -200.0, Some(600.0)), 240.0);
    assert_eq!(state(&rt), (300.0, 240.0));
}

fn set_strip_width(rt: &mut Runtime<Host>, width: f32) {
    rt.update(move |s, tx| {
        tx.instant();
        s.width = width;
    });
    rt.frame(DT);
    rt.frame(DT);
}

#[test]
fn strip_shrink_keeps_active_column_visible() {
    // 1. Repeated shrink / grow / shrink past the 0.5 s recheck window keeps the active column
    // fully visible immediately even when animations are enabled.
    let mut look = Look::fallback(false);
    look.animations = true;
    let mut rt = make_rt(4, 700.0, look, Some(3), false);
    rt.frame(0.6);
    assert_eq!(rt.state.columns.strip_offset(), 500.0);

    for (width, expected_offset) in [(620.0, 580.0), (660.0, 540.0), (520.0, 680.0)] {
        set_strip_width(&mut rt, width);
        assert_eq!(rt.state.columns.strip_offset(), expected_offset);
        assert_eq!(rt.state.columns.clipped_slice(3, &rt.state.look), None);
    }
    assert!(rt.live_only_warnings().is_empty());

    // 2. Cumulative sub-0.5 px shrinks alongside height changes still trigger follow_shrink.
    for (step, width) in [(1.0, 519.6), (2.0, 519.2)] {
        rt.update(move |s, tx| {
            tx.instant();
            s.width = width;
            s.height = H - step * 10.0;
        });
        rt.frame(DT);
        rt.frame(DT);
    }
    assert!((rt.state.columns.strip_offset() - 680.8).abs() < 0.05);

    // 3. Intermediate active column with trailing child follows shrink without snapping to show the child,
    // and stays put when already fully visible.
    let mut rt = make_rt(3, 600.0, Look::fallback(false), Some(1), false);
    rt.update(|_, tx| tx.scroll_to_instant(keys::strip("t"), 0.0, 0.0));
    rt.frame(DT);
    set_strip_width(&mut rt, 520.0);
    assert_eq!(rt.state.columns.strip_offset(), 80.0);

    set_strip_width(&mut rt, 600.0);
    rt.update(|_, tx| tx.scroll_to_instant(keys::strip("t"), 300.0, 0.0));
    rt.frame(DT);
    set_strip_width(&mut rt, 520.0);
    assert_eq!(rt.state.columns.strip_offset(), 300.0);

    // 4. Active column wider than the narrowed viewport keeps its leading edge aligned.
    let mut rt = make_rt(2, 450.0, Look::fallback(false), Some(1), false);
    rt.update(|s, tx| {
        s.columns.set_column_width(1, 450.0);
        s.columns.reveal_active(&s.look, tx);
    });
    settle(&mut rt);
    assert_eq!(rt.state.columns.strip_offset(), 300.0);
    set_strip_width(&mut rt, 350.0);
    assert_eq!(rt.state.columns.strip_offset(), 300.0);

    // 5. An edge's release holds the strip for its own layout only, not for a later shrink.
    let mut look = Look::fallback(false);
    look.animations = false;
    let mut rt = make_rt(4, 700.0, look, Some(3), false);
    let col2 = rt.state.columns.column_key(2).unwrap();
    drag_column_edge(&mut rt, &col2, 0.0, None);
    rt.frame(0.6);
    set_strip_width(&mut rt, 620.0);
    assert_eq!(rt.state.columns.strip_offset(), 580.0);
}

#[test]
fn pending_reveal_and_inflight_glide_preserve_layout_timing() {
    // 1. reveal_active from an in-frame press handler survives commit and the next-frame initial
    // poll so on_strip_layout reveals on the subsequent layout report (even on a grow).
    let mut look = Look::fallback(false);
    look.animations = false;
    let mut rt = make_rt(4, 700.0, look, Some(3), true);
    rt.update(|s, tx| {
        s.width = 500.0;
        tx.instant();
    });
    settle(&mut rt);
    rt.update(|s, tx| {
        tx.scroll_to_instant(keys::strip("t"), 0.0, 0.0);
        s.on_other_press = Some(|s, tx| {
            // Grow the strip while calling reveal_active: only pending_reveal (not follow_shrink)
            // can scroll to column 3 on a grow.
            tx.instant();
            s.width = 600.0;
            s.columns.reveal_active(&s.look, tx);
            // Reset offset to 0 so the layout-time reveal must be what moves the strip.
            tx.scroll_to_instant(keys::strip("t"), 0.0, 0.0);
        });
    });
    rt.frame(DT);
    rt.pointer_move(20.0, 12.0);
    rt.pointer_down(20.0, 12.0);
    rt.pointer_up(20.0, 12.0);
    rt.frame(DT);
    rt.frame(DT);
    assert_eq!(rt.state.columns.strip_offset(), 600.0);

    // 2. Stale reveal_active (no layout change) expires and does not yank a manually scrolled strip on grow.
    rt.update(|s, tx| s.columns.reveal_active(&s.look, tx));
    for _ in 0..4 {
        rt.frame(DT);
    }
    rt.update(|_, tx| tx.scroll_to_instant(keys::strip("t"), 0.0, 0.0));
    rt.frame(DT);
    set_strip_width(&mut rt, 680.0);
    assert_eq!(rt.state.columns.strip_offset(), 0.0);

    // 3. Animated truncate + strip shrink keeps the in-flight glide instead of snapping to target.
    let mut look = Look::fallback(false);
    look.animations = true;
    let mut rt = make_rt(4, 700.0, look, Some(3), false);
    assert_eq!(rt.state.columns.strip_offset(), 500.0);
    rt.update(|s, tx| {
        let look = s.look.clone();
        s.columns.truncate(3, &look, tx);
        s.sources.0.truncate(3);
        s.columns.set_active(0, &look, tx);
        s.width = 620.0;
    });
    rt.frame(DT);
    rt.frame(DT);
    let mid = rt.state.columns.strip_offset();
    assert!(
        mid > 0.0 && mid < 280.0,
        "truncate glide should stay animated on shrink, got offset {mid}"
    );
    settle(&mut rt);
    assert_eq!(rt.state.columns.strip_offset(), 0.0);

    // 4. Shrinking during an active RECHECK window (within 0.5 s of reveal) still immediately
    // keeps the active column visible when the prior glide target no longer covers it.
    let mut look = Look::fallback(false);
    look.animations = true;
    let mut rt = make_rt(4, 700.0, look, Some(3), false);
    rt.update(|s, tx| s.columns.reveal_active(&s.look, tx));
    for _ in 0..3 {
        rt.frame(DT);
    }
    set_strip_width(&mut rt, 600.0);
    assert_eq!(rt.state.columns.strip_offset(), 600.0);
}

#[test]
fn single_click_folder_press_keeps_active_column_and_strip_still() {
    let mut rt = make_rt(3, 500.0, Look::fallback(false), Some(2), false);
    rt.update(|s, _| {
        s.pointer =
            PointerSettings::default().modes(ClickModes::new(ClickCount::One, ClickCount::One));
    });
    rt.frame(0.6);
    let markers = |rt: &Runtime<Host>| {
        (
            rt.state.columns.active(),
            rt.state.columns.targeted(),
            rt.state.columns.strip_offset(),
        )
    };
    assert_eq!(markers(&rt), (2, 2, 400.0));
    let col1 = rt.state.columns.column_key(1).unwrap();
    // The open child, then a sibling folder.
    for id in [EntryId::new(101), EntryId::new(102)] {
        let row = row_in_col(&rt, &col1, id).unwrap().rect;
        let (x, y) = (row[0] + row[2] * 0.5, row[1] + row[3] * 0.5);
        rt.pointer_move(x, y);
        rt.frame(DT);
        rt.pointer_down(x, y);
        rt.frame(DT);
        assert_eq!(
            markers(&rt),
            (2, 2, 400.0),
            "press on {id:?} moved the strip"
        );
        rt.pointer_up(x, y);
        rt.frame(DT);
        settle(&mut rt);
        assert_eq!(
            markers(&rt),
            (2, 2, 400.0),
            "release on {id:?} moved the strip"
        );
    }
}

#[test]
fn replace_with_empty_sources_resets_active_and_targeted() {
    let look = Look::fallback(false);
    let mut tx = Tx::default();
    let mut columns = ColumnsState::new("t", Autoscroll::new());
    let sources = Sources((0..3).map(listing).collect());
    columns.replace(&sources, 2, &|_| None, &look, &mut tx);
    assert_eq!(columns.active(), 2);
    columns.replace(&Sources(vec![]), 0, &|_| None, &look, &mut tx);
    assert_eq!((columns.active(), columns.targeted()), (0, 0));
}

#[test]
fn blank_click_uses_the_target_columns_pointer_mode() {
    let mut rt = make_rt(2, W, Look::fallback(false), Some(0), false);
    rt.update(|s, _| {
        s.focus_depth = Some(1);
        let first = &mut s.columns.column_mut(0).unwrap().collection;
        first.selection.select_only(&s.sources.0[0], 3);
    });
    rt.frame(DT);
    click_empty(&mut rt, 1);
    assert_eq!(rt.state.columns.active(), 1);
    let second = &rt.state.columns.column(1).unwrap().collection;
    assert_eq!(second.selection.cursor(), Some(EntryId::new(101)));
    assert!(second.selection.is_empty());
    assert_eq!(
        rt.state
            .columns
            .column(0)
            .unwrap()
            .collection
            .selection
            .len(),
        1
    );

    rt.update(|s, tx| {
        let second = &mut s.columns.column_mut(1).unwrap().collection;
        second.selection.select_only(&s.sources.0[1], 3);
        s.columns.set_active(0, &s.look, tx);
    });
    rt.frame(DT);
    click_empty(&mut rt, 1);
    let second = &rt.state.columns.column(1).unwrap().collection;
    assert_eq!(second.selection.cursor(), Some(EntryId::new(104)));
    assert_eq!(second.selection.len(), 1);

    click_empty(&mut rt, 0);
    assert_eq!(rt.state.columns.active(), 0);
    let first = &rt.state.columns.column(0).unwrap().collection;
    assert_eq!(
        first.selection.selected_ids(&rt.state.sources.0[0]),
        [EntryId::new(1)]
    );
}

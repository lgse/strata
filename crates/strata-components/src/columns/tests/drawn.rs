// SPDX-License-Identifier: MIT

use rune::{Cx, El, Env, Runtime, Spring, Tx, col};
use strata_kit::look::Look;

use super::super::*;
use crate::collection::element::DropOver;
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
    fn source(&self, depth: usize) -> &dyn EntrySource {
        &self.0[depth]
    }
    fn version(&self, _depth: usize) -> u64 {
        1
    }
    fn title(&self, _depth: usize) -> &str {
        "Folder"
    }
    fn open_child(&self, depth: usize) -> Option<EntryId> {
        (depth + 1 < self.0.len()).then(|| self.0[depth].id_at(0))
    }
}

struct Host {
    sources: Sources,
    columns: ColumnsState,
    look: Look,
}

fn listing(depth: u64) -> ListSource {
    ListSource::new(
        (0..5)
            .map(|i| {
                ListEntry::new(
                    EntryId::new(depth * 100 + i + 1),
                    format!("folder {i}"),
                    EntryKind::Folder,
                    "",
                )
            })
            .collect(),
    )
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

fn view(s: &Host, cx: &mut Cx<Host>) -> El {
    col().size(W, H).child(view_of().build(s, cx))
}

fn host() -> Runtime<Host> {
    let look = Look::fallback(false);
    let mut host = Host {
        sources: Sources(vec![listing(0), listing(1)]),
        columns: ColumnsState::new("t", Autoscroll::new()),
        look,
    };
    let mut tx = Tx::default();
    for depth in 0..2 {
        let source = &host.sources.0[depth];
        host.columns.push(
            Opening::new(source, Listing::Complete),
            Focus::No,
            &host.look,
            &mut tx,
        );
    }
    let mut rt = Runtime::new(host, view, (W, H), Env::new(false, 1.0));
    rt.set_system_reduced_motion(false);
    rt.poll = Some(|s: &mut Host, t, tx| view_of().tick(s, t, tx));
    rt.frame(0.0);
    for _ in 0..24 {
        rt.frame(DT);
    }
    rt
}

#[test]
fn drop_targets_follow_drawn_columns_through_a_width_spring() {
    let mut rt = host();
    let v = view_of();
    let col0_first = EntryId::new(1);
    let col1_first = EntryId::new(101);
    // y = 50 sits inside row 0 below the 36 pt column header.
    let at_350 = Point::new(350.0, 50.0);
    let at_420 = Point::new(420.0, 50.0);

    // At rest (two 300 pt columns), x = 350 and x = 420 are over column 1's first folder row.
    assert_eq!(
        v.drop_target_at(&rt.state, at_350),
        Some((1, Some(col1_first)))
    );

    rt.update(|s, tx| {
        s.columns.set_column_width(0, 500.0);
        tx.animated();
        tx.motion(SPRING);
    });
    rt.frame(DT);
    assert_eq!(
        v.drop_target_at(&rt.state, at_350),
        Some((1, Some(col1_first))),
        "first widening frame keeps x = 350 over column 1's drawn row, not column 0's target"
    );

    rt.update(|s, tx| {
        super::super::view::drag_over(&v.sh, s, Some(at_350), tx);
    });
    assert_eq!(
        rt.state.columns.drag.hovered(),
        Some(1),
        "autoscroll pointer tracking follows drawn column 1 even when drop is not accepted"
    );
    assert_eq!(
        rt.state.columns.drop_column(),
        None,
        "refused or unaccepted column must not highlight as a drop column"
    );

    rt.update(|s, tx| {
        s.columns
            .column_mut(1)
            .expect("col 1")
            .collection
            .set_drop_over(Some(DropOver::Row(col1_first)));
        super::super::view::drag_over(&v.sh, s, Some(at_350), tx);
    });
    assert_eq!(
        rt.state.columns.drop_column(),
        None,
        "hovering a specific folder row highlights the row rather than the whole column"
    );

    rt.update(|s, tx| {
        s.columns
            .column_mut(1)
            .expect("col 1")
            .collection
            .set_drop_over(Some(DropOver::Background));
        super::super::view::drag_over(&v.sh, s, Some(at_350), tx);
    });
    assert_eq!(
        rt.state.columns.drop_column(),
        Some(1),
        "accepted background drop highlights column 1 through the width spring"
    );

    rt.update(|s, tx| {
        s.columns
            .column_mut(1)
            .expect("col 1")
            .collection
            .set_drop_over(None);
        super::super::view::drag_over(&v.sh, s, None, tx);
    });
    assert_eq!(rt.state.columns.drop_column(), None);

    // Once the spring settles at 500, both x = 350 and x = 420 belong to column 0's first row.
    for _ in 0..30 {
        rt.frame(DT);
    }
    assert_eq!(
        v.drop_target_at(&rt.state, at_420),
        Some((0, Some(col0_first)))
    );

    rt.update(|s, tx| {
        s.columns.set_column_width(0, 300.0);
        tx.animated();
        tx.motion(SPRING);
    });
    rt.frame(DT);
    assert_eq!(
        v.drop_target_at(&rt.state, at_420),
        Some((0, Some(col0_first))),
        "first shrinking frame still hits column 0's drawn folder row past its 300 pt target"
    );
}

fn row_fill_in_column(rt: &Runtime<Host>, col_key: &str, id: EntryId) -> Option<rune::Color> {
    let row_key = crate::collection::element::row_key(id);
    let prefix = format!("{col_key}/");
    let row = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(row_key.as_str()) && e.path.contains(&prefix))?
        .path;
    let row_prefix = format!("{row}/");
    rt.elements()
        .into_iter()
        .find(|e| e.path.starts_with(&row_prefix) && e.fill != rune::Color::TRANSPARENT)
        .map(|e| e.fill)
}

#[test]
fn open_ancestor_and_parent_folders_keep_distinct_fills_without_selection() {
    use strata_kit::slots::collection::{active_parent_fill, active_path_fill};

    let look = Look::fallback(false);
    let mut state = Host {
        sources: Sources(vec![listing(0), listing(1), listing(2)]),
        columns: ColumnsState::new("t", Autoscroll::new()),
        look,
    };
    let mut tx = Tx::default();
    for depth in 0..3 {
        let source = &state.sources.0[depth];
        state.columns.push(
            Opening::new(source, Listing::Complete),
            Focus::No,
            &state.look,
            &mut tx,
        );
    }
    state.columns.set_active(2, &state.look, &mut tx);
    let mut rt = Runtime::new(state, view, (W, H), Env::new(false, 1.0));
    rt.set_system_reduced_motion(false);
    rt.frame(0.0);
    for _ in 0..24 {
        rt.frame(DT);
    }

    let col0 = rt.state.columns.column_key(0).expect("col 0");
    let col1 = rt.state.columns.column_key(1).expect("col 1");
    assert_eq!(
        row_fill_in_column(&rt, &col0, EntryId::new(1)),
        Some(active_path_fill(&rt.state.look)),
        "open ancestor folder gets active_path_fill even when unselected"
    );
    assert_eq!(
        row_fill_in_column(&rt, &col0, EntryId::new(2)),
        None,
        "ordinary unselected sibling has no fill"
    );
    assert_eq!(
        row_fill_in_column(&rt, &col1, EntryId::new(101)),
        Some(active_parent_fill(&rt.state.look)),
        "immediate parent of active column gets active_parent_fill"
    );
}

#[test]
fn refused_drag_still_edge_autoscrolls_without_highlighting_column() {
    let look = Look::fallback(false);
    let mut state = Host {
        sources: Sources(vec![listing(0), listing(1), listing(2), listing(3)]),
        columns: ColumnsState::new("t", Autoscroll::new()),
        look,
    };
    let mut tx = Tx::default();
    for depth in 0..4 {
        let source = &state.sources.0[depth];
        state.columns.push(
            Opening::new(source, Listing::Complete),
            Focus::No,
            &state.look,
            &mut tx,
        );
    }
    let mut rt = Runtime::new(state, view, (W, H), Env::new(false, 1.0));
    rt.set_system_reduced_motion(false);
    rt.poll = Some(|s: &mut Host, t, tx| view_of().tick(s, t, tx));
    rt.frame(0.0);
    for _ in 0..10 {
        rt.frame(DT);
    }
    assert_eq!(rt.state.columns.strip_offset(), 0.0);

    // Park a refused drag (no column DropOver) near the right edge of the strip.
    let v = view_of();
    let near_right_edge = Point::new(W - 8.0, H / 2.0);
    rt.update(|s, tx| {
        super::super::view::drag_over(&v.sh, s, Some(near_right_edge), tx);
    });
    for _ in 0..15 {
        rt.frame(DT);
        assert_eq!(
            rt.state.columns.drop_column(),
            None,
            "refused drag must never highlight a column while autoscrolling"
        );
    }
    assert!(
        rt.state.columns.strip_offset() > 0.0,
        "refused URI drag near strip edge still autoscrolls horizontally"
    );
}

fn paints_row_focus_outline<S: 'static>(rt: &Runtime<S>, row_key: &str) -> bool {
    let row = rt
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(row_key))
        .unwrap_or_else(|| panic!("row `{row_key}` must be mounted"));
    let [rx, ry, rw, rh] = row.rect;
    rt.instances.iter().any(|inst| {
        inst.params[1] == rune::render::KIND_RECT
            && inst.fill[3] == 0.0
            && inst.border[3] > 0.5
            && inst.rect[0] >= rx - 1.0
            && inst.rect[1] >= ry - 1.0
            && inst.rect[0] + inst.rect[2] <= rx + rw + 1.0
            && inst.rect[1] + inst.rect[3] <= ry + rh + 1.0
    })
}

#[test]
fn active_column_cursor_ring_follows_strip_focus() {
    let look = Look::fallback(false);
    let mut state = Host {
        sources: Sources(vec![listing(0)]),
        columns: ColumnsState::new("t", Autoscroll::new()),
        look,
    };
    let mut tx = Tx::default();
    let source = &state.sources.0[0];
    state.columns.push(
        Opening::new(source, Listing::Complete),
        Focus::No,
        &state.look,
        &mut tx,
    );
    let mut rt = Runtime::new(
        state,
        |s: &Host, cx: &mut Cx<Host>| {
            col()
                .size(W, H)
                .child(rune::el().key("other").size(W, 24.0).focusable(true))
                .child(col().w(W).h(H - 24.0).child(view_of().build(s, cx)))
        },
        (W, H),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    rt.frame(DT);

    // Focus the strip and move the cursor with keyboard mode on.
    rt.update(|s, tx| {
        let col0 = s.columns.column_mut(0).expect("column 0");
        col0.collection.selection.move_cursor(
            &s.sources.0[0],
            0,
            crate::collection::selection::AnchorRule::Keep,
        );
        col0.collection.keyboard_moved();
        tx.focus("t", true);
    });
    rt.frame(DT);
    assert!(rt.state.columns.focused());
    assert!(
        rt.state
            .columns
            .column(0)
            .unwrap()
            .collection
            .cursor_shown()
    );
    assert!(paints_row_focus_outline(&rt, "row-1"));

    // Pushing a new column while focused inherits strip focus on the newly active column.
    rt.update(|s, tx| {
        s.sources.0.push(listing(1));
        let source = &s.sources.0[1];
        s.columns.push(
            Opening::new(source, Listing::Complete),
            Focus::FirstEntry,
            &s.look,
            tx,
        );
    });
    rt.frame(DT);
    assert!(
        rt.state
            .columns
            .column(1)
            .unwrap()
            .collection
            .cursor_shown()
    );
    assert!(
        !rt.state
            .columns
            .column(0)
            .unwrap()
            .collection
            .cursor_shown()
    );
    assert!(paints_row_focus_outline(&rt, "row-101"));
    assert!(!paints_row_focus_outline(&rt, "row-1"));

    // Moving focus out of the strip clears cursor_shown and removes the painted focus ring.
    rt.update(|_, tx| tx.focus("other", true));
    rt.frame(DT);
    assert!(!rt.state.columns.focused());
    assert!(
        !rt.state
            .columns
            .column(1)
            .unwrap()
            .collection
            .cursor_shown()
    );
    assert!(!paints_row_focus_outline(&rt, "row-101"));

    // Returning focus to the strip restores the active column's cursor ring.
    rt.update(|_, tx| tx.focus("t", true));
    rt.frame(DT);
    assert!(rt.state.columns.focused());
    assert!(
        rt.state
            .columns
            .column(1)
            .unwrap()
            .collection
            .cursor_shown()
    );
    assert!(paints_row_focus_outline(&rt, "row-101"));
}

fn rect_of(rt: &Runtime<Host>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("mounted element `{key}`"))
        .rect
}

fn host_with_look(look: Look) -> Runtime<Host> {
    let mut host = Host {
        sources: Sources(vec![listing(0), listing(1)]),
        columns: ColumnsState::new("t", Autoscroll::new()),
        look,
    };
    let mut tx = Tx::default();
    for depth in 0..2 {
        let source = &host.sources.0[depth];
        host.columns.push(
            Opening::new(source, Listing::Complete),
            Focus::No,
            &host.look,
            &mut tx,
        );
    }
    let mut rt = Runtime::new(host, view, (W, H), Env::new(false, 1.0));
    rt.set_system_reduced_motion(false);
    rt.poll = Some(|s: &mut Host, t, tx| view_of().tick(s, t, tx));
    rt.frame(0.0);
    for _ in 0..24 {
        rt.frame(DT);
    }
    rt
}

fn assert_caption_inside_header_and_above_row_one(rt: &Runtime<Host>, col_key: &str, label: &str) {
    let header = rect_of(rt, &keys::header(col_key));
    let caption = rect_of(rt, &keys::caption(col_key));
    let row_one = rect_of(rt, "row-1");

    let header_top = header[1];
    let header_bottom = header[1] + header[3];
    let caption_left = caption[0];
    let caption_top = caption[1];
    let caption_right = caption[0] + caption[2];
    let caption_bottom = caption[1] + caption[3];
    let row_one_top = row_one[1];

    assert!(
        caption[2] > 0.0 && caption[3] > 0.0,
        "{label}: caption must have non-zero size: {caption:?}"
    );
    assert!(
        caption_top >= header_top,
        "{label}: caption top ({caption_top}) must not clip above header ({header_top})"
    );
    assert!(
        caption_bottom <= header_bottom + 0.5,
        "{label}: caption bottom ({caption_bottom}) must stay inside header band ({header_bottom})"
    );
    assert!(
        caption_bottom <= row_one_top,
        "{label}: caption bottom ({caption_bottom}) must stay above row 1 ({row_one_top})"
    );
    assert!(
        caption_left >= header[0],
        "{label}: caption left ({caption_left}) must not overflow column left ({})",
        header[0]
    );
    assert!(
        caption_right <= header[0] + header[2],
        "{label}: caption right ({caption_right}) must not clip past column right ({})",
        header[0] + header[2]
    );
}

#[test]
fn resize_caption_stays_inside_header_band_and_clear_of_row_one() {
    use strata_kit::look::LookParams;

    for text_size in [13u16, 20, 28] {
        let params = LookParams {
            text_size,
            ..LookParams::default()
        };
        let look = Look::fallback(false).with_params(&params);
        let mut rt = host_with_look(look);
        let col0 = rt.state.columns.column_key(0).expect("col 0");
        let edge = rect_of(&rt, &keys::edge(&col0));
        let edge_x = edge[0] + edge[2] * 0.5;
        let edge_y = edge[1] + edge[3] * 0.5;

        // Resting on the resize edge past CAPTION_DELAY shows the caption inside the header band.
        rt.pointer_move(edge_x, edge_y);
        rt.frame(DT);
        rt.frame(0.45);
        assert_caption_inside_header_and_above_row_one(
            &rt,
            &col0,
            &format!("hover at {text_size}px"),
        );

        // Dragging the resize edge keeps the caption inside the header band and clear of row 1.
        rt.pointer_down(edge_x, edge_y);
        rt.frame(DT);
        rt.pointer_move(edge_x + 40.0, edge_y);
        rt.frame(DT);
        assert_caption_inside_header_and_above_row_one(
            &rt,
            &col0,
            &format!("drag at {text_size}px"),
        );

        rt.pointer_up(edge_x + 40.0, edge_y);
        rt.frame(DT);
    }
}

fn pulse_element_in_column(
    rt: &Runtime<Host>,
    col_key: &str,
    id: EntryId,
) -> Option<rune::runtime::ElementInfo> {
    let row_key = crate::collection::element::row_key(id);
    let prefix = format!("{col_key}/");
    let row = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(row_key.as_str()) && e.path.contains(&prefix))?
        .path;
    let row_prefix = format!("{row}/");
    rt.elements().into_iter().find(|e| {
        !e.exiting
            && e.path.starts_with(&row_prefix)
            && e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("active-path-pulse-"))
    })
}

fn three_column_host(look: Look) -> Runtime<Host> {
    let mut state = Host {
        sources: Sources(vec![listing(0), listing(1), listing(2)]),
        columns: ColumnsState::new("t", Autoscroll::new()),
        look,
    };
    let mut tx = Tx::default();
    for depth in 0..3 {
        let source = &state.sources.0[depth];
        state.columns.push(
            Opening::new(source, Listing::Complete),
            Focus::No,
            &state.look,
            &mut tx,
        );
    }
    state.columns.set_active(2, &state.look, &mut tx);
    state.columns.set_focused(true);
    let mut rt = Runtime::new(state, view, (W, H), Env::new(false, 1.0));
    rt.set_system_reduced_motion(false);
    rt.poll = Some(|s: &mut Host, t, tx| view_of().tick(s, t, tx));
    rt.frame(0.0);
    for _ in 0..30 {
        rt.frame(DT);
    }
    rt
}

fn click_empty_space(rt: &mut Runtime<Host>, depth: usize) {
    let vp = rt
        .state
        .columns
        .column(depth)
        .expect("column")
        .collection
        .viewport();
    // Five rows occupy ~150 pt from viewport top; click cleanly in empty space below them.
    let (x, y) = (vp.x + vp.w * 0.5, vp.y + vp.h - 24.0);
    rt.pointer_move(x, y);
    rt.frame(DT);
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_up(x, y);
    rt.frame(DT);
}

#[test]
fn empty_space_click_pulses_parent_row_for_420ms_and_expires_cleanly() {
    let mut rt = three_column_host(Look::fallback(false));
    let col0 = rt.state.columns.column_key(0).expect("col 0");
    let col1 = rt.state.columns.column_key(1).expect("col 1");

    assert!(
        pulse_element_in_column(&rt, &col1, EntryId::new(101)).is_none(),
        "no pulse before empty-space click"
    );
    assert_eq!(rt.wake_deadline(), None, "idle before empty-space click");

    // Empty-space click in column 2 (depth > 0) pulses column 1's parent folder row.
    click_empty_space(&mut rt, 2);
    let start = pulse_element_in_column(&rt, &col1, EntryId::new(101))
        .expect("parent folder row in column 1 mounts pulse overlay");
    assert!(
        pulse_element_in_column(&rt, &col1, EntryId::new(102)).is_none(),
        "sibling rows in column 1 must not pulse"
    );
    assert!(
        pulse_element_in_column(&rt, &col0, EntryId::new(1)).is_none(),
        "older ancestor row in column 0 must not pulse when clicking column 2"
    );
    assert!(
        rt.wake_deadline().is_some(),
        "active pulse arms a wake deadline for its 420 ms expiry"
    );

    // Mid-pulse (~180 ms): overlay stays mounted and its opacity eases down from peak.
    for _ in 0..10 {
        rt.frame(DT);
    }
    let mid = pulse_element_in_column(&rt, &col1, EntryId::new(101))
        .expect("pulse remains mounted mid-cycle");
    assert!(
        mid.opacity < start.opacity,
        "pulse opacity should ease out across the 420 ms cycle ({} -> {})",
        start.opacity,
        mid.opacity
    );

    // Past 420 ms: pulse expires cleanly with zero lingering wakeups or active animation frames.
    rt.frame(0.35);
    rt.frame(DT);
    assert!(
        pulse_element_in_column(&rt, &col1, EntryId::new(101)).is_none(),
        "pulse overlay must unmount once 420 ms elapse"
    );
    assert_eq!(
        rt.wake_deadline(),
        None,
        "expired pulse must drop wakeups cleanly"
    );
    assert!(
        !rt.frame(DT),
        "expired pulse must not keep requesting animation frames"
    );

    // Truncating the clicked child column mid-pulse clears the parent pulse immediately.
    click_empty_space(&mut rt, 2);
    assert!(pulse_element_in_column(&rt, &col1, EntryId::new(101)).is_some());
    rt.update(|s, tx| {
        s.columns.truncate(2, &s.look, tx);
    });
    rt.frame(DT);
    assert!(
        pulse_element_in_column(&rt, &col1, EntryId::new(101)).is_none(),
        "closing the child column clears the parent pulse"
    );
    assert!(
        rt.state.columns.parent_pulse.get().is_none(),
        "parent_pulse state cleared on truncate"
    );

    // Clicking empty space in the root column (depth == 0) is a no-op for the parent pulse.
    click_empty_space(&mut rt, 0);
    assert!(
        rt.state.columns.parent_pulse.get().is_none(),
        "root column empty-space click must not start a parent pulse"
    );
}

#[test]
fn parent_pulse_invalidates_only_parent_row_and_skips_per_frame_row_rebuilds() {
    use std::cell::Cell;
    use std::rc::Rc;

    struct CountedHost {
        host: Host,
        built: Rc<Cell<usize>>,
    }

    fn counted_view_of(built: Rc<Cell<usize>>) -> ColumnsView<CountedHost> {
        ColumnsView::new(
            |s: &CountedHost| ColumnsParts {
                sources: &s.host.sources,
                state: &s.host.columns,
                look: &s.host.look,
            },
            |s: &mut CountedHost| ColumnsPartsMut {
                sources: &s.host.sources,
                state: &mut s.host.columns,
                look: &s.host.look,
            },
        )
        .collection(move |_: &CountedHost, _, c| {
            let built = built.clone();
            c.label(crate::collection::element::Slot::pure(
                move |_: &CountedHost, rcx| {
                    built.set(built.get() + 1);
                    rune::text(rcx.entry.name.to_owned())
                },
            ))
        })
    }

    let look = Look::fallback(false);
    let mut host = Host {
        sources: Sources(vec![listing(0), listing(1)]),
        columns: ColumnsState::new("t", Autoscroll::new()),
        look,
    };
    let mut tx = Tx::default();
    for depth in 0..2 {
        let source = &host.sources.0[depth];
        host.columns.push(
            Opening::new(source, Listing::Complete),
            Focus::No,
            &host.look,
            &mut tx,
        );
    }
    host.columns.set_active(1, &host.look, &mut tx);
    let built = Rc::new(Cell::new(0));
    let mut rt = Runtime::new(
        CountedHost { host, built },
        |s: &CountedHost, cx: &mut Cx<CountedHost>| {
            col()
                .size(W, H)
                .child(counted_view_of(s.built.clone()).build(s, cx))
        },
        (W, H),
        Env::new(false, 1.0),
    );
    rt.set_system_reduced_motion(false);
    rt.poll = Some(|s: &mut CountedHost, t, tx| counted_view_of(s.built.clone()).tick(s, t, tx));
    rt.frame(0.0);
    for _ in 0..30 {
        rt.frame(DT);
    }

    // Trigger empty-space click in column 1 to pulse column 0's parent folder row.
    let vp = rt
        .state
        .host
        .columns
        .column(1)
        .expect("col 1")
        .collection
        .viewport();
    let (x, y) = (vp.x + vp.w * 0.5, vp.y + vp.h - 24.0);
    rt.pointer_move(x, y);
    rt.frame(DT);
    let before_start = rt.state.built.get();
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_up(x, y);
    rt.frame(DT);
    assert_eq!(
        rt.state.built.get() - before_start,
        1,
        "starting the parent pulse should rebuild only the single parent row"
    );

    // Intermediate animation frames run the GPU sequence with zero row rebuilds.
    let mid_start = rt.state.built.get();
    for _ in 0..12 {
        rt.frame(DT);
    }
    assert_eq!(
        rt.state.built.get() - mid_start,
        0,
        "intermediate pulse animation frames must not rebuild any rows"
    );

    // Expiry past 420 ms rebuilds only the single parent row once to unmount the overlay.
    let before_end = rt.state.built.get();
    rt.frame(0.35);
    rt.frame(DT);
    assert_eq!(
        rt.state.built.get() - before_end,
        1,
        "expiring the parent pulse should rebuild only the single parent row"
    );
}

#[test]
fn empty_space_click_parent_pulse_respects_animations_and_reduced_motion() {
    // 1. look.animations == false skips starting a pulse and arms no wakeups.
    let mut no_anim = Look::fallback(false);
    no_anim.animations = false;
    let mut rt = three_column_host(no_anim);
    let col1 = rt.state.columns.column_key(1).expect("col 1");
    click_empty_space(&mut rt, 2);
    assert!(
        pulse_element_in_column(&rt, &col1, EntryId::new(101)).is_none(),
        "look.animations = false must skip the parent pulse"
    );
    assert_eq!(
        rt.wake_deadline(),
        None,
        "look.animations = false must not arm pulse wakeups"
    );

    // 2. System reduced motion skips starting a pulse even when look.animations == true.
    let mut rt = three_column_host(Look::fallback(false));
    let col1 = rt.state.columns.column_key(1).expect("col 1");
    rt.set_system_reduced_motion(true);
    rt.frame(DT);
    click_empty_space(&mut rt, 2);
    assert!(
        pulse_element_in_column(&rt, &col1, EntryId::new(101)).is_none(),
        "system reduced motion must skip the parent pulse"
    );
    assert_eq!(
        rt.wake_deadline(),
        None,
        "system reduced motion must not arm pulse wakeups"
    );

    // 3. Enabling system reduced motion mid-pulse clears the pulse overlay immediately.
    rt.set_system_reduced_motion(false);
    rt.frame(DT);
    click_empty_space(&mut rt, 2);
    assert!(
        pulse_element_in_column(&rt, &col1, EntryId::new(101)).is_some(),
        "pulse starts when reduced motion is off"
    );
    rt.set_system_reduced_motion(true);
    rt.frame(DT);
    assert!(
        pulse_element_in_column(&rt, &col1, EntryId::new(101)).is_none(),
        "enabling reduced motion mid-pulse clears the pulse overlay"
    );
    assert!(rt.state.columns.parent_pulse.get().is_none());
}

fn painted_row_fill_alpha<S: 'static>(rt: &Runtime<S>, row_rect: [f32; 4]) -> Option<f32> {
    let [rx, ry, rw, rh] = row_rect;
    rt.instances
        .iter()
        .find(|inst| {
            inst.params[1] == rune::render::KIND_RECT
                && inst.fill[3] > 0.0
                && inst.rect[0] >= rx - 1.0
                && inst.rect[1] >= ry - 1.0
                && inst.rect[0] + inst.rect[2] <= rx + rw + 1.0
                && inst.rect[1] + inst.rect[3] <= ry + rh + 1.0
        })
        .map(|inst| inst.fill[3])
}

#[test]
fn unfocused_selected_older_open_path_uses_17_percent_fill_and_drops_on_hover() {
    use strata_kit::slots::collection::{
        active_parent_fill, active_path_fill, active_path_unfocused_fill,
    };

    let look = strata_kit::theme::bundled_theme("tokyo-night")
        .expect("tokyo-night")
        .look();
    let mut rt = three_column_host(look);
    let col0 = rt.state.columns.column_key(0).expect("col 0");
    let col1 = rt.state.columns.column_key(1).expect("col 1");

    // Select the older open-path ancestor (`EntryId(1)`) in unfocused column 0 while column 2 is active.
    rt.update(|s, _| {
        let src0 = &s.sources.0[0];
        let col = s.columns.column_mut(0).expect("col 0");
        col.collection.selection.select_only(src0, 0);
        col.collection.note_selection(src0);
    });
    for _ in 0..30 {
        rt.frame(DT);
    }

    let unfocused = active_path_unfocused_fill(&rt.state.look);
    let generic = active_path_fill(&rt.state.look);
    let parent = active_parent_fill(&rt.state.look);
    assert_ne!(unfocused, generic);
    assert_ne!(unfocused, parent);

    assert_eq!(
        row_fill_in_column(&rt, &col0, EntryId::new(1)),
        Some(unfocused),
        "selected older open-path row in unfocused column uses 17% active_path_unfocused_fill"
    );
    assert_eq!(
        row_fill_in_column(&rt, &col1, EntryId::new(101)),
        Some(parent),
        "immediate parent row keeps 28% active_parent_fill"
    );

    // Hovering the unfocused-selected older open-path row drops the 17% fill to hover fill.
    let row0_rect = {
        let row_key = crate::collection::element::row_key(EntryId::new(1));
        let prefix = format!("{col0}/");
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(row_key.as_str()) && e.path.contains(&prefix))
            .expect("col 0 row 0")
            .rect
    };
    let rest_alpha = painted_row_fill_alpha(&rt, row0_rect).expect("painted rest fill");
    assert!(
        (rest_alpha - unfocused.a).abs() < 1e-3,
        "rest painted alpha {rest_alpha} should match 17% ({})",
        unfocused.a
    );
    rt.pointer_move(
        row0_rect[0] + row0_rect[2] * 0.5,
        row0_rect[1] + row0_rect[3] * 0.5,
    );
    for _ in 0..30 {
        rt.frame(DT);
    }
    let hover_alpha = painted_row_fill_alpha(&rt, row0_rect).expect("painted hover fill");
    assert!(
        (hover_alpha - rt.state.look.kit.c.hover.a).abs() < 1e-3,
        "pointer hover drops 17% fill to hover alpha {} (got {hover_alpha})",
        rt.state.look.kit.c.hover.a
    );

    // Keyboard navigation suppresses hover, keeping the 17% fill steady under the resting pointer.
    rt.update(|s, _| {
        s.columns
            .column_mut(0)
            .expect("col 0")
            .collection
            .keyboard_moved();
    });
    for _ in 0..30 {
        rt.frame(DT);
    }
    let kbd_alpha = painted_row_fill_alpha(&rt, row0_rect).expect("painted keyboard fill");
    assert!(
        (kbd_alpha - unfocused.a).abs() < 1e-3,
        "keyboard navigation keeps 17% fill alpha {} (got {kbd_alpha})",
        unfocused.a
    );

    // Holding column 0 with a context menu restores the 24% active_path_fill without hover drop.
    rt.update(|s, _| {
        s.columns.set_context_selection(Some(0));
    });
    rt.pointer_move(
        row0_rect[0] + row0_rect[2] * 0.5 + 2.0,
        row0_rect[1] + row0_rect[3] * 0.5,
    );
    for _ in 0..30 {
        rt.frame(DT);
    }
    let menu_alpha = painted_row_fill_alpha(&rt, row0_rect).expect("painted context-menu fill");
    assert!(
        (menu_alpha - generic.a).abs() < 1e-3,
        "context-menu selection keeps 24% active_path_fill alpha {} without hover drop (got {menu_alpha})",
        generic.a
    );
}

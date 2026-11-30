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

fn view(s: &Host, _: &mut Cx<Host>) -> El {
    col().size(W, H).child(view_of().build(s))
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
        |s: &Host, _: &mut Cx<Host>| {
            col()
                .size(W, H)
                .child(rune::el().key("other").size(W, 24.0).focusable(true))
                .child(col().w(W).h(H - 24.0).child(view_of().build(s)))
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

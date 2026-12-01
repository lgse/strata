// SPDX-License-Identifier: MIT

use std::cell::RefCell;
use std::rc::Rc;

use rune::runtime::ElementInfo;
use rune::{Cursor, Cx, El, Env, Runtime, WheelEvent, col};
use strata_kit::look::Look;
use strata_kit::shape::LookParams;

use super::super::header::heading_cell_key;
use super::super::*;
use crate::collection::element::{Collection, CollectionState};
use crate::contract::{EntryId, EntryKind, ListEntry, ListSource};

const W: f32 = 900.0;
const H: f32 = 500.0;

struct Pane {
    listing: ListSource,
    coll: CollectionState,
    table: ListTableState,
    widths: ColumnWidths,
}

struct Host {
    panes: Vec<Pane>,
    layout: ColumnLayout,
    look: Look,
    sort: Option<SortShown>,
    sorts: Vec<SortIntent>,
    layouts: Vec<LayoutChange>,
    widths_heard: Vec<ColumnWidths>,
    shown: bool,
    /// What two host followers of each table's sideways scroll heard: (follower, pane, x).
    sideways: Rc<RefCell<Vec<(u8, usize, f32)>>>,
}

fn types(i: u64) -> &'static str {
    match i {
        7 => "A very long type description that only one row has",
        40 => "An even longer type description, far below the rows on screen ever",
        _ => "Text",
    }
}

fn columns() -> Vec<Column<Host>> {
    vec![
        Column::primary("name", "Name")
            .width(160.0)
            .min(160.0)
            .sortable(),
        Column::new("mode", "Mode", |_: &Host, _| {
            Cell::text("-rw-r--r--  644").mono()
        })
        .width(160.0)
        .min(80.0),
        Column::new("size", "Size", |_: &Host, _| Cell::text("1 kB"))
            .width(90.0)
            .min(70.0)
            .sortable(),
        Column::new("type", "Type", |_: &Host, rcx| {
            Cell::text(types(rcx.entry.id.get()))
        })
        .width(120.0)
        .min(80.0)
        .max(1000.0)
        .sortable(),
        Column::new("modified", "Modified", |_: &Host, _| {
            Cell::text("2026-01-01 00:00")
        })
        .width(150.0)
        .min(110.0)
        .sortable(),
    ]
}

fn pane(n: u64) -> Pane {
    let mut coll = CollectionState::new();
    coll.controllers.pointer = Some(Box::new(crate::collection::pointer::PointerIntent::new()));
    Pane {
        listing: ListSource::new(
            (0..n)
                .map(|i| {
                    ListEntry::new(
                        EntryId::new(i + 1),
                        format!("file {i:03}.txt"),
                        EntryKind::File,
                        "",
                    )
                })
                .collect(),
        ),
        coll,
        table: ListTableState::new(),
        widths: ColumnWidths::new(),
    }
}

impl Host {
    fn new(panes: usize, look: Look) -> Self {
        Self {
            panes: (0..panes).map(|_| pane(60)).collect(),
            layout: ColumnLayout::new(columns().iter().map(|c| c.id().clone())),
            look,
            sort: Some(SortShown {
                column: ColumnId::new("name"),
                dir: SortDir::Ascending,
            }),
            sorts: Vec::new(),
            layouts: Vec::new(),
            widths_heard: Vec::new(),
            shown: true,
            sideways: Rc::default(),
        }
    }
}

fn table(i: usize) -> ListTable<Host> {
    ListTable::new(
        &format!("t{i}"),
        columns(),
        move |s: &Host| ListParts {
            source: &s.panes[i].listing,
            collection: &s.panes[i].coll,
            table: &s.panes[i].table,
            layout: &s.layout,
            widths: &s.panes[i].widths,
            sort: s.sort.clone(),
            look: &s.look,
        },
        move |s: &mut Host| &mut s.panes[i].table,
    )
    .on_sort(|s: &mut Host, intent, _| s.sorts.push(intent))
    .on_layout(|s: &mut Host, change, _| {
        s.layout = change.layout.clone();
        s.layouts.push(change);
    })
    .on_widths(move |s: &mut Host, widths, _| {
        s.panes[i].widths = widths.clone();
        s.widths_heard.push(widths);
    })
    .follow_sideways(move |s: &Host| {
        let log = s.sideways.clone();
        move |p: rune::ScrollPos| log.borrow_mut().push((1, i, p.offset[0]))
    })
    .follow_sideways(move |s: &Host| {
        let log = s.sideways.clone();
        move |p: rune::ScrollPos| log.borrow_mut().push((2, i, p.offset[0]))
    })
}

fn base(i: usize) -> Collection<Host> {
    Collection::new(
        format!("list{i}"),
        move |s: &Host| (&s.panes[i].listing, &s.panes[i].coll),
        move |s: &mut Host| {
            let p = &mut s.panes[i];
            (&p.listing, &mut p.coll)
        },
        |s: &Host| &s.look,
        |_: &Host| 1,
    )
}

fn view(s: &Host, _: &mut Cx<Host>) -> El {
    let mut layer = Vec::new();
    let mut page = rune::row().size(W, H);
    if s.shown {
        let w = W / s.panes.len() as f32;
        for i in 0..s.panes.len() {
            page = page.child(
                col()
                    .key(format!("pane{i}"))
                    .w(w)
                    .h_full()
                    .child(table(i).build(s, base(i), &mut layer)),
            );
        }
    }
    rune_kit::root(page, layer)
}

fn runtime(host: Host) -> Runtime<Host> {
    let mut rt = Runtime::new(host, view, (W, H), Env::new(false, 1.0));
    rt.frame(0.0);
    settle(&mut rt);
    rt
}

fn settle(rt: &mut Runtime<Host>) {
    for _ in 0..10 {
        rt.frame(1.0 / 60.0);
    }
}

fn element(rt: &Runtime<Host>, path: &str) -> Option<ElementInfo> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && (e.path == path || e.path.ends_with(&format!("/{path}"))))
}

fn rect(rt: &Runtime<Host>, path: &str) -> [f32; 4] {
    element(rt, path)
        .unwrap_or_else(|| panic!("no element {path}"))
        .visible
}

/// Presses at `(x, y)`, moves by `dx` in `steps`, then releases.
fn drag(rt: &mut Runtime<Host>, x: f32, y: f32, dx: f32, steps: usize) {
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    for k in 1..=steps {
        rt.pointer_move(x + dx * k as f32 / steps as f32, y);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(x + dx, y);
    settle(rt);
}

fn heading(rt: &Runtime<Host>, pane: usize, id: &str) -> [f32; 4] {
    rect(
        rt,
        &format!(
            "t{pane}-headings/{}/{}",
            heading_cell_key(id),
            heading_key(id)
        ),
    )
}

#[test]
fn a_resize_follows_the_pointer_from_the_drawn_width_and_the_host_hears_it_once() {
    let mut rt = runtime(Host::new(1, Look::fallback(false)));
    let [x, y, w, h] = heading(&rt, 0, "size");
    let (px, py) = (x + w - 3.0, y + h / 2.0);
    rt.pointer_down(px, py);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(px + 12.0, py);
    rt.frame(1.0 / 60.0);
    let (col, live) = rt.state.panes[0].table.resizing().expect("resizing");
    assert_eq!(col.as_str(), "size");
    assert_eq!(live, 90.0 + 12.0, "from the drawn 90 pt, no jump");
    rt.pointer_move(px + 30.0, py);
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.widths_heard.is_empty(),
        "nothing until the release"
    );
    rt.pointer_up(px + 30.0, py);
    settle(&mut rt);
    assert_eq!(rt.state.widths_heard.len(), 1);
    assert_eq!(
        rt.state.panes[0].widths.get(&ColumnId::new("size")),
        Some(120.0)
    );
    assert_eq!(
        rt.state.panes[0].widths.get(&ColumnId::new("name")),
        None,
        "list: Name is saved only after it is resized itself"
    );
    assert!(
        rt.state.layouts.is_empty() && rt.state.sorts.is_empty(),
        "never a reorder or a sort"
    );
}

#[test]
fn at_a_larger_text_size_a_resize_hands_the_host_base_units() {
    let big = Look::fallback(false).with_params(&LookParams {
        text_size: 26,
        ..LookParams::default()
    });
    let mut rt = runtime(Host::new(1, big));
    let [x, y, w, h] = heading(&rt, 0, "size");
    assert_eq!(w, 180.0, "90 base points at twice the size");
    drag(&mut rt, x + w - 3.0, y + h / 2.0, 40.0, 4);
    assert_eq!(
        rt.state.panes[0].widths.get(&ColumnId::new("size")),
        Some(110.0),
        "40 pt drawn is 20 base points"
    );
}

#[test]
fn a_double_press_on_the_edge_fits_the_column_to_the_widest_cell_on_screen() {
    let mut rt = runtime(Host::new(1, Look::fallback(false)));
    let [x, y, w, h] = heading(&rt, 0, "type");
    let (px, py) = (x + w - 3.0, y + h / 2.0);
    rt.pointer_down(px, py);
    rt.pointer_up(px, py);
    rt.frame(0.1);
    rt.pointer_down(px, py);
    rt.pointer_up(px, py);
    settle(&mut rt);
    let fitted = rt.state.panes[0]
        .widths
        .get(&ColumnId::new("type"))
        .expect("fitted");
    let look = Look::fallback(false);
    let measure = |t: &str| rune::text::measure(t, &[], look.kit.ty.ui_compact, None).0;
    let on_screen = measure(types(7)) + 2.0 * look.space.sm;
    assert!(
        (fitted - on_screen).abs() <= 1.0,
        "{fitted} fits the widest cell on screen ({on_screen})"
    );
    assert!(
        fitted < measure(types(40)),
        "a row out of view isn't measured"
    );
    let shown = rt.state.panes[0].coll.visible_range();
    assert!(shown.contains(&6) && !shown.contains(&39), "{shown:?}");
}

#[test]
fn a_heading_drag_grabs_marks_the_drop_point_and_moves_no_heading() {
    let mut rt = runtime(Host::new(1, Look::fallback(false)));
    let [x, y, w, h] = heading(&rt, 0, "mode");
    let before: Vec<[f32; 4]> = ["name", "mode", "size", "type", "modified"]
        .iter()
        .map(|c| heading(&rt, 0, c))
        .collect();
    let (px, py) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_down(px, py);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(px + 6.0, py);
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.panes[0].table.reordering().is_none(),
        "below 10 pt"
    );
    assert!(element(&rt, "reorder-line").is_none());
    // Over Size's left half: Mode's own place, no line.
    rt.pointer_move(px + 20.0, py);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.cursor(), Cursor::Grabbing);
    assert!(element(&rt, "reorder-line").is_none(), "its own place");
    // Into Type's left half.
    let [tx, _, tw, _] = heading(&rt, 0, "type");
    rt.pointer_move(tx + 10.0, py);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let line = element(&rt, "reorder-line").expect("a line");
    assert!(line.path.contains("head-type/"), "{}", line.path);
    assert!(line.visible[0] < tx + tw / 2.0, "on Type's left edge");
    // Out of the strip, into the rows: no line.
    rt.pointer_move(tx + 10.0, py + 120.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(
        element(&rt, "reorder-line").is_none(),
        "outside the heading row"
    );
    // Past the last heading.
    let [mx, _, mw, _] = heading(&rt, 0, "modified");
    rt.pointer_move(mx + mw - 2.0, py);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let line = element(&rt, "reorder-line").expect("a line");
    assert!(line.path.contains("head-modified/"), "{}", line.path);
    assert!(
        line.visible[0] > mx + mw / 2.0,
        "on the last heading's right edge"
    );
    let after: Vec<[f32; 4]> = ["name", "mode", "size", "type", "modified"]
        .iter()
        .map(|c| heading(&rt, 0, c))
        .collect();
    assert_eq!(before, after, "the headings don't move");
    rt.key(rune::KeyEvent {
        key: rune::Key::Escape,
        mods: rune::Mods::default(),
    });
    settle(&mut rt);
    assert!(
        element(&rt, "reorder-line").is_none(),
        "Escape clears the line"
    );
    assert_ne!(
        rt.cursor(),
        Cursor::Grabbing,
        "Escape clears the cursor, with the button still down"
    );
    rt.pointer_up(mx + mw - 2.0, py);
    settle(&mut rt);
    assert!(element(&rt, "reorder-line").is_none());
    assert!(rt.state.layouts.is_empty());
}

#[test]
fn a_drop_on_the_columns_own_place_shows_no_line_and_changes_nothing() {
    let mut rt = runtime(Host::new(1, Look::fallback(false)));
    let [x, y, w, h] = heading(&rt, 0, "type");
    let (px, py) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_down(px, py);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(px + 20.0, py);
    settle(&mut rt);
    assert!(
        rt.state.panes[0].table.reordering().is_some(),
        "past the threshold"
    );
    assert!(element(&rt, "reorder-line").is_none(), "no line");
    rt.pointer_up(px + 20.0, py);
    settle(&mut rt);
    assert!(rt.state.layouts.is_empty(), "nothing changes");
    assert!(rt.state.sorts.is_empty(), "and it isn't a sort click");
}

#[test]
fn a_table_removed_mid_drag_leaves_the_order_and_comes_back_with_no_line() {
    let mut rt = runtime(Host::new(1, Look::fallback(false)));
    let [x, y, w, h] = heading(&rt, 0, "mode");
    let [tx, ..] = heading(&rt, 0, "type");
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(tx + 10.0, y + h / 2.0);
    settle(&mut rt);
    assert!(element(&rt, "reorder-line").is_some());
    rt.update(|s, _| {
        s.shown = false;
        s.panes[0].table.reset();
    });
    settle(&mut rt);
    rt.pointer_up(tx + 10.0, y + h / 2.0);
    settle(&mut rt);
    rt.update(|s, _| s.shown = true);
    settle(&mut rt);
    assert!(element(&rt, "reorder-line").is_none());
    assert_ne!(rt.cursor(), Cursor::Grabbing);
    assert!(rt.state.layouts.is_empty(), "the order is unchanged");
}

#[test]
fn two_tables_over_one_layout_both_hide_a_column_one_of_them_hid() {
    let mut rt = runtime(Host::new(2, Look::fallback(false)));
    assert!(
        element(
            &rt,
            &format!(
                "t1-headings/{}/{}",
                heading_cell_key("size"),
                heading_key("size")
            )
        )
        .is_some()
    );
    rt.update(|s, _| s.panes[0].table.open_columns_menu(MenuAt::Headings(None)));
    settle(&mut rt);
    // The menu's items after its group label: Name, Mode, then Size.
    let [x, y, w, h] = rect(&rt, "t0-headings-menu-item3");
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    settle(&mut rt);
    assert_eq!(rt.state.layouts.len(), 1);
    assert_eq!(rt.state.layouts[0].why, LayoutWhy::Visibility);
    for t in ["t0", "t1"] {
        assert!(
            element(
                &rt,
                &format!(
                    "{t}-headings/{}/{}",
                    heading_cell_key("size"),
                    heading_key("size")
                )
            )
            .is_none(),
            "{t} hides Size"
        );
    }
    assert!(rt.state.sorts.is_empty(), "never a sort");
}

#[test]
fn assistive_technology_presses_a_heading_to_sort() {
    let mut rt = runtime(Host::new(1, Look::fallback(false)));
    assert!(rt.accessibility_action(&heading_key("size"), rune::accesskit::Action::Click, None));
    settle(&mut rt);
    assert_eq!(
        rt.state.sorts,
        [SortIntent {
            column: ColumnId::new("size"),
            dir: SortDir::Ascending
        }]
    );
}

fn at_press(rt: &mut Runtime<Host>, id: &str) {
    assert!(rt.accessibility_action(&heading_key(id), rune::accesskit::Action::Click, None));
    settle(rt);
}

#[test]
fn an_assistive_press_after_a_reorder_released_outside_the_strip_sorts() {
    let mut rt = runtime(Host::new(1, Look::fallback(false)));
    let [x, y, w, h] = heading(&rt, 0, "size");
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(x + w / 2.0 - 30.0, y + h / 2.0 + 150.0);
    settle(&mut rt);
    rt.pointer_up(x + w / 2.0 - 30.0, y + h / 2.0 + 150.0);
    settle(&mut rt);
    at_press(&mut rt, "type");
    assert_eq!(rt.state.sorts.len(), 1, "the press on Type sorts");
}

/// As above, after a reorder drag Escape cancelled.
#[test]
fn an_assistive_press_after_an_escaped_reorder_sorts() {
    let mut rt = runtime(Host::new(1, Look::fallback(false)));
    let [x, y, w, h] = heading(&rt, 0, "size");
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(x + w / 2.0 + 40.0, y + h / 2.0);
    settle(&mut rt);
    rt.key(rune::KeyEvent {
        key: rune::Key::Escape,
        mods: rune::Mods::default(),
    });
    settle(&mut rt);
    rt.pointer_up(x + w / 2.0 + 40.0, y + h / 2.0);
    settle(&mut rt);
    at_press(&mut rt, "type");
    assert_eq!(rt.state.sorts.len(), 1, "the press on Type sorts");
}

#[test]
fn an_assistive_press_after_dragging_a_heading_that_doesnt_sort_sorts() {
    let mut rt = runtime(Host::new(1, Look::fallback(false)));
    let [x, y, w, h] = heading(&rt, 0, "mode");
    drag(&mut rt, x + w / 2.0, y + h / 2.0, 15.0, 3);
    assert!(rt.state.layouts.is_empty());
    at_press(&mut rt, "size");
    assert_eq!(rt.state.sorts.len(), 1, "the press on Size sorts");
}

#[test]
fn outside_the_heading_row_the_line_hides_and_a_release_changes_nothing() {
    let mut rt = runtime(Host::new(1, Look::fallback(false)));
    let [x, y, w, h] = heading(&rt, 0, "mode");
    let [tx, ..] = heading(&rt, 0, "type");
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(tx + 10.0, y + h / 2.0);
    settle(&mut rt);
    assert!(element(&rt, "reorder-line").is_some(), "over the headings");
    rt.pointer_move(tx + 10.0, y + h / 2.0 + 150.0);
    settle(&mut rt);
    assert!(
        element(&rt, "reorder-line").is_none(),
        "outside the heading row"
    );
    rt.pointer_up(tx + 10.0, y + h / 2.0 + 150.0);
    settle(&mut rt);
    assert!(rt.state.layouts.is_empty(), "the order is unchanged");
}

#[test]
fn an_assistive_press_after_a_sortable_heading_released_on_itself_sorts() {
    let mut rt = runtime(Host::new(1, Look::fallback(false)));
    let [x, y, w, h] = heading(&rt, 0, "type");
    drag(&mut rt, x + w / 2.0, y + h / 2.0, 20.0, 4);
    assert!(rt.state.layouts.is_empty(), "its own place");
    assert!(rt.state.sorts.is_empty(), "the release isn't a sort click");
    at_press(&mut rt, "size");
    assert_eq!(rt.state.sorts.len(), 1, "the press on Size sorts");
}

#[test]
fn an_assistive_press_after_a_release_over_a_clipped_heading_sorts() {
    // Two 450 pt panes, narrower than the columns: Type's heading runs past pane 0's edge.
    let mut rt = runtime(Host::new(2, Look::fallback(false)));
    let [x, y, w, h] = heading(&rt, 0, "type");
    let full = element(
        &rt,
        &format!(
            "t0-headings/{}/{}",
            heading_cell_key("type"),
            heading_key("type")
        ),
    )
    .unwrap()
    .rect;
    assert!(full[2] > w + 20.0, "clipped: drawn {w} of {}", full[2]);
    let right = x + w;
    rt.pointer_down(right - 15.0, y + h / 2.0);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(right - 40.0, y + h / 2.0);
    settle(&mut rt);
    rt.pointer_move(right + 10.0, y + h / 2.0);
    settle(&mut rt);
    rt.pointer_up(right + 10.0, y + h / 2.0);
    settle(&mut rt);
    assert!(rt.state.sorts.is_empty());
    at_press(&mut rt, "size");
    assert_eq!(rt.state.sorts.len(), 1, "the press on Size sorts");
}

#[test]
fn a_sideways_scroll_reaches_both_bars_and_every_follower_and_the_rows_bar_stays_in_reach() {
    let mut rt = runtime(Host::new(3, Look::fallback(false)));
    let [px, py, pw, ph] = rect(&rt, "pane0");
    assert!(
        rt.state.panes[0].table.feed().get().max[1] > 0.0,
        "the rows overflow"
    );
    let thumb_x = |rt: &Runtime<Host>| rect(rt, "t0-sideways-bar/trough/thumb")[0];
    let before = thumb_x(&rt);
    rt.state.sideways.borrow_mut().clear();
    rt.pointer_move(px + pw / 2.0, py + ph / 2.0);
    rt.frame(1.0 / 60.0);
    rt.wheel_event(WheelEvent::new(-200.0, 0.0).at(px + pw / 2.0, py + ph / 2.0));
    rt.frame(1.0 / 60.0);
    let x = rt.state.panes[0].table.sideways_feed().get().offset[0];
    assert!(x > 100.0, "the table scrolled sideways: {x}");
    let heard = rt.state.sideways.borrow().clone();
    assert!(
        heard.contains(&(1, 0, x)) && heard.contains(&(2, 0, x)),
        "both followers heard {x}: {heard:?}"
    );
    assert!(thumb_x(&rt) > before, "the sideways bar's thumb followed");
    settle(&mut rt);

    // The rows' bar, at the pane's right edge: a drag down on it scrolls the rows.
    rt.pointer_move(px + pw / 2.0, py + ph / 2.0);
    rt.frame(1.0 / 60.0);
    let (bx, by) = (px + pw - 3.0, py + ph / 2.0);
    rt.pointer_move(bx, by);
    rt.frame(1.0 / 60.0);
    rt.pointer_down(bx, by);
    rt.frame(1.0 / 60.0);
    for k in 1..=5 {
        rt.pointer_move(bx, by + 20.0 * k as f32);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(bx, by + 100.0);
    settle(&mut rt);
    assert!(
        rt.state.panes[0].table.feed().get().offset[1] > 0.0,
        "the drag at the visible edge scrolled the rows"
    );
    assert!(
        rt.state.panes[0].coll.selection.is_empty(),
        "and selected nothing"
    );
}

#[test]
fn bottom_row_stays_interactive_when_sideways_bar_overflows() {
    let mut host = Host::new(3, Look::fallback(false));
    host.panes[0]
        .table
        .set_bar_mode(crate::scroll::BarMode::Always);
    let mut rt = runtime(host);
    assert!(
        rt.state.panes[0].table.sideways_overflows(),
        "three panes in 900 pt overflow sideways"
    );

    let vp_key = crate::collection::element::viewport_path("list0");
    let max_y = rt.state.panes[0].table.feed().get().max[1];
    assert!(max_y > 0.0, "rows must overflow vertically");
    rt.update(|_, tx| {
        tx.scroll_to_instant(vp_key.clone(), 0.0, max_y);
    });
    settle(&mut rt);

    let last_index = rt.state.panes[0].listing.len() - 1;
    let last_id = rt.state.panes[0].listing.id_at(last_index);
    let last_key = crate::collection::element::row_key(last_id);
    let last_rect = rt
        .elements()
        .into_iter()
        .find(|e| {
            !e.exiting && e.key.as_deref() == Some(last_key.as_str()) && e.path.contains("pane0")
        })
        .expect("last row")
        .rect;

    let before_x = rt.state.panes[0].table.sideways_feed().get().offset[0];
    let click_x = last_rect[0] + 200.0;
    let click_y = last_rect[1] + last_rect[3] - 1.5;
    rt.pointer_down(click_x, click_y);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(click_x, click_y);
    settle(&mut rt);

    assert!(
        rt.state.panes[0]
            .coll
            .selection
            .contains(&rt.state.panes[0].listing, last_id),
        "clicking the bottom edge of the last row selects it"
    );
    assert_eq!(
        rt.state.panes[0].table.sideways_feed().get().offset[0],
        before_x,
        "clicking the last row must not hit the horizontal scrollbar"
    );
}

#[test]
fn columns_menu_scales_rows_and_stays_inside_viewport_at_large_text_size() {
    fn view_with_button(s: &Host, _: &mut Cx<Host>) -> El {
        let mut layer = Vec::new();
        let t = table(0);
        let button = t.columns_button(s, &mut layer);
        let page = col()
            .w_full()
            .h_full()
            .child(
                rune::row()
                    .w_full()
                    .justify_end()
                    .padding(8.0)
                    .child(button),
            )
            .child(t.build(s, base(0), &mut layer));
        rune_kit::root(page, layer)
    }

    for (text_size, vp) in [(24u16, (W, H)), (48u16, (W, H)), (48u16, (420.0, 320.0))] {
        let look = Look::fallback(false).with_params(&LookParams {
            text_size,
            ..LookParams::default()
        });
        let line = strata_kit::typography::line_of(look.kit.ty.ui_compact);
        let mut rt = Runtime::new(
            Host::new(1, look),
            view_with_button,
            vp,
            Env::new(false, 1.0),
        );
        rt.frame(0.0);
        settle(&mut rt);

        let btn = element(&rt, "t0-columns-button")
            .expect("columns button")
            .visible;
        let (bx, by) = (btn[0] + btn[2] / 2.0, btn[1] + btn[3] / 2.0);
        rt.pointer_down(bx, by);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(bx, by);
        settle(&mut rt);

        let surface = element(&rt, "t0-columns-menu-menu")
            .expect("columns menu open")
            .visible;
        assert!(
            surface[0] >= 0.0
                && surface[1] >= 0.0
                && surface[0] + surface[2] <= vp.0 + 0.5
                && surface[1] + surface[3] <= vp.1 + 0.5,
            "text_size={text_size} vp={vp:?}: menu {surface:?} must fit inside viewport"
        );

        let mut rows: Vec<(String, [f32; 4])> = rt
            .elements()
            .into_iter()
            .filter(|e| {
                !e.exiting
                    && e.key
                        .as_deref()
                        .is_some_and(|k| k.starts_with("t0-columns-menu-item"))
            })
            .map(|e| (e.key.unwrap_or_default(), e.rect))
            .collect();
        assert!(
            rows.len() >= 6,
            "all column menu items drawn: {}",
            rows.len()
        );
        rows.sort_by(|a, b| a.1[1].total_cmp(&b.1[1]));
        for (key, rect) in &rows {
            assert!(
                rect[3] > line,
                "text_size={text_size} vp={vp:?}: {key} height {} must exceed line height {line}",
                rect[3]
            );
        }
        for pair in rows.windows(2) {
            let (ak, a) = &pair[0];
            let (bk, b) = &pair[1];
            assert!(
                a[1] + a[3] <= b[1] + 0.5,
                "text_size={text_size} vp={vp:?}: {ak} {a:?} overlaps {bk} {b:?}"
            );
        }
        let surface_right = surface[0] + surface[2];
        for el in rt.elements().into_iter().filter(|e| {
            !e.exiting
                && e.opacity > 0.0
                && e.text.is_some()
                && e.path.contains("/t0-columns-menu-menu/")
        }) {
            assert!(
                el.rect[0] >= surface[0] - 0.5 && el.rect[0] + el.rect[2] <= surface_right + 0.5,
                "text_size={text_size} vp={vp:?}: text {:?} rect {:?} bleeds outside {surface:?}",
                el.text,
                el.rect
            );
        }

        // Clicking a visible toggleable column item hides that column.
        let toggle_key = rows[1].0.clone();
        let target = element(&rt, &toggle_key).expect("toggle row").visible;
        assert!(
            target[3] > 0.0,
            "text_size={text_size} vp={vp:?}: {toggle_key} must be visible in menu {surface:?}"
        );
        let (tx, ty) = (target[0] + target[2] / 2.0, target[1] + target[3] / 2.0);
        rt.pointer_down(tx, ty);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(tx, ty);
        settle(&mut rt);
        assert!(
            !rt.state.layouts.is_empty(),
            "text_size={text_size} vp={vp:?}: clicking {toggle_key} emits a layout change"
        );
    }
}

#[test]
fn columns_menu_wheel_handoff_scrolls_rows_without_scrolling_overflowing_sidebar() {
    use std::cell::Cell;

    use rune::{GesturePhase, ScrollSpec, el};

    use crate::collection::element::viewport_path;
    use crate::scroll::WheelHandoff;

    thread_local! {
        static SIDEBAR_Y: Cell<f32> = const { Cell::new(0.0) };
    }
    SIDEBAR_Y.with(|y| y.set(0.0));

    fn view_with_sidebar(s: &Host, cx: &mut Cx<Host>) -> El {
        let mut layer = Vec::new();
        let vp = viewport_path("list0");
        let listing_rect = cx.window_layout(&vp);
        let viewports = listing_rect
            .map(|r| vec![(vp.clone(), r)])
            .unwrap_or_default();
        let handoff = WheelHandoff::new(listing_rect, viewports);
        let t = table(0).wheel_handoff(handoff);
        let button = t.columns_button(s, &mut layer);
        let sidebar = col()
            .key("sidebar-scroll")
            .w(180.0)
            .h_full()
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .on_scroll_offset(|pos| SIDEBAR_Y.with(|y| y.set(pos.offset[1])))
            .child(el().w_full().h(H * 4.0));
        let pane = col()
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .child(
                rune::row()
                    .w_full()
                    .justify_end()
                    .padding(8.0)
                    .child(button),
            )
            .child(t.build(s, base(0), &mut layer));
        rune_kit::root(
            rune::row().w_full().h_full().child(sidebar).child(pane),
            layer,
        )
    }

    let mut rt = Runtime::new(
        Host::new(1, Look::fallback(false)),
        view_with_sidebar,
        (W, H),
        Env::new(false, 1.0),
    );
    let wheel_down = |rt: &mut Runtime<Host>, x: f32, y: f32| {
        rt.wheel_event(
            WheelEvent::new(0.0, -120.0)
                .at(x, y)
                .phase(GesturePhase::Began),
        );
        rt.wheel_event(
            WheelEvent::new(0.0, 0.0)
                .at(x, y)
                .phase(GesturePhase::Ended),
        );
        settle(rt);
    };
    rt.frame(0.0);
    settle(&mut rt);

    // Wheel over the overflowing sidebar closes the menu without scrolling the sidebar.
    rt.update(|s, _| s.panes[0].table.open_columns_menu(MenuAt::Button));
    settle(&mut rt);
    assert!(rt.state.panes[0].table.columns_menu().is_some());
    wheel_down(&mut rt, 60.0, 200.0);
    assert!(
        rt.state.panes[0].table.columns_menu().is_none(),
        "wheel over sidebar closes columns menu"
    );
    assert_eq!(
        SIDEBAR_Y.with(Cell::get),
        0.0,
        "overflowing sidebar must not scroll"
    );
    assert_eq!(
        rt.state.panes[0].table.feed().get().offset[1],
        0.0,
        "rows must not scroll on sidebar wheel"
    );

    // Wheel over the rows viewport closes the menu and forwards the tick to scroll rows.
    rt.update(|s, _| s.panes[0].table.open_columns_menu(MenuAt::Button));
    settle(&mut rt);
    wheel_down(&mut rt, 300.0, H - 40.0);
    assert!(
        rt.state.panes[0].table.columns_menu().is_none(),
        "wheel over rows closes columns menu"
    );
    assert!(
        rt.state.panes[0].table.feed().get().offset[1] > 0.0,
        "wheel over rows scrolls the list table"
    );
    assert_eq!(SIDEBAR_Y.with(Cell::get), 0.0, "sidebar remains unmoved");
}

#[test]
fn columns_button_and_menus_accessibility_and_idle_status() {
    use rune::accesskit::Role;

    fn view_with_button(s: &Host, _: &mut Cx<Host>) -> El {
        let mut layer = Vec::new();
        let labels = ListTableLabels {
            button: "Spalten".to_owned(),
            ..ListTableLabels::default()
        };
        let t = table(0).labels(labels);
        let button = t.columns_button(s, &mut layer);
        let page = col()
            .size(W, H)
            .child(
                rune::row()
                    .w_full()
                    .justify_end()
                    .padding(8.0)
                    .child(button),
            )
            .child(t.build(s, base(0), &mut layer));
        rune_kit::root(page, layer)
    }

    let find_a11y = |rt: &Runtime<Host>, id: &str| {
        rt.accessibility_tree()
            .nodes
            .into_iter()
            .find(|(_, n)| n.author_id() == Some(id))
            .map(|(_, n)| {
                (
                    n.role(),
                    n.label().map(str::to_owned),
                    n.description().map(str::to_owned),
                )
            })
    };

    let mut rt = Runtime::new(
        Host::new(1, Look::fallback(false)),
        view_with_button,
        (W, H),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    settle(&mut rt);

    // Trigger exposes the translated label as name without duplicating it into description, while keeping tooltip.
    assert_eq!(
        find_a11y(&rt, "t0-columns-button"),
        Some((Role::Button, Some("Spalten".to_owned()), None))
    );
    let btn = rect(&rt, "t0-columns-button");
    rt.pointer_move(btn[0] + btn[2] * 0.5, btn[1] + btn[3] * 0.5);
    rt.frame(1.0 / 60.0);
    rt.frame(rt.help_delay + 0.1);
    assert_eq!(rt.help_tooltip().map(|(text, _)| text), Some("Spalten"));

    // Idle list omits any empty status node from the accessibility tree.
    assert_eq!(find_a11y(&rt, crate::collection::element::STATUS), None);

    // Button-anchored and heading-anchored Columns menus both expose role=Menu and the translated name.
    rt.update(|s, _| s.panes[0].table.open_columns_menu(MenuAt::Button));
    settle(&mut rt);
    assert_eq!(
        find_a11y(&rt, "t0-columns-menu-menu"),
        Some((Role::Menu, Some("Spalten".to_owned()), None))
    );

    rt.update(|s, _| s.panes[0].table.open_columns_menu(MenuAt::Headings(None)));
    settle(&mut rt);
    assert_eq!(
        find_a11y(&rt, "t0-headings-menu-menu"),
        Some((Role::Menu, Some("Spalten".to_owned()), None))
    );
}

#[test]
fn sorted_column_header_exposes_accesskit_sort_direction_and_localized_description() {
    use rune::accesskit::{Role, SortDirection};

    fn view_with_sort(s: &Host, _: &mut Cx<Host>) -> El {
        let mut layer = Vec::new();
        let labels = ListTableLabels {
            sorted_ascending: "Aufsteigend sortiert".to_owned(),
            sorted_descending: "Absteigend sortiert".to_owned(),
            ..ListTableLabels::default()
        };
        let t = table(0).labels(labels).on_sort(|s: &mut Host, intent, _| {
            s.sort = Some(SortShown {
                column: intent.column.clone(),
                dir: intent.dir,
            });
            s.sorts.push(intent);
        });
        let page = col().size(W, H).child(t.build(s, base(0), &mut layer));
        rune_kit::root(page, layer)
    }

    let heading_a11y = |rt: &Runtime<Host>, id: &str| {
        rt.accessibility_tree()
            .nodes
            .into_iter()
            .find(|(_, n)| n.author_id() == Some(id))
            .map(|(_, n)| {
                (
                    n.role(),
                    n.label().map(str::to_owned),
                    n.description().map(str::to_owned),
                    n.sort_direction(),
                )
            })
    };

    let click_heading = |rt: &mut Runtime<Host>, id: &str| {
        let r = rect(rt, id);
        let (x, y) = (r[0] + r[2] * 0.5, r[1] + r[3] * 0.5);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(x, y);
        settle(rt);
    };

    let mut rt = Runtime::new(
        Host::new(1, Look::fallback(false)),
        view_with_sort,
        (W, H),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    settle(&mut rt);

    // Initial state: Name sorted ascending; other headers expose no sort direction or description.
    assert_eq!(
        heading_a11y(&rt, "head-name"),
        Some((
            Role::Button,
            Some("Name".to_owned()),
            Some("Aufsteigend sortiert".to_owned()),
            Some(SortDirection::Ascending),
        ))
    );
    assert_eq!(
        heading_a11y(&rt, "head-size"),
        Some((Role::Button, Some("Size".to_owned()), None, None))
    );
    assert_eq!(
        heading_a11y(&rt, "head-mode"),
        Some((Role::Button, Some("Mode".to_owned()), None, None))
    );

    // Labelled column header buttons must not show hover tooltips.
    let head = rect(&rt, "head-name");
    rt.pointer_move(head[0] + head[2] * 0.5, head[1] + head[3] * 0.5);
    rt.frame(1.0 / 60.0);
    rt.frame(rt.help_delay + 0.1);
    assert_eq!(rt.help_tooltip(), None);

    // Clicking the active column flips sort direction to descending.
    click_heading(&mut rt, "head-name");
    assert_eq!(
        heading_a11y(&rt, "head-name"),
        Some((
            Role::Button,
            Some("Name".to_owned()),
            Some("Absteigend sortiert".to_owned()),
            Some(SortDirection::Descending),
        ))
    );
    assert_eq!(
        heading_a11y(&rt, "head-size"),
        Some((Role::Button, Some("Size".to_owned()), None, None))
    );

    // Clicking another sortable column moves both sort_direction and description to it.
    click_heading(&mut rt, "head-size");
    assert_eq!(
        heading_a11y(&rt, "head-name"),
        Some((Role::Button, Some("Name".to_owned()), None, None))
    );
    assert_eq!(
        heading_a11y(&rt, "head-size"),
        Some((
            Role::Button,
            Some("Size".to_owned()),
            Some("Aufsteigend sortiert".to_owned()),
            Some(SortDirection::Ascending),
        ))
    );

    // Clearing the sort removes both sort_direction and description from every header.
    rt.update(|s, _| s.sort = None);
    settle(&mut rt);
    assert_eq!(
        heading_a11y(&rt, "head-name"),
        Some((Role::Button, Some("Name".to_owned()), None, None))
    );
    assert_eq!(
        heading_a11y(&rt, "head-size"),
        Some((Role::Button, Some("Size".to_owned()), None, None))
    );
}

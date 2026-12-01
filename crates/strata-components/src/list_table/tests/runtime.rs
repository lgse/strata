// SPDX-License-Identifier: MIT

use std::cell::{Cell as StdCell, RefCell};
use std::rc::Rc;

use rune::accesskit::{Action, Role, SortDirection};
use rune::runtime::ElementInfo;
use rune::{Cursor, Cx, El, Env, GesturePhase, Runtime, ScrollSpec, WheelEvent, col, el};
use strata_kit::look::Look;
use strata_kit::shape::LookParams;

use super::super::header::heading_cell_key;
use super::super::*;
use crate::collection::element::{Collection, CollectionState, row_key, viewport_path};
use crate::contract::{EntryId, EntryKind, ListEntry, ListSource};
use crate::scroll::WheelHandoff;

const W: f32 = 900.0;
const H: f32 = 500.0;
const DT: f64 = 1.0 / 60.0;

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
    with_button: bool,
    with_sidebar: bool,
    update_sort: bool,
    labels: Option<ListTableLabels>,
    sideways: Rc<RefCell<Vec<(u8, usize, f32)>>>,
    sidebar_y: Rc<StdCell<f32>>,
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

impl Host {
    fn new(panes: usize, look: Look) -> Self {
        let make_pane = || {
            let mut coll = CollectionState::new();
            coll.controllers.pointer =
                Some(Box::new(crate::collection::pointer::PointerIntent::new()));
            let entries = (0..60u64)
                .map(|i| {
                    ListEntry::new(
                        EntryId::new(i + 1),
                        format!("file {i:03}.txt"),
                        EntryKind::File,
                        "",
                    )
                })
                .collect();
            Pane {
                listing: ListSource::new(entries),
                coll,
                table: ListTableState::new(),
                widths: ColumnWidths::new(),
            }
        };
        Self {
            panes: (0..panes).map(|_| make_pane()).collect(),
            layout: ColumnLayout::new(columns().iter().map(|c| c.id().clone())),
            look,
            sort: Some(SortShown {
                column: ColumnId::new("name"),
                dir: SortDir::Ascending,
            }),
            sorts: Vec::new(),
            layouts: Vec::new(),
            widths_heard: Vec::new(),
            with_button: false,
            with_sidebar: false,
            update_sort: false,
            labels: None,
            sideways: Rc::default(),
            sidebar_y: Rc::default(),
        }
    }
}

fn table(i: usize, s: &Host) -> ListTable<Host> {
    let mut t = ListTable::new(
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
    .on_sort(|s: &mut Host, intent, _| {
        if s.update_sort {
            s.sort = Some(SortShown {
                column: intent.column.clone(),
                dir: intent.dir,
            });
        }
        s.sorts.push(intent);
    })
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
    });
    if let Some(labels) = s.labels.clone() {
        t = t.labels(labels);
    }
    t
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

fn view(s: &Host, cx: &mut Cx<Host>) -> El {
    let mut layer = Vec::new();
    if s.with_button || s.with_sidebar {
        let mut t = table(0, s);
        if s.with_sidebar {
            let vp = viewport_path("list0");
            let r = cx.window_layout(&vp);
            t = t.wheel_handoff(WheelHandoff::new(
                r,
                r.map(|r| vec![(vp, r)]).unwrap_or_default(),
            ));
        }
        let button = t.columns_button(s, &mut layer);
        let pane = if s.with_sidebar {
            col().grow(1.0).min_w(0.0).h_full()
        } else {
            col().w_full().h_full()
        }
        .child(
            rune::row()
                .w_full()
                .justify_end()
                .padding(8.0)
                .child(button),
        )
        .child(t.build(s, base(0), &mut layer));
        let page = if s.with_sidebar {
            let sy = s.sidebar_y.clone();
            let sidebar = col()
                .key("sidebar-scroll")
                .w(180.0)
                .h_full()
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .on_scroll_offset(move |pos| sy.set(pos.offset[1]))
                .child(el().w_full().h(H * 4.0));
            rune::row().w_full().h_full().child(sidebar).child(pane)
        } else {
            pane
        };
        return rune_kit::root(page, layer);
    }
    let mut page = rune::row().size(W, H);
    let w = W / s.panes.len() as f32;
    for i in 0..s.panes.len() {
        page = page.child(
            col()
                .key(format!("pane{i}"))
                .w(w)
                .h_full()
                .child(table(i, s).build(s, base(i), &mut layer)),
        );
    }
    rune_kit::root(page, layer)
}

fn settle(rt: &mut Runtime<Host>) {
    for _ in 0..10 {
        rt.frame(DT);
    }
}

fn runtime_sized(host: Host, vp: (f32, f32)) -> Runtime<Host> {
    let mut rt = Runtime::new(host, view, vp, Env::new(false, 1.0));
    rt.frame(0.0);
    settle(&mut rt);
    rt
}

fn runtime(host: Host) -> Runtime<Host> {
    runtime_sized(host, (W, H))
}

fn element(rt: &Runtime<Host>, path: &str) -> Option<ElementInfo> {
    let tail = format!("/{path}");
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && (e.path == path || e.path.ends_with(&tail)))
}

fn rect(rt: &Runtime<Host>, path: &str) -> [f32; 4] {
    element(rt, path)
        .unwrap_or_else(|| panic!("no {path}"))
        .visible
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

fn drag(rt: &mut Runtime<Host>, x: f32, y: f32, dx: f32, steps: usize) {
    rt.pointer_down(x, y);
    rt.frame(DT);
    for k in 1..=steps {
        rt.pointer_move(x + dx * k as f32 / steps as f32, y);
        rt.frame(DT);
    }
    rt.pointer_up(x + dx, y);
    settle(rt);
}

fn click_el(rt: &mut Runtime<Host>, id: &str) {
    let r = rect(rt, id);
    let (x, y) = (r[0] + r[2] * 0.5, r[1] + r[3] * 0.5);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_up(x, y);
    settle(rt);
}

fn at_press(rt: &mut Runtime<Host>, id: &str) {
    assert!(rt.accessibility_action(&heading_key(id), Action::Click, None));
    settle(rt);
}

#[test]
fn column_resize_scaling_and_double_click_fit() {
    let mut rt = runtime(Host::new(1, Look::fallback(false)));
    let [x, y, w, h] = heading(&rt, 0, "size");
    let (px, py) = (x + w - 3.0, y + h / 2.0);
    rt.pointer_down(px, py);
    rt.frame(DT);
    rt.pointer_move(px + 12.0, py);
    rt.frame(DT);
    let (col_id, live) = rt.state.panes[0].table.resizing().expect("resizing");
    assert!(col_id.as_str() == "size" && live == 102.0 && rt.state.widths_heard.is_empty());
    rt.pointer_move(px + 30.0, py);
    rt.frame(DT);
    rt.pointer_up(px + 30.0, py);
    settle(&mut rt);
    assert!(
        rt.state.widths_heard.len() == 1
            && rt.state.panes[0].widths.get(&ColumnId::new("size")) == Some(120.0)
            && rt.state.panes[0]
                .widths
                .get(&ColumnId::new("name"))
                .is_none()
            && rt.state.layouts.is_empty()
            && rt.state.sorts.is_empty()
    );

    // Double-click edge fits widest visible cell, ignoring offscreen rows.
    let [x, y, w, h] = heading(&rt, 0, "type");
    let (px, py) = (x + w - 3.0, y + h / 2.0);
    for dt in [0.1, DT] {
        rt.pointer_down(px, py);
        rt.pointer_up(px, py);
        rt.frame(dt);
    }
    settle(&mut rt);
    let fitted = rt.state.panes[0]
        .widths
        .get(&ColumnId::new("type"))
        .unwrap();
    let look = Look::fallback(false);
    let measure = |t: &str| rune::text::measure(t, &[], look.kit.ty.ui_compact, None).0;
    assert!(
        (fitted - (measure(types(7)) + 2.0 * look.space.sm)).abs() <= 1.0
            && fitted < measure(types(40))
    );

    // At 2x text size, resize hands back base units.
    let big = Look::fallback(false).with_params(&LookParams {
        text_size: 26,
        ..Default::default()
    });
    let mut rt = runtime(Host::new(1, big));
    let [x, y, w, h] = heading(&rt, 0, "size");
    assert_eq!(w, 180.0);
    drag(&mut rt, x + w - 3.0, y + h / 2.0, 40.0, 4);
    assert_eq!(
        rt.state.panes[0].widths.get(&ColumnId::new("size")),
        Some(110.0)
    );
}

#[test]
fn heading_reorder_aborted_at_sort_and_shared_menu() {
    let mut rt = runtime(Host::new(1, Look::fallback(false)));
    let [x, y, w, h] = heading(&rt, 0, "mode");
    let (px, py) = (x + w / 2.0, y + h / 2.0);

    rt.pointer_down(px, py);
    rt.frame(DT);
    rt.pointer_move(px + 6.0, py);
    rt.frame(DT);
    assert!(
        rt.state.panes[0].table.reordering().is_none() && element(&rt, "reorder-line").is_none()
    );
    rt.pointer_move(px + 20.0, py);
    rt.frame(DT);
    rt.frame(DT);
    assert!(rt.cursor() == Cursor::Grabbing && element(&rt, "reorder-line").is_none());

    let [tx, _, tw, _] = heading(&rt, 0, "type");
    rt.pointer_move(tx + 10.0, py);
    rt.frame(DT);
    rt.frame(DT);
    let line = element(&rt, "reorder-line").expect("line");
    assert!(line.path.contains("head-type/") && line.visible[0] < tx + tw / 2.0);

    rt.pointer_move(tx + 10.0, py + 120.0);
    rt.frame(DT);
    rt.frame(DT);
    assert!(element(&rt, "reorder-line").is_none());

    rt.pointer_move(tx + 10.0, py);
    rt.frame(DT);
    rt.key(rune::KeyEvent {
        key: rune::Key::Escape,
        mods: rune::Mods::default(),
    });
    settle(&mut rt);
    rt.pointer_up(tx + 10.0, py);
    settle(&mut rt);
    assert!(
        element(&rt, "reorder-line").is_none()
            && rt.cursor() != Cursor::Grabbing
            && rt.state.layouts.is_empty()
    );
    at_press(&mut rt, "size");
    assert_eq!(
        rt.state.sorts,
        [SortIntent {
            column: ColumnId::new("size"),
            dir: SortDir::Ascending
        }]
    );

    // Two panes: hiding column via menu updates both panes without sorting.
    let mut rt = runtime(Host::new(2, Look::fallback(false)));
    rt.update(|s, _| s.panes[0].table.open_columns_menu(MenuAt::Headings(None)));
    settle(&mut rt);
    click_el(&mut rt, "t0-headings-menu-item3");
    assert!(
        rt.state.layouts.len() == 1
            && rt.state.layouts[0].why == LayoutWhy::Visibility
            && rt.state.sorts.is_empty()
    );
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
            .is_none()
        );
    }
}

#[test]
fn sideways_scroll_followers_vertical_bar_and_bottom_row() {
    let mut host = Host::new(3, Look::fallback(false));
    host.panes[0]
        .table
        .set_bar_mode(crate::scroll::BarMode::Always);
    let mut rt = runtime(host);
    let [px, py, pw, ph] = rect(&rt, "pane0");
    assert!(
        rt.state.panes[0].table.feed().get().max[1] > 0.0
            && rt.state.panes[0].table.sideways_overflows()
    );

    let before = rect(&rt, "t0-sideways-bar/trough/thumb")[0];
    rt.state.sideways.borrow_mut().clear();
    rt.pointer_move(px + pw / 2.0, py + ph / 2.0);
    rt.frame(DT);
    rt.wheel_event(WheelEvent::new(-200.0, 0.0).at(px + pw / 2.0, py + ph / 2.0));
    rt.frame(DT);
    let x = rt.state.panes[0].table.sideways_feed().get().offset[0];
    let heard = rt.state.sideways.borrow().clone();
    assert!(x > 100.0 && heard.contains(&(1, 0, x)) && heard.contains(&(2, 0, x)));
    assert!(rect(&rt, "t0-sideways-bar/trough/thumb")[0] > before);
    settle(&mut rt);

    // Vertical scrollbar drag scrolls without selecting.
    let (bx, by) = (px + pw - 3.0, py + ph / 2.0);
    rt.pointer_move(bx, by);
    rt.pointer_down(bx, by);
    rt.frame(DT);
    for k in 1..=5 {
        rt.pointer_move(bx, by + 20.0 * k as f32);
        rt.frame(DT);
    }
    rt.pointer_up(bx, by + 100.0);
    settle(&mut rt);
    assert!(
        rt.state.panes[0].table.feed().get().offset[1] > 0.0
            && rt.state.panes[0].coll.selection.is_empty()
    );

    // Bottom edge of last row remains clickable without scrolling sideways bar.
    let vp_key = viewport_path("list0");
    let max_y = rt.state.panes[0].table.feed().get().max[1];
    rt.update(|_, tx| tx.scroll_to_instant(vp_key.clone(), 0.0, max_y));
    settle(&mut rt);
    let last_id = rt.state.panes[0]
        .listing
        .id_at(rt.state.panes[0].listing.len() - 1);
    let last_key = row_key(last_id);
    let r = rt
        .elements()
        .into_iter()
        .find(|e| {
            !e.exiting && e.key.as_deref() == Some(last_key.as_str()) && e.path.contains("pane0")
        })
        .unwrap()
        .rect;
    let before_x = rt.state.panes[0].table.sideways_feed().get().offset[0];
    let (cx, cy) = (r[0] + 200.0, r[1] + r[3] - 1.5);
    rt.pointer_down(cx, cy);
    rt.frame(DT);
    rt.pointer_up(cx, cy);
    settle(&mut rt);
    assert!(
        rt.state.panes[0]
            .coll
            .selection
            .contains(&rt.state.panes[0].listing, last_id)
    );
    assert_eq!(
        rt.state.panes[0].table.sideways_feed().get().offset[0],
        before_x
    );
}

#[test]
fn columns_menu_fit_wheel_handoff_and_a11y() {
    // Columns menu fits constrained viewport at large text size & toggles layout on click.
    let look = Look::fallback(false).with_params(&LookParams {
        text_size: 48,
        ..Default::default()
    });
    let mut h = Host::new(1, look);
    h.with_button = true;
    let mut rt = runtime_sized(h, (420.0, 320.0));
    click_el(&mut rt, "t0-columns-button");
    let s = rect(&rt, "t0-columns-menu-menu");
    assert!(s[0] >= 0.0 && s[1] >= 0.0 && s[0] + s[2] <= 420.5 && s[1] + s[3] <= 320.5);
    click_el(&mut rt, "t0-columns-menu-item2");
    assert!(!rt.state.layouts.is_empty());

    // Wheel handoff closes menu over sidebar without scrolling it; over rows closes & scrolls rows.
    let mut h = Host::new(1, Look::fallback(false));
    h.with_sidebar = true;
    let mut rt = runtime(h);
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
    rt.update(|s, _| s.panes[0].table.open_columns_menu(MenuAt::Button));
    settle(&mut rt);
    wheel_down(&mut rt, 60.0, 200.0);
    assert!(
        rt.state.panes[0].table.columns_menu().is_none()
            && rt.state.sidebar_y.get() == 0.0
            && rt.state.panes[0].table.feed().get().offset[1] == 0.0
    );
    rt.update(|s, _| s.panes[0].table.open_columns_menu(MenuAt::Button));
    settle(&mut rt);
    wheel_down(&mut rt, 300.0, H - 40.0);
    assert!(
        rt.state.panes[0].table.columns_menu().is_none()
            && rt.state.panes[0].table.feed().get().offset[1] > 0.0
            && rt.state.sidebar_y.get() == 0.0
    );

    // Localized columns button tooltip/a11y, menu roles, and sort header descriptions.
    let mut h = Host::new(1, Look::fallback(false));
    h.with_button = true;
    h.update_sort = true;
    h.labels = Some(ListTableLabels {
        button: "Spalten".into(),
        sorted_ascending: "Aufsteigend sortiert".into(),
        sorted_descending: "Absteigend sortiert".into(),
        ..ListTableLabels::default()
    });
    let mut rt = runtime(h);
    let a11y = |rt: &Runtime<Host>, id: &str| {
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
    let sort_of = |rt: &Runtime<Host>, id: &str| a11y(rt, id).map(|(_, _, d, s)| (d, s));
    assert_eq!(
        a11y(&rt, "t0-columns-button"),
        Some((Role::Button, Some("Spalten".into()), None, None))
    );
    let btn = rect(&rt, "t0-columns-button");
    rt.pointer_move(btn[0] + btn[2] * 0.5, btn[1] + btn[3] * 0.5);
    rt.frame(DT);
    rt.frame(rt.help_delay + 0.1);
    assert!(
        rt.help_tooltip().map(|(t, _)| t) == Some("Spalten")
            && a11y(&rt, crate::collection::element::STATUS).is_none()
    );
    for (at, key) in [
        (MenuAt::Button, "t0-columns-menu-menu"),
        (MenuAt::Headings(None), "t0-headings-menu-menu"),
    ] {
        rt.update(|s, _| s.panes[0].table.open_columns_menu(at));
        settle(&mut rt);
        assert_eq!(
            a11y(&rt, key),
            Some((Role::Menu, Some("Spalten".into()), None, None))
        );
    }
    rt.update(|s, _| s.panes[0].table = ListTableState::new());
    settle(&mut rt);

    let (asc, desc) = (
        Some("Aufsteigend sortiert".into()),
        Some("Absteigend sortiert".into()),
    );
    assert_eq!(
        sort_of(&rt, "head-name"),
        Some((asc.clone(), Some(SortDirection::Ascending)))
    );
    assert_eq!(sort_of(&rt, "head-mode"), Some((None, None)));
    click_el(&mut rt, "head-name");
    assert_eq!(
        sort_of(&rt, "head-name"),
        Some((desc, Some(SortDirection::Descending)))
    );
    click_el(&mut rt, "head-size");
    assert_eq!(sort_of(&rt, "head-name"), Some((None, None)));
    assert_eq!(
        sort_of(&rt, "head-size"),
        Some((asc, Some(SortDirection::Ascending)))
    );
    rt.update(|s, _| s.sort = None);
    settle(&mut rt);
    assert_eq!(sort_of(&rt, "head-size"), Some((None, None)));
}

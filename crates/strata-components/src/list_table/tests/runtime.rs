// SPDX-License-Identifier: MIT

use std::cell::{Cell as StdCell, RefCell};
use std::rc::Rc;

use rune::accesskit::{Action, Role, SortDirection};
use rune::runtime::ElementInfo;
use rune::{
    Cursor, Cx, El, Env, GesturePhase, Key, KeyEvent, Runtime, ScrollSpec, WheelEvent, col, el,
};
use strata_kit::look::Look;
use strata_kit::shape::LookParams;

use super::super::header::heading_cell_key;
use super::super::*;
use crate::collection::element::{
    Collection, CollectionState, Groups, STUCK, header_key, row_key, viewport_path,
};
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
    with_sidebar: bool,
    with_button: bool,
    labels: Option<ListTableLabels>,
    sideways: Rc<RefCell<Vec<(usize, f32)>>>,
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
    ]
}

impl Host {
    fn new(panes: usize, look: Look) -> Self {
        let pane = || {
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
            panes: (0..panes).map(|_| pane()).collect(),
            layout: ColumnLayout::new(columns().iter().map(|c| c.id().clone())),
            look,
            sort: Some(SortShown {
                column: ColumnId::new("name"),
                dir: SortDir::Ascending,
            }),
            sorts: Vec::new(),
            layouts: Vec::new(),
            widths_heard: Vec::new(),
            with_sidebar: false,
            with_button: false,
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
        s.sort = Some(SortShown {
            column: intent.column.clone(),
            dir: intent.dir,
        });
        s.sorts.push(intent);
    })
    .on_layout(|s: &mut Host, ch, _| {
        s.layout = ch.layout.clone();
        s.layouts.push(ch);
    })
    .on_widths(move |s: &mut Host, w, _| {
        s.panes[i].widths = w.clone();
        s.widths_heard.push(w);
    })
    .follow_sideways(move |s: &Host| {
        let l = s.sideways.clone();
        move |p: rune::ScrollPos| l.borrow_mut().push((i, p.offset[0]))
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
        let btn = t.columns_button(s, &mut layer);
        let pane = col()
            .grow(1.0)
            .min_w(0.0)
            .h_full()
            .child(rune::row().w_full().justify_end().padding(8.0).child(btn))
            .child(t.build(s, base(0), &mut layer));
        let page = if s.with_sidebar {
            let sy = s.sidebar_y.clone();
            let sb = col()
                .key("sidebar-scroll")
                .w(180.0)
                .h_full()
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .on_scroll_offset(move |p| sy.set(p.offset[1]))
                .child(el().w_full().h(H * 4.0));
            rune::row().w_full().h_full().child(sb).child(pane)
        } else {
            pane
        };
        return rune_kit::root(page, layer);
    }
    let w = W / s.panes.len() as f32;
    let page = (0..s.panes.len()).fold(rune::row().size(W, H), |p, i| {
        p.child(
            col()
                .key(format!("pane{i}"))
                .w(w)
                .h_full()
                .child(table(i, s).build(s, base(i), &mut layer)),
        )
    });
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
fn a11y_contains(rt: &Runtime<Host>, ancestor: &str, descendant: &str) -> bool {
    let update = rt.accessibility_tree();
    let by_id: std::collections::HashMap<_, _> =
        update.nodes.iter().map(|(id, n)| (*id, n)).collect();
    let Some((root_id, _)) = update
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some(ancestor))
    else {
        return false;
    };
    let mut stack = vec![*root_id];
    while let Some(id) = stack.pop() {
        let Some(node) = by_id.get(&id) else { continue };
        for &child in node.children() {
            if by_id
                .get(&child)
                .is_some_and(|n| n.author_id() == Some(descendant))
            {
                return true;
            }
            stack.push(child);
        }
    }
    false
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

#[test]
fn resize_double_click_fit_scaling_reorder_and_shared_menu() {
    let mut rt = runtime_sized(Host::new(1, Look::fallback(false)), (W, H));
    let [x, y, w, h] = heading(&rt, 0, "size");
    let (px, py) = (x + w - 3.0, y + h / 2.0);
    rt.pointer_down(px, py);
    rt.frame(DT);
    rt.pointer_move(px + 12.0, py);
    rt.frame(DT);
    assert!(
        rt.state.panes[0].table.resizing() == Some((&ColumnId::new("size"), 102.0))
            && rt.state.widths_heard.is_empty()
    );
    rt.pointer_move(px + 30.0, py);
    rt.frame(DT);
    rt.pointer_up(px + 30.0, py);
    settle(&mut rt);
    assert!(
        rt.state.widths_heard.len() == 1
            && rt.state.panes[0].widths.get(&ColumnId::new("size")) == Some(120.0)
            && rt.state.layouts.is_empty()
            && rt.state.sorts.is_empty()
    );

    // Double-click edge fits widest visible cell, ignoring offscreen row 40.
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
    let meas = |t: &str| rune::text::measure(t, &[], look.kit.ty.ui_compact, None).0;
    assert!(
        (fitted - (meas(types(7)) + 2.0 * look.space.sm)).abs() <= 1.0 && fitted < meas(types(40))
    );

    // Heading reorder threshold, line placement, Escape abort, AT sort.
    let [x, y, w, h] = heading(&rt, 0, "mode");
    let (px, py) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_down(px, py);
    rt.frame(DT);
    rt.pointer_move(px + 20.0, py);
    rt.frame(DT);
    rt.frame(DT);
    let [tx, _, tw, _] = heading(&rt, 0, "type");
    rt.pointer_move(tx + 10.0, py);
    rt.frame(DT);
    rt.frame(DT);
    let line = element(&rt, "reorder-line").expect("line");
    assert!(
        rt.cursor() == Cursor::Grabbing
            && line.path.contains("head-type/")
            && line.visible[0] < tx + tw / 2.0
    );
    rt.key(KeyEvent::from(Key::Escape));
    settle(&mut rt);
    rt.pointer_up(tx + 10.0, py);
    settle(&mut rt);
    assert!(
        element(&rt, "reorder-line").is_none()
            && rt.cursor() != Cursor::Grabbing
            && rt.state.layouts.is_empty()
    );
    assert!(rt.accessibility_action(&heading_key("size"), Action::Click, None));
    settle(&mut rt);
    assert_eq!(
        rt.state.sorts,
        [SortIntent {
            column: ColumnId::new("size"),
            dir: SortDir::Ascending
        }]
    );

    // At 2x text size, resize hands back base units.
    let big = Look::fallback(false).with_params(&LookParams {
        text_size: 26,
        ..Default::default()
    });
    let mut rt = runtime_sized(Host::new(1, big), (W, H));
    let [x, y, w, h] = heading(&rt, 0, "size");
    assert_eq!(w, 180.0);
    let (px, py) = (x + w - 3.0, y + h / 2.0);
    rt.pointer_down(px, py);
    rt.frame(DT);
    rt.pointer_move(px + 40.0, py);
    rt.frame(DT);
    rt.pointer_up(px + 40.0, py);
    settle(&mut rt);
    assert_eq!(
        rt.state.panes[0].widths.get(&ColumnId::new("size")),
        Some(110.0)
    );

    // Two panes: hiding column via menu updates both panes without sorting.
    let mut rt = runtime_sized(Host::new(2, Look::fallback(false)), (W, H));
    rt.update(|s, _| s.panes[0].table.open_columns_menu(MenuAt::Headings(None)));
    settle(&mut rt);
    click_el(&mut rt, "t0-headings-menu-item3");
    assert!(
        rt.state.layouts.len() == 1
            && rt.state.layouts[0].why == LayoutWhy::Visibility
            && rt.state.sorts.is_empty()
            && ["t0", "t1"].into_iter().all(|t| {
                element(
                    &rt,
                    &format!(
                        "{t}-headings/{}/{}",
                        heading_cell_key("size"),
                        heading_key("size")
                    ),
                )
                .is_none()
            })
    );
}

#[test]
fn sideways_scroll_vertical_bar_bottom_row_menu_handoff_and_a11y() {
    let mut host = Host::new(3, Look::fallback(false));
    host.panes[0]
        .table
        .set_bar_mode(crate::scroll::BarMode::Always);
    let mut rt = runtime_sized(host, (W, H));
    let [px, py, pw, ph] = rect(&rt, "pane0");
    let before = rect(&rt, "t0-sideways-bar/trough/thumb")[0];
    rt.state.sideways.borrow_mut().clear();
    rt.pointer_move(px + pw / 2.0, py + ph / 2.0);
    rt.frame(DT);
    rt.wheel_event(WheelEvent::new(-200.0, 0.0).at(px + pw / 2.0, py + ph / 2.0));
    rt.frame(DT);
    let x = rt.state.panes[0].table.sideways_feed().get().offset[0];
    assert!(
        x > 100.0
            && rt.state.sideways.borrow().contains(&(0, x))
            && rect(&rt, "t0-sideways-bar/trough/thumb")[0] > before
    );
    settle(&mut rt);

    // Vertical scrollbar drag scrolls without selecting; bottom edge of last row stays clickable.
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

    let (vp_key, max_y) = (
        viewport_path("list0"),
        rt.state.panes[0].table.feed().get().max[1],
    );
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
            && rt.state.panes[0].table.sideways_feed().get().offset[0] == before_x
    );

    // Large-text columns menu clamps in viewport & toggles layout.
    let mut h = Host::new(
        1,
        Look::fallback(false).with_params(&LookParams {
            text_size: 48,
            ..Default::default()
        }),
    );
    h.with_button = true;
    let mut rt = runtime_sized(h, (420.0, 320.0));
    click_el(&mut rt, "t0-columns-button");
    let s = rect(&rt, "t0-columns-menu-menu");
    assert!(s[0] >= 0.0 && s[1] >= 0.0 && s[0] + s[2] <= 420.5 && s[1] + s[3] <= 320.5);
    click_el(&mut rt, "t0-columns-menu-item2");
    assert!(!rt.state.layouts.is_empty());

    // Localized columns button/menu/sort a11y + wheel handoff.
    let mut h = Host::new(1, Look::fallback(false));
    h.with_sidebar = true;
    h.labels = Some(ListTableLabels {
        button: "Spalten".into(),
        sorted_ascending: "Aufsteigend sortiert".into(),
        sorted_descending: "Absteigend sortiert".into(),
        ..ListTableLabels::default()
    });
    let mut rt = runtime_sized(h, (W, H));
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
    let btn = rect(&rt, "t0-columns-button");
    rt.pointer_move(btn[0] + btn[2] * 0.5, btn[1] + btn[3] * 0.5);
    rt.frame(DT);
    rt.frame(rt.help_delay + 0.1);
    assert!(
        a11y(&rt, "t0-columns-button") == Some((Role::Button, Some("Spalten".into()), None, None))
            && rt.help_tooltip().map(|(t, _)| t) == Some("Spalten")
            && a11y(&rt, crate::collection::element::STATUS).is_none()
    );
    rt.update(|s, _| s.panes[0].table.open_columns_menu(MenuAt::Button));
    settle(&mut rt);
    assert_eq!(
        a11y(&rt, "t0-columns-menu-menu"),
        Some((Role::Menu, Some("Spalten".into()), None, None))
    );
    rt.update(|s, _| s.panes[0].table = ListTableState::new());
    settle(&mut rt);
    assert!(
        !a11y_contains(&rt, "list0", "t0-headings")
            && !a11y_contains(&rt, "list0", "head-name")
            && a11y_contains(&rt, "list0", "row-1")
    );
    click_el(&mut rt, "row-1");
    assert!(rt.state.panes[0].coll.focused());
    click_el(&mut rt, "head-name");
    assert!(rt.state.panes[0].coll.focused());
    assert_eq!(
        a11y(&rt, "head-name").map(|(_, _, d, s)| (d, s)),
        Some((
            Some("Absteigend sortiert".into()),
            Some(SortDirection::Descending)
        ))
    );

    for (x, y, scrolled) in [(60.0, 200.0, false), (300.0, H - 40.0, true)] {
        rt.update(|s, _| s.panes[0].table.open_columns_menu(MenuAt::Button));
        settle(&mut rt);
        for (dy, ph) in [(-120.0, GesturePhase::Began), (0.0, GesturePhase::Ended)] {
            rt.wheel_event(WheelEvent::new(0.0, dy).at(x, y).phase(ph));
        }
        settle(&mut rt);
        assert!(
            rt.state.panes[0].table.columns_menu().is_none()
                && (rt.state.panes[0].table.feed().get().offset[1] > 0.0) == scrolled
                && rt.state.sidebar_y.get() == 0.0
        );
    }
}

#[test]
fn hidden_rows_dim_all_cells_and_follow_token_override() {
    let mut host = Host::new(1, Look::fallback(false));
    let mut hidden_file = ListEntry::new(EntryId::new(2), ".env", EntryKind::File, "");
    hidden_file.hidden = true;
    host.panes[0].listing = ListSource::new(vec![
        ListEntry::new(EntryId::new(1), "readme.md", EntryKind::File, ""),
        hidden_file,
    ]);
    let mut rt = Runtime::new(
        host,
        |s: &Host, _: &mut Cx<Host>| {
            let mut layer = Vec::new();
            let list = ListTable::new(
                "list0",
                columns(),
                |s: &Host| ListParts {
                    source: &s.panes[0].listing,
                    collection: &s.panes[0].coll,
                    table: &s.panes[0].table,
                    layout: &s.layout,
                    widths: &s.panes[0].widths,
                    sort: s.sort.clone(),
                    look: &s.look,
                },
                |s: &mut Host| &mut s.panes[0].table,
            )
            .build(
                s,
                Collection::new(
                    "list0",
                    |s: &Host| (&s.panes[0].listing, &s.panes[0].coll),
                    |s: &mut Host| {
                        let p = &mut s.panes[0];
                        (&p.listing, &mut p.coll)
                    },
                    |s: &Host| &s.look,
                    |_: &Host| 1,
                ),
                &mut layer,
            );
            col().w(W).h(H).child(list)
        },
        (W, H),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    rt.frame(DT);

    let opacity_of = |rt: &Runtime<Host>, row_id: u64, key: &str| {
        let needle = format!("/row-{row_id}/");
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.path.contains(&needle) && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key} in {needle}"))
            .opacity
    };
    let row_opacity = |rt: &Runtime<Host>, row_id: u64| {
        let key = row_key(EntryId::new(row_id));
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key.as_str()))
            .expect("row")
            .opacity
    };

    let hidden = strata_kit::slots::collection::hidden_opacity(&rt.state.look);
    assert!((row_opacity(&rt, 1) - 1.0).abs() < 1e-4);
    assert!((row_opacity(&rt, 2) - 1.0).abs() < 1e-4);
    for key in [
        crate::collection::element::ICON,
        crate::collection::element::LABEL,
        "cell-mode",
        "cell-size",
        "cell-type",
    ] {
        assert!(
            (opacity_of(&rt, 1, key) - 1.0).abs() < 1e-4,
            "visible {key}"
        );
        assert!(
            (opacity_of(&rt, 2, key) - hidden).abs() < 1e-4,
            "hidden {key}"
        );
    }

    // Live override of `collection.hidden.opacity` invalidates memoized rows.
    rt.update(|s, _| {
        strata_kit::tokens::set(
            &mut s.look,
            "collection.hidden.opacity",
            strata_kit::tokens::Value::Number(0.45),
        )
        .unwrap();
    });
    for _ in 0..30 {
        rt.frame(DT);
    }
    assert!((opacity_of(&rt, 2, crate::collection::element::LABEL) - 0.45).abs() < 1e-3);
    assert!((opacity_of(&rt, 2, "cell-size") - 0.45).abs() < 1e-3);
}

fn grouped_list_runtime() -> Runtime<Host> {
    let mut host = Host::new(1, Look::fallback(false));
    host.panes[0].coll.set_groups(groups_from_runs(60, |i| {
        if i < 5 {
            (1, std::sync::Arc::from("Folders"))
        } else if i < 20 {
            (2, std::sync::Arc::from("Images"))
        } else {
            (3, std::sync::Arc::from("Text"))
        }
    }));
    runtime_sized(host, (W, H))
}

fn click_point(rt: &mut Runtime<Host>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_up(x, y);
    settle(rt);
}

#[test]
fn grouped_first_section_header_is_flush_with_column_header_at_top() {
    let mut rt = grouped_list_runtime();
    let row_h = strata_kit::slots::list::row_height(&rt.state.look) + 2.0 * ROW_GAP_Y;
    let strip = rect(&rt, "t0-headings");
    let strip_bottom = strip[1] + strip[3];
    let head0 = rect(&rt, &header_key(1));
    let stuck = rect(&rt, STUCK);
    let head1 = rect(&rt, &header_key(2));
    assert!((head0[1] - strip_bottom).abs() < 0.5);
    assert!((stuck[1] - strip_bottom).abs() < 0.5);
    assert!((head1[1] - (strip_bottom + 6.0 * row_h)).abs() < 0.5);

    // Clicking the flush first header hits no row; clicking directly below it hits entry 0.
    click_point(&mut rt, head0[0] + 60.0, strip_bottom + row_h * 0.5);
    assert!(rt.state.panes[0].coll.selection.is_empty());
    click_point(&mut rt, head0[0] + 60.0, strip_bottom + row_h * 1.5);
    assert_eq!(
        rt.state.panes[0]
            .coll
            .selection
            .selected_ids(&rt.state.panes[0].listing),
        [EntryId::new(1)]
    );

    // Scrolling down into the second group and back to the top keeps the first header flush.
    let vp_key = viewport_path("list0");
    rt.update(|_, tx| tx.scroll_to_instant(vp_key.clone(), 0.0, 8.0 * row_h));
    settle(&mut rt);
    assert!((rect(&rt, STUCK)[1] - strip_bottom).abs() < 0.5);
    rt.update(|_, tx| tx.scroll_to_instant(vp_key.clone(), 0.0, 0.0));
    settle(&mut rt);
    assert!((rect(&rt, &header_key(1))[1] - strip_bottom).abs() < 0.5);
    assert!((rect(&rt, STUCK)[1] - strip_bottom).abs() < 0.5);

    // Single group stays flush; ungrouping restores TOP_PAD above row 0 and keeps click hit-testing aligned.
    rt.update(|s, _| {
        s.panes[0]
            .coll
            .set_groups(groups_from_runs(60, |_| (9, std::sync::Arc::from("All"))));
    });
    settle(&mut rt);
    assert!((rect(&rt, &header_key(9))[1] - strip_bottom).abs() < 0.5);
    assert!((rect(&rt, STUCK)[1] - strip_bottom).abs() < 0.5);

    rt.update(|s, _| s.panes[0].coll.set_groups(Groups::default()));
    settle(&mut rt);
    let row0 = rect(&rt, &row_key(EntryId::new(1)));
    assert!((row0[1] - (strip_bottom + TOP_PAD)).abs() < 0.5);
    click_point(&mut rt, row0[0] + 60.0, strip_bottom + 2.0);
    assert!(rt.state.panes[0].coll.selection.is_empty());
    click_point(&mut rt, row0[0] + 60.0, row0[1] + row_h * 0.5);
    assert_eq!(
        rt.state.panes[0]
            .coll
            .selection
            .selected_ids(&rt.state.panes[0].listing),
        [EntryId::new(1)]
    );
}

#[test]
fn column_default_sort_dir_activates_descending_on_first_heading_click_then_flips() {
    struct StatusHost {
        listing: ListSource,
        coll: CollectionState,
        table: ListTableState,
        layout: ColumnLayout,
        widths: ColumnWidths,
        look: Look,
        sort: Option<SortShown>,
        intents: Vec<SortIntent>,
    }

    fn status_columns() -> Vec<Column<StatusHost>> {
        vec![
            Column::primary("name", "Name").width(180.0).sortable(),
            Column::new("status", "Git status", |_: &StatusHost, rcx| {
                Cell::text("Modified").semantic_color(rcx.look.kit.c.warning.fg)
            })
            .width(120.0)
            .sortable()
            .default_sort_dir(SortDir::Descending),
        ]
    }
    let cols = status_columns();
    let layout = ColumnLayout::new(cols.iter().map(|c| c.id().clone()));
    let host = StatusHost {
        listing: ListSource::new(vec![ListEntry::new(
            EntryId::new(1),
            "README.md",
            EntryKind::File,
            "",
        )]),
        coll: CollectionState::new(),
        table: ListTableState::new(),
        layout,
        widths: ColumnWidths::new(),
        look: Look::fallback(false),
        sort: Some(SortShown {
            column: ColumnId::new("name"),
            dir: SortDir::Ascending,
        }),
        intents: Vec::new(),
    };
    let mut rt = Runtime::new(
        host,
        |s: &StatusHost, _: &mut Cx<StatusHost>| {
            let base = Collection::new(
                "st",
                |s: &StatusHost| (&s.listing, &s.coll),
                |s: &mut StatusHost| (&s.listing, &mut s.coll),
                |s: &StatusHost| &s.look,
                |_: &StatusHost| 1,
            );
            let mut layer = Vec::new();
            let el = ListTable::new(
                "st",
                status_columns(),
                |s: &StatusHost| ListParts {
                    source: &s.listing,
                    collection: &s.coll,
                    table: &s.table,
                    layout: &s.layout,
                    widths: &s.widths,
                    sort: s.sort.clone(),
                    look: &s.look,
                },
                |s: &mut StatusHost| &mut s.table,
            )
            .on_sort(|s: &mut StatusHost, intent, _| {
                s.sort = Some(SortShown {
                    column: intent.column.clone(),
                    dir: intent.dir,
                });
                s.intents.push(intent);
            })
            .build(s, base, &mut layer);
            rune_kit::root(col().size(600.0, 300.0).child(el), layer)
        },
        (600.0, 300.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    rt.frame(DT);

    let head = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(heading_key("status").as_str()))
        .expect("status heading")
        .rect;
    let (x, y) = (head[0] + head[2] * 0.5, head[1] + head[3] * 0.5);
    for _ in 0..2 {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(DT);
    }
    assert_eq!(
        rt.state.intents,
        [
            SortIntent {
                column: ColumnId::new("status"),
                dir: SortDir::Descending,
            },
            SortIntent {
                column: ColumnId::new("status"),
                dir: SortDir::Ascending,
            },
        ]
    );
}

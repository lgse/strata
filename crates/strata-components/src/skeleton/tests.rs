// SPDX-License-Identifier: MIT

use std::cell::Cell;
use std::rc::Rc;

use rune::{Align, Cx, El, Env, Key, KeyEvent, Mods, Runtime, accesskit::Role, col, el};
use strata_kit::look::Look;

use super::*;
use crate::collection::element::CollectionState;
use crate::contract::ListSource;
use crate::list_table::{
    Column as TableColumn, ColumnId, ColumnLayout, ColumnWidths, ListParts, ListTable,
    ListTableState,
};

const W: f32 = 800.0;
const H: f32 = 400.0;

#[test]
fn skeletons_inert_a11y_pulse_and_variant_adaptation() {
    // 1. All 3 skeleton variants pass pointer through, refuse focus, and expose a single Status a11y node.
    struct Host {
        mode: u8,
        look: Look,
        bg_clicks: Rc<Cell<u32>>,
        cols: Vec<ListSkeletonColumn>,
    }
    fn view(s: &Host, _: &mut Cx<Host>) -> El {
        let clicks = s.bg_clicks.clone();
        let skel = match s.mode {
            0 => ColumnsSkeleton::new("skel").label("Loading").build(&s.look),
            1 => IconsSkeleton::new("skel", 64.0)
                .label("Loading")
                .viewport(W, H)
                .build(&s.look),
            _ => ListSkeleton::new("skel", &s.cols)
                .label("Loading")
                .build(&s.look),
        };
        let bg = el()
            .key("bg")
            .a11y_hidden()
            .w_full()
            .h_full()
            .on_press(move |_: &mut Host| clicks.set(clicks.get() + 1));
        col().size(W, H).child(bg).child(
            col()
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .child(skel),
        )
    }
    let cols = vec![
        ListSkeletonColumn {
            id: "name".into(),
            width: 240.0,
            primary: true,
            align: Align::Start,
            bar_width: LIST_NAME_MAX_WIDTH,
        },
        ListSkeletonColumn {
            id: "size".into(),
            width: 90.0,
            primary: false,
            align: Align::End,
            bar_width: 38.0,
        },
    ];
    for mode in 0..3u8 {
        let bg_clicks = Rc::new(Cell::new(0));
        let mut rt = Runtime::new(
            Host {
                mode,
                look: Look::fallback(true),
                bg_clicks: bg_clicks.clone(),
                cols: cols.clone(),
            },
            view,
            (W, H),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.pointer_down(120.0, 60.0);
        rt.pointer_up(120.0, 60.0);
        rt.key(KeyEvent {
            key: Key::Tab,
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert!(bg_clicks.get() == 1 && rt.elements().iter().all(|e| !e.focused));
        let tree = rt.accessibility_tree();
        assert_eq!(
            tree.nodes
                .iter()
                .filter(|(_, n)| n.role() == Role::Status && n.label() == Some("Loading"))
                .count(),
            1
        );
        assert!(tree.nodes.iter().all(|(_, n)| !matches!(
            n.role(),
            Role::ListBoxOption | Role::ListItem | Role::GridCell | Role::Button
        )));
    }

    // 2. Pulse animates when enabled and halts under reduced motion or animations=false.
    let opacity = |rt: &Runtime<Host>| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("skel-body"))
            .unwrap()
            .opacity
    };
    let mut rt = Runtime::new(
        Host {
            mode: 0,
            look: Look::fallback(true),
            bg_clicks: Rc::default(),
            cols: Vec::new(),
        },
        view,
        (W, H),
        Env::new(true, 1.0),
    );
    rt.set_system_reduced_motion(false);
    assert!(!rt.frame(0.0) && rt.wake_deadline().is_some());
    let start = opacity(&rt);
    rt.frame(0.8);
    assert!((opacity(&rt) - start).abs() > 0.1);
    rt.set_system_reduced_motion(true);
    rt.frame(0.0);
    assert!(rt.wake_deadline().is_none() && opacity(&rt) == 1.0);
    let mut no_anim = Look::fallback(true);
    no_anim.animations = false;
    let mut rt = Runtime::new(
        Host {
            mode: 0,
            look: no_anim,
            bg_clicks: Rc::default(),
            cols: Vec::new(),
        },
        view,
        (W, H),
        Env::new(true, 1.0),
    );
    rt.set_system_reduced_motion(false);
    rt.frame(0.0);
    assert!(rt.wake_deadline().is_none() && opacity(&rt) == 1.0);

    // 3. ColumnsSkeleton follows live theme & show_sizes; IconsSkeleton adapts to tile_size.
    struct AdaptHost {
        look: Look,
        show_sizes: bool,
        tile_size: f32,
        is_icons: bool,
    }
    fn adapt_view(s: &AdaptHost, _: &mut Cx<AdaptHost>) -> El {
        let child = if s.is_icons {
            IconsSkeleton::new("icons", s.tile_size)
                .viewport(W, H)
                .build(&s.look)
        } else {
            ColumnsSkeleton::new("cols")
                .show_sizes(s.show_sizes)
                .build(&s.look)
        };
        col().size(W, H).child(child)
    }
    let mut rt = Runtime::new(
        AdaptHost {
            look: Look::fallback(true),
            show_sizes: true,
            tile_size: 48.0,
            is_icons: false,
        },
        adapt_view,
        (280.0, H),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    let dark = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("cols-size-0"))
        .unwrap()
        .fill;
    rt.update(|s, tx| {
        tx.instant();
        s.look = Look::fallback(false);
    });
    rt.frame(0.0);
    assert_ne!(
        dark,
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("cols-size-0"))
            .unwrap()
            .fill
    );
    rt.update(|s, tx| {
        tx.instant();
        s.show_sizes = false;
    });
    rt.frame(0.0);
    assert!(
        rt.elements()
            .iter()
            .all(|e| e.exiting || e.key.as_deref() != Some("cols-size-0"))
    );

    let mut irt = Runtime::new(
        AdaptHost {
            look: Look::fallback(true),
            show_sizes: false,
            tile_size: 48.0,
            is_icons: true,
        },
        adapt_view,
        (W, H),
        Env::new(true, 1.0),
    );
    irt.frame(0.0);
    let stats = |rt: &Runtime<AdaptHost>| {
        let els = rt.elements();
        let n = els
            .iter()
            .filter(|e| {
                e.path.contains("/icons-line-0/")
                    && e.key
                        .as_deref()
                        .is_some_and(|k| k.starts_with("icons-tile-"))
            })
            .count();
        let w = els
            .iter()
            .find(|e| e.key.as_deref() == Some("icons-icon-0"))
            .unwrap()
            .rect[2];
        (n, w)
    };
    let (sn, sw) = stats(&irt);
    irt.update(|s, tx| {
        tx.instant();
        s.tile_size = 160.0;
    });
    irt.frame(0.0);
    let (ln, lw) = stats(&irt);
    assert!(lw > sw && ln < sn);

    // 4. ListSkeleton follows reordered and hidden ColumnLayout.
    struct ListHost {
        source: ListSource,
        collection: CollectionState,
        table: ListTableState,
        layout: ColumnLayout,
        widths: ColumnWidths,
        look: Look,
    }
    fn list_view(s: &ListHost, _: &mut Cx<ListHost>) -> El {
        let cols = vec![
            TableColumn::primary("name", "Name").width(200.0),
            TableColumn::new("size", "Size", |_, _| crate::list_table::Cell::text("")).width(80.0),
            TableColumn::new("type", "Type", |_, _| crate::list_table::Cell::text("")).width(100.0),
            TableColumn::new("modified", "Modified", |_, _| {
                crate::list_table::Cell::text("")
            })
            .width(140.0),
        ];
        let table = ListTable::new(
            "list",
            cols,
            |s: &ListHost| ListParts {
                source: &s.source,
                collection: &s.collection,
                table: &s.table,
                layout: &s.layout,
                widths: &s.widths,
                sort: None,
                look: &s.look,
            },
            |s: &mut ListHost| &mut s.table,
        );
        let skel_cols: Vec<_> = table
            .resolved_columns(s)
            .iter()
            .map(|c| ListSkeletonColumn::from_resolved(c, 50.0))
            .collect();
        col()
            .size(W, H)
            .child(ListSkeleton::new("list-skel", &skel_cols).build(&s.look))
    }
    let defaults = ["name", "size", "type", "modified"].map(ColumnId::new);
    let layout = ColumnLayout::normalize(
        &defaults,
        Some(&ColumnId::new("name")),
        ["size", "name", "modified", "type"],
        ["type"],
    );
    let mut lrt = Runtime::new(
        ListHost {
            source: ListSource::new(Vec::new()),
            collection: CollectionState::new(),
            table: ListTableState::new(),
            layout,
            widths: ColumnWidths::new(),
            look: Look::fallback(true),
        },
        list_view,
        (W, H),
        Env::new(true, 1.0),
    );
    lrt.frame(0.0);
    let els = lrt.elements();
    let x_of = |id: &str| {
        els.iter()
            .find(|e| e.key.as_deref() == Some(format!("list-skel-row-0-cell-{id}").as_str()))
            .map(|e| e.rect[0])
    };
    assert!(
        x_of("type").is_none()
            && x_of("size").unwrap() < x_of("name").unwrap()
            && x_of("name").unwrap() < x_of("modified").unwrap()
    );
}

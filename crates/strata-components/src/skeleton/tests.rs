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
fn skeletons_are_inert_non_focusable_and_expose_only_status_accessibility() {
    #[derive(Clone, Copy)]
    enum Mode {
        Columns,
        Icons,
        List,
    }

    struct Host {
        mode: Mode,
        look: Look,
        bg_clicks: Rc<Cell<u32>>,
        columns: Vec<ListSkeletonColumn>,
    }

    fn view(s: &Host, _: &mut Cx<Host>) -> El {
        let clicks = s.bg_clicks.clone();
        let skeleton = match s.mode {
            Mode::Columns => ColumnsSkeleton::new("skel").label("Loading").build(&s.look),
            Mode::Icons => IconsSkeleton::new("skel", 64.0)
                .label("Loading")
                .viewport(W, H)
                .build(&s.look),
            Mode::List => ListSkeleton::new("skel", &s.columns)
                .label("Loading")
                .build(&s.look),
        };
        let background =
            el().key("bg")
                .a11y_hidden()
                .w_full()
                .h_full()
                .on_press(move |_: &mut Host| {
                    clicks.set(clicks.get() + 1);
                });
        col().size(W, H).child(background).child(
            col()
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .child(skeleton),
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

    for mode in [Mode::Columns, Mode::Icons, Mode::List] {
        let bg_clicks = Rc::new(Cell::new(0));
        let host = Host {
            mode,
            look: Look::fallback(true),
            bg_clicks: bg_clicks.clone(),
            columns: cols.clone(),
        };
        let mut rt = Runtime::new(host, view, (W, H), Env::new(true, 1.0));
        rt.frame(0.0);

        // Clicking directly over the skeleton passes through to the underlying surface.
        rt.pointer_down(120.0, 60.0);
        rt.pointer_up(120.0, 60.0);
        rt.frame(0.0);
        assert_eq!(
            bg_clicks.get(),
            1,
            "inert skeleton must let pointer presses pass through"
        );

        // Tab navigation cannot focus any element inside the skeleton.
        rt.key(KeyEvent {
            key: Key::Tab,
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert!(
            rt.elements().iter().all(|e| !e.focused),
            "skeleton elements must never take keyboard focus"
        );

        // Accessibility tree exposes one Loading status node and zero fake item/option/cell nodes.
        let tree = rt.accessibility_tree();
        let statuses = tree
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::Status && n.label() == Some("Loading"))
            .count();
        assert_eq!(statuses, 1, "expected exactly one Loading status node");

        let interactive = tree
            .nodes
            .iter()
            .filter(|(_, n)| {
                matches!(
                    n.role(),
                    Role::ListBoxOption | Role::ListItem | Role::GridCell | Role::Button
                )
            })
            .count();
        assert_eq!(
            interactive, 0,
            "skeleton must not expose fake interactive rows or cells to assistive technology"
        );
    }
}

#[test]
fn pulse_respects_animations_flag_and_system_reduced_motion() {
    struct Host {
        look: Look,
    }

    fn view(s: &Host, _: &mut Cx<Host>) -> El {
        col()
            .size(W, H)
            .child(ColumnsSkeleton::new("skel").label("Loading").build(&s.look))
    }

    let body_opacity = |rt: &Runtime<Host>| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("skel-body"))
            .expect("skeleton body")
            .opacity
    };

    // Animated with reduced motion off: schedules discrete wakes and varies opacity without continuous frames.
    let mut rt = Runtime::new(
        Host {
            look: Look::fallback(true),
        },
        view,
        (W, H),
        Env::new(true, 1.0),
    );
    rt.set_system_reduced_motion(false);
    assert!(
        !rt.frame(0.0),
        "pulse must use discrete cycle wakes rather than requesting continuous frames"
    );
    assert!(
        rt.wake_deadline().is_some(),
        "animated skeleton must arm a discrete pulse wake"
    );
    let at_start = body_opacity(&rt);
    rt.frame(0.8);
    let at_half = body_opacity(&rt);
    assert!(
        (at_half - at_start).abs() > 0.1,
        "animated skeleton opacity should pulse across the cycle ({at_start} -> {at_half})"
    );

    // System reduced motion holds steady opacity with no pending wakes.
    rt.set_system_reduced_motion(true);
    rt.frame(0.0);
    assert_eq!(
        rt.wake_deadline(),
        None,
        "reduced motion must stop skeleton pulse wakes"
    );
    assert_eq!(body_opacity(&rt), 1.0);

    // Disabling animations in Look mounts no pulse cycle at all.
    let mut no_anim = Look::fallback(true);
    no_anim.animations = false;
    let mut rt = Runtime::new(Host { look: no_anim }, view, (W, H), Env::new(true, 1.0));
    rt.set_system_reduced_motion(false);
    rt.frame(0.0);
    assert_eq!(
        rt.wake_deadline(),
        None,
        "look.animations = false must not schedule skeleton pulse wakes"
    );
    assert_eq!(body_opacity(&rt), 1.0);
}

#[test]
fn columns_skeleton_toggles_size_bars_and_follows_theme_tokens() {
    struct Host {
        look: Look,
        show_sizes: bool,
    }

    fn view(s: &Host, _: &mut Cx<Host>) -> El {
        col().size(280.0, H).child(
            ColumnsSkeleton::new("cols")
                .show_sizes(s.show_sizes)
                .build(&s.look),
        )
    }

    let mut rt = Runtime::new(
        Host {
            look: Look::fallback(true),
            show_sizes: true,
        },
        view,
        (280.0, H),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("cols-size-0")),
        "show_sizes(true) renders trailing size bars"
    );
    let dark_fill = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("cols-size-0"))
        .expect("size bar")
        .fill;

    rt.update(|s, tx| {
        tx.instant();
        s.look = Look::fallback(false);
    });
    rt.frame(0.0);
    let light_fill = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("cols-size-0"))
        .expect("size bar")
        .fill;
    assert_ne!(
        dark_fill, light_fill,
        "skeleton bars must derive their fill live from Look theme tokens"
    );

    rt.update(|s, tx| {
        tx.instant();
        s.show_sizes = false;
    });
    rt.frame(0.0);
    assert!(
        !rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("cols-size-0") && !e.exiting),
        "show_sizes(false) omits trailing size bars"
    );
}

#[test]
fn icons_skeleton_adapts_tile_size_and_columns_to_viewport() {
    struct Host {
        look: Look,
        tile_size: f32,
        viewport: (f32, f32),
    }

    fn view(s: &Host, _: &mut Cx<Host>) -> El {
        col().size(s.viewport.0, s.viewport.1).child(
            IconsSkeleton::new("icons", s.tile_size)
                .viewport(s.viewport.0, s.viewport.1)
                .build(&s.look),
        )
    }

    let mut rt = Runtime::new(
        Host {
            look: Look::fallback(true),
            tile_size: 48.0,
            viewport: (W, H),
        },
        view,
        (W, H),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    let tiles_in_first_line = |rt: &Runtime<Host>| {
        rt.elements()
            .into_iter()
            .filter(|e| {
                e.path.contains("/icons-line-0/")
                    && e.key
                        .as_deref()
                        .is_some_and(|k| k.starts_with("icons-tile-"))
            })
            .count()
    };
    let first_icon_width = |rt: &Runtime<Host>| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("icons-icon-0"))
            .expect("first icon placeholder")
            .rect[2]
    };

    let small_per_line = tiles_in_first_line(&rt);
    let small_icon = first_icon_width(&rt);

    rt.update(|s, tx| {
        tx.instant();
        s.tile_size = 160.0;
    });
    rt.frame(0.0);
    let large_per_line = tiles_in_first_line(&rt);
    let large_icon = first_icon_width(&rt);

    assert!(
        large_icon > small_icon,
        "larger tile size must grow skeleton icon blocks ({small_icon} -> {large_icon})"
    );
    assert!(
        large_per_line < small_per_line,
        "larger tile size must reduce skeleton tiles per row ({small_per_line} -> {large_per_line})"
    );
}

#[test]
fn list_skeleton_matches_reordered_and_hidden_column_layout() {
    struct Host {
        source: ListSource,
        collection: CollectionState,
        table: ListTableState,
        layout: ColumnLayout,
        widths: ColumnWidths,
        look: Look,
    }

    fn make_table() -> ListTable<Host> {
        let cols = vec![
            TableColumn::primary("name", "Name").width(200.0),
            TableColumn::new("size", "Size", |_, _| crate::list_table::Cell::text("")).width(80.0),
            TableColumn::new("type", "Type", |_, _| crate::list_table::Cell::text("")).width(100.0),
            TableColumn::new("modified", "Modified", |_, _| {
                crate::list_table::Cell::text("")
            })
            .width(140.0),
        ];
        ListTable::new(
            "list",
            cols,
            |s: &Host| ListParts {
                source: &s.source,
                collection: &s.collection,
                table: &s.table,
                layout: &s.layout,
                widths: &s.widths,
                sort: None,
                look: &s.look,
            },
            |s: &mut Host| &mut s.table,
        )
    }

    fn view(s: &Host, _: &mut Cx<Host>) -> El {
        let resolved = make_table().resolved_columns(s);
        let cols: Vec<_> = resolved
            .iter()
            .map(|c| ListSkeletonColumn::from_resolved(c, 50.0))
            .collect();
        col()
            .size(W, H)
            .child(ListSkeleton::new("list-skel", &cols).build(&s.look))
    }

    let defaults = ["name", "size", "type", "modified"].map(ColumnId::new);
    // Reorder: Size before Name, hide Type.
    let layout = ColumnLayout::normalize(
        &defaults,
        Some(&ColumnId::new("name")),
        ["size", "name", "modified", "type"],
        ["type"],
    );

    let host = Host {
        source: ListSource::new(Vec::new()),
        collection: CollectionState::new(),
        table: ListTableState::new(),
        layout,
        widths: ColumnWidths::new(),
        look: Look::fallback(true),
    };
    let mut rt = Runtime::new(host, view, (W, H), Env::new(true, 1.0));
    rt.frame(0.0);

    let elements = rt.elements();
    let x_of = |col_id: &str| {
        let key = format!("list-skel-row-0-cell-{col_id}");
        elements
            .iter()
            .find(|e| e.key.as_deref() == Some(key.as_str()))
            .map(|e| e.rect[0])
    };

    assert!(
        x_of("type").is_none(),
        "hidden column must not render in ListSkeleton"
    );
    let size_x = x_of("size").expect("size cell");
    let name_x = x_of("name").expect("name cell");
    let modified_x = x_of("modified").expect("modified cell");
    assert!(
        size_x < name_x && name_x < modified_x,
        "skeleton cells must follow reordered ColumnLayout left-to-right (size={size_x}, name={name_x}, modified={modified_x})"
    );
}

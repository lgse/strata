// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_core::util::DateFormat;
use strata_fs::app::VisibleDepths;

#[cfg(feature = "qa")]
use super::Load;
use super::{Columns, Hands, VIEW, fills, intents, size, thumbs, view, width};
#[cfg(feature = "qa")]
use crate::slots::Probe;
use crate::{
    App,
    events::{self, Change},
    shell,
    slots::{Editing, Listener, Part, Place, Rows, Setup, View},
};

/// The saved `browser_mode` that names this view.
const MODE: &str = "columns";

/// Applies one change the listener read, or a rebuild's.
fn apply(app: &mut App, change: Change, tx: &mut Tx) -> bool {
    let hands = &mut Hands {
        browser: &app.browser,
        look: &app.look,
        tx,
        focus_on_enter: !app.chooser.name_focused(),
    };
    app.columns.apply(change, hands);
    let relocated = app.columns.take_relocated_thumbnails();
    let outdated = app.columns.take_outdated_thumbnails();
    crate::thumbnails::rekey(app, relocated, outdated);
    true
}

impl Part for Columns {
    const PLACE: Place<App> = Place::View(View {
        build: |app, frame| {
            let scale = frame.cx.env().scale;
            app.columns.rebuilding.set(false);
            app.columns.scale.set(scale);
            app.columns.thumbs.set_scale(scale);
            let built = view(app).build(app, frame.cx);
            let host = rune::col()
                .key("columns-host")
                .w_full()
                .h_full()
                .min_w(0.0)
                .min_h(0.0)
                .fill(strata_kit::slots::pane::view_fill(&app.look))
                .child(built);
            let zoned = crate::dnd::PointZone::new(intents::strip_zone(), intents::strip_action);
            let host = crate::dnd::drop_target_by_point(app, host, "columns-host", zoned);
            Some(host.on_layout(|app: &mut App, rect| width::fit_area(app, rect)))
        },
        shows: |mode| mode == MODE,
        focus: VIEW,
        supports_type_grouping: false,
        rechecks: VisibleDepths::All,
        apply,
        returns: Some(|app| {
            app.columns
                .refresh_mirror_preferences(shell::preferences(app));
            app.columns.mirrors()
        }),
        pointer_at: Some(|app, at| app.columns.pointer_at(at)),
        end_gestures: |app| app.columns.end_gestures(),
        rows: Rows {
            position: |app, (depth, id)| app.columns.position(depth, id),
            neighbour: |app, (depth, id), step| app.columns.neighbour(depth, id, step),
            activate: intents::clicked_open,
            select_only: |app, at, tx| {
                app.columns.select_only(at, &app.look, tx);
                if app.columns.shows_hits(at.0) || crate::filter::shows_in_place(app, at.0) {
                    crate::filter::picked(app);
                }
            },
            select_all: |app, depth| {
                app.columns.select_all(depth);
                app.columns.publish(&app.browser, None);
            },
            reveal: |app, at, tx| app.columns.reveal_row(at, tx),
        },
        editing: Editing {
            begin: |app, start, tx| app.columns.begin_rename(&mut app.rename.state, start, tx),
            tick: |app| app.columns.tick_rename(&mut app.rename.state),
            hold: Some(|app, editing| app.columns.hold_mirror(editing)),
            follow_now: Some(|app| app.columns.mirror_now(&app.browser)),
        },
        #[cfg(feature = "qa")]
        probe: Probe {
            name: "Columns",
            roles: ("list-box", "list-box-option"),
            listed: |app| {
                let root = app.columns.load(0);
                matches!(root, Some(Load::Listed | Load::Failed(_)))
            },
            lists: |app| app.columns.list_keys(),
            presented: |app| app.columns.presented(),
        },
    });

    fn new(setup: &Setup<'_>) -> Self {
        Self::with_setup(setup)
    }

    fn customized(app: &mut App) {
        let worn = shell::worn(app).clone();
        app.columns.set_worn(&worn);
    }

    fn listen(setup: &Setup<'_>) -> Option<Listener<App>> {
        let ids = setup.ids.clone();
        Some(Box::new(move |event, browser, heard| {
            match event {
                strata_fs::app::BrowserEvent::FolderCountsInvalidated => {
                    heard.then(|app: &mut App, _: &mut Tx| {
                        app.columns.fills.invalidate();
                        true
                    });
                }
                strata_fs::app::BrowserEvent::ColumnReloaded { depth }
                | strata_fs::app::BrowserEvent::ColumnRefreshing { depth } => {
                    let depth = *depth;
                    heard.then(move |app: &mut App, _: &mut Tx| {
                        app.columns.fills.invalidate_depth(depth);
                        true
                    });
                }
                _ => {}
            }
            let read = events::read(event, browser, &ids);
            heard.copied(read.copied);
            for change in read.changes {
                heard.then(move |app: &mut App, tx: &mut Tx| apply(app, change, tx));
            }
        }))
    }

    fn publish(app: &mut App) {
        app.columns
            .refresh_mirror_preferences(shell::preferences(app));
        app.columns.publish(&app.browser, None);
    }

    fn caught_up(app: &mut App) {
        app.columns.caught_up();
    }

    fn tab_hidden(app: &mut App, _: &mut Tx) {
        app.columns.clear_location_hold();
    }

    fn tab_shown(app: &mut App, tx: &mut Tx) {
        let saved = shell::preferences(app);
        app.columns.refresh_mirror_preferences(saved);
        let format = saved.date_format();
        let (sizes, width, ratios) = (
            saved.columns_show_sizes,
            super::width::saved(saved),
            saved.columns_width_ratio.clone(),
        );
        let worn = shell::worn(app).clone();
        app.columns.sync_date_format(format);
        app.columns.show_sizes(sizes);
        if strata_components::columns::width::is_default_ratios(ratios.as_slice()) {
            app.columns.state.set_default_width(width);
        } else {
            app.columns.state.apply_default_width(width, &app.look, tx);
        }
        app.columns
            .state
            .set_width_ratios(ratios.as_slice(), &app.look, tx);
        app.columns.set_worn(&worn);
        restore_scroll(&app.columns.state, tx);
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        let said = app.columns.watch_surface(clock, tx);
        let resized = size::follow(app, tx);
        let pruned = thumbs::poll(app, clock, tx);
        fills::poll(app, clock, tx);
        view(app).tick(app, clock, tx) | said | resized | pruned | redate(app, clock, tx)
    }
}

/// Restores the strip and column scroll offsets after a tab remounts.
fn restore_scroll(state: &strata_components::columns::ColumnsState, tx: &mut Tx) {
    let strip_x = state.strip_offset();
    if strip_x > 0.0 {
        tx.scroll_to_instant(strata_components::columns::keys::strip(VIEW), strip_x, 0.0);
    }
    for depth in 0..state.len() {
        let Some(key) = state.column_key(depth) else {
            continue;
        };
        let Some(column) = state.column(depth) else {
            continue;
        };
        let y = column.collection.scroll_offset();
        if y > 0.0 {
            tx.scroll_to_instant(
                strata_components::collection::element::viewport_path(&key),
                0.0,
                y,
            );
        }
    }
}

/// Refreshes relative modified dates in Columns hover tooltips every 30 s while rows show.
fn redate(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let columns = &mut app.columns;
    let live =
        columns.listings.date_format() == DateFormat::Relative && columns.listings.has_rows();
    let tick = columns.dates.tick(live, clock);
    if let Some(wake) = tick.wake {
        tx.wake_after(wake);
    }
    if tick.moved {
        columns.listings.set_relative_epoch(columns.dates.epoch());
    }
    tick.moved
}

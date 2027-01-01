// SPDX-License-Identifier: MIT

//! The List view as a part of the window: the third of the view slot.

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    time::Duration,
};

use rune::{Align, Tx};
use strata_components::{
    contract::EntrySource,
    list_table::{MenuAt, ROW_GAP_Y},
    rename::RenameEditor,
    scroll::Autoscroll,
};
use strata_fs::app::VisibleDepths;
use strata_kit::slots::list;

use super::{List, VIEW, size, view};
#[cfg(feature = "qa")]
use crate::slots::Probe;
use crate::{
    App,
    commands::Holds,
    rename::Rename,
    shell,
    single::{self, Single, SinglePane},
    slots::{Listener, Part, Place, Setup, View},
};

fn fill(app: &mut App, clock: f64, tx: &mut Tx) {
    let list = &mut app.list;
    let dragging = list.table.is_dragging();
    let pane = &list.single.pane;
    if let (Some(depth), Some(listing)) = (pane.depth(), pane.listing())
        && let Some(left) = list.fills.request_settled(
            &app.browser,
            depth,
            listing,
            crate::fills::ScrollPoll { clock, dragging },
        )
    {
        tx.wake_after(Duration::from_secs_f64(left));
    }
}

fn redate(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let filter_rows =
        app.filter.pane.shows() && app.filter.pane.hits().is_some_and(|hits| !hits.is_empty());
    let list = &mut app.list;
    let rows = filter_rows
        || list
            .single
            .pane
            .listing()
            .is_some_and(|listing| !listing.is_empty());
    let tick = list.dates.tick(list.relative_dates && rows, clock);
    if let Some(wake) = tick.wake {
        tx.wake_after(wake);
    }
    tick.moved
}

fn shows(mode: &str) -> bool {
    matches!(mode, "list" | "explorer")
}

impl SinglePane for List {
    const KEY: &'static str = VIEW;

    fn rename_align(_: &App, _: f32) -> Align {
        Align::Start
    }

    /// One line of text needs no more than an unzoomed row, however tall the icons make it.
    fn shape_rename(editor: RenameEditor<App>) -> RenameEditor<App> {
        editor.max_height(list::row_height)
    }

    fn single(app: &App) -> &Single {
        &app.list.single
    }

    fn single_mut(app: &mut App) -> &mut Single {
        &mut app.list.single
    }

    fn feed(app: &App) -> &strata_components::scroll::ScrollFeed {
        app.list.table.feed()
    }

    fn autoscroll(app: &App) -> &Autoscroll {
        app.list.autoscroll()
    }

    fn fills_mut(app: &mut App) -> &mut crate::fills::Fills {
        &mut app.list.fills
    }

    fn renaming(app: &mut App) -> (&Single, &mut Rename) {
        (&app.list.single, &mut app.rename)
    }

    fn clicks(
        settings: &strata_desktop::settings::Preferences,
    ) -> strata_components::collection::pointer::ClickModes {
        crate::clicks::list(settings)
    }

    fn follow_folder(app: &mut App, tx: &mut Tx) -> bool {
        size::follow_folder(app, tx)
    }

    /// The table's mode and its row height: rows of one height scroll alike at any width.
    fn layout_key(app: &App) -> u64 {
        let mut hasher = DefaultHasher::new();
        VIEW.hash(&mut hasher);
        size::row_height(&app.look, app.list.size.chosen)
            .to_bits()
            .hash(&mut hasher);
        hasher.finish()
    }

    fn loading_skeleton(app: &App, label: &str) -> rune::El {
        let chosen = app.list.size.chosen;
        let columns: Vec<_> = view::table(app)
            .resolved_columns(app)
            .into_iter()
            .map(|col| {
                let bar_width = super::columns::skeleton_bar_width(col.id.as_str());
                strata_components::skeleton::ListSkeletonColumn::from_resolved(&col, bar_width)
            })
            .collect();
        strata_components::skeleton::ListSkeleton::new("list-skeleton", &columns)
            .label(label)
            .row_height(size::row_height(&app.look, chosen) + 2.0 * ROW_GAP_Y)
            .icon_size(size::icon_points(&app.look, chosen))
            .build(&app.look)
    }

    fn message_in_view(app: &App, message: rune::El) -> rune::El {
        view::table(app).in_view(app, message)
    }
}

impl Part for List {
    const PLACE: Place<App> = Place::View(View {
        build: view::build,
        shows,
        focus: VIEW,
        // `BrowserMode::supports_type_grouping`: the List view groups by file type.
        supports_type_grouping: true,
        rechecks: VisibleDepths::Active,
        apply: single::apply::<Self>,
        returns: None,
        pointer_at: None,
        end_gestures: |app| {
            app.list.table.reset();
            single::end_gestures::<Self>(app);
        },
        rows: single::rows::<Self>(),
        editing: single::editing::<Self>(),
        #[cfg(feature = "qa")]
        probe: Probe {
            name: "List",
            roles: ("list", "list-item"),
            listed: single::listed::<Self>,
            lists: single::lists::<Self>,
            presented: single::presented::<Self>,
        },
    });

    fn new(setup: &Setup<'_>) -> Self {
        Self::with_setup(setup)
    }

    fn listen(setup: &Setup<'_>) -> Option<Listener<App>> {
        single::listen::<Self>(setup)
    }

    fn customized(app: &mut App) {
        single::sync_worn::<Self>(app);
    }

    fn tab_shown(app: &mut App, tx: &mut Tx) {
        let saved = shell::preferences(app).clone();
        let format = saved.date_format();
        crate::list::sync_plugin_columns(app);
        app.list.sync_date_format(format);
        single::sync_worn::<Self>(app);
        single::restore_scroll::<Self>(app, tx);
        if !app.filter.pane.shows() {
            let x = app.list.table.sideways_feed().get().offset[0];
            if x > 0.0 {
                tx.scroll_to_instant(format!("{VIEW}-scroll"), x, 0.0);
            }
        }
    }

    fn publish(app: &mut App) {
        single::publish::<Self>(app);
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        let said = single::poll::<Self>(app, clock, tx);
        let resized = Self::follow_folder(app, tx);
        // A filter's results tick in the table's place, and the table waits under them.
        let ticked = tick_active(app, tx);
        fill(app, clock, tx);
        let pruned = super::thumbs::poll(app, clock, tx);
        ticked | said | resized | pruned | redate(app, clock, tx)
    }

    fn keyboard(app: &App) -> Option<Holds> {
        let open = match app.list.table.columns_menu() {
            Some(MenuAt::Button) => true,
            Some(MenuAt::Headings(_)) => !app.filter.pane.shows(),
            None => false,
        };
        open.then_some(Holds::Popover)
    }
}

pub(crate) fn tick_active(app: &mut App, tx: &mut Tx) -> bool {
    match app.filter.pane.shows() {
        true => app.filter.pane.collection().needs_tick() && view::results(app).tick(app, tx),
        false => app.list.single.pane.collection().needs_tick() && view::ticked(app).tick(app, tx),
    }
}

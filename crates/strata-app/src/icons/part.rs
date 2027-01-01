// SPDX-License-Identifier: MIT

//! The Icons view as a part of the window: the second of the view slot.

use std::{borrow::Cow, time::Duration};

use rune::{Align, TextEdit, Tx};
use strata_core::util::DateFormat;
use strata_fs::app::VisibleDepths;

use strata_components::{
    contract::{EntryId, EntrySource},
    icons_grid::{IconsGrid, TileMetrics},
    rename::field_content_width,
    scroll::Autoscroll,
    thumbnails::ThumbnailStore,
};

use super::{Icons, VIEW, size, view};
#[cfg(feature = "qa")]
use crate::slots::Probe;
use crate::{
    App,
    rename::Rename,
    single::{self, Single, SinglePane},
    slots::{Listener, Part, Place, Setup, View},
    thumbnails::Viewer,
};

fn thumbnail_parts(app: &mut App) -> (&mut Viewer, &mut ThumbnailStore) {
    (&mut app.icons.thumbs, app.window.thumbnails_mut())
}

pub(crate) fn drop_thumbs(app: &mut App) {
    crate::thumbnails::drop_viewer(app, thumbnail_parts);
}

/// Where entry `id` of the folder shown is in the browser.
pub(super) fn locate(app: &App, id: EntryId) -> Option<(usize, usize)> {
    let pane = &app.icons.single.pane;
    let depth = pane.depth()?;
    Some((depth, pane.position(depth, id)?))
}

fn fill(app: &mut App, clock: f64, tx: &mut Tx) {
    let icons = &mut app.icons;
    let dragging = icons.grid.is_dragging();
    let pane = &icons.single.pane;
    if let (Some(depth), Some(listing)) = (pane.depth(), pane.listing())
        && let Some(left) = icons.fills.request_settled(
            &app.browser,
            depth,
            listing,
            crate::fills::ScrollPoll { clock, dragging },
        )
    {
        tx.wake_after(Duration::from_secs_f64(left));
    }
}

fn sync_worn(app: &mut App) {
    single::sync_worn::<Icons>(app);
    let worn = crate::shell::worn(app).clone();
    app.filter.pane.set_worn(&worn);
    if let Some(id) = app.icons.thumbs.id() {
        let (source, version) = match app.filter.pane.shows() {
            true => (app.filter.pane.source(), app.filter.pane.thumb_version()),
            false => (
                app.icons.single.pane.source(),
                app.icons.single.pane.thumb_version(),
            ),
        };
        app.window.thumbnails_mut().resync(id, source, version);
    }
}

fn shows(mode: &str) -> bool {
    matches!(mode, "icons" | "grid")
}

/// Caret width (~2 pt at 1x) plus 1 pt layout-rounding slack so `single_line_scroll` stays at 0.
const RENAME_CARET_SLACK: f32 = 3.0;

fn displayed_rename_text(edit: &TextEdit) -> Cow<'_, str> {
    match edit.preedit() {
        Some((preedit, _)) if !preedit.is_empty() => {
            let (start, end) = edit.range();
            let mut composed =
                String::with_capacity(edit.text.len() - (end - start) + preedit.len());
            composed.push_str(&edit.text[..start]);
            composed.push_str(preedit);
            composed.push_str(&edit.text[end..]);
            Cow::Owned(composed)
        }
        _ => Cow::Borrowed(&edit.text),
    }
}

impl SinglePane for Icons {
    const KEY: &'static str = VIEW;

    fn rename_align(app: &App, viewport_w: f32) -> Align {
        if app.rename.state.renaming_in(VIEW).is_none() {
            return Align::Start;
        }
        // Rune 81d3d067 computes `Align::Center` as `x0 + (x1 - x0 - width) * 0.5` without
        // clamping to `x0`, while `single_line_scroll` assumes an `x0` origin and shifts the
        // text further left when it overflows. Fall back to `Align::Start` whenever the text
        // and caret no longer fit inside the tile's rename box.
        let metrics = TileMetrics::new(&app.look, app.icons.size, 2, true);
        let cell_w = metrics.cell_width(viewport_w, metrics.per_line(viewport_w));
        let inner = metrics.card_inner_width(cell_w);
        let content_w = field_content_width(inner);
        let text = displayed_rename_text(&app.rename.state.edit);
        let width = rune::text::advance(&text, app.look.kit.ty.ui_compact);
        if width + RENAME_CARET_SLACK <= content_w {
            Align::Center
        } else {
            Align::Start
        }
    }

    fn single(app: &App) -> &Single {
        &app.icons.single
    }

    fn single_mut(app: &mut App) -> &mut Single {
        &mut app.icons.single
    }

    fn feed(app: &App) -> &strata_components::scroll::ScrollFeed {
        app.icons.grid.feed()
    }

    fn autoscroll(app: &App) -> &Autoscroll {
        app.icons.autoscroll()
    }

    fn fills_mut(app: &mut App) -> &mut crate::fills::Fills {
        &mut app.icons.fills
    }

    fn renaming(app: &mut App) -> (&Single, &mut Rename) {
        (&app.icons.single, &mut app.rename)
    }

    fn clicks(
        settings: &strata_desktop::settings::Preferences,
    ) -> strata_components::collection::pointer::ClickModes {
        crate::clicks::icons(settings)
    }

    fn follow_folder(app: &mut App, _: &mut Tx) -> bool {
        size::follow_folder(app)
    }

    fn layout_key(app: &App) -> u64 {
        let width = app.icons.single.pane.collection().viewport().w;
        IconsGrid::<App>::layout_key(width, app.icons.size, &app.look)
    }

    fn loading_skeleton(app: &App, label: &str) -> rune::El {
        let viewport = app.icons.single.pane.collection().viewport();
        strata_components::skeleton::IconsSkeleton::new("icons-skeleton", app.icons.size)
            .label(label)
            .viewport(viewport.w, viewport.h)
            .build(&app.look)
    }
}

impl Part for Icons {
    const PLACE: Place<App> = Place::View(View {
        build: view::build,
        shows,
        focus: VIEW,
        supports_type_grouping: false,
        rechecks: VisibleDepths::Active,
        apply: single::apply::<Self>,
        returns: None,
        pointer_at: None,
        end_gestures: |app| {
            app.icons.grid.reset();
            app.filter.pane.grid.reset();
            single::end_gestures::<Self>(app);
        },
        rows: single::rows::<Self>(),
        editing: single::editing::<Self>(),
        #[cfg(feature = "qa")]
        probe: Probe {
            name: "Icons",
            roles: ("grid", "grid-cell"),
            listed: single::listed::<Self>,
            lists: single::lists::<Self>,
            presented: single::presented::<Self>,
        },
    });

    fn new(setup: &Setup<'_>) -> Self {
        Self::with_setup(setup)
    }

    fn customized(app: &mut App) {
        sync_worn(app);
    }

    fn tab_shown(app: &mut App, tx: &mut Tx) {
        let format = crate::shell::preferences(app).date_format();
        app.icons.sync_date_format(format);
        sync_worn(app);
        single::restore_scroll::<Self>(app, tx);
    }

    fn listen(setup: &Setup<'_>) -> Option<Listener<App>> {
        single::listen::<Self>(setup)
    }

    fn publish(app: &mut App) {
        single::publish::<Self>(app);
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        let said = single::poll::<Self>(app, clock, tx);
        let resized = Self::follow_folder(app, tx);
        let created = app.icons.thumbs.id().is_none();
        app.icons.thumbs.fit(app.window.thumbnails_mut(), 1);
        let shows_hits = app.filter.pane.shows();
        // A filter's results tick in the grid's place, and the grid waits under them.
        let ticked = match shows_hits {
            true => {
                let results = view::results();
                let ticked = app.filter.pane.collection().needs_tick()
                    && results.collection(app).tick(app, tx);
                let pruned = results.poll(app, tx);
                ticked | pruned
            }
            false => {
                let grid = view::grid();
                let ticked = app.icons.single.pane.collection().needs_tick()
                    && grid.collection(app).tick(app, tx);
                let pruned = grid.poll(app, tx);
                ticked | pruned
            }
        };
        let deferred = match shows_hits {
            true => app.filter.pane.grid.thumbs_deferred(),
            false => app.icons.grid.thumbs_deferred(),
        };
        if !deferred {
            Viewer::pump(app, thumbnail_parts, clock);
        }
        fill(app, clock, tx);
        ticked | said | resized | created | redate(app, clock, tx)
    }
}

/// Refreshes relative modified dates in Icons hover tooltips every 30 s while rows show.
fn redate(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let filter_rows =
        app.filter.pane.shows() && app.filter.pane.hits().is_some_and(|hits| !hits.is_empty());
    let icons = &mut app.icons;
    let rows = filter_rows
        || icons
            .single
            .pane
            .listing()
            .is_some_and(|listing| !listing.is_empty());
    let live = icons.date_format == DateFormat::Relative && rows;
    let tick = icons.dates.tick(live, clock);
    if let Some(wake) = tick.wake {
        tx.wake_after(wake);
    }
    tick.moved
}

pub(crate) fn tick_active(app: &mut App, tx: &mut Tx) -> bool {
    match app.filter.pane.shows() {
        true => {
            app.filter.pane.collection().needs_tick()
                && view::results().collection(app).tick(app, tx)
        }
        false => {
            app.icons.single.pane.collection().needs_tick()
                && view::grid().collection(app).tick(app, tx)
        }
    }
}

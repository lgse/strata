// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use rune::Tx;
use strata_components::{
    collection::{
        element::DropOver,
        keyboard::{KeySettings, Letters},
        selection::{Listing, SyncRule},
    },
    columns::{ColumnSources, ColumnsState, Focus, Opening},
    context_menu::AnchorEdge,
    contract::{EntryId, EntrySource},
    scroll::Autoscroll,
};
use strata_core::util::DateFormat;
use strata_desktop::settings::Preferences;
use strata_fs::app::Browser;
use strata_kit::look::Look;

use crate::{
    appearance::thumbnail_size::{self, points},
    commands,
    events::{Added, Change, Marks, Moved},
    handover::{self, Held, Kept, Moving},
    list::dates::Dates,
    listing::{Column, Edit, Load, PendingName, PluginSortPlan, Row},
    slots::{Ids, Setup, Worn},
    surface::{Page, Surface},
};

mod editing;
mod fills;
mod filtered;
mod intents;
mod listings;
mod mirror;
mod part;
mod selection;
pub(crate) mod size;
pub(crate) mod thumbs;
mod view;
mod width;

pub(crate) use intents::spring_open;
#[cfg(test)]
pub(crate) use mirror::WAIT as MIRROR_WAIT;
pub(crate) use selection::Input;
#[cfg(test)]
pub(crate) use view::row_marks;
pub(crate) use view::view;

use fills::ColumnFills;
use listings::Listings;
use mirror::Mirror;
use thumbs::Thumbs;

/// The view's key: every element key of the strip starts with it.
pub(crate) const VIEW: &str = "columns";

/// What applying a change needs beside the change.
struct Hands<'a> {
    browser: &'a Rc<Browser>,
    look: &'a Look,
    tx: &'a mut Tx,
    /// A new location focuses the view, unless a chooser's name field holds focus.
    focus_on_enter: bool,
}

/// Hover state of a drag over `columns-host`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum StripHover {
    #[default]
    Idle,
    Accepting {
        uri_list: bool,
    },
    Rejecting {
        uri_list: bool,
    },
}

impl StripHover {
    pub(super) fn uri_list(self) -> bool {
        matches!(
            self,
            Self::Accepting { uri_list: true } | Self::Rejecting { uri_list: true }
        )
    }
}

pub(crate) struct Columns {
    listings: Listings,
    state: ColumnsState,
    ids: Ids,
    held: Vec<Held>,
    kept: Vec<Kept>,
    /// The cursor the child column last followed, or was told of: its column and entry.
    followed: Option<(usize, EntryId)>,
    /// The active column as the browser was last told of it.
    published_active: Option<usize>,
    /// Entries a rename gave another id, until the listing shows the change.
    moving: Moving,
    mirror: Mirror,
    tenxer: Cell<bool>,
    chooser: Cell<bool>,
    labels: view::Labels,
    /// What a column says while it shows no entry.
    surface: Surface,
    /// The rows' thumbnails: a store viewer for each open column.
    thumbs: Thumbs,
    /// The chosen icon size the columns were last laid out at.
    size: Option<f32>,
    /// The rows' metadata fills: one for each open column.
    fills: ColumnFills,
    pub(super) rebuilding: Cell<bool>,
    /// The window's display scale at the last build, for drag preview icons.
    pub(super) scale: Cell<f32>,
    /// Whether a drag over `columns-host` is accepted or refused, and whether it offers `text/uri-list`.
    pub(super) strip_hover: StripHover,
    /// Active tab-location hold while a single-click folder press is in progress.
    pub(super) location_hold: Option<crate::shell::tab_location::HoldId>,
    /// When relative modified dates in hover tooltips read the clock again.
    dates: Dates,
    /// Deferred per-depth plugin-sort updates while rename or marquee/drag is active.
    pending_plugin_sort: BTreeMap<usize, Option<PluginSortPlan>>,
    /// Depths whose plugin sort was cleared while parked and need a `CollectionState` sync on show.
    plugin_sort_dirty_depths: BTreeSet<usize>,
}

pub(super) fn live_keys(settings: &Preferences, multiple: bool) -> Option<KeySettings> {
    if settings.tenxer_mode {
        Some(KeySettings::tenxer().multiple(multiple))
    } else if !settings.type_to_search {
        Some(
            KeySettings::default()
                .letters(Letters::Arrows)
                .multiple(multiple),
        )
    } else if !multiple {
        Some(KeySettings::default().multiple(false))
    } else {
        None
    }
}

pub(crate) fn use_chooser_widths(app: &mut crate::App) {
    let width = width::chooser_saved(crate::shell::preferences(app));
    app.columns.state.set_default_width(width);
}

fn has_live_cursor(depth: usize, unpublished: bool, browser: &Browser) -> bool {
    unpublished || browser.cursor_entry(depth).is_some()
}

impl Columns {
    fn with_setup(setup: &Setup<'_>) -> Self {
        let settings: &Preferences = setup.settings;
        let mut listings = Listings::translated(setup.worn.clone());
        listings.sync_date_format(settings.date_format());
        Self {
            listings,
            state: {
                let mut state = ColumnsState::new(VIEW, Autoscroll::new());
                state.set_default_width(width::saved(settings));
                state.set_width_ratios_initial(settings.columns_width_ratio.as_slice());
                state
            },
            ids: setup.ids.clone(),
            held: Vec::new(),
            kept: Vec::new(),
            followed: None,
            published_active: None,
            moving: Moving::default(),
            mirror: Mirror::new(
                settings.columns_mirror_selection,
                settings.single_click_previews
                    && settings.preview_destination
                        == strata_desktop::settings::PreviewDestination::Panel,
                setup.shown.clone(),
            ),
            tenxer: Cell::new(settings.tenxer_mode),
            chooser: Cell::new(false),
            labels: view::Labels::translated(),
            surface: Surface::translated(Page::Column),
            thumbs: Thumbs::new(setup.later.clone()),
            size: settings.columns_thumbnail_size.map(points),
            fills: ColumnFills::new(settings.columns_show_sizes),
            rebuilding: Cell::new(true),
            scale: Cell::new(1.0),
            strip_hover: StripHover::Idle,
            location_hold: None,
            dates: Dates::default(),
            pending_plugin_sort: BTreeMap::new(),
            plugin_sort_dirty_depths: BTreeSet::new(),
        }
    }

    pub(crate) fn clear_location_hold(&mut self) {
        self.location_hold = None;
    }

    pub(crate) fn sync_date_format(&mut self, format: DateFormat) {
        self.listings.sync_date_format(format);
    }

    pub(crate) fn sync_focus(&mut self, focused: bool) -> bool {
        if self.state.focused() == focused {
            return false;
        }
        self.state.set_focused(focused);
        true
    }

    pub(crate) fn sync_context_selection(&mut self, depth: Option<usize>) -> bool {
        self.state.set_context_selection(depth)
    }

    pub(crate) fn set_worn(&mut self, worn: &Rc<Worn>) {
        self.listings.set_worn(worn);
    }

    pub(crate) fn set_pending_rename(&mut self, pending: Option<PendingName>) {
        self.listings.set_pending_rename(pending);
    }

    pub(crate) fn cancel_thumbnails(&mut self, tickets: &[strata_components::thumbnails::Ticket]) {
        self.thumbs.cancel(tickets);
    }

    pub(crate) fn show_sizes(&mut self, show: bool) {
        self.fills.show_sizes(show);
    }

    /// Whether the selection's folder opens as the child column: the saved choice.
    pub(crate) fn mirrors(&self) -> bool {
        self.mirror.enabled()
    }

    pub(crate) fn set_chooser_mode(&self, chooser: bool) {
        self.chooser.set(chooser);
    }

    pub(crate) fn refresh_mirror_preferences(&self, settings: &Preferences) {
        self.tenxer.set(settings.tenxer_mode);
        self.mirror.set_preferences(
            settings.columns_mirror_selection,
            settings.single_click_previews
                && (self.chooser.get()
                    || settings.preview_destination
                        == strata_desktop::settings::PreviewDestination::Panel),
        );
    }

    pub(crate) fn last_edge_lit(&self) -> bool {
        self.state.last_edge_lit()
    }

    pub(crate) fn is_resizing(&self) -> bool {
        self.state.is_resizing()
    }

    pub(crate) fn set_width_cap(&mut self, cap: Option<f32>) {
        self.state.set_width_cap(cap);
    }

    pub(crate) fn set_width_ratios(&mut self, ratios: &[f32], look: &Look, tx: &mut Tx) -> bool {
        self.state.set_width_ratios(ratios, look, tx)
    }

    pub(crate) fn set_default_width(&mut self, base: f32) {
        self.state.set_default_width(base);
    }

    pub(crate) fn apply_default_width(&mut self, base: f32, look: &Look, tx: &mut Tx) -> bool {
        self.state.apply_default_width(base, look, tx)
    }

    pub(crate) fn has_default_ratios(&self) -> bool {
        self.state.has_default_ratios()
    }

    #[cfg(test)]
    pub(crate) fn column_widths(&self) -> Vec<f32> {
        (0..self.state.len())
            .filter_map(|d| self.state.column(d).map(|c| c.width()))
            .collect()
    }

    pub(crate) fn narrow_to_cap(&mut self, look: &Look, tx: &mut Tx) -> bool {
        self.state.narrow_to_cap(look, tx)
    }

    pub(crate) fn reveal_active(&mut self, look: &Look, tx: &mut Tx) {
        self.state.reveal_active(look, tx);
    }

    pub(crate) fn clear_selection(&mut self) {
        self.state.clear_selection(&self.listings);
    }

    pub(crate) fn has_column_key(&self, key: &str) -> bool {
        (0..self.open()).any(|depth| self.state.column_key(depth).as_deref() == Some(key))
    }

    pub(crate) fn clear_drag_over(&mut self) {
        self.strip_hover = StripHover::Idle;
        self.state.drag_over(None);
        for depth in 0..self.state.len() {
            if let Some(column) = self.state.column_mut(depth) {
                column.collection.set_drop_over(None);
            }
        }
    }

    pub(crate) fn hovered_folder_drop(&self) -> Option<(usize, EntryId)> {
        for depth in 0..self.open() {
            if self.shows_hits(depth) {
                continue;
            }
            if let Some(DropOver::Row(id)) = self
                .state
                .column(depth)
                .and_then(|column| column.collection.drop_over())
                && self.listings.open_child(depth) != Some(id)
            {
                return Some((depth, id));
            }
        }
        None
    }

    pub(crate) fn thumbnail_of(
        &self,
        id: EntryId,
    ) -> Option<strata_components::contract::ThumbKey> {
        self.listings.thumbnail_of(id)
    }

    /// The scroll viewport path of each open column's listing, leading column first.
    pub(crate) fn listing_viewports(&self) -> Vec<String> {
        (0..self.state.len())
            .filter_map(|depth| self.state.column_key(depth))
            .map(|key| strata_components::collection::element::viewport_path(&key))
            .collect()
    }

    pub(crate) fn autoscroll(&self) -> &Autoscroll {
        self.state.autoscroll()
    }

    /// Column 0's source, collection state, and viewport path, for a leading marquee origin.
    pub(crate) fn leading_marquee_parts(
        &mut self,
    ) -> Option<(
        &dyn EntrySource,
        &mut strata_components::collection::element::CollectionState,
        String,
    )> {
        let key = self.state.column_key(0)?;
        let source = self.listings.shown(0)?;
        let column = self.state.column_mut(0)?;
        let viewport = strata_components::collection::element::viewport_path(&key);
        Some((source, &mut column.collection, viewport))
    }

    pub(crate) fn activate_leading(&mut self, look: &Look, tx: &mut Tx) {
        if self.state.active() != 0 && !self.state.is_empty() {
            self.state.set_active(0, look, tx);
        }
    }

    pub(crate) fn in_band(&self) -> bool {
        (0..self.state.len()).any(|depth| {
            self.state
                .column(depth)
                .is_some_and(|column| column.collection.selection.in_band())
        })
    }

    pub(crate) fn ended_band(&self, depth: usize) -> bool {
        self.state
            .column(depth)
            .is_some_and(|column| column.collection.selection.ended_band())
    }

    /// How many columns both the listings and the view hold.
    fn open(&self) -> usize {
        self.state.len().min(self.listings.columns.len())
    }

    pub(crate) fn open_count(&self) -> usize {
        self.open()
    }

    pub(crate) fn column_key(&self, depth: usize) -> Option<String> {
        self.state.column_key(depth)
    }

    pub(crate) fn targeted_depth(&self) -> usize {
        self.state.targeted()
    }

    pub(crate) fn target_header(&mut self, depth: usize, look: &Look, tx: &mut Tx) {
        self.state.target_column(depth, look, tx);
    }

    /// Makes column `depth` the active column without altering selection, for keyboard return from its header.
    pub(crate) fn focus_column(&mut self, depth: usize, look: &Look, tx: &mut Tx) {
        if depth < self.open() {
            self.state.set_active(depth, look, tx);
        }
    }

    /// Visible `(depth, EntryId)` pairs across open columns, for external file provider queries.
    pub(crate) fn visible_rows(&self) -> Vec<(usize, EntryId)> {
        let mut out = Vec::new();
        for depth in 0..self.open() {
            let Some(shown) = self.listings.shown(depth) else {
                continue;
            };
            let vis = self
                .state
                .column(depth)
                .map_or(0..0, |col| col.collection.visible_range());
            let range = crate::file_providers::visible_row_range(shown.len(), vis);
            out.extend(range.map(|i| (depth, shown.id_at(i))));
        }
        out
    }

    /// The browser's position of entry `id` in column `depth`.
    pub(crate) fn position(&self, depth: usize, id: EntryId) -> Option<usize> {
        self.listings.columns.get(depth)?.position_of(id)
    }

    fn row(&self, depth: usize, id: EntryId) -> Option<&Row> {
        self.listings.columns.get(depth)?.row_of(id)
    }

    /// Applies one change the view's listener queued.
    fn apply(&mut self, change: Change, hands: &mut Hands<'_>) {
        match change {
            // The first column's `Added` follows, and replaces the strip.
            Change::Reset => {
                self.rebuilding.set(true);
                self.listings.drop_hits();
                self.listings.columns.clear();
                self.held.clear();
                self.kept.clear();
                self.pending_plugin_sort.clear();
                self.plugin_sort_dirty_depths.clear();
            }
            Change::Truncated { len, replacing, .. } => self.truncate(len, replacing, hands),
            Change::Added(added) => self.add(added, hands),
            Change::Relocated {
                from_depth,
                columns,
            } => self.relocate(from_depth, columns, hands),
            Change::Moved { from, to } => self.moved(from, to),
            within => self.apply_within(within, hands),
        }
    }

    /// The changes inside a column: its rows, its load, its cursor and selection.
    fn apply_within(&mut self, change: Change, hands: &mut Hands<'_>) {
        match change {
            Change::Rows {
                depth, edit, marks, ..
            } => self.edit(depth, edit, marks, hands),
            Change::Loaded {
                depth,
                load,
                truncated,
                marks,
                ..
            } => self.loaded(depth, (load, truncated), &marks, hands),
            Change::Reloading { depth } => self.reload(depth, hands.tx),
            Change::Busy { depth, busy } => {
                if let Some(column) = self.listings.columns.get_mut(depth) {
                    column.set_busy(busy);
                }
            }
            Change::NotResponding { depth, stalled } => {
                if let Some(column) = self.listings.columns.get_mut(depth) {
                    column.set_not_responding(stalled);
                }
            }
            Change::Disconnected {
                depth,
                disconnected,
            } => {
                if let Some(column) = self.listings.columns.get_mut(depth) {
                    column.set_disconnected(disconnected);
                }
            }
            Change::Hidden { show_hidden, marks } => {
                for column in &mut self.listings.columns {
                    column.set_show_hidden(show_hidden);
                }
                for (depth, marks) in marks.iter().enumerate() {
                    self.settle(depth, marks, hands);
                }
            }
            selection @ Change::Selection { .. } => self.selected(selection, hands),
            // `apply` took the rest.
            _ => {}
        }
    }

    fn reload(&mut self, depth: usize, tx: &mut Tx) {
        if self.listings.hits_at(depth) {
            return;
        }
        let Some(listing) = self
            .listings
            .columns
            .get(depth)
            .filter(|column| !column.is_loading() && *column.load() == Load::Listed)
        else {
            return;
        };
        let Some(key) = self.state.column_key(depth) else {
            return;
        };
        let Some(column) = self.state.column_mut(depth) else {
            return;
        };
        if column.collection.restore_pending() {
            return;
        }
        let position = column.collection.position(listing);
        let keyboard = column.collection.keyboard_mode();
        let _ = column
            .collection
            .enter(&key, listing, Some(&position), Listing::Loading, tx);
        if keyboard {
            column.collection.keyboard_moved();
        }
        let held = Held::of(&column.collection);
        if let Some(slot) = self.held.get_mut(depth) {
            *slot = held;
        }
    }

    fn selected(&mut self, selection: Change, hands: &mut Hands<'_>) {
        let Change::Selection {
            depth,
            marks,
            reveal,
            explicit,
            landed,
        } = selection
        else {
            return;
        };
        let pending = self
            .state
            .column(depth)
            .is_some_and(|column| column.collection.restore_pending());
        if pending {
            if !explicit {
                self.activate(hands);
                return;
            }
            if let Some(column) = self.state.column_mut(depth) {
                column.collection.cancel_restore();
            }
        }
        self.adopt(depth, &marks);
        self.activate(hands);
        if reveal {
            self.reveal_cursor(depth, hands.tx);
        }
        if let Some(landed) = landed {
            self.mirror
                .follow(hands.browser, depth, landed.position, landed.by_removal);
        }
    }

    fn loaded(
        &mut self,
        depth: usize,
        (load, truncated): (Load, bool),
        marks: &Marks,
        hands: &mut Hands<'_>,
    ) {
        if let Some(column) = self.listings.columns.get_mut(depth) {
            column.set_load(load);
            column.set_truncated(truncated);
            column.set_busy(false);
            self.settle(depth, marks, hands);
        }
    }

    fn truncate(&mut self, len: usize, replacing: bool, hands: &mut Hands<'_>) {
        self.listings.drop_hits_from(len);
        self.listings.columns.truncate(len);
        self.held.truncate(len);
        self.kept.truncate(len);
        self.pending_plugin_sort.retain(|&depth, _| depth < len);
        self.plugin_sort_dirty_depths.retain(|&depth| depth < len);
        // A sibling takes the place of the column at `len` when it is added, with no exit.
        if !replacing {
            if !self.rebuilding.get() && hands.look.animations {
                hands.tx.animated();
            }
            self.state.truncate(len, hands.look, hands.tx);
            self.published_active = Some(self.state.active());
        }
    }

    fn add(&mut self, added: Added, hands: &mut Hands<'_>) {
        let Added {
            depth,
            location,
            show_hidden,
            active,
            not_responding,
            disconnected,
            ..
        } = added;
        self.listings.drop_hits_from(depth);
        self.listings.columns.truncate(depth);
        self.held.truncate(depth);
        self.kept.truncate(depth);
        self.pending_plugin_sort.retain(|&d, _| d < depth);
        self.plugin_sort_dirty_depths.retain(|&d| d < depth);
        // The browser adds columns in order, each after the last.
        if self.listings.columns.len() != depth {
            return;
        }
        // The row of the column before it that this folder is: the open path.
        let from = depth.checked_sub(1).map(|_| self.ids.of(&location));
        let worn = self.listings.worn.clone();
        let pending = self.listings.pending_rename.clone();
        let mut column = Column::new(location, show_hidden, from)
            .with_worn(worn)
            .with_pending_rename(pending);
        column.set_not_responding(not_responding);
        column.set_disconnected(disconnected);
        self.listings.columns.push(column);
        if depth == 0 {
            self.rebuilding.set(true);
            // Another location: the old columns go with no exit.
            self.state
                .replace(&self.listings, 0, &|_| None, hands.look, hands.tx);
            if hands.focus_on_enter {
                hands.tx.focus(VIEW, false);
            }
        } else {
            if !self.rebuilding.get() && hands.look.animations {
                hands.tx.animated();
            }
            let opening = Opening::new(&self.listings.columns[depth], Listing::Loading);
            // The browser places the cursor of a folder it opens, once it is listed.
            let active_now = hands
                .browser
                .active_depth()
                .map_or(active, |live| live == depth);
            let focus = if active_now { Focus::Column } else { Focus::No };
            self.state
                .swap_from(depth, opening, focus, hands.look, hands.tx);
        }
        self.published_active = Some(self.state.active());
        self.follow_active(hands.browser.active_depth(), hands.look, hands.tx);
        self.read_menu_keys(depth);
        self.held.push(self.held_now(depth));
        self.kept.push(Kept::default());
    }

    fn read_menu_keys(&mut self, depth: usize) {
        if let Some(column) = self.state.column_mut(depth) {
            commands::view_keys(&mut column.collection, AnchorEdge::Right);
        }
    }

    fn relocate(&mut self, from_depth: usize, moved: Vec<Moved>, hands: &mut Hands<'_>) {
        self.listings.drop_hits_from(from_depth);
        for (depth, moved) in (from_depth..).zip(moved) {
            let Some(column) = self.listings.columns.get_mut(depth) else {
                return;
            };
            let from = depth.checked_sub(1).map(|_| self.ids.of(&moved.location));
            column.relocate(moved.location, from);
            column.set_not_responding(moved.not_responding);
            column.set_disconnected(moved.disconnected);
            column.apply(Edit::Replace(moved.rows));
            self.settle(depth, &moved.marks, hands);
        }
    }

    fn edit(&mut self, depth: usize, edit: Edit, marks: Option<Marks>, hands: &mut Hands<'_>) {
        let Some(column) = self.listings.columns.get_mut(depth) else {
            return;
        };
        let before = column.key_version();
        let outdated = column.apply(edit);
        // Results draw these files by the keys they were found with.
        if !self.listings.hits_at(depth) {
            self.moving.changed(outdated);
        }
        let column = &self.listings.columns[depth];
        if marks.is_none() && before == column.key_version() {
            return;
        }
        self.arrived(depth);
        match marks {
            Some(marks) => self.settle(depth, &marks, hands),
            None => self.sync(depth, hands.tx),
        }
    }

    fn sync(&mut self, depth: usize, tx: &mut Tx) {
        self.sync_by(depth, handover::sync_rule, tx);
    }

    /// [`Columns::sync`] by `rule`: [`handover::settle_rule`] when the browser's marks follow.
    fn sync_by(&mut self, depth: usize, rule: fn(&Column) -> SyncRule, tx: &mut Tx) {
        let Some(column) = self.listings.shown(depth) else {
            return;
        };
        self.state.sync(depth, column, rule(column), tx);
    }

    fn is_stale_empty(&self, depth: usize, before: Option<EntryId>, marks: &Marks) -> bool {
        handover::unplaced(marks) && before.is_some() && self.cursor(depth) == before
    }

    fn adopt_settled_marks(&mut self, depth: usize, before: Option<EntryId>, marks: &Marks) {
        let kept = self.kept_neighbour(depth, before, marks);
        self.adopt(depth, kept.as_ref().unwrap_or(marks));
        // A settle that removed nothing leaves any kept neighbour to `Kept::marks`, which
        // clears it once the browser places marks or the cursor leaves that entry.
        if let (Some(kept), Some(slot)) = (kept.as_ref(), self.kept.get_mut(depth)) {
            slot.keep(kept);
        }
    }

    fn settle(&mut self, depth: usize, marks: &Marks, hands: &mut Hands<'_>) {
        let before = self.cursor(depth);
        let unpublished = self.held.get(depth) != Some(&self.held_now(depth));
        let restoring = self
            .state
            .column(depth)
            .is_some_and(|column| column.collection.restore_pending());
        let rule = match restoring {
            true => handover::sync_rule,
            false => handover::settle_rule,
        };
        self.sync_by(depth, rule, hands.tx);
        let still_pending = self
            .state
            .column(depth)
            .is_some_and(|column| column.collection.restore_pending());
        let restored = restoring && !still_pending;
        let placed = self
            .state
            .column(depth)
            .is_some_and(|column| handover::placed(before, &column.collection));
        // An empty snapshot from a mirrored load must not clear a cursor the view just placed
        // via `Pending::First` (or already handed to the browser) before `LoadFinished` drained.
        let stale_empty = self.is_stale_empty(depth, before, marks)
            && has_live_cursor(depth, unpublished, hands.browser);
        if restored {
            self.adopt(depth, marks);
        } else if !still_pending && !placed && !stale_empty {
            self.adopt_settled_marks(depth, before, marks);
        }
        if let Some(column) = self.listings.columns.get(depth) {
            tracing::trace!(
                depth,
                "the Columns view lists {} rows of {}",
                column.len(),
                column.title()
            );
        }
    }

    fn activate(&mut self, hands: &mut Hands<'_>) {
        // Follow the browser's live active depth so a queued selection event never
        // snaps focus back to an earlier column and desyncs `published_active`.
        // While a navigation validates, the browser's depth is the column the
        // activation left — a transition, not a destination.
        if hands.browser.pending_navigation_generation().is_none() {
            self.follow_active(hands.browser.active_depth(), hands.look, hands.tx);
        }
    }

    pub(crate) fn follow_active(&mut self, active: Option<usize>, look: &Look, tx: &mut Tx) {
        let Some(active) = active.filter(|active| *active < self.open()) else {
            return;
        };
        if active != self.state.active() {
            self.state.set_active(active, look, tx);
        }
        self.published_active = Some(active);
    }

    /// Keeps the active column's cursor in view across an icon size change.
    fn keep_cursor_shown(&self, tx: &mut Tx) {
        let depth = self.state.active();
        if let (Some(source), Some(column), Some(key)) = (
            self.listings.shown(depth),
            self.state.column(depth),
            self.state.column_key(depth),
        ) {
            thumbnail_size::keep_cursor_shown(&key, source, &column.collection, tx);
        }
    }

    fn reveal_cursor(&self, depth: usize, tx: &mut Tx) {
        let (Some(column), Some(state), Some(key)) = (
            self.listings.shown(depth),
            self.state.column(depth),
            self.state.column_key(depth),
        ) else {
            return;
        };
        if let Some(index) = state.collection.selection.cursor_index(column) {
            state.collection.reveal(&key, column, index, tx);
        }
    }

    /// Applies or defers a [`PluginSortPlan`] on column `depth` (and its active `hits` overlay,
    /// if filtered), preserving cursor and selection by `EntryId` without resetting scroll.
    pub(crate) fn sync_plugin_sort(
        &mut self,
        depth: usize,
        plan: Option<PluginSortPlan>,
        defer: bool,
        tx: &mut Tx,
    ) -> bool {
        let depth_in_band = self
            .state
            .column(depth)
            .is_some_and(|column| column.collection.selection.in_band());
        if defer || depth_in_band {
            if self.listings.columns.get(depth).is_some() {
                self.pending_plugin_sort.insert(depth, plan);
            }
            return false;
        }
        self.pending_plugin_sort.remove(&depth);
        let mut changed = self.plugin_sort_dirty_depths.remove(&depth);
        let hits_plan = (!self.listings.hits_are_recursive_at(depth))
            .then(|| plan.clone())
            .flatten();
        if let Some(column) = self.listings.columns.get_mut(depth) {
            changed |= column.set_plugin_sort(plan);
        }
        if let Some(hits) = self.listings.hits_mut(depth) {
            changed |= hits.set_plugin_sort(hits_plan);
        }
        if changed && depth < self.open() {
            self.sync(depth, tx);
            self.note(depth);
        }
        changed
    }

    pub(crate) fn flush_pending_plugin_sort(&mut self, defer: bool, tx: &mut Tx) -> bool {
        if defer || self.pending_plugin_sort.is_empty() {
            return false;
        }
        let ready: Vec<usize> = self
            .pending_plugin_sort
            .keys()
            .copied()
            .filter(|&depth| {
                !self
                    .state
                    .column(depth)
                    .is_some_and(|col| col.collection.selection.in_band())
            })
            .collect();
        let mut changed = false;
        for depth in ready {
            if let Some(plan) = self.pending_plugin_sort.remove(&depth) {
                changed |= self.sync_plugin_sort(depth, plan, false, tx);
            }
        }
        changed
    }

    pub(crate) fn clear_plugin_sorts(&mut self, tx: &mut Tx) -> bool {
        self.pending_plugin_sort.clear();
        let mut changed = false;
        for depth in 0..self.listings.columns.len() {
            changed |= self.sync_plugin_sort(depth, None, false, tx);
        }
        self.plugin_sort_dirty_depths.clear();
        changed
    }

    pub(crate) fn clear_plugin_sorts_parked(&mut self) {
        self.pending_plugin_sort.clear();
        for (depth, column) in self.listings.columns.iter_mut().enumerate() {
            if column.set_plugin_sort(None) {
                self.plugin_sort_dirty_depths.insert(depth);
            }
        }
        if let Some(depth) = self
            .listings
            .columns
            .iter()
            .enumerate()
            .find_map(|(d, _)| self.listings.hits_at(d).then_some(d))
            && let Some(hits) = self.listings.hits_mut(depth)
            && hits.set_plugin_sort(None)
        {
            self.plugin_sort_dirty_depths.insert(depth);
        }
    }

    pub(crate) fn clear_plugin_sorts_for_parked(&mut self, plugin_id: &str) {
        self.pending_plugin_sort.retain(|_, plan| {
            !plan
                .as_ref()
                .is_some_and(|p| p.belongs_to_plugin(plugin_id))
        });
        for (depth, column) in self.listings.columns.iter_mut().enumerate() {
            if column
                .plugin_sort()
                .is_some_and(|plan| plan.belongs_to_plugin(plugin_id))
                && column.set_plugin_sort(None)
            {
                self.plugin_sort_dirty_depths.insert(depth);
            }
        }
        if let Some(depth) = self
            .listings
            .columns
            .iter()
            .enumerate()
            .find_map(|(d, _)| self.listings.hits_at(d).then_some(d))
            && let Some(hits) = self.listings.hits_mut(depth)
            && hits
                .plugin_sort()
                .is_some_and(|plan| plan.belongs_to_plugin(plugin_id))
            && hits.set_plugin_sort(None)
        {
            self.plugin_sort_dirty_depths.insert(depth);
        }
    }

    pub(crate) fn sync_if_plugin_sort_dirty(&mut self, tx: &mut Tx) -> bool {
        if self.plugin_sort_dirty_depths.is_empty() {
            return false;
        }
        let dirty = std::mem::take(&mut self.plugin_sort_dirty_depths);
        let mut changed = false;
        for depth in dirty {
            if depth < self.open() {
                self.sync(depth, tx);
                self.note(depth);
                changed = true;
            }
        }
        changed
    }

    #[cfg(test)]
    pub(crate) fn has_pending_plugin_sort(&self, depth: usize) -> bool {
        self.pending_plugin_sort.contains_key(&depth)
    }
}

impl Columns {
    pub(crate) fn watch_surface(&mut self, clock: f64, tx: &mut rune::Tx) -> bool {
        let surface = self
            .surface
            .watch(self.listings.columns.iter().map(Some), clock, tx);
        let spinner = self.listings.watch_spinners(clock, tx);
        surface | spinner
    }

    pub(crate) fn collect_ids(&self, out: &mut impl Extend<EntryId>) {
        self.listings.collect_ids(out);
        for kept in &self.kept {
            if let Some(id) = kept.id() {
                out.extend(std::iter::once(id));
            }
        }
        self.moving.collect_ids(out);
    }
}

/// What the offscreen host's readers ask of the adapter beside the tree.
#[cfg(any(test, feature = "qa"))]
impl Columns {
    pub(crate) fn load(&self, depth: usize) -> Option<&Load> {
        self.listings.columns.get(depth).map(Column::load)
    }
}

#[cfg(test)]
impl Columns {
    /// How many rows column `depth` shows, mounted or not.
    pub(crate) fn rows_shown(&self, depth: usize) -> usize {
        self.listings.columns.get(depth).map_or(0, Column::len)
    }
}

impl Columns {
    /// The key of each column's entry list in the tree, the first column's first.
    #[cfg(any(test, feature = "qa"))]
    pub(crate) fn list_keys(&self) -> Vec<String> {
        (0..)
            .map_while(|depth| self.state.column_key(depth))
            .collect()
    }

    #[cfg(feature = "qa")]
    pub(crate) fn presented(&self) -> handover::Presented<'_> {
        let shown = (0..self.open())
            .filter_map(|depth| {
                Some(handover::Shown {
                    depth,
                    column: self.listings.columns.get(depth)?,
                    collection: &self.state.column(depth)?.collection,
                })
            })
            .collect();
        let pending = (0..self.open())
            .filter(|depth| self.held.get(*depth) != Some(&self.held_now(*depth)))
            .collect();
        let results: Vec<usize> = (0..self.open())
            .filter(|depth| self.listings.hits_at(*depth))
            .collect();
        let drawn = results
            .iter()
            .filter_map(|depth| {
                Some(handover::Drawn {
                    depth: *depth,
                    column: self.listings.shown(*depth)?,
                    collection: &self.state.column(*depth)?.collection,
                })
            })
            .collect();
        handover::Presented {
            active: Some(self.state.active()),
            strip: Some(self.state.len()),
            listings: self.listings.columns.iter().collect(),
            shown,
            pending,
            results,
            drawn,
            kept: (0..self.open())
                .filter_map(|depth| Some((depth, self.kept.get(depth)?.id()?)))
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests;

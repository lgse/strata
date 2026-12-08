// SPDX-License-Identifier: MIT

//! Per-tab custom plugin-column sort state, navigation history, view-mode transfer, and sync.

use std::collections::{BTreeMap, HashMap};

use rune::Tx;
use strata_components::list_table::ColumnId;
use strata_core::model::{Location, NameComparison, SortDirection};

use crate::{App, listing::PluginSortPlan, plugins::ComposedColumn, shell};

const MAX_HISTORY_ENTRIES: usize = 128;

/// Active plugin-column sort applied to a directory listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ActivePluginSort {
    pub(crate) column_id: ColumnId,
    pub(crate) plugin_id: String,
    pub(crate) col_key: String,
    pub(crate) title: String,
    pub(crate) direction: SortDirection,
    /// Name tie-breaker override set while this plugin sort is active (including when the
    /// underlying browser sort key is `SortKey::Unsorted`).
    pub(crate) name_comparison: Option<NameComparison>,
}

/// Per-tab plugin-sort tracking (active slots + in-memory per-tab navigation history).
///
/// Plugin sorts are never persisted to `folder_views.toml`; leaving a directory where the
/// column is inactive suspends it, and Back/Forward restores it from `history`.
#[derive(Default)]
pub(super) struct PluginSortState {
    single: Option<(Location, ActivePluginSort)>,
    columns: BTreeMap<usize, (Location, ActivePluginSort)>,
    history: HashMap<Location, ActivePluginSort>,
}

impl PluginSortState {
    pub(crate) fn clear_all(&mut self) {
        self.single = None;
        self.columns.clear();
        self.history.clear();
    }

    pub(crate) fn prune_columns_from(&mut self, len: usize) {
        self.columns.retain(|&depth, _| depth < len);
    }

    pub(crate) fn clear_columns(&mut self) {
        self.columns.clear();
    }

    fn record_history(&mut self, loc: Location, sort: ActivePluginSort) {
        if !self.history.contains_key(&loc)
            && self.history.len() >= MAX_HISTORY_ENTRIES
            && let Some(evict) = self.history.keys().next().cloned()
        {
            self.history.remove(&evict);
        }
        self.history.insert(loc, sort);
    }

    pub(super) fn remove_plugin(&mut self, plugin_id: &str) -> bool {
        let mut removed = false;
        if self
            .single
            .as_ref()
            .is_some_and(|(_, active)| active.plugin_id == plugin_id)
        {
            self.single = None;
            removed = true;
        }
        let before_cols = self.columns.len();
        self.columns
            .retain(|_, (_, active)| active.plugin_id != plugin_id);
        removed |= self.columns.len() != before_cols;
        let before_hist = self.history.len();
        self.history
            .retain(|_, active| active.plugin_id != plugin_id);
        removed |= self.history.len() != before_hist;
        removed
    }
}

fn in_columns_view(app: &App) -> bool {
    shell::view_focus(app) == Some(crate::columns::VIEW)
}

fn deferral_active(app: &App) -> bool {
    app.rename.state.is_open() || crate::dnd::is_dragging(app) || crate::dnd::has_incoming_drag(app)
}

/// Returns all currently active sortable plugin columns for the directory at `depth`.
pub(crate) fn sortable_columns_for(app: &App, depth: usize) -> Vec<ComposedColumn> {
    let Some(loc) = app.browser.location_at(depth) else {
        return Vec::new();
    };
    app.plugins
        .columns_for_location(&loc)
        .into_iter()
        .filter(|col| col.sortable)
        .collect()
}

/// Returns the active plugin sort for `depth` if one is currently in effect for its directory.
pub(crate) fn active_for(app: &App, depth: usize) -> Option<&ActivePluginSort> {
    if !app.plugins.service().globally_enabled() {
        return None;
    }
    let loc = app.browser.location_at(depth)?;
    let slot = if in_columns_view(app) {
        app.sort.plugin.columns.get(&depth)
    } else if app.browser.active_depth() == Some(depth) {
        app.sort.plugin.single.as_ref()
    } else {
        None
    }?;
    if slot.0 != loc {
        return None;
    }
    let col_active = app
        .plugins
        .columns_for_location(&loc)
        .iter()
        .any(|col| col.sortable && col.column_id == slot.1.column_id.as_str());
    col_active.then_some(&slot.1)
}

/// Activates a plugin-column sort on `depth`, recording it in per-tab navigation history.
pub(crate) fn activate(
    app: &mut App,
    depth: usize,
    col: &ComposedColumn,
    direction: SortDirection,
    tx: &mut Tx,
) {
    let Some(loc) = app.browser.location_at(depth) else {
        return;
    };
    let active = ActivePluginSort {
        column_id: ColumnId::new(&col.column_id),
        plugin_id: col.plugin_id.clone(),
        col_key: col.col_key.clone(),
        title: col.title.clone(),
        direction,
        name_comparison: None,
    };
    app.sort.plugin.record_history(loc.clone(), active.clone());
    if in_columns_view(app) {
        app.sort.plugin.columns.insert(depth, (loc, active));
    } else {
        app.sort.plugin.single = Some((loc, active));
    }
    sync_all(app, false, tx);
}

/// Flips the direction of an active plugin sort on `depth`, returning `true` if handled.
pub(crate) fn flip_direction(app: &mut App, depth: usize, tx: &mut Tx) -> bool {
    let Some(loc) = app.browser.location_at(depth) else {
        return false;
    };
    let Some(current) = active_for(app, depth).cloned() else {
        return false;
    };
    let flipped = ActivePluginSort {
        direction: match current.direction {
            SortDirection::Ascending => SortDirection::Descending,
            SortDirection::Descending => SortDirection::Ascending,
        },
        ..current
    };
    app.sort.plugin.record_history(loc.clone(), flipped.clone());
    if in_columns_view(app) {
        app.sort.plugin.columns.insert(depth, (loc, flipped));
    } else {
        app.sort.plugin.single = Some((loc, flipped));
    }
    sync_all(app, false, tx);
    true
}

/// Updates the name tie-breaker comparison on an active plugin sort at `depth`.
///
/// Stored on [`ActivePluginSort`] so toggling `Name order` works immediately even when the
/// browser's underlying sort key is `SortKey::Unsorted` (where `Browser::set_name_comparison`
/// is a no-op).
pub(crate) fn set_name_comparison(
    app: &mut App,
    depth: usize,
    comparison: NameComparison,
    tx: &mut Tx,
) -> bool {
    let Some(loc) = app.browser.location_at(depth) else {
        return false;
    };
    let Some(current) = active_for(app, depth).cloned() else {
        return false;
    };
    let updated = ActivePluginSort {
        name_comparison: Some(comparison),
        ..current
    };
    app.sort.plugin.record_history(loc.clone(), updated.clone());
    if in_columns_view(app) {
        app.sort.plugin.columns.insert(depth, (loc, updated));
    } else {
        app.sort.plugin.single = Some((loc, updated));
    }
    sync_all(app, false, tx);
    true
}

/// Explicitly clears any active plugin sort on `depth` and removes its location from history.
pub(crate) fn clear_at(app: &mut App, depth: usize, tx: &mut Tx) {
    let loc = app.browser.location_at(depth);
    if in_columns_view(app) {
        app.sort.plugin.columns.remove(&depth);
    } else if app.browser.active_depth() == Some(depth) {
        app.sort.plugin.single = None;
    }
    if let Some(loc) = loc {
        app.sort.plugin.history.remove(&loc);
    }
    sync_all(app, false, tx);
}

/// Transfers `ActivePluginSort` deterministically when switching between Columns and List/Icons.
pub(crate) fn transfer_on_view_switch(app: &mut App, tx: &mut Tx) {
    let active_depth = app.browser.active_depth();
    let active_loc = active_depth.and_then(|depth| app.browser.location_at(depth));
    if in_columns_view(app) {
        if let (Some(depth), Some(loc), Some((single_loc, active))) =
            (active_depth, active_loc, app.sort.plugin.single.take())
            && single_loc == loc
        {
            app.sort.plugin.columns.insert(depth, (loc, active));
        }
    } else {
        let transferred = active_depth
            .and_then(|depth| app.sort.plugin.columns.remove(&depth))
            .filter(|(col_loc, _)| active_loc.as_ref() == Some(col_loc));
        app.sort.plugin.columns.clear();
        if let Some(slot) = transferred {
            app.sort.plugin.single = Some(slot);
        }
    }
    sync_all(app, false, tx);
}

/// Clears any active or remembered plugin sorts belonging to `plugin_id` across active and parked tabs.
pub(crate) fn clear_plugin(app: &mut App, plugin_id: &str, tx: &mut Tx) {
    crate::shell::tabs::clear_parked_plugin_sort_for(app, plugin_id);
    let mut changed = app.sort.plugin.remove_plugin(plugin_id);
    app.list
        .single
        .pane
        .clear_plugin_sorts_for_parked(plugin_id);
    app.icons
        .single
        .pane
        .clear_plugin_sorts_for_parked(plugin_id);
    app.columns.clear_plugin_sorts_for_parked(plugin_id);
    changed |= app.list.single.pane.sync_if_plugin_sort_dirty(tx);
    changed |= app.icons.single.pane.sync_if_plugin_sort_dirty(tx);
    changed |= app.columns.sync_if_plugin_sort_dirty(tx);
    if changed {
        sync_all(app, false, tx);
    }
}

/// Clears every active and remembered plugin sort across the active tab and all parked tabs.
pub(crate) fn clear_all(app: &mut App, tx: &mut Tx) {
    app.sort.plugin.clear_all();
    app.list.single.pane.clear_plugin_sorts(tx);
    app.icons.single.pane.clear_plugin_sorts(tx);
    app.columns.clear_plugin_sorts(tx);
    crate::shell::tabs::clear_parked_plugin_sorts(app);
}

/// Flushes any deferred plugin-sort updates once rename, drag, and marquee gestures end.
pub(crate) fn flush_deferred(app: &mut App, tx: &mut Tx) -> bool {
    let defer = deferral_active(app);
    let mut changed = false;
    changed |= app.list.single.pane.flush_pending_plugin_sort(defer, tx);
    changed |= app.icons.single.pane.flush_pending_plugin_sort(defer, tx);
    changed |= app.columns.flush_pending_plugin_sort(defer, tx);
    changed
}

/// Synchronizes all open listings with active (or history-restored) plugin sorts and latest annotations.
pub(crate) fn sync_all(app: &mut App, allow_defer: bool, tx: &mut Tx) -> bool {
    let mut changed = app.list.single.pane.sync_if_plugin_sort_dirty(tx);
    changed |= app.icons.single.pane.sync_if_plugin_sort_dirty(tx);
    changed |= app.columns.sync_if_plugin_sort_dirty(tx);
    if !app.plugins.service().globally_enabled() {
        let had_active = app.sort.plugin.single.is_some() || !app.sort.plugin.columns.is_empty();
        if had_active {
            clear_all(app, tx);
            return true;
        }
        return changed;
    }
    let defer = allow_defer && deferral_active(app);
    changed |= flush_deferred(app, tx);
    if in_columns_view(app) {
        changed |= sync_columns_view(app, defer, tx);
    } else {
        changed |= sync_single_view(app, defer, tx);
    }
    changed
}

fn sync_columns_view(app: &mut App, defer: bool, tx: &mut Tx) -> bool {
    let count = app.columns.column_count();
    app.sort.plugin.prune_columns_from(count);
    let mut changed = false;
    for depth in 0..count {
        let Some(loc) = app.columns.listing(depth).map(|col| col.location().clone()) else {
            continue;
        };
        reconcile_column_slot(app, depth, &loc);
        let plan = app
            .sort
            .plugin
            .columns
            .get(&depth)
            .filter(|(slot_loc, _)| *slot_loc == loc)
            .and_then(|(_, active)| build_plan(app, depth, &loc, active));
        changed |= app.columns.sync_plugin_sort(depth, plan, defer, tx);
    }
    changed
}

fn sync_single_view(app: &mut App, defer: bool, tx: &mut Tx) -> bool {
    let is_icons = shell::view_focus(app) == Some(crate::icons::VIEW);
    let active = if is_icons {
        app.icons.single.pane.depth().zip(
            app.icons
                .single
                .pane
                .listing()
                .map(|c| c.location().clone()),
        )
    } else {
        app.list
            .single
            .pane
            .depth()
            .zip(app.list.single.pane.listing().map(|c| c.location().clone()))
    };
    let Some((depth, loc)) = active else {
        return false;
    };
    reconcile_single_slot(app, &loc);
    let plan = app
        .sort
        .plugin
        .single
        .as_ref()
        .filter(|(slot_loc, _)| *slot_loc == loc)
        .and_then(|(_, active)| build_plan(app, depth, &loc, active));
    if is_icons {
        app.icons
            .single
            .pane
            .set_plugin_sort(depth, plan, defer, tx)
    } else {
        app.list.single.pane.set_plugin_sort(depth, plan, defer, tx)
    }
}

fn reconcile_column_slot(app: &mut App, depth: usize, loc: &Location) {
    if app
        .sort
        .plugin
        .columns
        .get(&depth)
        .is_some_and(|(slot_loc, _)| slot_loc != loc)
    {
        app.sort.plugin.columns.remove(&depth);
    }
    if !app.sort.plugin.columns.contains_key(&depth)
        && let Some(restored) = restored_from_history(app, loc)
    {
        app.sort
            .plugin
            .columns
            .insert(depth, (loc.clone(), restored));
    }
}

fn reconcile_single_slot(app: &mut App, loc: &Location) {
    if app
        .sort
        .plugin
        .single
        .as_ref()
        .is_some_and(|(slot_loc, _)| slot_loc != loc)
    {
        app.sort.plugin.single = None;
    }
    if app.sort.plugin.single.is_none()
        && let Some(restored) = restored_from_history(app, loc)
    {
        app.sort.plugin.single = Some((loc.clone(), restored));
    }
}

fn restored_from_history(app: &App, loc: &Location) -> Option<ActivePluginSort> {
    let saved = app.sort.plugin.history.get(loc)?;
    let col = app
        .plugins
        .columns_for_location(loc)
        .into_iter()
        .find(|col| col.sortable && col.column_id == saved.column_id.as_str())?;
    Some(ActivePluginSort {
        title: col.title,
        ..saved.clone()
    })
}

fn build_plan(
    app: &App,
    depth: usize,
    loc: &Location,
    active: &ActivePluginSort,
) -> Option<PluginSortPlan> {
    let ann = app.plugins.annotation_arc_for(loc)?;
    let col = ann
        .columns
        .iter()
        .find(|col| col.sortable && col.column_id == active.column_id.as_str())?;
    let prefs = app
        .browser
        .requested_column_preferences(depth)
        .unwrap_or_default();
    Some(PluginSortPlan {
        column_id: active.column_id.as_str().to_owned(),
        direction: active.direction,
        default_sort_rank: col.default_sort_rank,
        folders_first: prefs.folders_first,
        name_comparison: active.name_comparison.unwrap_or(prefs.name_comparison),
        annotation: Some(ann),
    })
}

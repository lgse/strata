// SPDX-License-Identifier: MIT

use std::collections::HashSet;

use strata_components::contract::EntryId;

use crate::App;

const PRUNE_THRESHOLD: usize = 131_072;

pub(super) fn prune_if_needed(app: &mut App) {
    if !app.window.ids_prune_pending || !can_prune(app) {
        return;
    }
    app.window.ids_prune_pending = false;
    if app.window.ids.len() > PRUNE_THRESHOLD {
        prune_now(app);
    }
}

fn prune_now(app: &App) {
    let mut keep = HashSet::new();
    collect_live_ids(app, &mut keep);
    let dropped = app.window.ids.retain_ids(&keep);
    if dropped > 0 {
        tracing::debug!(
            dropped,
            retained = keep.len(),
            "pruned unreferenced entry ids"
        );
    }
}

fn can_prune(app: &App) -> bool {
    let idle = app.window.events.is_empty() && !app.window.tabs.has_held_updates();
    idle && !crate::dnd::is_dragging(app) && !crate::dnd::has_incoming_drag(app)
}

fn collect_live_ids(app: &App, keep: &mut HashSet<EntryId>) {
    // Active tab views, filter hits, peek, and restore memory.
    app.columns.collect_ids(keep);
    app.icons.single.pane.collect_ids(keep);
    app.list.single.pane.collect_ids(keep);
    app.filter.pane.collect_ids(keep);
    app.peek.collect_ids(keep);
    app.palette.collect_ids(keep);
    app.window.here.restore.collect_ids(keep);
    // Parked tabs.
    app.window.tabs.collect_parked_ids(keep);
    // Window-wide state holding EntryIds.
    app.window.worn.collect_ids(keep);
    app.clipboard.collect_ids(keep);
    crate::shelf::collect_ids(app, keep);
}

#[cfg(test)]
mod tests;

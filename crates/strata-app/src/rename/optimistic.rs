// SPDX-License-Identifier: MIT

use std::{rc::Rc, time::Instant};

use rune::Tx;
use strata_components::contract::EntryId;
use strata_core::model::Location;
use strata_fs::services::RequestId;

use super::shown::PATIENCE;
use crate::{
    App,
    listing::{Column, Load, PendingName},
    shell,
};

/// Optimistic display override for a committed plain inline rename.
pub(super) struct Pending {
    id: EntryId,
    parent: Option<Location>,
    name: Rc<str>,
    request_at_ask: Option<RequestId>,
    awaiting_refresh: bool,
    deadline: Option<Instant>,
}

impl Pending {
    fn label(&self) -> PendingName {
        PendingName {
            id: self.id,
            name: self.name.clone(),
        }
    }
}

pub(super) fn name(app: &App, id: EntryId) -> Option<&str> {
    app.rename
        .optimistic
        .as_ref()
        .filter(|pending| pending.id == id)
        .map(|pending| pending.name.as_ref())
}

pub(super) fn start(
    app: &mut App,
    id: EntryId,
    parent: Option<Location>,
    name: String,
    request_at_ask: Option<RequestId>,
) {
    app.rename.optimistic = Some(Pending {
        id,
        parent,
        name: Rc::from(name),
        request_at_ask,
        awaiting_refresh: false,
        deadline: None,
    });
    sync(app);
}

pub(super) fn clear(app: &mut App) -> bool {
    if app.rename.optimistic.take().is_none() {
        return false;
    }
    sync(app);
    true
}

pub(super) fn clear_for(app: &mut App, id: EntryId) -> bool {
    if app
        .rename
        .optimistic
        .take_if(|pending| pending.id == id)
        .is_none()
    {
        return false;
    }
    sync(app);
    true
}

pub(super) fn mark_completed(app: &mut App, id: EntryId, tx: &mut Tx) -> bool {
    if let Some(pending) = app
        .rename
        .optimistic
        .as_mut()
        .filter(|pending| pending.id == id)
    {
        pending.awaiting_refresh = true;
        pending.deadline = Some(Instant::now() + PATIENCE);
    }
    tick(app, tx)
}

pub(super) fn tick(app: &mut App, tx: &mut Tx) -> bool {
    let Some(pending) = app.rename.optimistic.as_ref() else {
        return false;
    };
    if should_clear(app, pending) {
        return clear(app);
    }
    if let Some(deadline) = pending.deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if !remaining.is_zero() {
            tx.wake_after(remaining);
        }
    }
    false
}

fn sync(app: &mut App) {
    let pending = app.rename.optimistic.as_ref().map(Pending::label);
    app.columns.set_pending_rename(pending.clone());
    app.list.single.pane.set_pending_rename(pending.clone());
    app.icons.single.pane.set_pending_rename(pending.clone());
    app.filter.pane.set_pending_rename(pending);
}

#[derive(Clone, Copy)]
struct ActiveState {
    in_hits: bool,
    in_listing: bool,
    parent_shown: bool,
    parent_loading: bool,
}

fn active_state(app: &App, pending: &Pending) -> ActiveState {
    let Some(view) = shell::shown_view(app) else {
        return ActiveState {
            in_hits: false,
            in_listing: false,
            parent_shown: false,
            parent_loading: false,
        };
    };
    if (view.shows)(crate::columns::VIEW) {
        return columns_state(app, pending);
    }
    let listing = if (view.shows)(crate::list::VIEW) {
        app.list.single.pane.listing()
    } else if (view.shows)(crate::icons::VIEW) {
        app.icons.single.pane.listing()
    } else {
        None
    };
    single_state(listing, app.filter.pane.hits(), pending)
}

fn columns_state(app: &App, pending: &Pending) -> ActiveState {
    let mut state = ActiveState {
        in_hits: false,
        in_listing: false,
        parent_shown: false,
        parent_loading: false,
    };
    for depth in 0..app.columns.column_count() {
        if app.columns.shows_hits(depth)
            && app
                .columns
                .shown(depth)
                .is_some_and(|hits| hits.position_of(pending.id).is_some())
        {
            state.in_hits = true;
        }
        if let Some(column) = app.columns.listing(depth) {
            record_column(column, pending, &mut state);
        }
    }
    state
}

fn single_state(listing: Option<&Column>, hits: Option<&Column>, pending: &Pending) -> ActiveState {
    let mut state = ActiveState {
        in_hits: hits.is_some_and(|hits| hits.position_of(pending.id).is_some()),
        in_listing: false,
        parent_shown: false,
        parent_loading: false,
    };
    if let Some(column) = listing {
        record_column(column, pending, &mut state);
    }
    state
}

fn record_column(column: &Column, pending: &Pending, state: &mut ActiveState) {
    if column.position_of(pending.id).is_some() {
        state.in_listing = true;
    }
    if pending.parent.as_ref() == Some(column.location()) {
        state.parent_shown = true;
        if *column.load() == Load::Loading {
            state.parent_loading = true;
        }
    }
}

fn parent_reloaded(app: &App, pending: &Pending) -> bool {
    let Some(depth) = pending
        .parent
        .as_ref()
        .and_then(|parent| app.browser.open_depth(parent))
    else {
        return false;
    };
    app.browser.column_request_id(depth) != pending.request_at_ask
        && app
            .browser
            .column_snapshot(depth)
            .is_some_and(|snapshot| !snapshot.loading)
}

fn should_clear(app: &App, pending: &Pending) -> bool {
    let active = active_state(app, pending);
    if !active.in_hits && !active.parent_shown && !active.in_listing {
        return true;
    }
    if !pending.awaiting_refresh {
        return false;
    }
    let expired = pending
        .deadline
        .is_some_and(|deadline| Instant::now() >= deadline);
    if active.in_hits {
        return expired;
    }
    let listing_settled = !active.in_listing && !active.parent_loading;
    listing_settled || parent_reloaded(app, pending) || expired
}

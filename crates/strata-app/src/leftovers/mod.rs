// SPDX-License-Identifier: MIT

use std::ffi::{OsStr, OsString};

use rune::Tx;
use strata_components::progress_dock::NoticeCard;
use strata_core::{
    i18n::tr,
    model::{FileEntry, Location, hidden_names::Leftover},
};
use strata_fs::{
    app::{Browser, BrowserEvent},
    services::{LeftoverInside, LoadHandle, OperationRequestId, ReviewedLeftover},
};
use strata_kit::icons::IconName;

use crate::{
    App,
    commands::Holds,
    error_dialog::{self, Error},
    filter, new_item, shell,
    slots::{Later, Listener, Part, Place, Setup},
    transfer, trash,
};

mod dialog;
mod text;

#[cfg(test)]
mod tests;

const CARD_SHOWN_SECONDS: f64 = 15.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Restore,
    Show,
    Delete,
}

struct ReviewItem {
    entry: FileEntry,
    kind: Leftover,
    modified: Option<i64>,
    inside: Option<text::Inside>,
    can_restore: bool,
}

struct Review {
    generation: u64,
    depth: usize,
    folder: Location,
    items: Vec<ReviewItem>,
    loading: bool,
}

pub(crate) struct Leftovers {
    later: Later<App>,
    review: Option<Review>,
    open: bool,
    generations: u64,
    loading: Option<LoadHandle>,
    recovered: Option<(OperationRequestId, Location)>,
}

impl Part for Leftovers {
    const PLACE: Place<App> = Place::Dialogs(dialog::build);

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            later: setup.later.clone(),
            review: None,
            open: false,
            generations: 0,
            loading: None,
            recovered: None,
        }
    }

    fn listen(_: &Setup<'_>) -> Option<Listener<App>> {
        Some(Box::new(|event, _, heard| match event {
            BrowserEvent::LeftoverReviewRequested { depth } => {
                let depth = *depth;
                heard.then(move |app: &mut App, _: &mut Tx| {
                    show_review(app, depth);
                    true
                });
            }
            BrowserEvent::LeftoversChanged { depth, announce } => {
                let (depth, announce) = (*depth, *announce);
                heard.then(move |app: &mut App, tx: &mut Tx| {
                    follow_leftovers(app, depth, announce, tx);
                    true
                });
            }
            BrowserEvent::RenameCompleted { request_id } => {
                let request_id = *request_id;
                heard.then(move |app: &mut App, tx: &mut Tx| {
                    on_rename_completed(app, request_id, tx)
                });
            }
            BrowserEvent::RenameAbandoned { request_id } => {
                let request_id = *request_id;
                heard.then(move |app: &mut App, _: &mut Tx| {
                    clear_recovered_if(app, Some(request_id));
                    false
                });
            }
            BrowserEvent::RenameFailed { request_id, .. } => {
                let request_id = *request_id;
                heard.then(move |app: &mut App, _: &mut Tx| {
                    clear_recovered_if(app, request_id);
                    false
                });
            }
            _ => {}
        }))
    }

    fn keyboard(app: &App) -> Option<Holds> {
        app.leftovers.open.then_some(Holds::Modal { field: false })
    }
}

pub(crate) fn leftover_kind(app: &App, depth: usize, entry: &FileEntry) -> Option<Leftover> {
    app.browser
        .column_leftovers(depth)
        .into_iter()
        .find(|(leftover, _)| leftover.location == entry.location)
        .map(|(_, kind)| kind)
        .filter(|kind| {
            app.browser
                .location_at(depth)
                .is_some_and(|folder| text::restorable(*kind, &folder))
        })
}

fn refused_while_busy(app: &mut App, folder: &Location) -> bool {
    let busy = Browser::leftovers_busy(folder);
    if busy {
        error_dialog::show(
            app,
            Error::new(
                text::title(),
                tr("Wait for the running operation to finish, then try again."),
            ),
        );
    }
    busy
}

fn follow_leftovers(app: &mut App, depth: usize, announce: bool, tx: &mut Tx) {
    if !announce || app.browser.is_chooser_mode() || app.browser.column_leftovers(depth).is_empty()
    {
        return;
    }
    let Some(folder) = app.browser.location_at(depth) else {
        return;
    };
    let card = NoticeCard {
        icon: IconName::Warning,
        title: text::title(),
        text: rust_i18n::t!(
            "“%{folder}” holds originals that an interrupted operation set aside.",
            folder = folder.display_name()
        )
        .into_owned(),
        action: tr("Review"),
        shown_for: CARD_SHOWN_SECONDS,
    };
    transfer::show_notice_card(
        app,
        card,
        move |app, _| match app.browser.open_depth(&folder) {
            Some(depth) => show_review(app, depth),
            None => app.browser.navigate(folder),
        },
        tx,
    );
}

pub(crate) fn show_review(app: &mut App, depth: usize) {
    let leftovers = app.browser.column_leftovers(depth);
    let Some(folder) = app.browser.location_at(depth) else {
        return;
    };
    if leftovers.is_empty() {
        refused_while_busy(app, &folder);
        return;
    }
    let names: Vec<OsString> = leftovers
        .iter()
        .map(|(entry, _)| entry.native_name.clone())
        .collect();
    let items: Vec<ReviewItem> = leftovers
        .into_iter()
        .map(|(entry, kind)| ReviewItem {
            can_restore: text::restorable(kind, &folder),
            entry,
            kind,
            modified: None,
            inside: None,
        })
        .collect();
    let state = &mut app.leftovers;
    state.generations += 1;
    let generation = state.generations;
    state.review = Some(Review {
        generation,
        depth,
        folder: folder.clone(),
        items,
        loading: true,
    });
    state.open = true;
    state.loading = None;

    let later = state.later.downgrade();
    let handle = app.browser.review_leftovers(
        &folder,
        names,
        Box::new(move |reviewed: Vec<ReviewedLeftover>| {
            if let Some(later) = later.upgrade() {
                later.then(move |app: &mut App, _| apply_reviewed(app, generation, reviewed));
                crate::host::queues::wake_pending();
            }
        }),
    );
    if app.leftovers.open
        && app
            .leftovers
            .review
            .as_ref()
            .is_some_and(|review| review.generation == generation)
    {
        app.leftovers.loading = Some(handle);
    }
}

fn apply_reviewed(app: &mut App, generation: u64, reviewed: Vec<ReviewedLeftover>) -> bool {
    let Some(review) = app
        .leftovers
        .review
        .as_mut()
        .filter(|review| app.leftovers.open && review.generation == generation)
    else {
        return false;
    };
    for result in reviewed {
        let Some(item) = review
            .items
            .iter_mut()
            .find(|item| item.entry.native_name == result.name)
        else {
            continue;
        };
        item.modified = result.modified;
        item.inside = text::describe(&result.inside);
        if matches!(
            result.inside,
            LeftoverInside::StillOpen(_) | LeftoverInside::Gone
        ) {
            item.can_restore = false;
        }
    }
    review.loading = false;
    app.leftovers.loading = None;
    true
}

fn close(app: &mut App) {
    app.leftovers.open = false;
    app.leftovers.loading = None;
}

fn run_review_action(app: &mut App, index: usize, action: Action, tx: &mut Tx) {
    let picked = app.leftovers.review.as_ref().and_then(|review| {
        let item = review.items.get(index)?;
        Some((review.depth, item.entry.clone(), item.kind))
    });
    close(app);
    if let Some((depth, entry, kind)) = picked {
        act_on_leftover(app, depth, entry, kind, action, tx);
    }
}

fn act_on_leftover(
    app: &mut App,
    depth: usize,
    entry: FileEntry,
    kind: Leftover,
    action: Action,
    tx: &mut Tx,
) {
    let Some(folder) = entry.location.parent() else {
        return;
    };
    match action {
        Action::Show => {
            if let Some(open_depth) = app.browser.open_depth(&folder) {
                filter::clear_for_reveal(app, open_depth, tx);
            }
            app.browser.reveal_locations(folder, vec![entry.location]);
            if let Some(view) = shell::view_focus(app) {
                tx.focus(view, false);
            }
        }
        Action::Delete => {
            if !refused_while_busy(app, &folder) {
                trash::request_confirmed_delete(app, vec![entry], false);
            }
        }
        Action::Restore => restore_leftover(app, depth, entry, kind, tx),
    }
}

pub(crate) fn restore_leftover(
    app: &mut App,
    depth: usize,
    entry: FileEntry,
    kind: Leftover,
    tx: &mut Tx,
) {
    let Some(folder) = entry.location.parent() else {
        return;
    };
    if refused_while_busy(app, &folder) {
        return;
    }
    if matches!(kind, Leftover::Originals | Leftover::MergeOriginals) {
        app.browser.recover(entry.location);
        return;
    }
    let taken = app
        .browser
        .column_snapshot(depth)
        .and_then(|snapshot| {
            app.browser
                .with_entries(depth, 0..snapshot.count, |entries| {
                    entries
                        .iter()
                        .map(|entry| entry.display_name.clone())
                        .collect::<Vec<_>>()
                })
        })
        .unwrap_or_default();
    let name = text::recovered_name(&taken);
    let Some(recovered) = folder.child(OsStr::new(&name)) else {
        return;
    };
    new_item::expect_recovered(app, depth, folder, tx);
    match app.browser.rename(entry, name) {
        Some(request_id) => app.leftovers.recovered = Some((request_id, recovered)),
        None => {
            app.leftovers.recovered = None;
            new_item::cancel(app);
        }
    }
}

fn on_rename_completed(app: &mut App, request_id: OperationRequestId, tx: &mut Tx) -> bool {
    let Some((_, recovered)) = app
        .leftovers
        .recovered
        .take_if(|(pending, _)| *pending == request_id)
    else {
        return false;
    };
    new_item::notify_recovered(app, recovered);
    tx.wake_after(std::time::Duration::ZERO);
    true
}

fn clear_recovered_if(app: &mut App, request_id: Option<OperationRequestId>) {
    let matches = app
        .leftovers
        .recovered
        .as_ref()
        .is_some_and(|(pending, _)| request_id.is_none_or(|id| *pending == id));
    if matches {
        app.leftovers.recovered = None;
        new_item::cancel(app);
    }
}

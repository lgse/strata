// SPDX-License-Identifier: MIT

use std::{cell::Cell, rc::Rc};

use gio::prelude::*;
use rune::Tx;
use strata_components::progress_dock::OpId;
use strata_core::model::Location;
use strata_desktop::keys::{
    Modifiers,
    bindings::{REDO, UNDO},
};
use strata_fs::{
    adapters::probes::{self, Presence},
    app::Browser,
    services::{MoveRecord, UndoMoveItem},
};

use crate::{
    App,
    commands::{Action, Call, Keys, Outcome, Stage},
    conflict_dialog::{self, ConflictActions, ConflictChoice, ConflictPrompt},
    shell,
    slots::{Frame, Part, Place, Setup, TabKey},
    transfer::{self, PreparingRow},
};

mod replay;

use replay::{
    GroupReplay, PendingReplay, Replay, Sorted, found, replay_conflict_explanation,
    replay_destination, replay_prompt_options,
};

struct CheckingTask {
    replay: Replay,
    op_id: OpId,
    cancellable: gio::Cancellable,
}

pub(crate) struct Undo {
    /// The replays whose check has not answered (`transfer_in_progress`).
    checking: Vec<CheckingTask>,
    checking_count: Rc<Cell<usize>>,
}

impl Undo {
    pub(crate) fn has_checking(&self) -> bool {
        !self.checking.is_empty()
    }

    pub(crate) fn checking_count(&self) -> &Rc<Cell<usize>> {
        &self.checking_count
    }

    fn is_checking(&self, replay: Replay) -> bool {
        self.checking.iter().any(|task| task.replay == replay)
    }

    fn push_checking(&mut self, task: CheckingTask) {
        self.checking.push(task);
        self.checking_count.set(self.checking.len());
    }

    fn take_checking(&mut self, op_id: OpId) -> Option<CheckingTask> {
        let index = self.checking.iter().position(|task| task.op_id == op_id)?;
        let task = self.checking.remove(index);
        self.checking_count.set(self.checking.len());
        Some(task)
    }
}

impl Drop for Undo {
    fn drop(&mut self) {
        for task in self.checking.drain(..) {
            task.cancellable.cancel();
        }
        self.checking_count.set(0);
    }
}

pub(crate) fn cancel_checking(app: &mut App, tab: TabKey, op_id: OpId) {
    if let Some(task) =
        shell::tabs::with_tab_undo(app, tab, |_, undo| undo.take_checking(op_id)).flatten()
    {
        task.cancellable.cancel();
    }
}

pub(crate) fn on_tab_closed(app: &mut App, tab: TabKey) -> Vec<OpId> {
    shell::tabs::with_tab_undo(app, tab, |_, undo| {
        let ids = undo
            .checking
            .drain(..)
            .map(|task| {
                task.cancellable.cancel();
                task.op_id
            })
            .collect();
        undo.checking_count.set(0);
        ids
    })
    .unwrap_or_default()
}

/// Nothing of undo is drawn here: its conflict prompt lives in [`crate::conflict_dialog`].
fn nothing(_: &App, _: &mut Frame<'_, App>) -> Option<rune::El> {
    None
}

impl Part for Undo {
    const PLACE: Place<App> = Place::Overlays(nothing);

    fn new(_: &Setup<'_>) -> Self {
        Self {
            checking: Vec::new(),
            checking_count: Rc::new(Cell::new(0)),
        }
    }

    const COMMANDS: &'static [Action<App>] = &[
        Action::new("undo", undone).command(UNDO).keys(&[Keys::at(
            Stage::TextInput,
            &[UNDO.ignoring(Modifiers::empty())],
        )
        .when(|_, at| !at.text())]),
        Action::new("redo", redone).command(REDO).keys(&[Keys::at(
            Stage::TextInput,
            &[REDO.ignoring(Modifiers::empty())],
        )
        .when(|_, at| !at.text())]),
    ];
}

/// Taken when something was replayed or is being checked; else the next stage is asked.
fn taken(replayed: bool) -> Outcome {
    if replayed {
        Outcome::Ran
    } else {
        Outcome::Declined
    }
}

fn undone(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    taken(undo_last(app, tx))
}

fn redone(app: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    taken(redo_last(app))
}

/// `undo_last_operation`: the newest entry that is not the Trash's first, then the Trash's.
fn undo_last(app: &mut App, tx: &mut Tx) -> bool {
    let browser = app.browser.clone();
    if let Some((generation, _, _)) = browser.pending_undo_rename() {
        return browser.undo_rename(generation);
    }
    if let Some((generation, records)) = browser.pending_undo_move() {
        return replay_move(app, Replay::undo(generation), records, false);
    }
    if let Some((generation, records)) = browser.pending_undo_group() {
        return replay_move(app, Replay::undo(generation), records, true);
    }
    if let Some((generation, locations)) = browser.pending_undo_copy() {
        return replay_existing(app, Replay::undo(generation), locations, Browser::undo_copy);
    }
    if let Some((generation, created, overwritten)) = browser.pending_undo_merge() {
        return undo_merge(app, generation, created, overwritten);
    }
    let locations = browser.pending_undo_trash();
    let before = browser.last_started_operation();
    let undone = browser.undo_last_trash();
    if undone
        && let Some(locations) = locations
        && let Some(request_id) = browser
            .last_started_operation()
            .filter(|&id| Some(id) != before)
    {
        crate::motion::prepare_undo_trash_flight(app, request_id, &locations, tx);
    }
    undone
}

/// `redo_last_operation`.
fn redo_last(app: &mut App) -> bool {
    let browser = app.browser.clone();
    if let Some((generation, _, _)) = browser.pending_redo_rename() {
        return browser.redo_rename(generation);
    }
    if let Some((generation, records)) = browser.pending_redo_move() {
        return replay_move(app, Replay::redo(generation), records, false);
    }
    if let Some((generation, locations)) = browser.pending_redo_copy() {
        return browser.redo_copy(generation, locations);
    }
    if let Some((generation, locations)) = browser.pending_redo_trash() {
        return replay_existing(
            app,
            Replay::redo(generation),
            locations,
            Browser::redo_trash,
        );
    }
    false
}

struct CheckRequest {
    replay: Replay,
    row: PreparingRow,
    locations: Vec<Location>,
}

struct ActiveCheck {
    origin_tab: TabKey,
    op_id: OpId,
    cancellable: gio::Cancellable,
}

#[derive(Clone, Copy)]
struct MoveReplay {
    replay: Replay,
    grouped: bool,
}

fn folder_row(item: &Location, destination: &Location) -> PreparingRow {
    let folder = destination.parent().unwrap_or_else(|| destination.clone());
    PreparingRow::for_folder(item.display_name(), &folder)
}

fn check(
    app: &mut App,
    request: CheckRequest,
    resume: impl FnOnce(&mut App, Vec<Presence>, Option<OpId>) + 'static,
) -> bool {
    if app.undo.is_checking(request.replay) {
        return true;
    }
    let origin_tab = shell::tabs::shown_tab(app);
    let op_id = transfer::start_preparing_dialog(app, origin_tab, request.row);
    let cancellable = gio::Cancellable::new();
    app.undo.push_checking(CheckingTask {
        replay: request.replay,
        op_id,
        cancellable: cancellable.clone(),
    });
    let later = shell::window_later(app);
    let locations = request.locations;
    glib::MainContext::default().spawn_local(async move {
        let presence = probes::presence(&locations, &cancellable).await;
        later.then(move |app, tx| {
            let active = ActiveCheck {
                origin_tab,
                op_id,
                cancellable,
            };
            finish_checking(app, active, move |app, handoff| {
                resume(app, presence, handoff);
            });
            shell::settle(app, tx);
            true
        });
        crate::host::queues::wake_pending();
    });
    true
}

fn finish_checking(
    app: &mut App,
    active: ActiveCheck,
    resume: impl FnOnce(&mut App, Option<OpId>) + 'static,
) {
    let taken = shell::tabs::with_tab_undo(app, active.origin_tab, |_, undo| {
        undo.take_checking(active.op_id)
    });
    if !matches!(taken, Some(Some(_))) || active.cancellable.is_cancelled() {
        transfer::dismiss_preparing(app, active.op_id);
        return;
    }
    if active.origin_tab == shell::tabs::shown_tab(app) {
        resume(app, Some(active.op_id));
    } else {
        transfer::dismiss_preparing(app, active.op_id);
        shell::tabs::later_for(app, active.origin_tab).then(move |app, _| {
            resume(app, None);
            true
        });
    }
}

/// `replay_existing_locations`: a copy undone or the Trash redone, for what is still there.
fn replay_existing(
    app: &mut App,
    replay: Replay,
    locations: Vec<Location>,
    dispatch: fn(&Rc<Browser>, u64, Vec<Location>) -> bool,
) -> bool {
    let Some(first) = locations.first() else {
        replay.discard(&app.browser);
        return false;
    };
    let request = CheckRequest {
        replay,
        row: PreparingRow::for_trash(first.display_name()),
        locations: locations.clone(),
    };
    check(app, request, move |app, presence, preparing_op| {
        if let Some(op_id) = preparing_op {
            transfer::dismiss_preparing(app, op_id);
        }
        let existing = found(locations, presence);
        if existing.is_empty() {
            replay.discard(&app.browser);
        } else {
            dispatch(&app.browser, replay.generation, existing);
        }
    })
}

fn undo_merge(
    app: &mut App,
    generation: u64,
    created: Vec<Location>,
    overwritten: Vec<Location>,
) -> bool {
    let replay = Replay::undo(generation);
    let Some(first) = created.first() else {
        if overwritten.is_empty() {
            replay.discard(&app.browser);
            return false;
        }
        return app.browser.undo_merge(generation, created, overwritten);
    };
    let request = CheckRequest {
        replay,
        row: folder_row(first, first),
        locations: created.clone(),
    };
    check(app, request, move |app, presence, preparing_op| {
        if let Some(op_id) = preparing_op {
            transfer::dismiss_preparing(app, op_id);
        }
        let created = found(created, presence);
        if created.is_empty() && overwritten.is_empty() {
            replay.discard(&app.browser);
        } else {
            app.browser.undo_merge(generation, created, overwritten);
        }
    })
}

/// `replay_move`: each record's two ends are checked, and what can move moves.
fn replay_move(app: &mut App, replay: Replay, records: Vec<MoveRecord>, grouped: bool) -> bool {
    let Some((item, destination)) = records.first().map(|record| replay.ends(record)) else {
        replay.discard(&app.browser);
        return false;
    };
    let locations = records
        .iter()
        .flat_map(|record| <[Location; 2]>::from(replay.ends(record)))
        .collect();
    let request = CheckRequest {
        replay,
        row: folder_row(&item, &destination),
        locations,
    };
    let target = MoveReplay { replay, grouped };
    check(app, request, move |app, presence, preparing_op| {
        let sorted = Sorted::of(records, &presence);
        resume_move(app, target, sorted, preparing_op);
    })
}

fn resume_move(app: &mut App, target: MoveReplay, sorted: Sorted, preparing_op: Option<OpId>) {
    let MoveReplay { replay, grouped } = target;
    let Sorted {
        accepted,
        collisions,
        missing,
    } = sorted;
    if accepted.is_empty() && collisions.is_empty() {
        if let Some(op_id) = preparing_op {
            transfer::dismiss_preparing(app, op_id);
        }
        if grouped && missing > 0 && !replay.redo {
            app.browser
                .discard_group_keep_folder(replay.redo, replay.generation);
        } else {
            replay.discard(&app.browser);
        }
        return;
    }
    let pending = PendingReplay {
        replay,
        collisions,
        accepted,
        group: grouped.then_some(GroupReplay {
            had_missing: missing > 0,
            skipped: false,
        }),
    };
    if pending.collisions.is_empty() {
        dispatch_replay(app, pending, preparing_op);
        return;
    }
    if let Some(op_id) = preparing_op {
        transfer::dismiss_preparing(app, op_id);
    }
    resolve_replay_collisions(app, pending);
}

fn dispatch_replay(app: &mut App, pending: PendingReplay, preparing_op: Option<OpId>) {
    let PendingReplay {
        replay,
        accepted,
        group,
        ..
    } = pending;
    // Every conflict was skipped, so nothing moves: the entry stays, as after Cancel.
    if accepted.is_empty() {
        if let Some(op_id) = preparing_op {
            transfer::dismiss_preparing(app, op_id);
        }
        return;
    }
    let before = app.browser.last_started_operation();
    let started = start_replay_move(&app.browser, replay, accepted, group);
    if let Some(op_id) = preparing_op {
        let request_id = started
            .then(|| app.browser.last_started_operation())
            .flatten()
            .filter(|&id| Some(id) != before);
        match request_id {
            Some(request_id) => {
                let tab = shell::tabs::shown_tab(app);
                transfer::handoff_preparing(app, tab, request_id, op_id);
            }
            None => transfer::dismiss_preparing(app, op_id),
        }
    }
}

fn start_replay_move(
    browser: &Rc<Browser>,
    replay: Replay,
    accepted: Vec<UndoMoveItem>,
    group: Option<GroupReplay>,
) -> bool {
    let generation = replay.generation;
    if let Some(state) = group {
        if state.had_missing && !state.skipped {
            browser.undo_group_retaining_folder(generation, accepted)
        } else {
            browser.undo_group(generation, accepted)
        }
    } else if replay.redo {
        browser.redo_move(generation, accepted)
    } else {
        browser.undo_move(generation, accepted)
    }
}

fn resolve_replay_collisions(app: &mut App, mut pending: PendingReplay) {
    if pending.collisions.is_empty() {
        dispatch_replay(app, pending, None);
        return;
    }
    let collision = pending.collisions.remove(0);
    let redo = pending.replay.redo;
    let name = replay_destination(&collision.record, redo).display_name();
    let options = replay_prompt_options(&collision, &pending.collisions, pending.accepted.len());
    let explanation = replay_conflict_explanation(&collision, redo, options.discard);
    conflict_dialog::prompt(
        app,
        ConflictPrompt {
            name,
            explanation,
            apply_to_all_visible: options.apply_to_all,
            skip_visible: options.skip,
            actions: ConflictActions {
                replace: options.replace,
                discard: options.discard,
                ..ConflictActions::default()
            },
        },
        move |app, choice, apply_to_all| {
            if choice == ConflictChoice::Discard {
                pending.replay.discard(&app.browser);
                return;
            }
            let next = pending
                .clone()
                .apply_choice(&collision, choice, apply_to_all);
            resolve_replay_collisions(app, next);
        },
    );
}

#[cfg(test)]
mod tests;

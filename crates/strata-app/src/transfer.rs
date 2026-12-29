// SPDX-License-Identifier: MIT

use std::{cell::Cell, rc::Rc};

use gio::prelude::*;
use rune::Tx;
use strata_components::progress_dock::OpId;
use strata_core::{
    i18n::tr,
    model::{FileEntry, Location},
};
use strata_desktop::keys::{
    Map, Modifiers,
    bindings::{DUPLICATE, PASTE},
};
use strata_fs::{
    adapters::{TransferTargetCollision, gio_file_for_location, transfer_targets},
    app::{Browser, BrowserEvent},
    services::{OperationRequestId, ShownName},
};

use crate::{
    App,
    clipboard::{self, paths},
    commands::{Action, Call, Holds, Keys, On, Outcome, Stage},
    conflict_dialog::ConflictFocus,
    error_dialog::{self, Error},
    filter, menus, shell,
    slots::{Heard, Later, Listener, Part, Place, Scope, Setup, TabKey},
};

mod chosen;
mod collisions;
mod dock;
mod image_paste;
mod report;
pub(crate) mod reveal;
pub(crate) mod send_to;
mod tenxer;
#[cfg(test)]
mod tests;
mod words;

pub(crate) use chosen::transfer_to_chosen;
pub(crate) use dock::PreparingRow;
pub(crate) use report::{outcome_detail, present_report, reported};
pub(crate) use send_to::{
    SendToTransferContext, send_to, send_to_display_name, send_to_recent_destination,
    send_to_removable_device,
};
pub(crate) use tenxer::{InPlaceTransfer, paste_preferring, start_in_place_transfer};
pub(crate) use words::translated as progress_words;

#[derive(Clone, PartialEq, Eq)]
struct PreparingKey {
    origin_tab: TabKey,
    destination: Location,
    sources: Vec<Location>,
    move_sources: bool,
    link_sources: bool,
    reveal: bool,
    replace_cursor: bool,
    focus: ConflictFocus,
    navigate_if_unrevealed: bool,
    send_to: Option<SendToTransferContext>,
}

struct DropReceipt {
    reply: Cell<Option<strata_platform::dnd::AskReply>>,
    expected: usize,
    action: strata_platform::dnd::DragAction,
}

impl DropReceipt {
    fn new(reply: strata_platform::dnd::AskReply, expected: usize, moving: bool) -> Rc<Self> {
        use strata_platform::dnd::DragAction;
        Rc::new(Self {
            reply: Cell::new(Some(reply)),
            expected,
            action: if moving {
                DragAction::Move
            } else {
                DragAction::Copy
            },
        })
    }

    fn finish(&self, completed: Option<usize>) {
        if let Some(reply) = self.reply.take()
            && completed == Some(self.expected)
        {
            reply.choose(self.action);
        }
    }
}

#[derive(Clone)]
struct PreparingTask {
    receipt: Option<Rc<DropReceipt>>,
    key: PreparingKey,
    send_to_root: Option<send_to::SendToRoot>,
    op_id: OpId,
    cancellable: gio::Cancellable,
}

pub(crate) struct Transfer {
    later: Later<App>,
    drops: std::collections::HashMap<OperationRequestId, Rc<DropReceipt>>,
    preparing: Vec<PreparingTask>,
    preparing_count: Rc<Cell<usize>>,
    pending_reveal: Option<reveal::PendingReveal>,
    pending_navigate: Option<Location>,
}

pub(crate) struct ProgressDock {
    ops: dock::Ops,
    waiting: Vec<OpId>,
}

impl Transfer {
    pub(crate) fn track_trash_drop(
        &mut self,
        id: OperationRequestId,
        reply: strata_platform::dnd::AskReply,
        count: usize,
    ) {
        self.drops.insert(id, DropReceipt::new(reply, count, true));
    }

    pub(crate) fn has_preparing(&self) -> bool {
        !self.preparing.is_empty()
    }

    pub(crate) fn preparing_count(&self) -> &Rc<Cell<usize>> {
        &self.preparing_count
    }

    fn is_preparing_key(&self, key: &PreparingKey) -> bool {
        self.preparing.iter().any(|active| active.key == *key)
    }

    fn push_preparing(&mut self, task: PreparingTask) {
        self.preparing.push(task);
        self.preparing_count.set(self.preparing.len());
    }

    fn take_preparing(&mut self, op_id: OpId) -> Option<PreparingTask> {
        let index = self
            .preparing
            .iter()
            .position(|active| active.op_id == op_id)?;
        let task = self.preparing.remove(index);
        self.preparing_count.set(self.preparing.len());
        Some(task)
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        for task in self.preparing.drain(..) {
            task.cancellable.cancel();
        }
        self.preparing_count.set(0);
    }
}

fn cancel_preparing(app: &mut App, op_id: OpId) -> bool {
    let Some(owner) = app.progress_dock.ops.preparing_owner(op_id) else {
        return false;
    };
    if let Some(task) =
        shell::tabs::with_tab_transfer(app, owner, |_, transfer| transfer.take_preparing(op_id))
            .flatten()
    {
        task.cancellable.cancel();
    } else {
        crate::undo::cancel_checking(app, owner, op_id);
    }
    app.progress_dock.ops.dismiss_preparing(op_id);
    true
}

/// Cleans up preparing tasks and active operation tracking belonging to a closing tab.
/// Completed and pinned dock cards remain in the window dock.
pub(crate) fn on_tab_closed(app: &mut App, tab: TabKey) {
    let mut preparing_ops: Vec<OpId> = shell::tabs::with_tab_transfer(app, tab, |_, transfer| {
        let ids = transfer
            .preparing
            .drain(..)
            .map(|task| {
                task.cancellable.cancel();
                task.op_id
            })
            .collect();
        transfer.preparing_count.set(0);
        ids
    })
    .unwrap_or_default();
    preparing_ops.extend(crate::undo::on_tab_closed(app, tab));
    app.progress_dock.ops.clear_tab(tab, &preparing_ops);
    crate::motion::on_tab_closed(app, tab);
}

#[cfg(test)]
pub(crate) fn finish_removal_for_test(
    app: &mut App,
    tab: TabKey,
    bg: Option<strata_fs::services::OperationRequestId>,
    succeeded: bool,
    tx: &mut Tx,
) -> bool {
    dock::on_removal_finished(app, tab, bg, succeeded, tx)
}

/// Whether any blocking operation progress dialog is currently open.
pub(crate) fn dialog_open(app: &App) -> bool {
    app.progress_dock
        .ops
        .dialog_holds_keyboard(shell::tabs::shown_tab(app))
        || crate::trash::empty::dialog_open(app)
}

pub(crate) struct TransferDialog;

impl Part for Transfer {
    const PLACE: Place<App> = Place::Overlays(|_, _| None);
    const SCOPE: Scope = Scope::Tab;

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            later: setup.later.clone(),
            preparing: Vec::new(),
            preparing_count: Rc::new(Cell::new(0)),
            pending_reveal: None,
            pending_navigate: None,
            drops: Default::default(),
        }
    }

    fn listen(_: &Setup<'_>) -> Option<Listener<App>> {
        Some(Box::new(|event, _, heard| {
            queue_reveal_event(event, heard);
        }))
    }

    const COMMANDS: &'static [Action<App>] = &[
        Action::new("paste", paste).command(PASTE).keys(&[Keys::at(
            Stage::FileCommands,
            &[PASTE.ignoring(Modifiers::empty())],
        )
        .when(|_, at| !at.text() && !at.beside_files())]),
        Action::new("paste-as-symlink", paste_as_symlink),
        // The entry menu's rows, which open the floating chooser (`crate::chooser::floating`).
        Action::new("move-to", crate::chooser::floating::move_to),
        Action::new("copy-to", crate::chooser::floating::copy_to),
        Action::new("duplicate", duplicate)
            .command(DUPLICATE)
            .keys(&[
                Keys::at(Stage::DirectCommands, &[DUPLICATE.in_map(Map::Tenxer)]).when(
                    |app, at| {
                        shell::preferences(app).tenxer_mode && !at.text() && !at.beside_files()
                    },
                ),
                Keys::at(Stage::FileCommands, &[DUPLICATE.in_map(Map::Default)]).when(|app, at| {
                    !at.text() && !at.beside_files() && filter::targets::selected(app).is_none()
                }),
            ]),
    ];
}

impl Part for ProgressDock {
    const PLACE: Place<App> = Place::Ambient(dock::build_overlay);
    const SCOPE: Scope = Scope::Window;

    fn new(_: &Setup<'_>) -> Self {
        Self {
            ops: dock::Ops::default(),
            waiting: Vec::new(),
        }
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        app.progress_dock.ops.just_docked.clear();
        app.progress_dock
            .ops
            .dock
            .set_animations(app.look.animations);
        let cancels = std::mem::take(&mut app.progress_dock.ops.queued_cancels);
        let cancelled = !cancels.is_empty();
        for op_id in cancels {
            dock::cancel_op(app, op_id);
        }
        if cancelled {
            shell::settle(app, tx);
        }
        if !app.progress_dock.waiting.is_empty() && !crate::conflict_dialog::is_open(app) {
            let mut waiting = std::mem::take(&mut app.progress_dock.waiting);
            waiting.retain(|&id| !try_prepare(app, id));
            app.progress_dock.waiting = waiting;
        }
        let ticked = app.progress_dock.ops.dock.tick(clock, tx);
        if ticked {
            dock::discard_revealed_animations(app);
        }
        let ops = &mut app.progress_dock.ops;
        ops.notice_actions
            .retain(|id, _| ops.dock.op(*id).is_some());
        ticked || cancelled
    }
}

impl Part for TransferDialog {
    const PLACE: Place<App> = Place::Dialogs(dock::build_dialog);
    const SCOPE: Scope = Scope::Window;

    fn new(_: &Setup<'_>) -> Self {
        Self
    }

    fn keyboard(app: &App) -> Option<Holds> {
        app.progress_dock
            .ops
            .dialog_holds_keyboard(shell::tabs::shown_tab(app))
            .then_some(Holds::Modal { field: false })
    }
}

/// Routes operation progress, completions, and errors from any tab's browser (active or parked)
/// directly to the window-scoped progress dock and dialog host.
pub(crate) fn observe_tab_operations(browser: &Rc<Browser>, tab: TabKey, later: Later<App>) {
    let observed = Rc::downgrade(browser);
    browser.observe(move |event| {
        if let Some(browser) = observed.upgrade() {
            queue_transfer_event(tab, event, &browser, &later);
        }
    });
}

fn queue_for_tab(
    later: &Later<App>,
    tab: TabKey,
    update: impl FnOnce(&mut App, &mut Tx) -> bool + 'static,
) {
    later.then(move |app, tx| {
        if shell::tabs::tab_browser(app, tab).is_none() {
            return false;
        }
        update(app, tx)
    });
}

fn queue_transfer_event(
    tab: TabKey,
    event: &BrowserEvent,
    browser: &Browser,
    later: &Later<App>,
) -> bool {
    match event {
        BrowserEvent::FilesSettled {
            request_id,
            completed,
        } => {
            let (id, completed) = (*request_id, *completed);
            later.then(move |app, _| {
                shell::tabs::with_tab_transfer(app, tab, |_, transfer| {
                    if let Some(receipt) = transfer.drops.remove(&id) {
                        receipt.finish(completed);
                    }
                });
                false
            });
            true
        }
        BrowserEvent::ItemRemoved { location, .. }
        | BrowserEvent::ExternalItemRemoved { location } => {
            crate::shelf::broadcast_forget_locations(std::slice::from_ref(location));
            true
        }
        BrowserEvent::ItemRelocated { from, .. } => {
            crate::shelf::broadcast_forget_locations(std::slice::from_ref(from));
            true
        }
        BrowserEvent::TransferStarted { total, moving } => {
            let started = dock::StartedTransfer::capture(browser, *total, *moving);
            queue_for_tab(later, tab, move |app, tx| {
                dock::on_transfer_started(app, tab, started, tx);
                true
            });
            true
        }
        BrowserEvent::TransferProgress {
            completed_items,
            completed_files,
            total_files,
            current_file,
            transferred_bytes,
            total_bytes,
        } => {
            let update = dock::ProgressUpdate {
                completed_items: *completed_items,
                completed_files: *completed_files,
                total_files: *total_files,
                current_file: current_file.clone(),
                transferred_bytes: *transferred_bytes,
                total_bytes: *total_bytes,
            };
            queue_for_tab(later, tab, move |app, tx| {
                dock::on_transfer_progress(app, tab, None, update, tx)
            });
            true
        }
        BrowserEvent::FlushingToDevice => {
            queue_for_tab(later, tab, move |app, tx| {
                dock::on_flushing(app, tab, None, tx)
            });
            true
        }
        BrowserEvent::MoveInProgress => {
            queue_for_tab(later, tab, |app, _| {
                error_dialog::show(
                    app,
                    Error::new(
                        tr("Another operation is active"),
                        tr("Wait for the running operation to finish, then try again."),
                    ),
                );
                true
            });
            true
        }
        BrowserEvent::TransferCancellationPending => {
            queue_for_tab(later, tab, |app, _| dock::on_cancel_pending(app));
            true
        }
        BrowserEvent::BackgroundOperation { request_id, event } => {
            if matches!(event.as_ref(), BrowserEvent::TransferReveal { .. }) {
                return false;
            }
            if let BrowserEvent::TransferFinished { moved_locations } = event.as_ref()
                && !moved_locations.is_empty()
            {
                notify_moved(moved_locations);
            }
            let request_id = *request_id;
            let inner = (**event).clone();
            queue_for_tab(later, tab, move |app, tx| {
                dock::on_background_event(app, tab, request_id, inner, tx)
            });
            true
        }
        _ => {
            queue_removal_event(tab, event, browser, later)
                || queue_archive_event(tab, event, browser, later)
                || queue_outcome_event(tab, event, later)
        }
    }
}

fn queue_removal_event(
    tab: TabKey,
    event: &BrowserEvent,
    browser: &Browser,
    later: &Later<App>,
) -> bool {
    match event {
        BrowserEvent::DeletionStarted { total } | BrowserEvent::RestorationStarted { total } => {
            let restoring = matches!(event, BrowserEvent::RestorationStarted { .. });
            let started = dock::StartedRemoval::capture(browser, *total, restoring);
            queue_for_tab(later, tab, move |app, tx| {
                dock::on_removal_started(app, tab, started, tx);
                true
            });
            true
        }
        BrowserEvent::DeletionProgress { completed, total }
        | BrowserEvent::RestorationProgress { completed, total } => {
            let (completed, total) = (*completed, *total);
            queue_for_tab(later, tab, move |app, tx| {
                dock::on_removal_progress(app, tab, None, (completed, total), tx)
            });
            true
        }
        BrowserEvent::DeletionEntriesRemoved { removed } => {
            let removed = *removed;
            queue_for_tab(later, tab, move |app, tx| {
                dock::on_deletion_entries_removed(app, tab, None, removed, tx)
            });
            true
        }
        BrowserEvent::DeletionFinished { succeeded } => {
            let succeeded = *succeeded;
            queue_for_tab(later, tab, move |app, tx| {
                dock::on_removal_finished(app, tab, None, succeeded, tx)
            });
            true
        }
        BrowserEvent::RestorationFinished {
            succeeded,
            reselect,
        } => {
            let (succeeded, reselect) = (*succeeded, reselect.clone());
            queue_for_tab(later, tab, move |app, tx| {
                let finished = dock::on_removal_finished(app, tab, None, succeeded, tx);
                if shell::tabs::shown_tab(app) == tab {
                    reveal::reselect(app, reselect);
                }
                finished
            });
            true
        }
        _ => false,
    }
}

fn queue_archive_event(
    tab: TabKey,
    event: &BrowserEvent,
    browser: &Browser,
    later: &Later<App>,
) -> bool {
    match event {
        BrowserEvent::ArchiveStarted { total } => {
            let started = dock::StartedArchive::capture(browser, *total);
            queue_for_tab(later, tab, move |app, tx| {
                dock::on_archive_started(app, tab, started, tx);
                true
            });
            true
        }
        BrowserEvent::ArchiveProgress { completed, total } => {
            let (completed, total) = (*completed, *total);
            queue_for_tab(later, tab, move |app, tx| {
                dock::on_archive_progress(app, tab, None, (completed, total), tx)
            });
            true
        }
        BrowserEvent::ArchiveCompleted { .. } => {
            let end = dock::ArchiveEnd::of(event);
            queue_for_tab(later, tab, move |app, tx| {
                dock::on_archive_completed(app, tab, None, end, tx)
            });
            true
        }
        _ => false,
    }
}

/// Tells every window what a move took away: the clipboard and the shelf both let go of it.
fn notify_moved(moved: &[Location]) {
    clipboard::broadcast_moved_locations(moved);
    crate::shelf::broadcast_forget_locations(moved);
}

fn queue_outcome_event(tab: TabKey, event: &BrowserEvent, later: &Later<App>) -> bool {
    match event {
        BrowserEvent::TransferFinished { moved_locations } => {
            if !moved_locations.is_empty() {
                notify_moved(moved_locations);
            }
            queue_for_tab(later, tab, move |app, _| {
                dock::on_transfer_finished(app, tab, None);
                true
            });
            true
        }
        BrowserEvent::TransferCompleted => {
            queue_for_tab(later, tab, move |app, tx| {
                dock::on_transfer_completed(app, tab, None, tx)
            });
            true
        }
        BrowserEvent::ItemsReported { report } => {
            let report = report.clone();
            queue_for_tab(later, tab, move |app, tx| {
                dock::on_items_reported(app, tab, None, &report, tx)
            });
            true
        }
        BrowserEvent::OperationFailed {
            message,
            password_failure,
            report,
        } => {
            let outcome = dock::FailedOutcome {
                message: message.clone(),
                password_failure: *password_failure,
                report: report.clone(),
            };
            queue_for_tab(later, tab, move |app, tx| {
                dock::on_operation_failed(app, tab, None, outcome, tx)
            });
            true
        }
        BrowserEvent::OperationCompletedWithErrors { .. } => {
            queue_for_tab(later, tab, move |app, _| {
                dock::on_operation_completed_with_errors(app, tab)
            });
            true
        }
        BrowserEvent::OperationCancelled {
            completed,
            failed,
            not_attempted,
            affected_locations,
            report,
        } => {
            let outcome = dock::CancelledOutcome {
                completed: *completed,
                failed: *failed,
                not_attempted: *not_attempted,
                affected_locations: affected_locations.clone(),
                report: report.clone(),
            };
            queue_for_tab(later, tab, move |app, _| {
                dock::on_operation_cancelled(app, tab, None, outcome)
            });
            true
        }
        BrowserEvent::OperationRefreshRequired { depths } => {
            let depths = depths.clone();
            queue_for_tab(later, tab, move |app, _| {
                if let Some(browser) = shell::tabs::tab_browser(app, tab).cloned() {
                    browser.refresh_operation_columns(&depths);
                }
                false
            });
            true
        }
        _ => false,
    }
}

fn queue_reveal_event(event: &BrowserEvent, heard: &mut Heard<'_, App>) {
    match event {
        BrowserEvent::TransferReveal {
            destination,
            locations,
        } => {
            let destination = destination.clone();
            let locations = locations.clone();
            heard.then(move |app, tx| {
                reveal::apply(app, destination, locations, tx);
                true
            });
        }
        BrowserEvent::BackgroundOperation { event, .. } => {
            if let BrowserEvent::TransferReveal {
                destination,
                locations,
            } = event.as_ref()
            {
                let destination = destination.clone();
                let locations = locations.clone();
                heard.then(move |app, tx| {
                    reveal::apply(app, destination, locations, tx);
                    true
                });
            }
        }
        BrowserEvent::EntriesInserted { depth, .. }
        | BrowserEvent::EntriesReplaced { depth, .. }
        | BrowserEvent::EntriesPublished { depth, .. }
        | BrowserEvent::EntriesSpliced { depth, .. }
        | BrowserEvent::LoadFinished { depth, .. }
        | BrowserEvent::ColumnReloaded { depth } => {
            let depth = *depth;
            heard.then(move |app, _| {
                reveal::on_listing_changed(app, depth);
                false
            });
        }
        BrowserEvent::Reset => {
            heard.then(|app, _| {
                app.transfer.pending_reveal = None;
                false
            });
        }
        _ => {}
    }
}

fn valid_paste_destination(location: &Location) -> bool {
    !paths::is_trash(location) && !location.is_recent_location()
}

fn shows_columns(app: &App) -> bool {
    shell::shown_view(app).is_some_and(|view| (view.shows)("columns"))
}

pub(crate) fn paste_destination(
    selected: &[FileEntry],
    column: Option<Location>,
    load_cursor: bool,
) -> Option<Location> {
    let target = match selected {
        [folder] if folder.is_directory() && !load_cursor => Some(folder.location.clone()),
        _ => column,
    };
    target.filter(valid_paste_destination)
}

/// Where a paste on `on` lands.
pub(crate) fn resolve_paste_location(app: &App, on: &On) -> Option<Location> {
    let target = match on {
        On::Column(depth) => app
            .browser
            .location_at(*depth)
            .filter(valid_paste_destination),
        On::Place(location) => Some(location.clone()).filter(valid_paste_destination),
        On::Row((depth, _)) => app
            .browser
            .location_at(*depth)
            .filter(valid_paste_destination),
        On::Focus => {
            let selected = if app.browser.selected_count() == 1 {
                app.browser.selected_entries()
            } else {
                Vec::new()
            };
            let depth = if shell::preferences(app).tenxer_mode {
                crate::tenxer::focused_listing_depth(app)
            } else if shows_columns(app) {
                Some(app.columns.targeted())
            } else {
                app.browser.active_depth()
            };
            let column = depth
                .and_then(|d| app.browser.location_at(d))
                .or_else(|| app.browser.active_location());
            paste_destination(&selected, column, app.browser.selection_is_load_cursor())
        }
    };
    target.filter(|location| !crate::remote_status::is_location_disconnected(app, location))
}

fn paste(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    let Some(destination) = resolve_paste_location(app, &call.on) else {
        return Outcome::Ran;
    };
    let into = PasteInto {
        destination,
        focus: ConflictFocus::Replace,
        on_empty: None,
    };
    paste_into(app, into, tx);
    Outcome::Ran
}

fn paste_as_symlink(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    let Some(destination) = resolve_paste_location(app, &call.on) else {
        return Outcome::Ran;
    };
    if destination.native_path().is_none() {
        symlink_paste_error(
            app,
            tr("Symlinks can only be created for local files and folders."),
        );
        return Outcome::Ran;
    }
    let origin_tab = shell::tabs::shown_tab(app);
    clipboard::read_files(
        app,
        move |app, decoded, tx| {
            let Some((sources, _)) = decoded else {
                symlink_paste_error(app, tr("Nothing to paste"));
                return;
            };
            if sources.iter().any(|source| source.native_path().is_none()) {
                symlink_paste_error(
                    app,
                    tr("Symlinks can only be created for local files and folders."),
                );
                return;
            }
            let request = TransferRequest::links(destination, sources);
            begin_transfer_request_for(app, origin_tab, request);
            shell::settle(app, tx);
        },
        tx,
    );
    Outcome::Ran
}

fn symlink_paste_error(app: &mut App, message: String) {
    error_dialog::show(app, Error::new(tr("Unable to transfer"), message));
}

/// What a paste says when the clipboard holds no files.
pub(crate) type OnEmpty = std::rc::Rc<dyn Fn(&mut App, &mut Tx)>;

struct PasteInto {
    destination: Location,
    focus: ConflictFocus,
    on_empty: Option<OnEmpty>,
}

fn paste_into(app: &mut App, into: PasteInto, tx: &mut Tx) {
    let PasteInto {
        destination,
        focus,
        on_empty,
    } = into;
    let origin_tab = shell::tabs::shown_tab(app);
    clipboard::read_files(
        app,
        move |app, decoded, tx| {
            if let Some((sources, foreign_cut)) = decoded {
                let move_sources = foreign_cut || clipboard::is_cut_match(app, &sources);
                let request =
                    TransferRequest::new(destination, sources, move_sources).focusing(focus);
                begin_transfer_request_for(app, origin_tab, request);
                shell::settle(app, tx);
                return;
            }
            image_paste::paste_image_into(
                app,
                image_paste::ImagePasteRequest {
                    origin_tab,
                    destination,
                    on_empty,
                },
                tx,
            );
        },
        tx,
    );
}

fn focus_duplicate_entries(app: &App) -> Vec<FileEntry> {
    let tenxer = shell::preferences(app).tenxer_mode;
    if let Some(results) = filter::targets::selected(app) {
        if !results.is_empty() || !tenxer {
            return results;
        }
        return filter::targets::under_cursor(app)
            .map(|(_, entry)| entry)
            .into_iter()
            .collect();
    }
    if !tenxer {
        return app.browser.transfer_entries();
    }
    crate::tenxer::focused_listing_depth(app)
        .map(|d| app.browser.command_entries(d))
        .unwrap_or_default()
}

/// What a command on `on` acts on: the menu's entries, or the selection, or the cursor's entry.
pub(crate) fn selected_entries(app: &App, on: &On) -> Vec<FileEntry> {
    match *on {
        On::Row((depth, id)) => menus::context_entries(app, depth, id)
            .map(|(_, entries)| entries)
            .unwrap_or_default(),
        On::Focus => focus_duplicate_entries(app),
        On::Column(_) | On::Place(_) => Vec::new(),
    }
}

fn duplicate_transfer(entries: &[FileEntry]) -> Option<(Location, Vec<Location>)> {
    let destination = entries.first()?.location.parent()?;
    let shares_parent = entries
        .iter()
        .all(|entry| entry.location.parent().as_ref() == Some(&destination));
    if paths::is_trash(&destination) || !shares_parent {
        return None;
    }
    let sources = entries.iter().map(|entry| entry.location.clone()).collect();
    Some((destination, sources))
}

fn duplicate(app: &mut App, call: &Call<'_>, _: &mut Tx) -> Outcome {
    let entries = selected_entries(app, &call.on);
    if crate::remote_status::out_of_reach(app, None, &entries) {
        return Outcome::Ran;
    }
    let Some((destination, sources)) = duplicate_transfer(&entries) else {
        return match call.on {
            On::Focus => Outcome::Declined,
            _ => Outcome::Ran,
        };
    };
    begin_transfer(app, destination, sources, false);
    Outcome::Ran
}

fn transfer_is_noop(source: &Location, destination: &Location, move_sources: bool) -> bool {
    let source_file = gio_file_for_location(source);
    let dest_file = gio_file_for_location(destination);
    let moves_into_own_parent = || {
        source_file
            .parent()
            .is_some_and(|parent| parent.equal(&dest_file))
    };
    source_file.equal(&dest_file)
        || dest_file.has_prefix(&source_file)
        || (move_sources && moves_into_own_parent())
}

fn transfer_refused(destination: &Location, sources: &[Location], move_sources: bool) -> bool {
    !valid_paste_destination(destination)
        || (move_sources && sources.iter().any(|source| !paths::can_remove(source)))
}

type TargetTuple = (
    Location,
    Option<ShownName>,
    Option<TransferTargetCollision>,
    bool,
);

pub(crate) fn later(app: &App) -> Later<App> {
    app.transfer.later.clone()
}

struct TransferRequest {
    receipt: Option<Rc<DropReceipt>>,
    destination: Location,
    sources: Vec<Location>,
    move_sources: bool,
    link_sources: bool,
    reveal: bool,
    replace_cursor: bool,
    focus: ConflictFocus,
    navigate_if_unrevealed: bool,
    send_to: Option<SendToTransferContext>,
    send_to_root: Option<send_to::SendToRoot>,
}

impl TransferRequest {
    /// A transfer that reveals what it placed and focuses Replace on a conflict.
    fn new(destination: Location, sources: Vec<Location>, move_sources: bool) -> Self {
        Self {
            destination,
            sources,
            move_sources,
            receipt: None,
            link_sources: false,
            reveal: true,
            replace_cursor: false,
            focus: ConflictFocus::Replace,
            navigate_if_unrevealed: false,
            send_to: None,
            send_to_root: None,
        }
    }

    fn links(destination: Location, sources: Vec<Location>) -> Self {
        Self {
            destination,
            sources,
            move_sources: false,
            receipt: None,
            link_sources: true,
            reveal: true,
            replace_cursor: false,
            focus: ConflictFocus::Replace,
            navigate_if_unrevealed: false,
            send_to: None,
            send_to_root: None,
        }
    }

    fn revealing(mut self, reveal: bool) -> Self {
        self.reveal = reveal;
        self
    }

    fn replacing_cursor(mut self, replace: bool) -> Self {
        self.replace_cursor = replace;
        self
    }

    fn focusing(mut self, focus: ConflictFocus) -> Self {
        self.focus = focus;
        self
    }

    fn navigating_if_unrevealed(mut self) -> Self {
        self.navigate_if_unrevealed = true;
        self
    }

    fn sending_to(mut self, send_to: SendToTransferContext) -> Self {
        self.send_to = Some(send_to);
        self
    }

    fn validating_send_to(mut self, root: send_to::SendToRoot) -> Self {
        self.send_to_root = Some(root);
        self
    }
}

enum PreparedTransfer {
    Ready {
        destination: Location,
        remembered: Option<send_to::RememberedRecent>,
        targets: Vec<TargetTuple>,
    },
    Cancelled,
    DestinationUnavailable(String),
    Failed(String),
}

pub(crate) fn start_drop_transfer(
    app: &mut App,
    destination: Location,
    sources: Vec<Location>,
    move_sources: bool,
) {
    let reveal = shell::preferences(app).open_folder_after_drop;
    let receipt = app
        .dnd
        .reply
        .take()
        .map(|reply| DropReceipt::new(reply, sources.len(), move_sources));
    let mut request = TransferRequest::new(destination, sources, move_sources);
    request.receipt = receipt;
    begin_transfer_request(app, request.revealing(reveal));
}

/// Copies or moves what the shelf holds into `destination`, as a paste would.
pub(crate) fn start_shelf_transfer(
    app: &mut App,
    destination: Location,
    sources: Vec<Location>,
    move_sources: bool,
) {
    begin_transfer_request(
        app,
        TransferRequest::new(destination, sources, move_sources),
    );
}

pub(crate) fn move_into_group_folder(app: &mut App, destination: Location, sources: Vec<Location>) {
    let request = TransferRequest::new(destination, sources, true);
    begin_transfer_request(app, request.revealing(false));
}

/// Whether a transfer targeting `destination` is still resolving target names.
pub(crate) fn is_preparing_to(app: &App, destination: &Location) -> bool {
    app.transfer
        .preparing
        .iter()
        .any(|task| &task.key.destination == destination)
}

fn begin_transfer(
    app: &mut App,
    destination: Location,
    sources: Vec<Location>,
    move_sources: bool,
) {
    begin_transfer_request(
        app,
        TransferRequest::new(destination, sources, move_sources),
    );
}

fn begin_transfer_request(app: &mut App, req: TransferRequest) {
    let origin_tab = shell::tabs::shown_tab(app);
    begin_transfer_request_for(app, origin_tab, req);
}

fn begin_transfer_request_for(app: &mut App, origin_tab: TabKey, req: TransferRequest) {
    let TransferRequest {
        receipt,
        destination,
        sources,
        move_sources,
        link_sources,
        reveal,
        replace_cursor,
        focus,
        navigate_if_unrevealed,
        send_to,
        send_to_root,
    } = req;
    if transfer_refused(&destination, &sources, move_sources)
        || crate::write_access::refuse(app, &destination)
        || (move_sources && crate::write_access::refuse_changing(app, &sources))
    {
        return;
    }
    if link_sources
        && (move_sources
            || destination.native_path().is_none()
            || sources.iter().any(|source| source.native_path().is_none()))
    {
        return;
    }
    let sources: Vec<Location> = sources
        .into_iter()
        .filter(|source| link_sources || !transfer_is_noop(source, &destination, move_sources))
        .collect();
    if sources.is_empty() {
        return;
    }
    let info = sources
        .first()
        .map(Location::display_name)
        .unwrap_or_default();
    let key = PreparingKey {
        origin_tab,
        destination: destination.clone(),
        sources: sources.clone(),
        move_sources,
        link_sources,
        reveal,
        replace_cursor,
        focus,
        navigate_if_unrevealed,
        send_to,
    };
    let already_preparing = shell::tabs::with_tab_transfer(app, origin_tab, |_, transfer| {
        transfer.is_preparing_key(&key)
    });
    let Some(false) = already_preparing else {
        return;
    };
    let op_id = dock::start_preparing(
        &mut app.progress_dock.ops,
        origin_tab,
        dock::PreparingKind::Transfer {
            moving: key.move_sources,
        },
        PreparingRow::for_folder(info, &key.destination),
    );
    let task = PreparingTask {
        receipt,
        key,
        send_to_root,
        op_id,
        cancellable: gio::Cancellable::new(),
    };
    shell::tabs::with_tab_transfer(app, origin_tab, |_, transfer| {
        transfer.push_preparing(task);
    });
    let later = shell::window_later(app);
    later.then(|_, tx| {
        tx.wake_after(std::time::Duration::ZERO);
        false
    });
    crate::host::queues::wake_pending();
    if !try_prepare(app, op_id) {
        app.progress_dock.waiting.push(op_id);
    }
}

fn transfer_blocked(browser: &Browser) -> bool {
    browser.has_foreground_operation() && browser.backgroundable_operation().is_none()
}

// Only the head probes for conflicts, after any preceding move has changed the destination.
fn try_prepare(app: &mut App, op_id: OpId) -> bool {
    let Some(tab) = app.progress_dock.ops.preparing_owner(op_id) else {
        return true; // Cancelled or closed.
    };
    let task = shell::tabs::with_tab_transfer(app, tab, |browser, transfer| {
        transfer
            .preparing
            .first()
            .filter(|first| first.op_id == op_id && !transfer_blocked(browser))
            .cloned()
    });
    let Some(Some(task)) = task else {
        return false;
    };
    let later = shell::window_later(app);
    glib::MainContext::default().spawn_local(async move {
        let prepared = prepare_transfer_targets(&task).await;
        later.then(move |app, tx| {
            finish_preparing(app, &task, prepared, tx);
            true
        });
        crate::host::queues::wake_pending();
    });
    true
}

async fn prepare_transfer_targets(task: &PreparingTask) -> PreparedTransfer {
    let move_sources = task.key.move_sources;
    let link_sources = task.key.link_sources;
    let (destination, remembered) = match task.send_to_root.clone() {
        Some(device) => match device.destination().await {
            Ok((resolved, remembered)) => (resolved, remembered),
            Err(message) => return PreparedTransfer::DestinationUnavailable(message),
        },
        None => (task.key.destination.clone(), None),
    };
    if task.cancellable.is_cancelled() {
        return PreparedTransfer::Cancelled;
    }
    let sources: Vec<Location> = task
        .key
        .sources
        .iter()
        .filter(|source| link_sources || !transfer_is_noop(source, &destination, move_sources))
        .cloned()
        .collect();
    if sources.is_empty() {
        return PreparedTransfer::Ready {
            destination,
            remembered,
            targets: Vec::new(),
        };
    }
    match transfer_targets(
        &destination,
        &sources,
        move_sources,
        link_sources,
        &task.cancellable,
    )
    .await
    {
        Ok(targets) => PreparedTransfer::Ready {
            destination,
            remembered,
            targets: sources
                .into_iter()
                .zip(targets)
                .map(|(source, target)| {
                    (source, target.name, target.collision, target.fixes_inside)
                })
                .collect(),
        },
        Err(_) if task.cancellable.is_cancelled() => PreparedTransfer::Cancelled,
        Err(error) => PreparedTransfer::Failed(error.message().to_owned()),
    }
}

/// Starts a modal `"Preparing items…"` dialog entry for a tab and schedules a poll so
/// its reveal delay timer arms immediately.
pub(crate) fn start_preparing_dialog(app: &mut App, tab: TabKey, row: PreparingRow) -> OpId {
    let op_id = dock::start_preparing(
        &mut app.progress_dock.ops,
        tab,
        dock::PreparingKind::Replay,
        row,
    );
    let later = shell::window_later(app);
    later.then(|_, tx| {
        tx.wake_after(std::time::Duration::ZERO);
        false
    });
    crate::host::queues::wake_pending();
    op_id
}

/// Hands off a preparing dialog entry to a newly started browser transfer operation.
pub(crate) fn handoff_preparing(
    app: &mut App,
    tab: TabKey,
    request_id: OperationRequestId,
    op_id: OpId,
) {
    app.progress_dock
        .ops
        .set_preparing_handoff(tab, request_id, op_id);
}

pub(crate) fn dismiss_preparing(app: &mut App, op_id: OpId) {
    app.progress_dock.ops.dismiss_preparing(op_id);
}

/// Docks `tab`'s foreground operation if it can run in the background, freeing the foreground slot.
pub(crate) fn dock_foreground_if_backgroundable(app: &mut App, tab: TabKey) -> bool {
    let Some(browser) = shell::tabs::tab_browser(app, tab).cloned() else {
        return false;
    };
    let Some(request_id) = browser.backgroundable_operation() else {
        return false;
    };
    let early = dock::EarlyDock::capture(&browser);
    if !browser.background_file_operation(request_id) {
        return false;
    }
    crate::trash::dock_trashing(app, tab, request_id);
    app.progress_dock
        .ops
        .promote_foreground_to_background(tab, request_id, early);
    true
}

fn ready_targets(
    app: &mut App,
    op_id: OpId,
    prepared: PreparedTransfer,
) -> Option<(
    Location,
    Option<send_to::RememberedRecent>,
    Vec<TargetTuple>,
)> {
    match prepared {
        PreparedTransfer::Ready {
            destination,
            remembered,
            targets,
        } => Some((destination, remembered, targets)),
        PreparedTransfer::Cancelled => {
            dismiss_preparing(app, op_id);
            None
        }
        PreparedTransfer::DestinationUnavailable(message) => {
            dismiss_preparing(app, op_id);
            error_dialog::show(app, Error::new(tr("Destination unavailable"), message));
            None
        }
        PreparedTransfer::Failed(message) => {
            dismiss_preparing(app, op_id);
            error_dialog::show(app, Error::new(tr("Unable to transfer"), message));
            None
        }
    }
}

fn finish_preparing(app: &mut App, task: &PreparingTask, prepared: PreparedTransfer, tx: &mut Tx) {
    let key = &task.key;
    let origin_tab = key.origin_tab;
    // A move can have started while the asynchronous target probe was in flight.
    if matches!(prepared, PreparedTransfer::Ready { .. })
        && shell::tabs::tab_browser(app, origin_tab)
            .is_some_and(|browser| transfer_blocked(browser))
    {
        app.progress_dock.waiting.push(task.op_id);
        return;
    }
    let taken = shell::tabs::with_tab_transfer(app, origin_tab, |_, transfer| {
        transfer.take_preparing(task.op_id)
    });
    let Some(active) = taken else {
        return;
    };
    if active.is_none() || task.cancellable.is_cancelled() {
        dismiss_preparing(app, task.op_id);
        return;
    }
    let Some((destination, remembered, targets)) = ready_targets(app, task.op_id, prepared) else {
        return;
    };
    if let Some(remembered) = remembered {
        shell::saved(app).change(|preferences| {
            preferences.remember_send_to_destination(
                &remembered.device_id,
                &remembered.inside,
                Some(&remembered.remove),
            );
        });
    }
    if targets.is_empty() {
        dismiss_preparing(app, task.op_id);
        return;
    }
    let (sources, facts): (Vec<_>, Vec<_>) = targets
        .into_iter()
        .map(|(source, name, collision, fixes_inside)| (source, (name, collision, fixes_inside)))
        .unzip();
    let (accepted, collisions) = collisions::sort_transfer_targets(sources, facts);
    let plan = collisions::TransferPlan {
        receipt: task.receipt.clone(),
        origin_tab,
        destination,
        move_sources: key.move_sources,
        link_sources: key.link_sources,
        reveal: key.reveal,
        replace_cursor: key.replace_cursor,
        focus: key.focus,
        navigate_if_unrevealed: key.navigate_if_unrevealed,
        send_to: key.send_to.clone(),
    };
    if origin_tab == shell::tabs::shown_tab(app) {
        shell::publish(app);
    }
    if collisions.is_empty() {
        collisions::start_resolved_transfer(app, plan, accepted, Some(task.op_id));
    } else {
        dismiss_preparing(app, task.op_id);
        collisions::resolve(app, plan, collisions, accepted);
    }
    shell::settle(app, tx);
}

/// Shows a transient dock notice, as external file providers do.
pub(crate) fn show_notice(
    app: &mut App,
    notice: strata_components::progress_dock::Notice,
    tx: &mut Tx,
) {
    app.progress_dock.ops.dock.notice(notice, tx);
}

#[cfg(test)]
pub(crate) fn dock_notices(app: &App) -> Vec<strata_components::progress_dock::Notice> {
    app.progress_dock
        .ops
        .dock
        .notices()
        .map(|entry| entry.notice.clone())
        .collect()
}

/// Shows a dock countdown card with an action button (such as Leftovers' "Review").
pub(crate) fn show_notice_card(
    app: &mut App,
    card: strata_components::progress_dock::NoticeCard,
    on_action: impl FnOnce(&mut App, &mut Tx) + 'static,
    tx: &mut Tx,
) -> OpId {
    let ops = &mut app.progress_dock.ops;
    let op_id = ops.allocate_id();
    ops.notice_actions.insert(op_id, Box::new(on_action));
    ops.dock.notice_card(op_id, card, tx);
    op_id
}

/// Starts a non-cancellable docked progress card for a drive formatting operation.
pub(crate) fn start_drive_format(app: &mut App, display_name: &str, tx: &mut Tx) -> OpId {
    use strata_components::progress_dock::{OpSpec, Placement, Progress, Sample};
    use strata_kit::icons::IconName;

    let ops = &mut app.progress_dock.ops;
    let op_id = ops.allocate_id();
    let mut spec = OpSpec::new(
        IconName::Shredder,
        tr("Formatting drive"),
        tr("Do not unplug until formatting finishes."),
    );
    spec.destination =
        Some(rust_i18n::t!("Drive: %{display_name}", display_name = display_name).into_owned());
    spec.cancellable = false;
    spec.placement = Placement::Dock;
    spec.reveal_after = 0.0;
    let now = tx.clock();
    ops.dock.start(op_id, spec, tx);
    ops.dock.progress(
        op_id,
        Sample::new(Progress::Unknown).status(tr("Formatting…")),
        now,
        tx,
    );
    op_id
}

/// Transitions an active drive formatting dock card to `"Format complete"`.
pub(crate) fn complete_drive_format(app: &mut App, op_id: OpId, tx: &mut Tx) -> bool {
    app.progress_dock.ops.dock.complete_with_info(
        op_id,
        tr("Format complete"),
        tr("The drive was formatted successfully."),
        tx,
    )
}

/// Removes an active drive formatting dock card (on error or cancellation).
pub(crate) fn remove_drive_format(app: &mut App, op_id: OpId) {
    app.progress_dock.ops.dock.remove(op_id);
}

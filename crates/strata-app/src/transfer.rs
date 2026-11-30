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
    services::ShownName,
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
pub(crate) mod reveal;
pub(crate) mod send_to;
mod tenxer;
#[cfg(test)]
mod tests;
mod words;

pub(crate) use chosen::transfer_to_chosen;
pub(crate) use dock::{outcome_detail, present_report, reported};
pub(crate) use send_to::{
    SendToTransferContext, send_to, send_to_display_name, send_to_recent_destination,
    send_to_removable_device,
};
pub(crate) use tenxer::{paste_preferring, start_in_place_transfer};
pub(crate) use words::translated as progress_words;

#[derive(Clone, PartialEq, Eq)]
struct PreparingKey {
    origin_tab: TabKey,
    destination: Location,
    sources: Vec<Location>,
    move_sources: bool,
    reveal: bool,
    focus: ConflictFocus,
    navigate_if_unrevealed: bool,
    send_to: Option<SendToTransferContext>,
}

#[derive(Clone)]
struct PreparingTask {
    key: PreparingKey,
    op_id: OpId,
    cancellable: gio::Cancellable,
}

pub(crate) struct Transfer {
    later: Later<App>,
    ops: dock::Ops,
    preparing: Vec<PreparingTask>,
    preparing_count: Rc<Cell<usize>>,
    pending_reveal: Option<reveal::PendingReveal>,
    pending_navigate: Option<Location>,
}

impl Transfer {
    pub(crate) fn has_preparing(&self) -> bool {
        !self.preparing.is_empty()
    }

    pub(crate) fn preparing_count(&self) -> &Rc<Cell<usize>> {
        &self.preparing_count
    }

    fn start_preparing(&mut self, key: PreparingKey, info: String) -> Option<PreparingTask> {
        if self.preparing.iter().any(|active| active.key == key) {
            return None;
        }
        let op_id = dock::start_preparing(&mut self.ops, key.move_sources, info, &key.destination);
        let task = PreparingTask {
            key,
            op_id,
            cancellable: gio::Cancellable::new(),
        };
        self.preparing.push(task.clone());
        self.preparing_count.set(self.preparing.len());
        Some(task)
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

    fn cancel_preparing(&mut self, op_id: OpId) -> bool {
        let Some(task) = self.take_preparing(op_id) else {
            return false;
        };
        task.cancellable.cancel();
        self.ops.dismiss_preparing(op_id);
        true
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        for task in self.preparing.drain(..) {
            task.cancellable.cancel();
            self.ops.dismiss_preparing(task.op_id);
        }
        self.preparing_count.set(0);
    }
}

fn cancel_preparing(app: &mut App, op_id: OpId) -> bool {
    app.transfer.cancel_preparing(op_id)
}

/// Whether any blocking operation progress dialog is currently open.
pub(crate) fn dialog_open(app: &App) -> bool {
    app.transfer.ops.dialog_holds_keyboard() || crate::trash::empty::dialog_open(app)
}

pub(crate) struct TransferDialog;

impl Part for Transfer {
    const PLACE: Place<App> = Place::Overlays(dock::build_overlay);
    const SCOPE: Scope = Scope::Tab;

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            later: setup.later.clone(),
            ops: dock::Ops::default(),
            preparing: Vec::new(),
            preparing_count: Rc::new(Cell::new(0)),
            pending_reveal: None,
            pending_navigate: None,
        }
    }

    fn listen(_: &Setup<'_>) -> Option<Listener<App>> {
        Some(Box::new(|event, browser, heard| {
            if !queue_transfer_event(event, browser, heard) {
                queue_reveal_event(event, heard);
            }
        }))
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        app.transfer.ops.just_docked = None;
        app.transfer.ops.dock.set_animations(app.look.animations);
        let cancels = std::mem::take(&mut app.transfer.ops.queued_cancels);
        let cancelled = !cancels.is_empty();
        for op_id in cancels {
            dock::cancel_op(app, op_id);
        }
        if cancelled {
            shell::settle(app, tx);
        }
        app.transfer.ops.dock.tick(clock, tx) || cancelled
    }

    const COMMANDS: &'static [Action<App>] = &[
        Action::new("paste", paste).command(PASTE).keys(&[Keys::at(
            Stage::FileCommands,
            &[PASTE.ignoring(Modifiers::empty())],
        )
        .when(|_, at| !at.text() && !at.within("preview"))]),
        // The entry menu's rows, which open the floating chooser (`crate::chooser::floating`).
        Action::new("move-to", crate::chooser::floating::move_to),
        Action::new("copy-to", crate::chooser::floating::copy_to),
        Action::new("duplicate", duplicate)
            .command(DUPLICATE)
            .keys(&[
                Keys::at(Stage::DirectCommands, &[DUPLICATE.in_map(Map::Tenxer)]).when(
                    |app, at| {
                        shell::preferences(app).tenxer_mode && !at.text() && !at.within("preview")
                    },
                ),
                Keys::at(Stage::FileCommands, &[DUPLICATE.in_map(Map::Default)]).when(|app, at| {
                    !at.text() && !at.within("preview") && filter::targets::selected(app).is_none()
                }),
            ]),
    ];
}

impl Part for TransferDialog {
    const PLACE: Place<App> = Place::Dialogs(dock::build_dialog);
    const SCOPE: Scope = Scope::Tab;

    fn new(_: &Setup<'_>) -> Self {
        Self
    }

    fn keyboard(app: &App) -> Option<Holds> {
        app.transfer
            .ops
            .dialog_holds_keyboard()
            .then_some(Holds::Modal { field: false })
    }
}

fn queue_transfer_event(
    event: &BrowserEvent,
    browser: &Browser,
    heard: &mut Heard<'_, App>,
) -> bool {
    match event {
        BrowserEvent::TransferStarted { total, moving } => {
            let started = dock::StartedTransfer::capture(browser, *total, *moving);
            heard.then(move |app, tx| {
                dock::on_transfer_started(app, started, tx);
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
            heard.then(move |app, tx| dock::on_transfer_progress(app, None, update, tx));
            true
        }
        BrowserEvent::FlushingToDevice => {
            heard.then(|app, tx| dock::on_flushing(app, None, tx));
            true
        }
        BrowserEvent::TransferCancellationPending => {
            heard.then(|app, _| dock::on_cancel_pending(app));
            true
        }
        BrowserEvent::BackgroundOperation { request_id, event } => {
            if let BrowserEvent::TransferFinished { moved_locations } = event.as_ref()
                && !moved_locations.is_empty()
            {
                clipboard::broadcast_moved_locations(moved_locations);
            }
            let request_id = *request_id;
            let inner = (**event).clone();
            heard.then(move |app, tx| dock::on_background_event(app, request_id, inner, tx));
            true
        }
        _ => {
            queue_removal_event(event, browser, heard)
                || queue_archive_event(event, browser, heard)
                || queue_outcome_event(event, heard)
        }
    }
}

fn queue_removal_event(
    event: &BrowserEvent,
    browser: &Browser,
    heard: &mut Heard<'_, App>,
) -> bool {
    match event {
        BrowserEvent::DeletionStarted { total } | BrowserEvent::RestorationStarted { total } => {
            let restoring = matches!(event, BrowserEvent::RestorationStarted { .. });
            let started = dock::StartedRemoval::capture(browser, *total, restoring);
            heard.then(move |app, tx| {
                dock::on_removal_started(app, started, tx);
                true
            });
            true
        }
        BrowserEvent::DeletionProgress { completed, total }
        | BrowserEvent::RestorationProgress { completed, total } => {
            let (completed, total) = (*completed, *total);
            heard.then(move |app, tx| dock::on_removal_progress(app, None, (completed, total), tx));
            true
        }
        BrowserEvent::DeletionEntriesRemoved { removed } => {
            let removed = *removed;
            heard.then(move |app, tx| dock::on_deletion_entries_removed(app, None, removed, tx));
            true
        }
        BrowserEvent::DeletionFinished { succeeded }
        | BrowserEvent::RestorationFinished { succeeded } => {
            let succeeded = *succeeded;
            heard.then(move |app, tx| dock::on_removal_finished(app, None, succeeded, tx));
            true
        }
        _ => false,
    }
}

fn queue_archive_event(
    event: &BrowserEvent,
    browser: &Browser,
    heard: &mut Heard<'_, App>,
) -> bool {
    match event {
        BrowserEvent::ArchiveStarted { total } => {
            let started = dock::StartedArchive::capture(browser, *total);
            heard.then(move |app, tx| {
                dock::on_archive_started(app, started, tx);
                true
            });
            true
        }
        BrowserEvent::ArchiveProgress { completed, total } => {
            let (completed, total) = (*completed, *total);
            heard.then(move |app, tx| dock::on_archive_progress(app, None, (completed, total), tx));
            true
        }
        BrowserEvent::ArchiveCompleted { .. } => {
            let end = dock::ArchiveEnd::of(event);
            heard.then(move |app, tx| dock::on_archive_completed(app, None, end, tx));
            true
        }
        _ => false,
    }
}

fn queue_outcome_event(event: &BrowserEvent, heard: &mut Heard<'_, App>) -> bool {
    match event {
        BrowserEvent::TransferFinished { moved_locations } => {
            if !moved_locations.is_empty() {
                clipboard::broadcast_moved_locations(moved_locations);
            }
            heard.then(|app, _| {
                dock::on_transfer_finished(app, None);
                true
            });
            true
        }
        BrowserEvent::TransferCompleted => {
            heard.then(|app, tx| dock::on_transfer_completed(app, None, tx));
            true
        }
        BrowserEvent::ItemsReported { report } => {
            let report = report.clone();
            heard.then(move |app, tx| dock::on_items_reported(app, None, &report, tx));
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
            heard.then(move |app, tx| dock::on_operation_failed(app, None, outcome, tx));
            true
        }
        BrowserEvent::OperationCompletedWithErrors { .. } => {
            heard.then(|app, _| dock::on_operation_completed_with_errors(app));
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
            heard.then(move |app, _| dock::on_operation_cancelled(app, None, outcome));
            true
        }
        BrowserEvent::OperationRefreshRequired { depths } => {
            let depths = depths.clone();
            heard.then(move |app, _| {
                app.browser.refresh_operation_columns(&depths);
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

fn resolve_paste_location(app: &App, on: &On) -> Option<Location> {
    match on {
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
    }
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

fn duplicate_entries(app: &App, on: &On) -> Vec<FileEntry> {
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
    let entries = duplicate_entries(app, &call.on);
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
    destination: Location,
    sources: Vec<Location>,
    move_sources: bool,
    reveal: bool,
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
            reveal: true,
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
    let request = TransferRequest::new(destination, sources, move_sources);
    begin_transfer_request(app, request.revealing(reveal));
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
        destination,
        sources,
        move_sources,
        reveal,
        focus,
        navigate_if_unrevealed,
        send_to,
        send_to_root,
    } = req;
    if transfer_refused(&destination, &sources, move_sources) {
        return;
    }
    let sources: Vec<Location> = sources
        .into_iter()
        .filter(|source| !transfer_is_noop(source, &destination, move_sources))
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
        reveal,
        focus,
        navigate_if_unrevealed,
        send_to,
    };
    let task = shell::tabs::with_tab_transfer(app, origin_tab, |_, transfer| {
        transfer.start_preparing(key, info)
    })
    .flatten();
    let Some(task) = task else {
        return;
    };
    let later = shell::window_later(app);
    later.then(|_, tx| {
        tx.wake_after(std::time::Duration::ZERO);
        false
    });
    crate::host::queues::wake_pending();
    glib::MainContext::default().spawn_local(async move {
        let prepared = prepare_transfer_targets(&task, send_to_root).await;
        later.then(move |app, tx| {
            finish_preparing(app, &task, prepared, tx);
            true
        });
        crate::host::queues::wake_pending();
    });
}

async fn prepare_transfer_targets(
    task: &PreparingTask,
    send_to_root: Option<send_to::SendToRoot>,
) -> PreparedTransfer {
    let move_sources = task.key.move_sources;
    let (destination, remembered) = match send_to_root {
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
        .filter(|source| !transfer_is_noop(source, &destination, move_sources))
        .cloned()
        .collect();
    if sources.is_empty() {
        return PreparedTransfer::Ready {
            destination,
            remembered,
            targets: Vec::new(),
        };
    }
    match transfer_targets(&destination, &sources, move_sources, &task.cancellable).await {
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

fn dismiss_preparing(app: &mut App, origin_tab: TabKey, op_id: OpId) {
    shell::tabs::with_tab_transfer(app, origin_tab, |_, transfer| {
        transfer.ops.dismiss_preparing(op_id);
    });
}

fn ready_targets(
    app: &mut App,
    origin_tab: TabKey,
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
            dismiss_preparing(app, origin_tab, op_id);
            None
        }
        PreparedTransfer::DestinationUnavailable(message) => {
            dismiss_preparing(app, origin_tab, op_id);
            error_dialog::show(app, Error::new(tr("Destination unavailable"), message));
            None
        }
        PreparedTransfer::Failed(message) => {
            dismiss_preparing(app, origin_tab, op_id);
            error_dialog::show(app, Error::new(tr("Unable to transfer"), message));
            None
        }
    }
}

fn finish_preparing(app: &mut App, task: &PreparingTask, prepared: PreparedTransfer, tx: &mut Tx) {
    let key = &task.key;
    let origin_tab = key.origin_tab;
    let taken = shell::tabs::with_tab_transfer(app, origin_tab, |_, transfer| {
        transfer.take_preparing(task.op_id)
    });
    let Some(active) = taken else {
        return;
    };
    if active.is_none() || task.cancellable.is_cancelled() {
        dismiss_preparing(app, origin_tab, task.op_id);
        return;
    }
    let Some((destination, remembered, targets)) =
        ready_targets(app, origin_tab, task.op_id, prepared)
    else {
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
        dismiss_preparing(app, origin_tab, task.op_id);
        return;
    }
    let (sources, facts): (Vec<_>, Vec<_>) = targets
        .into_iter()
        .map(|(source, name, collision, fixes_inside)| (source, (name, collision, fixes_inside)))
        .unzip();
    let (accepted, collisions) = collisions::sort_transfer_targets(sources, facts);
    let plan = collisions::TransferPlan {
        origin_tab,
        destination,
        move_sources: key.move_sources,
        reveal: key.reveal,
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
        dismiss_preparing(app, origin_tab, task.op_id);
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
    app.transfer.ops.dock.notice(notice, tx);
}

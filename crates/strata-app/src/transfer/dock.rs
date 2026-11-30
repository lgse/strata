// SPDX-License-Identifier: MIT

use std::collections::{HashMap, HashSet};

use rune::{El, Tx};
use strata_components::progress_dock::{
    Dock, DockIntent, DockView, Notice, OpId, OpSpec, Placement, Progress, ProgressDialog,
    REVEAL_DELAY, Sample, Transfer as TransferCounts, reveal_after,
};
use strata_core::{
    i18n::{capitalize_first, count, integer, list, quoted, tr},
    model::Location,
};
use strata_fs::{
    app::{Browser, BrowserEvent, folder_destination_texts},
    services::{
        Holder, KeptCause, KeptItem, OperationRequestId, PasswordFailure, RenameCause, RenamedItem,
        SkippedItem, SpecialKind, TransferReport, io_error_detail,
    },
};
use strata_kit::icons::IconName;

use super::{
    send_to::{self, FinishedSendToCompletion, PendingSendToCompletion},
    words,
};
use crate::{
    App, archive,
    conflict_dialog::shown_name,
    error_dialog::{self, Error},
    shell,
    slots::Frame,
};

const NOTICE_SECONDS: f64 = 6.0;
const NOTICE_CHARS: usize = 120;
const LISTED_ITEMS: usize = 8;

#[derive(Clone)]
struct TrackedOp {
    op_id: OpId,
    request_id: Option<OperationRequestId>,
    docked: bool,
    restoring: bool,
    compressing: bool,
    archive_destination: Option<Location>,
    send_to: Option<PendingSendToCompletion>,
    total_items: usize,
    flushing: bool,
    last_transfer: TransferCounts,
}

pub(super) struct Ops {
    pub(super) dock: Dock,
    next_id: OpId,
    foreground: Option<TrackedOp>,
    background: HashMap<OperationRequestId, TrackedOp>,
    preparing_dialogs: Vec<OpId>,
    preparing_handoffs: HashMap<OperationRequestId, OpId>,
    pending_send_to: HashMap<OperationRequestId, PendingSendToCompletion>,
    finished_send_to: Option<FinishedSendToCompletion>,
    pub(super) just_docked: Option<OperationRequestId>,
    pub(super) queued_cancels: Vec<OpId>,
}

impl Default for Ops {
    fn default() -> Self {
        let mut dock = Dock::new();
        dock.set_words(words::translated());
        Self {
            dock,
            next_id: 0,
            foreground: None,
            background: HashMap::new(),
            preparing_dialogs: Vec::new(),
            preparing_handoffs: HashMap::new(),
            pending_send_to: HashMap::new(),
            finished_send_to: None,
            just_docked: None,
            queued_cancels: Vec::new(),
        }
    }
}

impl Ops {
    pub(super) fn set_pending_send_to(
        &mut self,
        request_id: OperationRequestId,
        completion: PendingSendToCompletion,
    ) {
        self.pending_send_to.insert(request_id, completion);
    }

    fn take_pending_send_to(
        &mut self,
        request_id: OperationRequestId,
    ) -> Option<PendingSendToCompletion> {
        self.pending_send_to.remove(&request_id)
    }

    pub(super) fn set_preparing_handoff(&mut self, request_id: OperationRequestId, op_id: OpId) {
        self.preparing_handoffs.insert(request_id, op_id);
    }

    fn take_preparing_handoff(&mut self, request_id: OperationRequestId) -> Option<OpId> {
        let op_id = self.preparing_handoffs.remove(&request_id)?;
        self.preparing_dialogs.retain(|&id| id != op_id);
        Some(op_id)
    }

    pub(super) fn dismiss_preparing(&mut self, op_id: OpId) {
        self.preparing_dialogs.retain(|&id| id != op_id);
        self.preparing_handoffs.retain(|_, &mut id| id != op_id);
        self.dock.remove(op_id);
    }

    fn allocate_id(&mut self) -> OpId {
        self.next_id += 1;
        self.next_id
    }

    #[cfg(test)]
    pub(super) fn foreground_op_id(&self) -> Option<OpId> {
        self.foreground.as_ref().map(|op| op.op_id)
    }

    #[cfg(test)]
    pub(super) fn dock_op_for_request(&self, request_id: OperationRequestId) -> Option<OpId> {
        self.background.get(&request_id).map(|op| op.op_id)
    }

    fn is_open_dialog(&self, op_id: OpId) -> bool {
        self.dock.op(op_id).is_some_and(|op| {
            op.revealed() && op.spec.placement == Placement::Dialog && op.ended().is_none()
        })
    }

    pub(super) fn dialog_op_id(&self) -> Option<OpId> {
        if let Some(fg) = &self.foreground
            && self.is_open_dialog(fg.op_id)
        {
            return Some(fg.op_id);
        }
        self.preparing_dialogs
            .iter()
            .copied()
            .find(|&op_id| self.is_open_dialog(op_id))
    }

    pub(super) fn dialog_holds_keyboard(&self) -> bool {
        self.dialog_op_id().is_some()
    }

    fn request_for_op(&self, op_id: OpId) -> Option<OperationRequestId> {
        if let Some(fg) = &self.foreground
            && fg.op_id == op_id
        {
            return fg.request_id;
        }
        self.background
            .iter()
            .find_map(|(req_id, tracked)| (tracked.op_id == op_id).then_some(*req_id))
    }

    fn tracked_mut(&mut self, bg: Option<OperationRequestId>) -> Option<&mut TrackedOp> {
        if let Some(req_id) = bg {
            return self.background.get_mut(&req_id);
        }
        if self.foreground.is_some() {
            return self.foreground.as_mut();
        }
        self.just_docked
            .and_then(|req_id| self.background.get_mut(&req_id))
    }

    fn take_tracked(&mut self, bg: Option<OperationRequestId>) -> Option<TrackedOp> {
        if let Some(req_id) = bg {
            if self.just_docked == Some(req_id) {
                self.just_docked = None;
            }
            return self.background.remove(&req_id);
        }
        if let Some(fg) = self.foreground.take() {
            return Some(fg);
        }
        let req_id = self.just_docked.take()?;
        self.background.remove(&req_id)
    }
}

#[derive(Clone)]
pub(super) struct StartedTransfer {
    total: usize,
    moving: bool,
    info: String,
    destination: String,
    destination_description: String,
    request_id: Option<OperationRequestId>,
    backgroundable: Option<OperationRequestId>,
}

impl StartedTransfer {
    pub(super) fn capture(browser: &Browser, total: usize, moving: bool) -> Self {
        Self {
            total,
            moving,
            info: browser.operation_description(),
            destination: browser.operation_destination_label(),
            destination_description: browser.operation_destination_description(),
            request_id: browser.last_started_operation(),
            backgroundable: browser.backgroundable_operation(),
        }
    }
}

#[derive(Clone)]
pub(super) struct StartedArchive {
    total: usize,
    compressing: bool,
    info: String,
    destination: String,
    destination_description: String,
    request_id: Option<OperationRequestId>,
    backgroundable: Option<OperationRequestId>,
}

impl StartedArchive {
    pub(super) fn capture(browser: &Browser, total: usize) -> Self {
        let backgroundable = browser.backgroundable_operation();
        Self {
            total,
            compressing: backgroundable.is_some(),
            info: browser.operation_description(),
            destination: browser.operation_destination_label(),
            destination_description: browser.operation_destination_description(),
            request_id: browser.last_started_operation(),
            backgroundable,
        }
    }
}

#[derive(Clone)]
pub(super) struct ProgressUpdate {
    pub(super) completed_items: usize,
    pub(super) completed_files: usize,
    pub(super) total_files: Option<usize>,
    pub(super) current_file: Option<String>,
    pub(super) transferred_bytes: u64,
    pub(super) total_bytes: Option<u64>,
}

#[derive(Clone)]
pub(super) struct FailedOutcome {
    pub(super) message: String,
    pub(super) password_failure: Option<PasswordFailure>,
    pub(super) report: TransferReport,
}

#[derive(Clone)]
pub(super) struct CancelledOutcome {
    pub(super) completed: usize,
    pub(super) failed: usize,
    pub(super) not_attempted: usize,
    pub(super) affected_locations: HashSet<Location>,
    pub(super) report: TransferReport,
}

pub(super) fn build_overlay(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    DockView::new(
        "dock",
        |app: &App| &app.transfer.ops.dock,
        |app: &mut App| &mut app.transfer.ops.dock,
    )
    .on_intent(on_dock_intent)
    .build(app, &app.look, frame.layer);
    None
}

pub(super) fn build_dialog(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let op_id = app.transfer.ops.dialog_op_id()?;
    let mut dialog = ProgressDialog::new(
        "progress",
        |app: &App| &app.transfer.ops.dock,
        |app: &mut App| &mut app.transfer.ops.dock,
        op_id,
    )
    .reduced_motion(!app.look.animations)
    .on_intent(on_dialog_intent);
    if let Some(focus) = shell::view_focus(app) {
        dialog = dialog.return_focus(focus);
    }
    dialog.build(app, &app.look, frame.layer);
    None
}

fn on_dock_intent(app: &mut App, intent: DockIntent, _: &mut Tx) {
    if let DockIntent::Cancel(op_id) = intent {
        cancel_op(app, op_id);
    }
}

fn on_dialog_intent(app: &mut App, intent: DockIntent) {
    if let DockIntent::Cancel(op_id) = intent
        && !super::cancel_preparing(app, op_id)
    {
        app.transfer.ops.queued_cancels.push(op_id);
    }
}

pub(super) fn cancel_op(app: &mut App, op_id: OpId) {
    if super::cancel_preparing(app, op_id) {
        return;
    }
    match app.transfer.ops.request_for_op(op_id) {
        Some(request_id) => app.browser.cancel_operation(request_id),
        None => app.browser.cancel_file_operation(),
    }
}

struct TransferSpec {
    moving: bool,
    info: String,
    destination: String,
    destination_description: String,
    placement: Placement,
    reveal_after: f64,
}

fn transfer_op_spec(spec: TransferSpec) -> OpSpec {
    let (icon, title, cancel_label) = if spec.moving {
        (IconName::Folder, tr("Moving items"), tr("Cancel moving"))
    } else {
        (IconName::Copy, tr("Copying items"), tr("Cancel copying"))
    };
    let mut op = OpSpec::new(icon, title, spec.info);
    op.subtitle = Some(tr("Cancelling will not undo completed changes"));
    op.destination = (!spec.destination.is_empty()).then_some(spec.destination);
    op.destination_description =
        (!spec.destination_description.is_empty()).then_some(spec.destination_description);
    op.cancel_label = cancel_label;
    op.transfer = true;
    op.placement = spec.placement;
    op.reveal_after = spec.reveal_after;
    op
}

pub(super) fn start_preparing(
    ops: &mut Ops,
    moving: bool,
    info: String,
    destination: &Location,
) -> OpId {
    let op_id = ops.allocate_id();
    let (destination_description, destination_label) = folder_destination_texts(destination);
    let placement = if moving {
        Placement::Dialog
    } else {
        Placement::Dock
    };
    let spec = transfer_op_spec(TransferSpec {
        moving,
        info,
        destination: destination_label,
        destination_description,
        placement,
        reveal_after: REVEAL_DELAY,
    });
    if moving {
        ops.preparing_dialogs.push(op_id);
    }
    let mut tx = Tx::default();
    ops.dock.start(op_id, spec, &mut tx);
    ops.dock.progress(
        op_id,
        Sample::new(Progress::Transfer(TransferCounts::default())),
        0.0,
        &mut tx,
    );
    op_id
}

pub(super) fn on_transfer_started(app: &mut App, start: StartedTransfer, tx: &mut Tx) {
    if let Some(previous) = app.transfer.ops.foreground.take() {
        app.transfer.ops.dock.remove(previous.op_id);
    }
    let docked = start
        .backgroundable
        .filter(|req_id| app.browser.background_file_operation(*req_id));
    app.transfer.ops.just_docked = docked;
    if docked.is_some() {
        super::chosen::forget_navigation(app);
    }
    let request_id = docked.or(start.request_id);
    let handoff = request_id.and_then(|req_id| app.transfer.ops.take_preparing_handoff(req_id));
    let handoff_revealed = handoff.is_some_and(|prep_id| {
        app.transfer
            .ops
            .dock
            .op(prep_id)
            .is_some_and(|op| op.revealed())
    });
    let op_id = handoff.unwrap_or_else(|| app.transfer.ops.allocate_id());
    let placement = if docked.is_some() {
        Placement::Dock
    } else {
        Placement::Dialog
    };
    let reveal_after = if handoff_revealed {
        0.0
    } else {
        reveal_after((start.total > 0).then_some(start.total))
    };
    let spec = transfer_op_spec(TransferSpec {
        moving: start.moving,
        info: start.info,
        destination: start.destination,
        destination_description: start.destination_description,
        placement,
        reveal_after,
    });

    let send_to = request_id.and_then(|req_id| app.transfer.ops.take_pending_send_to(req_id));
    if docked.is_none() {
        app.transfer.ops.finished_send_to = None;
    }
    let counts = TransferCounts {
        total_items: start.total,
        ..Default::default()
    };
    let tracked = TrackedOp {
        op_id,
        request_id,
        docked: docked.is_some(),
        restoring: false,
        compressing: false,
        archive_destination: None,
        send_to,
        total_items: start.total,
        flushing: false,
        last_transfer: counts,
    };
    match docked {
        Some(req_id) => {
            app.transfer.ops.background.insert(req_id, tracked);
        }
        None => app.transfer.ops.foreground = Some(tracked),
    }
    let now = tx.clock();
    app.transfer.ops.dock.start(op_id, spec, tx);
    app.transfer
        .ops
        .dock
        .progress(op_id, Sample::new(Progress::Transfer(counts)), now, tx);
}

pub(super) fn on_transfer_progress(
    app: &mut App,
    bg: Option<OperationRequestId>,
    update: ProgressUpdate,
    tx: &mut Tx,
) -> bool {
    let now = tx.clock();
    let Some(tracked) = app.transfer.ops.tracked_mut(bg) else {
        return false;
    };
    let counts = TransferCounts {
        completed_items: update.completed_items,
        total_items: tracked.total_items,
        completed_files: update.completed_files,
        total_files: update.total_files,
        bytes: update.transferred_bytes,
        total_bytes: update.total_bytes,
    };
    tracked.last_transfer = counts;
    let op_id = tracked.op_id;
    let flushing = tracked.flushing;
    let mut sample = Sample::new(Progress::Transfer(counts));
    if let Some(current) = update.current_file.filter(|name| !name.is_empty()) {
        sample = sample.current(current);
    }
    if flushing {
        sample = sample.busy(tr("Writing to device…"));
    }
    app.transfer.ops.dock.progress(op_id, sample, now, tx)
}

pub(super) fn on_flushing(app: &mut App, bg: Option<OperationRequestId>, tx: &mut Tx) -> bool {
    let now = tx.clock();
    let Some(tracked) = app.transfer.ops.tracked_mut(bg) else {
        return false;
    };
    tracked.flushing = true;
    let op_id = tracked.op_id;
    let sample =
        Sample::new(Progress::Transfer(tracked.last_transfer)).busy(tr("Writing to device…"));
    app.transfer.ops.dock.progress(op_id, sample, now, tx)
}

pub(super) fn on_transfer_finished(app: &mut App, bg: Option<OperationRequestId>) {
    if bg.is_none()
        && let Some(fg) = app.transfer.ops.foreground.take()
    {
        if let Some(completion) = fg.send_to {
            let progress_shown = app
                .transfer
                .ops
                .dock
                .op(fg.op_id)
                .is_some_and(|op| op.revealed());
            app.transfer.ops.finished_send_to = Some(FinishedSendToCompletion {
                completion,
                progress_shown,
            });
        }
        app.transfer.ops.dock.remove(fg.op_id);
    }
}

pub(super) fn on_transfer_completed(
    app: &mut App,
    bg: Option<OperationRequestId>,
    tx: &mut Tx,
) -> bool {
    if bg.is_none() {
        super::chosen::navigate_if_unrevealed(app);
        if let Some(finished) = app.transfer.ops.finished_send_to.take()
            && !finished.progress_shown
        {
            send_to::show_success(
                app,
                &finished.completion.device_name,
                finished.completion.item_count,
                tx,
            );
            return true;
        }
    }
    let Some(tracked) = app.transfer.ops.take_tracked(bg) else {
        return false;
    };
    let progress_shown = app
        .transfer
        .ops
        .dock
        .op(tracked.op_id)
        .is_some_and(|op| op.revealed());
    let completed = app
        .transfer
        .ops
        .dock
        .complete(tracked.op_id, tr("Copy complete"), tx);
    if !progress_shown && let Some(completion) = tracked.send_to {
        send_to::show_success(app, &completion.device_name, completion.item_count, tx);
        return true;
    }
    completed
}

/// "Extracting archive 2 of 5" while "Extract here" works through several archives.
fn extraction_title(batch: Option<(usize, usize)>) -> String {
    match batch {
        Some((current, total)) => rust_i18n::t!(
            "Extracting archive %{current} of %{total}",
            current = integer(current as u64),
            total = integer(total as u64)
        )
        .into_owned(),
        None => tr("Processing archive…"),
    }
}

pub(super) fn on_archive_started(app: &mut App, start: StartedArchive, tx: &mut Tx) {
    let batch = archive::batch_position(app).filter(|_| !start.compressing);
    let previous = app.transfer.ops.foreground.take().map(|op| op.op_id);
    // A batch's next archive takes over the progress its last one left up.
    let kept = previous.filter(|_| batch.is_some());
    if let Some(replaced) = previous.filter(|_| kept.is_none()) {
        app.transfer.ops.dock.remove(replaced);
    }
    let docked = start
        .backgroundable
        .filter(|req_id| app.browser.background_file_operation(*req_id));
    app.transfer.ops.just_docked = docked;
    let archive_destination = docked.and_then(|_| archive::take_pending_destination(app));
    let op_id = kept.unwrap_or_else(|| app.transfer.ops.allocate_id());
    let (title, cancel_label, placement) = if start.compressing {
        (
            tr("Compressing items"),
            tr("Cancel compressing"),
            Placement::Dock,
        )
    } else {
        (
            extraction_title(batch),
            tr("Cancel archive processing"),
            Placement::Dialog,
        )
    };
    let mut spec = OpSpec::new(IconName::Archive, title, start.info);
    spec.subtitle = Some(tr("Cancelling will not undo completed changes"));
    spec.destination = (!start.destination.is_empty()).then_some(start.destination);
    spec.destination_description =
        (!start.destination_description.is_empty()).then_some(start.destination_description);
    spec.cancel_label = cancel_label;
    spec.placement = placement;
    spec.reveal_after = reveal_after((start.total > 0).then_some(start.total));

    let tracked = TrackedOp {
        op_id,
        request_id: docked.or(start.request_id),
        docked: docked.is_some(),
        restoring: false,
        compressing: start.compressing,
        archive_destination,
        send_to: None,
        total_items: start.total,
        flushing: false,
        last_transfer: TransferCounts::default(),
    };
    match docked {
        Some(req_id) => {
            app.transfer.ops.background.insert(req_id, tracked);
        }
        None => app.transfer.ops.foreground = Some(tracked),
    }
    let now = tx.clock();
    let sample = archive_sample(0, start.total, start.compressing);
    app.transfer.ops.dock.start(op_id, spec, tx);
    app.transfer.ops.dock.progress(op_id, sample, now, tx);
}

pub(super) fn on_archive_progress(
    app: &mut App,
    bg: Option<OperationRequestId>,
    (completed, total): (usize, usize),
    tx: &mut Tx,
) -> bool {
    let now = tx.clock();
    let Some(tracked) = app.transfer.ops.tracked_mut(bg) else {
        return false;
    };
    let op_id = tracked.op_id;
    let sample = archive_sample(completed, total, tracked.compressing);
    app.transfer.ops.dock.progress(op_id, sample, now, tx)
}

fn archive_sample(completed: usize, total: usize, compressing: bool) -> Sample {
    if completed == 0 {
        let key = if total == 0 {
            "Preparing…"
        } else if compressing {
            "Compressing…"
        } else {
            "Processing archive…"
        };
        return Sample::new(Progress::Unknown).status(tr(key));
    }
    if total == 0 {
        return Sample::new(Progress::Count(completed)).status(count("files", completed));
    }
    let status = rust_i18n::t!(
        "%{completed} / %{items}",
        completed = integer(completed as u64),
        items = count("files", total)
    )
    .into_owned();
    Sample::new(Progress::Items {
        done: completed,
        total,
    })
    .status(status)
}

/// A delete or a restore from Trash as it starts.
#[derive(Clone)]
pub(super) struct StartedRemoval {
    total: usize,
    restoring: bool,
    info: String,
    destination: String,
    destination_description: String,
    request_id: Option<OperationRequestId>,
    backgroundable: Option<OperationRequestId>,
}

impl StartedRemoval {
    pub(super) fn capture(browser: &Browser, total: usize, restoring: bool) -> Self {
        Self {
            total,
            restoring,
            info: browser.operation_description(),
            destination: browser.operation_destination_label(),
            destination_description: browser.operation_destination_description(),
            request_id: browser.last_started_operation(),
            backgroundable: browser.backgroundable_operation(),
        }
    }
}

/// Docks a delete or a restore as its own job: left as the browser's foreground operation,
/// the next operation started in the tab would replace it and cancel it half done.
pub(super) fn on_removal_started(app: &mut App, start: StartedRemoval, tx: &mut Tx) {
    if let Some(previous) = app.transfer.ops.foreground.take() {
        app.transfer.ops.dock.remove(previous.op_id);
    }
    // No longer the browser's own: docked by someone else, or over before this ran.
    let backgrounded = start
        .backgroundable
        .filter(|req_id| app.browser.background_file_operation(*req_id));
    if let Some(req_id) = backgrounded {
        crate::trash::dock_trashing(app, req_id);
    }
    let docked = backgrounded.or_else(|| {
        start
            .backgroundable
            .filter(|req_id| !app.browser.is_current_operation(*req_id))
    });
    app.transfer.ops.just_docked = docked;
    let op_id = app.transfer.ops.allocate_id();
    let (icon, title, cancel_label) = if start.restoring {
        (
            IconName::Undo,
            tr("Restoring items"),
            tr("Cancel restoring"),
        )
    } else {
        (IconName::Trash, tr("Deleting items"), tr("Cancel deleting"))
    };
    let mut spec = OpSpec::new(icon, title, start.info);
    spec.subtitle = Some(tr("Cancelling will not undo completed changes"));
    spec.destination = (!start.destination.is_empty()).then_some(start.destination);
    spec.destination_description =
        (!start.destination_description.is_empty()).then_some(start.destination_description);
    spec.cancel_label = cancel_label;
    spec.placement = if docked.is_some() {
        Placement::Dock
    } else {
        Placement::Dialog
    };
    spec.reveal_after = reveal_after((start.total > 0).then_some(start.total));
    let tracked = TrackedOp {
        op_id,
        request_id: docked.or(start.request_id),
        docked: docked.is_some(),
        restoring: start.restoring,
        compressing: false,
        archive_destination: None,
        send_to: None,
        total_items: start.total,
        flushing: false,
        last_transfer: TransferCounts::default(),
    };
    match docked {
        Some(req_id) => {
            app.transfer.ops.background.insert(req_id, tracked);
        }
        None => app.transfer.ops.foreground = Some(tracked),
    }
    let now = tx.clock();
    app.transfer.ops.dock.start(op_id, spec, tx);
    let sample = removal_sample(0, start.total);
    app.transfer.ops.dock.progress(op_id, sample, now, tx);
}

fn removal_sample(completed: usize, total: usize) -> Sample {
    if total == 0 {
        return Sample::new(Progress::Unknown).status(tr("Preparing…"));
    }
    Sample::new(Progress::Items {
        done: completed,
        total,
    })
}

pub(super) fn on_removal_progress(
    app: &mut App,
    bg: Option<OperationRequestId>,
    (completed, total): (usize, usize),
    tx: &mut Tx,
) -> bool {
    let now = tx.clock();
    let Some(tracked) = app.transfer.ops.tracked_mut(bg) else {
        return false;
    };
    tracked.total_items = total;
    let op_id = tracked.op_id;
    let sample = removal_sample(completed, total);
    app.transfer.ops.dock.progress(op_id, sample, now, tx)
}

/// A single item stays at 0% until it is gone, so pulse and show the entries removed
/// instead. With several items the item count already carries the progress.
pub(super) fn on_deletion_entries_removed(
    app: &mut App,
    bg: Option<OperationRequestId>,
    removed: usize,
    tx: &mut Tx,
) -> bool {
    let now = tx.clock();
    let Some(tracked) = app.transfer.ops.tracked_mut(bg) else {
        return false;
    };
    if tracked.restoring || tracked.total_items > 1 {
        return false;
    }
    let op_id = tracked.op_id;
    if app
        .transfer
        .ops
        .dock
        .op(op_id)
        .is_none_or(|op| !op.running())
    {
        return false;
    }
    let status = rust_i18n::t!("%{items} deleted", items = count("items", removed)).into_owned();
    let sample = Sample::new(Progress::Count(removed)).status(status);
    app.transfer.ops.dock.progress(op_id, sample, now, tx)
}

/// A failure or a cancellation has taken the job down already when it reported one.
pub(super) fn on_removal_finished(
    app: &mut App,
    bg: Option<OperationRequestId>,
    succeeded: bool,
    tx: &mut Tx,
) -> bool {
    let Some(tracked) = app.transfer.ops.take_tracked(bg) else {
        return false;
    };
    if succeeded && tracked.docked && !tracked.restoring {
        return app
            .transfer
            .ops
            .dock
            .complete(tracked.op_id, tr("Deletion complete"), tx);
    }
    app.transfer.ops.dock.remove(tracked.op_id);
    true
}

/// How an archive operation ended: `cancelled` when `OperationCancelled` follows.
#[derive(Default)]
pub(super) struct ArchiveEnd {
    select_name: String,
    cancelled: bool,
}

impl ArchiveEnd {
    /// What an `ArchiveCompleted` says; no other event ends an archive operation.
    pub(super) fn of(event: &BrowserEvent) -> Self {
        let BrowserEvent::ArchiveCompleted {
            select_name,
            cancelled,
        } = event
        else {
            return Self::default();
        };
        Self {
            select_name: select_name.clone(),
            cancelled: *cancelled,
        }
    }
}

/// Takes down a foreground operation's progress, unless a batch's next archive continues it.
fn release_foreground(app: &mut App, tracked: Option<TrackedOp>) {
    let Some(tracked) = tracked else {
        return;
    };
    if archive::batch_extracting(app) {
        app.transfer.ops.foreground = Some(tracked);
    } else {
        app.transfer.ops.dock.remove(tracked.op_id);
    }
}

pub(super) fn on_archive_completed(
    app: &mut App,
    bg: Option<OperationRequestId>,
    end: ArchiveEnd,
    tx: &mut Tx,
) -> bool {
    let ArchiveEnd {
        select_name,
        cancelled,
    } = end;
    let tracked = app.transfer.ops.take_tracked(bg);
    let from_background = bg.is_some() || tracked.as_ref().is_some_and(|op| op.docked);
    if from_background {
        let Some(tracked) = tracked else {
            return false;
        };
        let completed =
            app.transfer
                .ops
                .dock
                .complete(tracked.op_id, tr("Compression complete"), tx);
        let revealed =
            archive::on_background_completed(app, tracked.archive_destination, select_name, tx);
        return completed || revealed;
    }
    archive::on_completed(app, select_name, cancelled, tx);
    release_foreground(app, tracked);
    true
}

pub(super) fn on_items_reported(
    app: &mut App,
    bg: Option<OperationRequestId>,
    report: &TransferReport,
    tx: &mut Tx,
) -> bool {
    if bg.is_none() && archive::defer_report(app, report) {
        return false;
    }
    present_report(app, report, tx)
}

pub(super) fn on_operation_failed(
    app: &mut App,
    bg: Option<OperationRequestId>,
    outcome: FailedOutcome,
    tx: &mut Tx,
) -> bool {
    let tracked = app.transfer.ops.take_tracked(bg);
    let from_background = bg.is_some() || tracked.as_ref().is_some_and(|op| op.docked);
    let detail = outcome_detail(outcome.message, &outcome.report);
    if from_background {
        if let Some(tracked) = tracked {
            app.transfer.ops.dock.remove(tracked.op_id);
        }
    } else {
        app.transfer.pending_reveal = None;
        app.transfer.ops.finished_send_to = None;
        super::chosen::forget_navigation(app);
        let handled = archive::on_operation_failed(app, outcome.password_failure, &detail, tx);
        release_foreground(app, tracked);
        if handled {
            return true;
        }
    }
    error_dialog::show(app, Error::new(tr("Unable to complete operation"), detail));
    true
}

pub(super) fn on_operation_completed_with_errors(app: &mut App) -> bool {
    app.transfer.pending_reveal = None;
    app.transfer.ops.finished_send_to = None;
    super::chosen::forget_navigation(app);
    if let Some(tracked) = app.transfer.ops.take_tracked(None) {
        app.transfer.ops.dock.remove(tracked.op_id);
        return true;
    }
    false
}

pub(super) fn on_operation_cancelled(
    app: &mut App,
    bg: Option<OperationRequestId>,
    outcome: CancelledOutcome,
) -> bool {
    let tracked = app.transfer.ops.take_tracked(bg);
    let from_background = bg.is_some() || tracked.as_ref().is_some_and(|op| op.docked);
    let mut earlier = None;
    if !from_background {
        app.transfer.pending_reveal = None;
        app.transfer.ops.finished_send_to = None;
        super::chosen::forget_navigation(app);
        earlier = archive::abandon_follow_ups(app);
    }
    if let Some(tracked) = tracked {
        app.transfer.ops.dock.remove(tracked.op_id);
    }
    app.browser
        .refresh_after_cancellation(&outcome.affected_locations);
    let summary = cancelled_summary(outcome.completed, outcome.failed, outcome.not_attempted);
    let mut detail = outcome_detail(summary, &outcome.report);
    if let Some(earlier) = earlier {
        detail = format!("{detail}\n\n{earlier}");
    }
    error_dialog::show(app, Error::new(tr("Operation cancelled"), detail));
    true
}

pub(super) fn on_cancel_pending(app: &mut App) -> bool {
    error_dialog::show(
        app,
        Error::new(
            tr("Transfer cancellation pending"),
            tr(
                "The device may still be writing. Wait for the transfer to finish or fail before starting another file operation. Do not unplug until you can safely eject it.",
            ),
        ),
    );
    true
}

pub(super) fn on_background_event(
    app: &mut App,
    request_id: OperationRequestId,
    event: BrowserEvent,
    tx: &mut Tx,
) -> bool {
    match event {
        BrowserEvent::TransferProgress {
            completed_items,
            completed_files,
            total_files,
            current_file,
            transferred_bytes,
            total_bytes,
        } => on_transfer_progress(
            app,
            Some(request_id),
            ProgressUpdate {
                completed_items,
                completed_files,
                total_files,
                current_file,
                transferred_bytes,
                total_bytes,
            },
            tx,
        ),
        BrowserEvent::FlushingToDevice => on_flushing(app, Some(request_id), tx),
        BrowserEvent::ArchiveStarted { total } => {
            on_archive_progress(app, Some(request_id), (0, total), tx)
        }
        BrowserEvent::ArchiveProgress { completed, total } => {
            on_archive_progress(app, Some(request_id), (completed, total), tx)
        }
        BrowserEvent::ArchiveCompleted { .. } => {
            on_archive_completed(app, Some(request_id), ArchiveEnd::of(&event), tx)
        }
        BrowserEvent::TransferFinished { .. } => {
            on_transfer_finished(app, Some(request_id));
            true
        }
        BrowserEvent::TransferCompleted => on_transfer_completed(app, Some(request_id), tx),
        BrowserEvent::ItemsReported { report } => {
            on_items_reported(app, Some(request_id), &report, tx)
        }
        BrowserEvent::DeletionProgress { completed, total }
        | BrowserEvent::RestorationProgress { completed, total } => {
            on_removal_progress(app, Some(request_id), (completed, total), tx)
        }
        BrowserEvent::DeletionEntriesRemoved { removed } => {
            on_deletion_entries_removed(app, Some(request_id), removed, tx)
        }
        BrowserEvent::DeletionFinished { succeeded }
        | BrowserEvent::RestorationFinished { succeeded } => {
            on_removal_finished(app, Some(request_id), succeeded, tx)
        }
        other => on_background_outcome(app, request_id, other, tx),
    }
}

fn on_background_outcome(
    app: &mut App,
    request_id: OperationRequestId,
    event: BrowserEvent,
    tx: &mut Tx,
) -> bool {
    match event {
        BrowserEvent::OperationFailed {
            message,
            password_failure,
            report,
        } => on_operation_failed(
            app,
            Some(request_id),
            FailedOutcome {
                message,
                password_failure,
                report,
            },
            tx,
        ),
        BrowserEvent::OperationCompletedWithErrors {
            message,
            retryable_locations,
            has_non_retryable_failures,
            blocker,
            report,
        } => {
            if let Some(tracked) = app.transfer.ops.take_tracked(Some(request_id)) {
                app.transfer.ops.dock.remove(tracked.op_id);
            }
            crate::trash::delete_error::background_completed_with_errors(
                app,
                request_id,
                crate::trash::delete_error::Failed {
                    message: outcome_detail(message, &report),
                    retryable: retryable_locations,
                    others_failed: has_non_retryable_failures,
                    blocker,
                },
            )
        }
        BrowserEvent::OperationCancelled {
            completed,
            failed,
            not_attempted,
            affected_locations,
            report,
        } => on_operation_cancelled(
            app,
            Some(request_id),
            CancelledOutcome {
                completed,
                failed,
                not_attempted,
                affected_locations,
                report,
            },
        ),
        BrowserEvent::OperationRefreshRequired { depths } => {
            app.browser.refresh_operation_columns(&depths);
            false
        }
        BrowserEvent::TransferReveal {
            destination,
            locations,
        } => {
            super::reveal::apply(app, destination, locations, tx);
            true
        }
        _ => false,
    }
}

fn cancelled_summary(completed: usize, failed: usize, not_attempted: usize) -> String {
    rust_i18n::t!(
        "%{results}.\n\nCompleted changes were not reverted.",
        results = capitalize_first(list([
            count("items_completed", completed),
            count("items_failed", failed),
            count("items_not_attempted", not_attempted),
        ]))
    )
    .into_owned()
}

fn display_name(location: &Location) -> String {
    shown_name(&location.file_name().unwrap_or_default())
}

fn rename_heading(cause: RenameCause, single: bool) -> String {
    tr(match (cause, single) {
        (RenameCause::Alias, true) => {
            "The destination can\u{2019}t tell this name apart from another"
        }
        (RenameCause::Alias, false) => "The destination can\u{2019}t tell these names apart",
        (RenameCause::Taken, true) => "This name was already taken",
        (RenameCause::Taken, false) => "These names were already taken",
        (RenameCause::Invalid, true) => "The destination doesn\u{2019}t allow this name",
        (RenameCause::Invalid, false) => "The destination doesn\u{2019}t allow these names",
        (RenameCause::TooLong, true) => "This name was too long for the destination",
        (RenameCause::TooLong, false) => "These names were too long for the destination",
    })
}

fn renamed_line(item: &RenamedItem) -> String {
    rust_i18n::t!(
        "“%{name}” was saved as “%{new_name}”",
        name = display_name(&item.requested),
        new_name = display_name(&item.saved_as)
    )
    .into_owned()
}

fn skipped_line(item: &SkippedItem) -> String {
    special_line(&display_name(&item.location), item.kind)
}

fn kept_changed_line(name: &str, folder: &str, in_trash: bool) -> String {
    if in_trash {
        rust_i18n::t!(
            "“%{name}” changed during the restore and was left in the Trash",
            name = name
        )
        .into_owned()
    } else {
        rust_i18n::t!(
            "“%{name}” changed during the move and was left in “%{folder}”",
            name = name,
            folder = folder
        )
        .into_owned()
    }
}

fn kept_still_open(name: &str, folder: &str, holder: &Option<Holder>) -> String {
    match holder {
        Some(Holder::Program(program)) => rust_i18n::t!(
            "“%{name}” was left in “%{folder}”, as a file in it is still open in %{program}",
            name = name,
            folder = folder,
            program = program
        )
        .into_owned(),
        Some(Holder::Strata) => rust_i18n::t!(
            "“%{name}” was left in “%{folder}”, as a file in it is still in use by Strata",
            name = name,
            folder = folder
        )
        .into_owned(),
        None => rust_i18n::t!(
            "“%{name}” was left in “%{folder}”, as a file in it is still open in another program",
            name = name,
            folder = folder
        )
        .into_owned(),
    }
}

fn kept_failure_line(name: &str, folder: &str, cause: &KeptCause) -> Option<String> {
    match cause {
        KeptCause::Undeletable(error) => Some(
            rust_i18n::t!(
                "Could not delete “%{name}”: %{error}",
                name = name,
                error = io_error_detail(&std::io::Error::from_raw_os_error(*error))
            )
            .into_owned(),
        ),
        KeptCause::Skipped(kind) => Some(special_line(name, *kind)),
        KeptCause::OriginalNotRemoved(error) => Some(
            rust_i18n::t!(
                "“%{name}” was replaced, but its original could not be removed from “%{kept}”: %{error}",
                name = name,
                kept = folder,
                error = error
            )
            .into_owned(),
        ),
        KeptCause::NameNotRestored { saved_as, error } => Some(
            rust_i18n::t!(
                "“%{new_name}” could not be renamed back to “%{name}”: %{error}",
                new_name = display_name(saved_as),
                name = name,
                error = error
            )
            .into_owned(),
        ),
        _ => None,
    }
}

fn kept_line(item: &KeptItem, in_trash: bool) -> String {
    let name = display_name(&item.location);
    let folder = item
        .location
        .parent()
        .map(|parent| display_name(&parent))
        .unwrap_or_default();
    if let Some(line) = kept_failure_line(&name, &folder, &item.cause) {
        return line;
    }
    match &item.cause {
        KeptCause::Changed => kept_changed_line(&name, &folder, in_trash),
        KeptCause::ReplacementChanged => rust_i18n::t!(
            "“%{name}” was left in the Trash, as what replaced it may have changed since",
            name = name
        )
        .into_owned(),
        KeptCause::CopyGone => rust_i18n::t!(
            "“%{name}” was left in “%{folder}”, as its copy was no longer where the move put it",
            name = name,
            folder = folder
        )
        .into_owned(),
        KeptCause::StillOpen(holder) => kept_still_open(&name, &folder, holder),
        _ => String::new(),
    }
}

fn special_line(name: &str, kind: SpecialKind) -> String {
    match kind {
        SpecialKind::Pipe => rust_i18n::t!("“%{name}” (named pipe)", name = name),
        SpecialKind::Socket => rust_i18n::t!("“%{name}” (socket)", name = name),
        SpecialKind::Device => rust_i18n::t!("“%{name}” (device file)", name = name),
        SpecialKind::Symlink => rust_i18n::t!("“%{name}” (symbolic link)", name = name),
    }
    .into_owned()
}

struct Lines {
    listed: Vec<String>,
    count: usize,
    note: Option<String>,
}

impl Lines {
    fn new() -> Self {
        Self {
            listed: Vec::new(),
            count: 0,
            note: None,
        }
    }

    fn of<T>(items: impl IntoIterator<Item = T>, line: impl Fn(T) -> String) -> Self {
        let mut lines = Self::new();
        for item in items {
            lines.push(|| line(item));
        }
        lines
    }

    fn push(&mut self, line: impl FnOnce() -> String) {
        if self.count < LISTED_ITEMS {
            self.listed.push(line());
        }
        self.count += 1;
    }
}

fn bullets(lines: &Lines) -> String {
    let mut text = lines
        .listed
        .iter()
        .map(|line| format!("• {line}"))
        .collect::<Vec<_>>()
        .join("\n\n");
    if lines.count > LISTED_ITEMS {
        text.push_str("\n\n");
        text.push_str(&count("more_items", lines.count - LISTED_ITEMS));
    }
    if let Some(note) = &lines.note {
        text.push_str("\n\n");
        text.push_str(note);
    }
    text
}

fn renamed_sections(renamed: &[RenamedItem]) -> Vec<(String, Lines)> {
    let mut sections = Vec::<(RenameCause, Lines)>::new();
    for item in renamed {
        let index = match sections.iter().position(|(cause, _)| *cause == item.cause) {
            Some(index) => index,
            None => {
                sections.push((item.cause, Lines::new()));
                sections.len() - 1
            }
        };
        sections[index].1.push(|| renamed_line(item));
    }
    sections
        .into_iter()
        .map(|(cause, lines)| (rename_heading(cause, lines.count == 1), lines))
        .collect()
}

fn sections(sections: Vec<(String, Lines)>) -> String {
    sections
        .into_iter()
        .map(|(heading, lines)| format!("{heading}\n\n{}", bullets(&lines)))
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn kept_undo_note(report: &TransferReport) -> Option<String> {
    if report.kept_out_of_undo.is_empty() {
        return None;
    }
    let left_out = Lines::of(&report.kept_out_of_undo, |item| quoted(&display_name(item)));
    let intro = tr(if report.kept_out_of_undo.len() == 1 {
        "Undo can\u{2019}t move this item back, as part of it stayed in its original folder."
    } else {
        "Undo can\u{2019}t move these items back, as part of each stayed in its original folder."
    });
    Some(format!("{intro}\n\n{}", bullets(&left_out)))
}

fn left_sections(report: &TransferReport) -> Vec<(String, Lines)> {
    let mut left = Vec::new();
    let (links, special): (Vec<_>, Vec<_>) = report
        .skipped
        .iter()
        .partition(|item| item.kind == SpecialKind::Symlink);
    for (skipped, one, several) in [
        (
            special,
            "This special file can\u{2019}t be copied and was left out",
            "These special files can\u{2019}t be copied and were left out",
        ),
        (
            links,
            "This symbolic link can\u{2019}t be stored at the destination and was left out",
            "These symbolic links can\u{2019}t be stored at the destination and were left out",
        ),
    ] {
        if !skipped.is_empty() {
            let heading = tr(if skipped.len() == 1 { one } else { several });
            left.push((heading, Lines::of(skipped, skipped_line)));
        }
    }
    for (kept, heading, in_trash) in [
        (&report.kept, "items_kept", false),
        (&report.kept_in_trash, "items_kept_in_trash", true),
    ] {
        if !kept.is_empty() {
            let mut lines = Lines::of(kept, |item| kept_line(item, in_trash));
            if !in_trash {
                lines.note = kept_undo_note(report);
            }
            left.push((count(heading, lines.count), lines));
        }
    }
    left
}

/// What a report has to tell, under its headings.
pub(crate) fn reported(report: &TransferReport) -> Option<String> {
    let mut reported = renamed_sections(&report.renamed);
    reported.extend(left_sections(report));
    (!reported.is_empty()).then(|| sections(reported))
}

pub(crate) fn outcome_detail(outcome: String, report: &TransferReport) -> String {
    match reported(report) {
        Some(reported) => format!("{outcome}\n\n{reported}"),
        None => outcome,
    }
}

pub(crate) fn present_report(app: &mut App, report: &TransferReport, tx: &mut Tx) -> bool {
    let mut renamed = renamed_sections(&report.renamed);
    let left = left_sections(report);
    if !left.is_empty() {
        renamed.extend(left);
        error_dialog::show(app, Error::partial_failure(sections(renamed)));
        return true;
    }
    let message = count("items_renamed", report.renamed.len());
    if renamed.len() > 1 {
        error_dialog::show(
            app,
            Error::information(
                message,
                tr("Names changed for different reasons"),
                sections(renamed),
            ),
        );
        return true;
    }
    let Some((heading, lines)) = renamed.pop() else {
        return false;
    };
    if let [line] = lines.listed.as_slice()
        && line.chars().count() <= NOTICE_CHARS
    {
        let notice = Notice::new(line.clone())
            .heading(heading)
            .joins()
            .shown_for(NOTICE_SECONDS);
        app.transfer.ops.dock.notice(notice, tx);
        return true;
    }
    error_dialog::show(app, Error::information(message, heading, bullets(&lines)));
    true
}

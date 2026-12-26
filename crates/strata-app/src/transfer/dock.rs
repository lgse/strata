// SPDX-License-Identifier: MIT

use std::collections::{HashMap, HashSet};

use rune::{El, Tx};
use strata_components::progress_dock::{
    Dock, DockIntent, DockView, OpId, OpSpec, Placement, Progress, ProgressDialog, REVEAL_DELAY,
    Sample, Transfer as TransferCounts, reveal_after,
};
use strata_core::{
    i18n::{count, integer, tr},
    model::Location,
};
use strata_fs::{
    app::{Browser, BrowserEvent, folder_destination_texts, trash_destination_texts},
    services::{OperationRequestId, PasswordFailure, TransferReport},
};
use strata_kit::icons::IconName;

#[cfg(test)]
pub(crate) use super::report::present_report;
use super::{
    report::{cancelled_summary, outcome_detail, present_report as present_transfer_report},
    send_to::{self, FinishedSendToCompletion, PendingSendToCompletion},
    words,
};
use crate::{
    App, archive,
    error_dialog::{self, Error},
    shell,
    slots::{Frame, TabKey},
};

type BgKey = (TabKey, OperationRequestId);
type NoticeAction = Box<dyn FnOnce(&mut App, &mut Tx)>;

#[derive(Clone)]
struct TrackedOp {
    op_id: OpId,
    tab: TabKey,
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
    foreground: HashMap<TabKey, TrackedOp>,
    background: HashMap<BgKey, TrackedOp>,
    preparing_owners: HashMap<OpId, TabKey>,
    preparing_dialogs: Vec<OpId>,
    preparing_handoffs: HashMap<BgKey, OpId>,
    pending_send_to: HashMap<BgKey, PendingSendToCompletion>,
    finished_send_to: HashMap<TabKey, FinishedSendToCompletion>,
    pre_docked: HashMap<BgKey, EarlyDock>,
    pub(super) just_docked: HashMap<TabKey, OperationRequestId>,
    pub(super) queued_cancels: Vec<OpId>,
    pub(super) notice_actions: HashMap<OpId, NoticeAction>,
}

impl Default for Ops {
    fn default() -> Self {
        let mut dock = Dock::new();
        dock.set_words(words::translated());
        Self {
            dock,
            next_id: 0,
            foreground: HashMap::new(),
            background: HashMap::new(),
            preparing_owners: HashMap::new(),
            preparing_dialogs: Vec::new(),
            preparing_handoffs: HashMap::new(),
            pending_send_to: HashMap::new(),
            finished_send_to: HashMap::new(),
            pre_docked: HashMap::new(),
            just_docked: HashMap::new(),
            queued_cancels: Vec::new(),
            notice_actions: HashMap::new(),
        }
    }
}

impl Ops {
    pub(super) fn set_pending_send_to(
        &mut self,
        tab: TabKey,
        request_id: OperationRequestId,
        completion: PendingSendToCompletion,
    ) {
        self.pending_send_to.insert((tab, request_id), completion);
    }

    fn take_pending_send_to(
        &mut self,
        tab: TabKey,
        request_id: OperationRequestId,
    ) -> Option<PendingSendToCompletion> {
        self.pending_send_to.remove(&(tab, request_id))
    }

    pub(super) fn set_preparing_handoff(
        &mut self,
        tab: TabKey,
        request_id: OperationRequestId,
        op_id: OpId,
    ) {
        self.preparing_handoffs.insert((tab, request_id), op_id);
    }

    fn take_preparing_handoff(
        &mut self,
        tab: TabKey,
        request_id: OperationRequestId,
    ) -> Option<OpId> {
        let op_id = self.preparing_handoffs.remove(&(tab, request_id))?;
        self.preparing_owners.remove(&op_id);
        self.preparing_dialogs.retain(|&id| id != op_id);
        Some(op_id)
    }

    pub(super) fn preparing_owner(&self, op_id: OpId) -> Option<TabKey> {
        self.preparing_owners.get(&op_id).copied()
    }

    pub(super) fn dismiss_preparing(&mut self, op_id: OpId) {
        self.preparing_owners.remove(&op_id);
        self.preparing_dialogs.retain(|&id| id != op_id);
        self.preparing_handoffs.retain(|_, &mut id| id != op_id);
        self.dock.remove(op_id);
    }

    pub(super) fn clear_tab(&mut self, tab: TabKey, preparing_ops: &[OpId]) {
        for &op_id in preparing_ops {
            self.dismiss_preparing(op_id);
        }
        let leftover: Vec<OpId> = self
            .preparing_owners
            .iter()
            .filter_map(|(&op_id, &owner)| (owner == tab).then_some(op_id))
            .collect();
        for op_id in leftover {
            self.dismiss_preparing(op_id);
        }
        self.preparing_handoffs
            .retain(|&(owner, _), _| owner != tab);
        self.pending_send_to.retain(|&(owner, _), _| owner != tab);
        self.finished_send_to.remove(&tab);
        self.pre_docked.retain(|&(owner, _), _| owner != tab);
        self.just_docked.remove(&tab);
        if let Some(fg) = self.foreground.remove(&tab) {
            self.dock.remove(fg.op_id);
        }
        let bg_keys: Vec<BgKey> = self
            .background
            .keys()
            .copied()
            .filter(|&(owner, _)| owner == tab)
            .collect();
        for key in bg_keys {
            if let Some(tracked) = self.background.remove(&key) {
                self.dock.remove(tracked.op_id);
            }
        }
    }

    pub(super) fn allocate_id(&mut self) -> OpId {
        self.next_id += 1;
        self.next_id
    }

    #[cfg(test)]
    pub(super) fn foreground_op_id(&self, tab: TabKey) -> Option<OpId> {
        self.foreground.get(&tab).map(|op| op.op_id)
    }

    #[cfg(test)]
    pub(super) fn dock_op_for_request(
        &self,
        tab: TabKey,
        request_id: OperationRequestId,
    ) -> Option<OpId> {
        self.background.get(&(tab, request_id)).map(|op| op.op_id)
    }

    fn is_open_dialog(&self, op_id: OpId) -> bool {
        self.dock.op(op_id).is_some_and(|op| {
            op.revealed() && op.spec.placement == Placement::Dialog && op.ended().is_none()
        })
    }

    pub(super) fn dialog_op_id(&self, active_tab: TabKey) -> Option<OpId> {
        if let Some(fg) = self.foreground.get(&active_tab)
            && self.is_open_dialog(fg.op_id)
        {
            return Some(fg.op_id);
        }
        if let Some(fg) = self
            .foreground
            .values()
            .find(|fg| self.is_open_dialog(fg.op_id))
        {
            return Some(fg.op_id);
        }
        self.preparing_dialogs
            .iter()
            .copied()
            .find(|&op_id| self.is_open_dialog(op_id))
    }

    pub(super) fn dialog_holds_keyboard(&self, active_tab: TabKey) -> bool {
        self.dialog_op_id(active_tab).is_some()
    }

    fn target_for_op(&self, op_id: OpId) -> Option<(TabKey, Option<OperationRequestId>)> {
        if let Some(fg) = self.foreground.values().find(|fg| fg.op_id == op_id) {
            return Some((fg.tab, fg.request_id));
        }
        self.background
            .iter()
            .find_map(|(&(tab, req_id), tracked)| {
                (tracked.op_id == op_id).then_some((tab, Some(req_id)))
            })
    }

    fn tracked_mut(
        &mut self,
        tab: TabKey,
        bg: Option<OperationRequestId>,
    ) -> Option<&mut TrackedOp> {
        if let Some(req_id) = bg {
            return self.background.get_mut(&(tab, req_id));
        }
        if self.foreground.contains_key(&tab) {
            return self.foreground.get_mut(&tab);
        }
        self.just_docked
            .get(&tab)
            .copied()
            .and_then(|req_id| self.background.get_mut(&(tab, req_id)))
    }

    fn take_tracked(&mut self, tab: TabKey, bg: Option<OperationRequestId>) -> Option<TrackedOp> {
        if let Some(req_id) = bg {
            if self.just_docked.get(&tab) == Some(&req_id) {
                self.just_docked.remove(&tab);
            }
            return self.background.remove(&(tab, req_id));
        }
        if let Some(fg) = self.foreground.remove(&tab) {
            return Some(fg);
        }
        let req_id = self.just_docked.remove(&tab)?;
        self.background.remove(&(tab, req_id))
    }

    fn set_just_docked(&mut self, tab: TabKey, docked: Option<OperationRequestId>) {
        match docked {
            Some(req_id) => {
                self.just_docked.insert(tab, req_id);
            }
            None => {
                self.just_docked.remove(&tab);
            }
        }
    }

    fn take_pre_docked(&mut self, tab: TabKey, request_id: OperationRequestId) -> bool {
        self.pre_docked.remove(&(tab, request_id)).is_some()
    }

    pub(super) fn promote_foreground_to_background(
        &mut self,
        tab: TabKey,
        request_id: OperationRequestId,
        early: EarlyDock,
    ) {
        let Some(mut tracked) = self
            .foreground
            .get(&tab)
            .is_some_and(|op| op.request_id == Some(request_id))
            .then(|| self.foreground.remove(&tab))
            .flatten()
        else {
            // The matching `*_Started` event has not drained yet; remember that this op
            // was already docked so `on_*_started` still tracks it in `background` even
            // if it finishes before `*_Started` runs.
            self.pre_docked.insert((tab, request_id), early);
            return;
        };
        tracked.docked = true;
        self.dock.set_placement(tracked.op_id, Placement::Dock);
        self.background.insert((tab, request_id), tracked);
        self.set_just_docked(tab, Some(request_id));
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

/// What a card says about an operation, read before docking clears it from the browser.
pub(super) struct EarlyDock {
    info: String,
    destination: String,
    destination_description: String,
}

impl EarlyDock {
    pub(super) fn capture(browser: &Browser) -> Self {
        Self {
            info: browser.operation_description(),
            destination: browser.operation_destination_label(),
            destination_description: browser.operation_destination_description(),
        }
    }

    /// A compression docked before its worker reported the start.
    fn compression(self, request_id: OperationRequestId, total: usize) -> StartedArchive {
        StartedArchive {
            total,
            compressing: true,
            info: self.info,
            destination: self.destination,
            destination_description: self.destination_description,
            request_id: Some(request_id),
            backgroundable: Some(request_id),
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
    let mut dock = DockView::new(
        "dock",
        |app: &App| &app.progress_dock.ops.dock,
        |app: &mut App| &mut app.progress_dock.ops.dock,
    )
    .on_intent(on_dock_intent);
    if let Some(focus) = shell::view_focus(app) {
        dock = dock.return_focus(focus);
    }
    dock.build(app, &app.look, frame.layer);
    None
}

pub(super) fn build_dialog(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let op_id = app
        .progress_dock
        .ops
        .dialog_op_id(shell::tabs::shown_tab(app))?;
    let mut dialog = ProgressDialog::new(
        "progress",
        |app: &App| &app.progress_dock.ops.dock,
        |app: &mut App| &mut app.progress_dock.ops.dock,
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

pub(super) fn on_dock_intent(app: &mut App, intent: DockIntent, tx: &mut Tx) {
    match intent {
        DockIntent::Cancel(op_id) => {
            cancel_op(app, op_id);
            restore_listing_focus(app, op_id, tx);
        }
        DockIntent::Action(op_id) => {
            if let Some(action) = app.progress_dock.ops.notice_actions.remove(&op_id) {
                action(app, tx);
            }
            restore_listing_focus(app, op_id, tx);
        }
        DockIntent::Dismissed(op_id) => {
            app.progress_dock.ops.notice_actions.remove(&op_id);
            restore_listing_focus(app, op_id, tx);
        }
    }
}

fn restore_listing_focus(app: &App, op_id: OpId, tx: &mut Tx) {
    if shell::modal_open(app) {
        return;
    }
    let card_key = format!("dock-card-{op_id}");
    if !tx.focus_within(&card_key) {
        return;
    }
    if let Some(view) = shell::view_focus(app) {
        tx.return_focus(view, tx.focus_visible() || tx.by_keys());
    }
}

fn on_dialog_intent(app: &mut App, intent: DockIntent) {
    if let DockIntent::Cancel(op_id) = intent
        && !super::cancel_preparing(app, op_id)
    {
        app.progress_dock.ops.queued_cancels.push(op_id);
    }
}

pub(super) fn cancel_op(app: &mut App, op_id: OpId) {
    if super::cancel_preparing(app, op_id) {
        return;
    }
    let Some((tab, request_id)) = app.progress_dock.ops.target_for_op(op_id) else {
        return;
    };
    let Some(browser) = shell::tabs::tab_browser(app, tab).cloned() else {
        return;
    };
    match request_id {
        Some(request_id) => browser.cancel_operation(request_id),
        None => browser.cancel_file_operation(),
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

pub(crate) struct PreparingRow {
    info: String,
    destination_description: String,
    destination_label: String,
}

impl PreparingRow {
    pub(crate) fn for_folder(info: String, destination: &Location) -> Self {
        let (destination_description, destination_label) = folder_destination_texts(destination);
        Self {
            info,
            destination_description,
            destination_label,
        }
    }

    pub(crate) fn for_trash(info: String) -> Self {
        let (destination_description, destination_label) = trash_destination_texts();
        Self {
            info,
            destination_description,
            destination_label,
        }
    }
}

pub(super) enum PreparingKind {
    Transfer { moving: bool },
    Replay,
}

pub(super) fn start_preparing(
    ops: &mut Ops,
    tab: TabKey,
    kind: PreparingKind,
    row: PreparingRow,
) -> OpId {
    let (moving, placement) = match kind {
        PreparingKind::Transfer { moving } => (moving, Placement::Dock),
        PreparingKind::Replay => (true, Placement::Dialog),
    };
    let op_id = ops.allocate_id();
    let spec = transfer_op_spec(TransferSpec {
        moving,
        info: row.info,
        destination: row.destination_label,
        destination_description: row.destination_description,
        placement,
        reveal_after: REVEAL_DELAY,
    });
    ops.preparing_owners.insert(op_id, tab);
    if placement == Placement::Dialog {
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

pub(super) fn on_transfer_started(app: &mut App, tab: TabKey, start: StartedTransfer, tx: &mut Tx) {
    let Some(browser) = shell::tabs::tab_browser(app, tab).cloned() else {
        return;
    };
    if let Some(previous) = app.progress_dock.ops.foreground.remove(&tab) {
        app.progress_dock.ops.dock.remove(previous.op_id);
        crate::motion::discard_for_op(app, tab, previous.request_id);
    }
    let pre_docked = start
        .backgroundable
        .filter(|req_id| app.progress_dock.ops.take_pre_docked(tab, *req_id));
    let docked = pre_docked.or_else(|| {
        start.backgroundable.filter(|req_id| {
            browser.background_file_operation(*req_id) || browser.is_background_operation(*req_id)
        })
    });
    app.progress_dock.ops.set_just_docked(tab, docked);
    let placement = if docked.is_some() || start.moving {
        Placement::Dock
    } else {
        Placement::Dialog
    };
    if placement == Placement::Dock {
        super::chosen::forget_navigation(app, tab);
    }
    let request_id = docked.or(start.request_id);
    let handoff =
        request_id.and_then(|req_id| app.progress_dock.ops.take_preparing_handoff(tab, req_id));
    let handoff_revealed = handoff.is_some_and(|prep_id| {
        app.progress_dock
            .ops
            .dock
            .op(prep_id)
            .is_some_and(|op| op.revealed())
    });
    let op_id = handoff.unwrap_or_else(|| app.progress_dock.ops.allocate_id());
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

    let send_to =
        request_id.and_then(|req_id| app.progress_dock.ops.take_pending_send_to(tab, req_id));
    if docked.is_none() {
        app.progress_dock.ops.finished_send_to.remove(&tab);
    }
    let counts = TransferCounts {
        total_items: start.total,
        ..Default::default()
    };
    let tracked = TrackedOp {
        op_id,
        tab,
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
            app.progress_dock
                .ops
                .background
                .insert((tab, req_id), tracked);
        }
        None => {
            app.progress_dock.ops.foreground.insert(tab, tracked);
        }
    }
    let now = tx.clock();
    app.progress_dock.ops.dock.start(op_id, spec, tx);
    app.progress_dock
        .ops
        .dock
        .progress(op_id, Sample::new(Progress::Transfer(counts)), now, tx);
}

pub(super) fn on_transfer_progress(
    app: &mut App,
    tab: TabKey,
    bg: Option<OperationRequestId>,
    update: ProgressUpdate,
    tx: &mut Tx,
) -> bool {
    let now = tx.clock();
    let Some(tracked) = app.progress_dock.ops.tracked_mut(tab, bg) else {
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
    app.progress_dock.ops.dock.progress(op_id, sample, now, tx)
}

pub(super) fn on_flushing(
    app: &mut App,
    tab: TabKey,
    bg: Option<OperationRequestId>,
    tx: &mut Tx,
) -> bool {
    let now = tx.clock();
    let Some(tracked) = app.progress_dock.ops.tracked_mut(tab, bg) else {
        return false;
    };
    tracked.flushing = true;
    let op_id = tracked.op_id;
    let sample =
        Sample::new(Progress::Transfer(tracked.last_transfer)).busy(tr("Writing to device…"));
    app.progress_dock.ops.dock.progress(op_id, sample, now, tx)
}

pub(super) fn on_transfer_finished(app: &mut App, tab: TabKey, bg: Option<OperationRequestId>) {
    if bg.is_none()
        && let Some(fg) = app.progress_dock.ops.foreground.remove(&tab)
    {
        if let Some(completion) = fg.send_to {
            let progress_shown = app
                .progress_dock
                .ops
                .dock
                .op(fg.op_id)
                .is_some_and(|op| op.revealed());
            app.progress_dock.ops.finished_send_to.insert(
                tab,
                FinishedSendToCompletion {
                    completion,
                    progress_shown,
                },
            );
        }
        app.progress_dock.ops.dock.remove(fg.op_id);
    }
}

pub(super) fn on_transfer_completed(
    app: &mut App,
    tab: TabKey,
    bg: Option<OperationRequestId>,
    tx: &mut Tx,
) -> bool {
    if bg.is_none() {
        if tab == shell::tabs::shown_tab(app) {
            super::chosen::navigate_if_unrevealed(app, tab);
        } else {
            shell::tabs::later_for(app, tab).then(move |app, _| {
                super::chosen::navigate_if_unrevealed(app, tab);
                true
            });
        }
        if let Some(finished) = app.progress_dock.ops.finished_send_to.remove(&tab)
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
    let Some(tracked) = app.progress_dock.ops.take_tracked(tab, bg) else {
        return false;
    };
    let progress_shown = app
        .progress_dock
        .ops
        .dock
        .op(tracked.op_id)
        .is_some_and(|op| op.revealed());
    let completed = app
        .progress_dock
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

pub(super) fn on_archive_started(app: &mut App, tab: TabKey, start: StartedArchive, tx: &mut Tx) {
    let Some(browser) = shell::tabs::tab_browser(app, tab).cloned() else {
        return;
    };
    let batch = archive::batch_position(app, tab).filter(|_| !start.compressing);
    let previous = app
        .progress_dock
        .ops
        .foreground
        .remove(&tab)
        .map(|op| op.op_id);
    // A batch's next archive takes over the progress its last one left up.
    let kept = previous.filter(|_| batch.is_some());
    if let Some(replaced) = previous.filter(|_| kept.is_none()) {
        app.progress_dock.ops.dock.remove(replaced);
    }
    let pre_docked = start
        .backgroundable
        .filter(|req_id| app.progress_dock.ops.take_pre_docked(tab, *req_id));
    let docked = pre_docked.or_else(|| {
        start.backgroundable.filter(|req_id| {
            browser.background_file_operation(*req_id) || browser.is_background_operation(*req_id)
        })
    });
    app.progress_dock.ops.set_just_docked(tab, docked);
    let op_id = kept.unwrap_or_else(|| app.progress_dock.ops.allocate_id());
    let title = extraction_title(batch);
    let card = ArchiveCard {
        start,
        op_id,
        docked,
        title,
    };
    track_archive(app, tab, card, tx);
}

struct ArchiveCard {
    start: StartedArchive,
    op_id: OpId,
    docked: Option<OperationRequestId>,
    title: String,
}

/// The start of a compression whose card early docking held back: its worker reports it only
/// after the browser has let the operation go.
fn on_early_docked_compression(app: &mut App, tab: TabKey, start: StartedArchive, tx: &mut Tx) {
    let card = ArchiveCard {
        op_id: app.progress_dock.ops.allocate_id(),
        docked: start.request_id,
        title: String::new(),
        start,
    };
    track_archive(app, tab, card, tx);
}

fn track_archive(app: &mut App, tab: TabKey, card: ArchiveCard, tx: &mut Tx) {
    let ArchiveCard {
        start,
        op_id,
        docked,
        title: extraction,
    } = card;
    let archive_destination = docked.and_then(|_| archive::take_pending_destination(app, tab));
    let (title, cancel_label, placement) = if start.compressing {
        (
            tr("Compressing items"),
            tr("Cancel compressing"),
            Placement::Dock,
        )
    } else {
        (
            extraction,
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
        tab,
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
            app.progress_dock
                .ops
                .background
                .insert((tab, req_id), tracked);
        }
        None => {
            app.progress_dock.ops.foreground.insert(tab, tracked);
        }
    }
    let now = tx.clock();
    let sample = archive_sample(0, start.total, start.compressing);
    app.progress_dock.ops.dock.start(op_id, spec, tx);
    app.progress_dock.ops.dock.progress(op_id, sample, now, tx);
}

pub(super) fn on_archive_progress(
    app: &mut App,
    tab: TabKey,
    bg: Option<OperationRequestId>,
    (completed, total): (usize, usize),
    tx: &mut Tx,
) -> bool {
    let now = tx.clock();
    let Some(tracked) = app.progress_dock.ops.tracked_mut(tab, bg) else {
        return false;
    };
    let op_id = tracked.op_id;
    let sample = archive_sample(completed, total, tracked.compressing);
    app.progress_dock.ops.dock.progress(op_id, sample, now, tx)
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
pub(super) fn on_removal_started(app: &mut App, tab: TabKey, start: StartedRemoval, tx: &mut Tx) {
    let Some(browser) = shell::tabs::tab_browser(app, tab).cloned() else {
        return;
    };
    if let Some(previous) = app.progress_dock.ops.foreground.remove(&tab) {
        app.progress_dock.ops.dock.remove(previous.op_id);
        crate::motion::discard_for_op(app, tab, previous.request_id);
    }
    // No longer the browser's own: docked by someone else, or over before this ran.
    let pre_docked = start
        .backgroundable
        .filter(|req_id| app.progress_dock.ops.take_pre_docked(tab, *req_id));
    let backgrounded = start
        .backgroundable
        .filter(|req_id| browser.background_file_operation(*req_id));
    if let Some(req_id) = backgrounded {
        crate::trash::dock_trashing(app, tab, req_id);
    }
    let docked = pre_docked.or(backgrounded).or_else(|| {
        start
            .backgroundable
            .filter(|req_id| !browser.is_current_operation(*req_id))
    });
    app.progress_dock.ops.set_just_docked(tab, docked);
    let op_id = app.progress_dock.ops.allocate_id();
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
    let request_id = docked.or(start.request_id);
    let tracked = TrackedOp {
        op_id,
        tab,
        request_id,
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
            app.progress_dock
                .ops
                .background
                .insert((tab, req_id), tracked);
        }
        None => {
            app.progress_dock.ops.foreground.insert(tab, tracked);
        }
    }
    let now = tx.clock();
    app.progress_dock.ops.dock.start(op_id, spec, tx);
    let sample = removal_sample(0, start.total);
    app.progress_dock.ops.dock.progress(op_id, sample, now, tx);
    if app
        .progress_dock
        .ops
        .dock
        .op(op_id)
        .is_some_and(|op| op.revealed())
    {
        crate::motion::discard_for_op(app, tab, request_id);
    }
}

/// Discards prepared animations for any tracked operation whose progress card/dialog has revealed.
pub(super) fn discard_revealed_animations(app: &mut App) {
    let ops = &app.progress_dock.ops;
    let revealed: Vec<(TabKey, Option<OperationRequestId>)> = ops
        .foreground
        .values()
        .chain(ops.background.values())
        .filter(|tracked| ops.dock.op(tracked.op_id).is_some_and(|op| op.revealed()))
        .map(|tracked| (tracked.tab, tracked.request_id))
        .collect();
    for (tab, request_id) in revealed {
        crate::motion::discard_for_op(app, tab, request_id);
    }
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
    tab: TabKey,
    bg: Option<OperationRequestId>,
    (completed, total): (usize, usize),
    tx: &mut Tx,
) -> bool {
    let now = tx.clock();
    let Some(tracked) = app.progress_dock.ops.tracked_mut(tab, bg) else {
        return false;
    };
    tracked.total_items = total;
    let op_id = tracked.op_id;
    let sample = removal_sample(completed, total);
    app.progress_dock.ops.dock.progress(op_id, sample, now, tx)
}

/// A single item stays at 0% until it is gone, so pulse and show the entries removed
/// instead. With several items the item count already carries the progress.
pub(super) fn on_deletion_entries_removed(
    app: &mut App,
    tab: TabKey,
    bg: Option<OperationRequestId>,
    removed: usize,
    tx: &mut Tx,
) -> bool {
    let now = tx.clock();
    let Some(tracked) = app.progress_dock.ops.tracked_mut(tab, bg) else {
        return false;
    };
    if tracked.restoring || tracked.total_items > 1 {
        return false;
    }
    let op_id = tracked.op_id;
    if app
        .progress_dock
        .ops
        .dock
        .op(op_id)
        .is_none_or(|op| !op.running())
    {
        return false;
    }
    let status = rust_i18n::t!("%{items} deleted", items = count("items", removed)).into_owned();
    let sample = Sample::new(Progress::Count(removed)).status(status);
    app.progress_dock.ops.dock.progress(op_id, sample, now, tx)
}

/// A failure or a cancellation has taken the job down already when it reported one.
pub(super) fn on_removal_finished(
    app: &mut App,
    tab: TabKey,
    bg: Option<OperationRequestId>,
    succeeded: bool,
    tx: &mut Tx,
) -> bool {
    if succeeded && let Some(req_id) = bg {
        crate::trash::forget_docked_trashing(app, tab, req_id);
    }
    let tracked = app.progress_dock.ops.take_tracked(tab, bg);
    let request_id = bg.or_else(|| tracked.as_ref().and_then(|op| op.request_id));
    let revealed = tracked.as_ref().is_some_and(|op| {
        app.progress_dock
            .ops
            .dock
            .op(op.op_id)
            .is_some_and(|shown| shown.revealed())
    });
    let motion_changed =
        crate::motion::on_removal_finished(app, tab, request_id, succeeded, revealed, tx);
    let Some(tracked) = tracked else {
        return motion_changed;
    };
    if succeeded && tracked.docked && !tracked.restoring {
        return app
            .progress_dock
            .ops
            .dock
            .complete(tracked.op_id, tr("Deletion complete"), tx)
            || motion_changed;
    }
    app.progress_dock.ops.dock.remove(tracked.op_id);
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

fn clear_tab_transfer_follow_ups(app: &mut App, tab: TabKey) {
    shell::tabs::with_tab_transfer(app, tab, |_, transfer| {
        transfer.pending_reveal = None;
        transfer.pending_navigate = None;
    });
}

/// Takes down a foreground operation's progress, unless a batch's next archive continues it.
fn release_foreground(app: &mut App, tab: TabKey, tracked: Option<TrackedOp>) {
    let Some(tracked) = tracked else {
        return;
    };
    if archive::batch_extracting(app, tab) {
        app.progress_dock.ops.foreground.insert(tab, tracked);
    } else {
        app.progress_dock.ops.dock.remove(tracked.op_id);
    }
}

pub(super) fn on_archive_completed(
    app: &mut App,
    tab: TabKey,
    bg: Option<OperationRequestId>,
    end: ArchiveEnd,
    tx: &mut Tx,
) -> bool {
    let ArchiveEnd {
        select_name,
        cancelled,
    } = end;
    let tracked = app.progress_dock.ops.take_tracked(tab, bg);
    let from_background = bg.is_some() || tracked.as_ref().is_some_and(|op| op.docked);
    if from_background {
        let Some(tracked) = tracked else {
            return false;
        };
        let completed =
            app.progress_dock
                .ops
                .dock
                .complete(tracked.op_id, tr("Compression complete"), tx);
        let revealed = if tab == shell::tabs::shown_tab(app) {
            archive::on_background_completed(app, tracked.archive_destination, select_name, tx)
        } else {
            if !select_name.is_empty()
                && let Some(destination) = tracked.archive_destination
            {
                shell::tabs::later_for(app, tab).then(move |app, tx| {
                    archive::on_background_completed(app, Some(destination), select_name, tx)
                });
            }
            false
        };
        return completed || revealed;
    }
    if tab == shell::tabs::shown_tab(app) {
        archive::on_completed(app, select_name, cancelled, tx);
        release_foreground(app, tab, tracked);
    } else {
        if let Some(tracked) = tracked {
            app.progress_dock.ops.dock.remove(tracked.op_id);
        }
        shell::tabs::later_for(app, tab).then(move |app, tx| {
            archive::on_completed(app, select_name, cancelled, tx);
            true
        });
    }
    true
}

pub(super) fn on_items_reported(
    app: &mut App,
    tab: TabKey,
    bg: Option<OperationRequestId>,
    report: &TransferReport,
    tx: &mut Tx,
) -> bool {
    if bg.is_none() && archive::defer_report(app, tab, report) {
        return false;
    }
    present_transfer_report(app, report, tx)
}

pub(super) fn on_operation_failed(
    app: &mut App,
    tab: TabKey,
    bg: Option<OperationRequestId>,
    outcome: FailedOutcome,
    tx: &mut Tx,
) -> bool {
    if let Some(req_id) = bg {
        crate::trash::forget_docked_trashing(app, tab, req_id);
    }
    let tracked = app.progress_dock.ops.take_tracked(tab, bg);
    let request_id = bg.or_else(|| tracked.as_ref().and_then(|op| op.request_id));
    crate::motion::discard_for_op(app, tab, request_id);
    let from_background = bg.is_some() || tracked.as_ref().is_some_and(|op| op.docked);
    let detail = outcome_detail(outcome.message, &outcome.report);
    if from_background {
        if let Some(tracked) = tracked {
            app.progress_dock.ops.dock.remove(tracked.op_id);
        }
    } else if handle_foreground_failure(app, tab, tracked, outcome.password_failure, &detail, tx) {
        return true;
    }
    error_dialog::show(app, Error::new(tr("Unable to complete operation"), detail));
    true
}

fn handle_foreground_failure(
    app: &mut App,
    tab: TabKey,
    tracked: Option<TrackedOp>,
    password_failure: Option<PasswordFailure>,
    detail: &str,
    tx: &mut Tx,
) -> bool {
    clear_tab_transfer_follow_ups(app, tab);
    app.progress_dock.ops.finished_send_to.remove(&tab);
    if tab == shell::tabs::shown_tab(app) {
        let handled = archive::on_operation_failed(app, password_failure, detail, tx);
        release_foreground(app, tab, tracked);
        return handled;
    }
    if let Some(tracked) = tracked {
        app.progress_dock.ops.dock.remove(tracked.op_id);
    }
    if !archive::has_foreground_follow_up(app, tab) {
        let _ = archive::abandon_follow_ups(app, tab);
        return false;
    }
    let detail = detail.to_owned();
    shell::tabs::later_for(app, tab).then(move |app, tx| {
        if !archive::on_operation_failed(app, password_failure, &detail, tx) {
            error_dialog::show(app, Error::new(tr("Unable to complete operation"), detail));
        }
        true
    });
    true
}

pub(super) fn on_operation_completed_with_errors(app: &mut App, tab: TabKey) -> bool {
    clear_tab_transfer_follow_ups(app, tab);
    app.progress_dock.ops.finished_send_to.remove(&tab);
    if let Some(tracked) = app.progress_dock.ops.take_tracked(tab, None) {
        let _ = crate::motion::discard_for_op(app, tab, tracked.request_id);
        app.progress_dock.ops.dock.remove(tracked.op_id);
        return true;
    }
    false
}

pub(super) fn on_operation_cancelled(
    app: &mut App,
    tab: TabKey,
    bg: Option<OperationRequestId>,
    outcome: CancelledOutcome,
) -> bool {
    if let Some(req_id) = bg {
        crate::trash::forget_docked_trashing(app, tab, req_id);
    }
    let tracked = app.progress_dock.ops.take_tracked(tab, bg);
    let request_id = bg.or_else(|| tracked.as_ref().and_then(|op| op.request_id));
    crate::motion::discard_for_op(app, tab, request_id);
    let from_background = bg.is_some() || tracked.as_ref().is_some_and(|op| op.docked);
    let mut earlier = None;
    if !from_background {
        clear_tab_transfer_follow_ups(app, tab);
        app.progress_dock.ops.finished_send_to.remove(&tab);
        earlier = archive::abandon_follow_ups(app, tab);
    }
    if let Some(tracked) = tracked {
        app.progress_dock.ops.dock.remove(tracked.op_id);
    }
    if let Some(browser) = shell::tabs::tab_browser(app, tab).cloned() {
        browser.refresh_after_cancellation(&outcome.affected_locations);
    }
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
    tab: TabKey,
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
            tab,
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
        BrowserEvent::FlushingToDevice => on_flushing(app, tab, Some(request_id), tx),
        BrowserEvent::ArchiveStarted { total } => {
            let early = app.progress_dock.ops.pre_docked.remove(&(tab, request_id));
            match early {
                Some(early) => {
                    let start = early.compression(request_id, total);
                    on_early_docked_compression(app, tab, start, tx);
                    true
                }
                None => on_archive_progress(app, tab, Some(request_id), (0, total), tx),
            }
        }
        BrowserEvent::ArchiveProgress { completed, total } => {
            on_archive_progress(app, tab, Some(request_id), (completed, total), tx)
        }
        BrowserEvent::ArchiveCompleted { .. } => {
            on_archive_completed(app, tab, Some(request_id), ArchiveEnd::of(&event), tx)
        }
        BrowserEvent::TransferFinished { .. } => {
            on_transfer_finished(app, tab, Some(request_id));
            true
        }
        BrowserEvent::TransferCompleted => on_transfer_completed(app, tab, Some(request_id), tx),
        BrowserEvent::ItemsReported { report } => {
            on_items_reported(app, tab, Some(request_id), &report, tx)
        }
        BrowserEvent::DeletionProgress { completed, total }
        | BrowserEvent::RestorationProgress { completed, total } => {
            on_removal_progress(app, tab, Some(request_id), (completed, total), tx)
        }
        BrowserEvent::DeletionEntriesRemoved { removed } => {
            on_deletion_entries_removed(app, tab, Some(request_id), removed, tx)
        }
        BrowserEvent::DeletionFinished { succeeded }
        | BrowserEvent::RestorationFinished { succeeded, .. } => {
            on_removal_finished(app, tab, Some(request_id), succeeded, tx)
        }
        other => on_background_outcome(app, tab, request_id, other, tx),
    }
}

fn on_background_outcome(
    app: &mut App,
    tab: TabKey,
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
            tab,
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
            if let Some(tracked) = app.progress_dock.ops.take_tracked(tab, Some(request_id)) {
                app.progress_dock.ops.dock.remove(tracked.op_id);
            }
            let motion_changed = crate::motion::discard_for_op(app, tab, Some(request_id));
            let shown = crate::trash::delete_error::background_completed_with_errors(
                app,
                tab,
                request_id,
                crate::trash::delete_error::Failed {
                    message: outcome_detail(message, &report),
                    retryable: retryable_locations,
                    others_failed: has_non_retryable_failures,
                    blocker,
                },
            );
            shown || motion_changed
        }
        BrowserEvent::OperationCancelled {
            completed,
            failed,
            not_attempted,
            affected_locations,
            report,
        } => on_operation_cancelled(
            app,
            tab,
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
            if let Some(browser) = shell::tabs::tab_browser(app, tab).cloned() {
                browser.refresh_operation_columns(&depths);
            }
            false
        }
        _ => false,
    }
}

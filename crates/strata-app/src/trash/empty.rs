// SPDX-License-Identifier: MIT

use std::{cell::Cell, rc::Rc, time::Instant};

use gio::prelude::*;
use rune::Tx;
use strata_components::{
    dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone},
    progress_dock::{Dock, DockIntent, OpId, OpSpec, Placement, Progress, ProgressDialog, Sample},
};
use strata_core::{
    i18n::{count, file_size, tr},
    model::Location,
};
use strata_fs::adapters::{
    directory_summary::{DirectorySummary, summarize_directory},
    gio_file_for_location,
    trash::{EmptyTrashOutcome, empty_trash},
};
use strata_kit::icons::IconName;

use super::sizes::item_count_label;
use crate::{
    App,
    commands::{Call, Outcome},
    error_dialog::{self, Error},
    shell,
    slots::{Frame, Later, TabKey},
};

pub(crate) fn root() -> Location {
    #[cfg(test)]
    if let Some(folder) = TEST_ROOT.with(|root| root.borrow().clone()) {
        return Location::local(folder);
    }
    Location::uri("trash:///")
}

#[cfg(test)]
thread_local! {
    static TEST_ROOT: std::cell::RefCell<Option<std::path::PathBuf>> =
        const { std::cell::RefCell::new(None) };
    static TEST_MEASURE_DELAY: Cell<Option<std::time::Duration>> = const { Cell::new(None) };
    static TEST_EMPTY_DELAY: Cell<Option<std::time::Duration>> = const { Cell::new(None) };
}

/// Points [`root`] at `folder` for this test.
#[cfg(test)]
pub(crate) fn use_test_root(folder: &std::path::Path) {
    TEST_ROOT.with(|root| root.replace(Some(folder.to_owned())));
}

/// Delays finishing Trash measurement in tests that exercise `Phase::Measuring`.
#[cfg(test)]
pub(crate) fn set_test_measure_delay(delay: Option<std::time::Duration>) {
    TEST_MEASURE_DELAY.with(|slot| slot.set(delay));
}

/// Delays starting `empty_trash` in tests that exercise progress, re-entry, cancel, or close guards.
#[cfg(test)]
pub(crate) fn set_test_empty_delay(delay: Option<std::time::Duration>) {
    TEST_EMPTY_DELAY.with(|slot| slot.set(delay));
}

/// What the confirmation dialog shows.
#[derive(Clone, Debug, PartialEq)]
enum Phase {
    Measuring,
    Confirm { subtitle: String },
}

pub(super) struct Dialog {
    phase: Phase,
    generation: u64,
}

struct EmptyingOp {
    op_id: OpId,
    trash: Location,
    cancellable: gio::Cancellable,
    task: glib::JoinHandle<()>,
}

/// The part's share of Empty Trash.
pub(super) struct Empty {
    /// The confirmation dialog, kept after it closes for its closing motion.
    dialog: Option<Dialog>,
    pub(super) open: bool,
    /// The walk of the Trash, which stops when the dialog closes.
    measuring: Option<glib::JoinHandle<()>>,
    generations: u64,
    /// The generation whose Empty Trash was pressed, for the part's next `poll`.
    pub(super) confirmed: Option<u64>,
    /// The active deletion pass, if one is running.
    emptying: Option<EmptyingOp>,
    /// Shared active counter (`0` or `1`) read by sibling-window close guards.
    running_count: Rc<Cell<usize>>,
    /// Drives the blocking `"Emptying Trash"` [`ProgressDialog`].
    progress: Dock,
    /// Cancel intent queued from the progress dialog handler for the next `poll`.
    cancel_requested: Option<OpId>,
    #[cfg(test)]
    observed_progress: Vec<String>,
}

impl Empty {
    pub(super) fn new() -> Self {
        let mut progress = Dock::new();
        progress.set_words(crate::transfer::progress_words());
        Self {
            dialog: None,
            open: false,
            measuring: None,
            generations: 0,
            confirmed: None,
            emptying: None,
            running_count: Rc::new(Cell::new(0)),
            progress,
            cancel_requested: None,
            #[cfg(test)]
            observed_progress: Vec::new(),
        }
    }

    pub(super) fn is_running(&self) -> bool {
        self.emptying.is_some() || self.confirmed.is_some()
    }

    pub(super) fn running_count(&self) -> &Rc<Cell<usize>> {
        &self.running_count
    }

    fn sync_running_count(&self) {
        self.running_count.set(usize::from(self.is_running()));
    }

    fn dialog_open(&self) -> bool {
        self.emptying.as_ref().is_some_and(|op| {
            self.progress.op(op.op_id).is_some_and(|shown| {
                shown.revealed()
                    && shown.spec.placement == Placement::Dialog
                    && shown.ended().is_none()
            })
        })
    }
}

impl Drop for Empty {
    fn drop(&mut self) {
        if let Some(task) = self.measuring.take() {
            task.abort();
        }
        if let Some(op) = self.emptying.take() {
            op.cancellable.cancel();
            op.task.abort();
        }
        self.confirmed = None;
        self.running_count.set(0);
    }
}

pub(crate) fn is_running(app: &App) -> bool {
    app.trash.is_emptying()
}

pub(crate) fn dialog_open(app: &App) -> bool {
    app.trash.empty.dialog_open()
}

pub(super) fn run(app: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    if app.trash.open
        || app.trash.empty.open
        || app.trash.empty.is_running()
        || app.trash.restore.open
        || app.trash.restore.is_confirmed()
        || listed_empty(app)
    {
        return Outcome::Ran;
    }
    let empty = &mut app.trash.empty;
    empty.generations += 1;
    let generation = empty.generations;
    empty.dialog = Some(Dialog {
        phase: Phase::Measuring,
        generation,
    });
    empty.open = true;
    let task = measure(&app.trash.later, generation);
    if let Some(earlier) = app.trash.empty.measuring.replace(task) {
        earlier.abort();
    }
    Outcome::Ran
}

/// `trash_listing_is_empty`: the view lists the Trash, and it shows nothing.
fn listed_empty(app: &App) -> bool {
    let trash = root();
    let depths = (0..).map_while(|depth| Some((depth, app.browser.location_at(depth)?)));
    depths
        .filter(|(_, location)| *location == trash)
        .any(|(depth, _)| {
            app.browser
                .column_entry_counts(depth)
                .is_some_and(|counts| counts.total == 0)
        })
}

/// `load_trash_summary`'s walk, answering through `later`.
fn measure(later: &Later<App>, generation: u64) -> glib::JoinHandle<()> {
    let later = later.clone();
    #[cfg(test)]
    let delay = TEST_MEASURE_DELAY.with(Cell::get);
    glib::MainContext::default().spawn_local(async move {
        #[cfg(test)]
        if let Some(delay) = delay {
            glib::timeout_future(delay).await;
        }
        let started = Instant::now();
        let result = summarize_directory(&gio_file_for_location(&root())).await;
        let measured = Measured::of(result, started);
        later.then(move |app: &mut App, _| measured.apply(app, generation));
    })
}

/// What the walk found, as the dialog takes it (`finish_trash_summary`).
enum Measured {
    Items(String),
    Nothing,
    Failed(String),
}

impl Measured {
    fn of(result: Result<DirectorySummary, glib::Error>, started: Instant) -> Self {
        match result {
            Ok(summary) if summary.item_count > 0 => {
                tracing::info!(
                    item_count = summary.item_count,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    truncated = summary.truncated(),
                    "trash summary built"
                );
                Self::Items(subtitle(&summary))
            }
            Ok(_) => Self::Nothing,
            Err(error) => {
                tracing::warn!(%error, "trash summary failed");
                Self::Failed(error.to_string())
            }
        }
    }

    /// Takes the answer while the dialog it was asked for is open and still measuring.
    fn apply(self, app: &mut App, generation: u64) -> bool {
        let empty = &mut app.trash.empty;
        let measuring = empty.open
            && empty.dialog.as_ref().is_some_and(|dialog| {
                dialog.generation == generation && dialog.phase == Phase::Measuring
            });
        if !measuring {
            return false;
        }
        empty.measuring = None;
        match self {
            Self::Items(subtitle) => {
                empty.generations += 1;
                empty.dialog = Some(Dialog {
                    phase: Phase::Confirm { subtitle },
                    generation: empty.generations,
                });
            }
            Self::Nothing => empty.open = false,
            Self::Failed(message) => {
                empty.open = false;
                error_dialog::show(app, Error::new(tr("Unable to read Trash"), message));
            }
        }
        true
    }
}

/// `empty_trash_subtitle`.
fn subtitle(summary: &DirectorySummary) -> String {
    let message = if summary.truncated() {
        "At least %{items} · at least %{size} will be reclaimed"
    } else {
        "%{items} · %{size} will be reclaimed"
    };
    rust_i18n::t!(
        message,
        items = item_count_label(summary.item_count),
        size = file_size(summary.total_size)
    )
    .into_owned()
}

/// Closes the dialog and stops its walk: Cancel, Escape, the close button, a click outside.
fn cancelled(app: &mut App) {
    let empty = &mut app.trash.empty;
    empty.open = false;
    if let Some(task) = empty.measuring.take() {
        task.abort();
    }
}

/// Empty Trash on the confirmation: only while that dialog is open and confirming.
pub(super) fn confirmed(app: &mut App) {
    let empty = &mut app.trash.empty;
    if empty.is_running() {
        return;
    }
    let Some(dialog) = empty.dialog.as_ref().filter(|_| empty.open) else {
        return;
    };
    if !matches!(dialog.phase, Phase::Confirm { .. }) {
        return;
    }
    empty.confirmed = Some(dialog.generation);
    empty.open = false;
    empty.sync_running_count();
}

pub(super) fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    app.trash.empty.progress.set_animations(app.look.animations);
    let cancelled = app
        .trash
        .empty
        .cancel_requested
        .take()
        .is_some_and(|op_id| cancel_emptying(app, op_id));
    let started = start_confirmed(app, tx);
    let ticked = app.trash.empty.progress.tick(clock, tx);
    if cancelled {
        shell::settle(app, tx);
    }
    cancelled || started || ticked
}

fn start_confirmed(app: &mut App, tx: &mut Tx) -> bool {
    let Some(generation) = app.trash.empty.confirmed.take() else {
        return false;
    };
    let latest = app
        .trash
        .empty
        .dialog
        .as_ref()
        .map(|dialog| dialog.generation);
    if latest != Some(generation) || app.trash.empty.emptying.is_some() {
        app.trash.empty.sync_running_count();
        return false;
    }
    start_emptying(app, tx);
    true
}

fn deleted_status(processed: usize) -> String {
    rust_i18n::t!("%{items} deleted", items = item_count_label(processed)).into_owned()
}

fn empty_sample(processed: usize) -> Sample {
    Sample::new(Progress::Count(processed)).status(deleted_status(processed))
}

fn start_emptying(app: &mut App, tx: &mut Tx) {
    app.browser.focus_active();
    let origin_tab = shell::tabs::shown_tab(app);
    let trash = root();
    let empty = &mut app.trash.empty;
    empty.dialog = None;
    empty.generations += 1;
    let op_id = empty.generations;

    let mut spec = OpSpec::new(IconName::Trash, tr("Emptying Trash"), String::new());
    spec.subtitle = Some(tr("This may take a moment"));
    spec.cancel_label = tr("Cancel emptying Trash");
    spec.placement = Placement::Dialog;
    spec.reveal_after = 0.0;
    let now = tx.clock();
    #[cfg(test)]
    empty.observed_progress.clear();
    empty.progress.start(op_id, spec, tx);
    empty.progress.progress(op_id, empty_sample(0), now, tx);

    let cancellable = gio::Cancellable::new();
    let task_cancellable = cancellable.clone();
    let task_trash = trash.clone();
    let later = shell::window_later(app);
    let progress_later = later.clone();
    #[cfg(test)]
    let delay = TEST_EMPTY_DELAY.with(Cell::get);
    let task = glib::MainContext::default().spawn_local(async move {
        #[cfg(test)]
        if let Some(delay) = delay {
            glib::timeout_future(delay).await;
        }
        let result = empty_trash(
            &gio_file_for_location(&task_trash),
            &task_cancellable,
            move |processed| {
                progress_later.then(move |app: &mut App, tx: &mut Tx| {
                    update_progress(app, origin_tab, op_id, processed, tx)
                });
            },
        )
        .await;
        later.then(move |app: &mut App, _| finished(app, origin_tab, op_id, &task_trash, result));
    });
    app.trash.empty.emptying = Some(EmptyingOp {
        op_id,
        trash,
        cancellable,
        task,
    });
    app.trash.empty.sync_running_count();
}

fn update_progress(
    app: &mut App,
    origin_tab: TabKey,
    op_id: OpId,
    processed: usize,
    tx: &mut Tx,
) -> bool {
    let now = tx.clock();
    shell::tabs::with_tab_trash(app, origin_tab, |_, trash| {
        let empty = &mut trash.empty;
        if empty.emptying.as_ref().is_none_or(|op| op.op_id != op_id) {
            return false;
        }
        let changed = empty
            .progress
            .progress(op_id, empty_sample(processed), now, tx);
        #[cfg(test)]
        if let Some(shown) = empty.progress.op(op_id) {
            empty
                .observed_progress
                .push(shown.live.status.get().to_string());
        }
        changed
    })
    .unwrap_or(false)
}

fn cancel_emptying(app: &mut App, op_id: OpId) -> bool {
    let Some(op) = app.trash.empty.emptying.take_if(|op| op.op_id == op_id) else {
        return false;
    };
    tracing::debug!("empty trash cancelled");
    op.cancellable.cancel();
    op.task.abort();
    app.trash.empty.sync_running_count();
    app.trash.empty.progress.remove(op.op_id);
    app.browser.refresh_columns_at(&op.trash);
    crate::sidebar::refresh_trash(app);
    crate::basket::broadcast_prune_missing_trash();
    app.browser.focus_active();
    true
}

fn finished(
    app: &mut App,
    origin_tab: TabKey,
    op_id: OpId,
    trash: &Location,
    result: Result<EmptyTrashOutcome, glib::Error>,
) -> bool {
    let completed = shell::tabs::with_tab_trash(app, origin_tab, |browser, trash_part| {
        let empty = &mut trash_part.empty;
        if empty.emptying.take_if(|op| op.op_id == op_id).is_none() {
            return false;
        }
        empty.sync_running_count();
        empty.progress.remove(op_id);
        browser.refresh_columns_at(trash);
        true
    })
    .unwrap_or(false);
    if !completed {
        return false;
    }
    crate::sidebar::refresh_trash(app);
    if matches!(&result, Ok(outcome) if outcome.failed == 0) {
        crate::basket::broadcast_forget_trash();
    } else {
        crate::basket::broadcast_prune_missing_trash();
    }
    report_result(app, result);
    true
}

/// `report_empty_trash_result`.
fn report_result(app: &mut App, result: Result<EmptyTrashOutcome, glib::Error>) {
    match result {
        Ok(outcome) => {
            if outcome.failed > 0 {
                error_dialog::show(app, Error::partial_failure(failure_summary(&outcome)));
            }
        }
        Err(error) if error.matches(gio::IOErrorEnum::Cancelled) => {}
        Err(error) => {
            tracing::warn!(%error, "empty trash failed");
            error_dialog::show(
                app,
                Error::new(tr("Unable to empty Trash"), error.to_string()),
            );
        }
    }
}

/// `empty_trash_error_summary`.
fn failure_summary(outcome: &EmptyTrashOutcome) -> String {
    let mut summary = rust_i18n::t!(
        "%{items} could not be deleted. The remaining items were processed.",
        items = item_count_label(outcome.failed)
    )
    .into_owned();
    for error in &outcome.errors {
        summary.push_str("\n\n• ");
        summary.push_str(error);
    }
    if outcome.failed > outcome.errors.len() {
        summary.push_str("\n\n");
        summary.push_str(&count("more_items", outcome.failed - outcome.errors.len()));
    }
    summary
}

fn on_progress_intent(app: &mut App, intent: DockIntent) {
    if let DockIntent::Cancel(op_id) = intent {
        app.trash.empty.cancel_requested = Some(op_id);
    }
}

fn dialog_key(generation: u64) -> String {
    format!("empty-trash-{generation}")
}

/// The confirmation or progress dialog, while it is open or closing.
pub(super) fn build(app: &App, frame: &mut Frame<'_, App>) {
    if let Some(op) = app.trash.empty.emptying.as_ref() {
        let mut progress = ProgressDialog::new(
            format!("empty-trash-progress-{}", op.op_id),
            |app: &App| &app.trash.empty.progress,
            |app: &mut App| &mut app.trash.empty.progress,
            op.op_id,
        )
        .reduced_motion(!app.look.animations)
        .on_intent(on_progress_intent);
        if let Some(view) = shell::view_focus(app) {
            progress = progress.return_focus(view);
        }
        progress.build(app, &app.look, frame.layer);
        return;
    }
    let empty = &app.trash.empty;
    let Some(dialog) = empty.dialog.as_ref() else {
        return;
    };
    let key = dialog_key(dialog.generation);
    let built = match &dialog.phase {
        Phase::Measuring => {
            let title = tr("Measuring Trash…");
            StrataDialog::new(key, title.clone(), cancelled)
                .blocking(true)
                .loading(Some(title))
                .message(tr(
                    "Calculating the number and size of items. This may take a few seconds.",
                ))
                .secondary(tr("Cancel"), cancelled)
                .initial_focus(Focus::Secondary)
        }
        Phase::Confirm { subtitle } => StrataDialog::new(key, tr("Empty Trash?"), cancelled)
            .subtitle(subtitle.clone())
            .tone(Tone::Danger)
            .message(tr(
                "Everything in Trash will be permanently deleted. This action cannot be undone.",
            ))
            .secondary(tr("Cancel"), cancelled)
            .primary(tr("Empty Trash"), confirmed)
            .initial_focus(Focus::Primary),
    };
    let mut built = built
        .open(empty.open)
        .icon(IconName::Trash)
        // Return presses the focused button only: nothing is the default.
        .default_button(false)
        .close_label(tr("Close dialog"))
        .width(MESSAGE_WIDTH);
    if let Some(view) = shell::view_focus(app) {
        built = built.return_focus(view);
    }
    built.build(&app.look, frame.layer);
}

/// The dialog is open: the window's commands wait.
pub(super) fn holds(app: &App) -> bool {
    app.trash.empty.open || dialog_open(app)
}

/// The key prefix of an open Empty Trash confirmation dialog, for Left/Right button focus.
pub(super) fn confirm_key(app: &App) -> Option<String> {
    let empty = &app.trash.empty;
    let dialog = empty.dialog.as_ref().filter(|_| empty.open)?;
    matches!(dialog.phase, Phase::Confirm { .. }).then(|| dialog_key(dialog.generation))
}

#[cfg(test)]
pub(super) fn shown(app: &App) -> Option<(bool, &'static str)> {
    let dialog = app.trash.empty.dialog.as_ref()?;
    let phase = match dialog.phase {
        Phase::Measuring => "measuring",
        Phase::Confirm { .. } => "confirm",
    };
    Some((app.trash.empty.open, phase))
}

#[cfg(test)]
pub(super) fn progress_status(app: &App) -> Option<String> {
    let op = app.trash.empty.emptying.as_ref()?;
    let shown = app.trash.empty.progress.op(op.op_id)?;
    Some(shown.live.status.get().to_string())
}

#[cfg(test)]
pub(super) fn observed_progress(app: &App) -> &[String] {
    &app.trash.empty.observed_progress
}

#[cfg(test)]
mod tests;

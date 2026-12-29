// SPDX-License-Identifier: MIT

use std::{cell::Cell, rc::Rc, time::Instant};

use gio::prelude::*;
use rune::Tx;
use strata_components::{
    dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone},
    progress_dock::OpId,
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
    transfer::emptying,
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
}

impl Empty {
    pub(super) fn new() -> Self {
        Self {
            dialog: None,
            open: false,
            measuring: None,
            generations: 0,
            confirmed: None,
            emptying: None,
            running_count: Rc::new(Cell::new(0)),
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

/// Whether a tab of this window is emptying the Trash.
pub(super) fn runs_in_window(app: &App) -> bool {
    let mut tabs = shell::tabs::tabs(app).iter();
    tabs.any(|&tab| shell::tabs::is_emptying_trash(app, tab))
}

/// Emptying the Trash now would run twice, or delete items still being restored.
fn refuse_while_trash_is_busy(app: &mut App) -> bool {
    let mut tabs = shell::tabs::tabs(app).iter();
    let restoring = tabs.any(|&tab| {
        shell::tabs::tab_browser(app, tab).is_some_and(|browser| browser.is_restoring_from_trash())
    });
    let busy = restoring || runs_in_window(app);
    if busy {
        error_dialog::show_operation_active(app);
    }
    busy
}

pub(super) fn run(app: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    if app.trash.open
        || app.trash.empty.open
        || app.trash.restore.open
        || app.trash.restore.is_confirmed()
        || listed_empty(app)
        || refuse_while_trash_is_busy(app)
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

/// Takes up an Empty Trash confirmed since the last poll.
pub(super) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let Some(generation) = app.trash.empty.confirmed.take() else {
        return false;
    };
    let latest = app
        .trash
        .empty
        .dialog
        .as_ref()
        .map(|dialog| dialog.generation);
    app.trash.empty.sync_running_count();
    if latest != Some(generation) {
        return false;
    }
    if refuse_while_trash_is_busy(app) {
        return true;
    }
    start_emptying(app, tx);
    true
}

fn start_emptying(app: &mut App, tx: &mut Tx) {
    app.browser.focus_active();
    let origin_tab = shell::tabs::shown_tab(app);
    let trash = root();
    let op_id = emptying::start(app, tx);
    let cancellable = gio::Cancellable::new();
    let task_cancellable = cancellable.clone();
    let trash_file = gio_file_for_location(&trash);
    let later = shell::window_later(app);
    let progress_later = later.clone();
    #[cfg(test)]
    let delay = TEST_EMPTY_DELAY.with(Cell::get);
    let task = glib::MainContext::default().spawn_local(async move {
        #[cfg(test)]
        if let Some(delay) = delay {
            glib::timeout_future(delay).await;
        }
        let result = empty_trash(&trash_file, &task_cancellable, move |done, total| {
            progress_later.then(move |app: &mut App, tx: &mut Tx| {
                emptying::progress(app, op_id, (done, total), tx)
            });
        })
        .await;
        later.then(move |app: &mut App, tx| finished(app, (origin_tab, op_id), result, tx));
    });
    app.trash.empty.emptying = Some(EmptyingOp {
        op_id,
        trash,
        cancellable,
        task,
    });
    app.trash.empty.sync_running_count();
}

/// Cancels the emptying that card `op_id` shows; `false` when it shows another operation.
pub(crate) fn cancel(app: &mut App, op_id: OpId) -> bool {
    let tabs = shell::tabs::tabs(app).to_vec();
    let cancelled = tabs.into_iter().any(|tab| {
        let taken = take_emptying(app, tab, op_id);
        taken.is_some_and(|op| {
            op.cancellable.cancel();
            op.task.abort();
            true
        })
    });
    if cancelled {
        tracing::debug!("empty trash cancelled");
        emptying::remove(app, op_id);
        crate::sidebar::refresh_trash(app);
    }
    cancelled
}

/// Ends `tab`'s emptying `op_id`, and reloads the Trash that tab lists.
fn take_emptying(app: &mut App, tab: TabKey, op_id: OpId) -> Option<EmptyingOp> {
    shell::tabs::with_tab_trash(app, tab, |browser, trash| {
        let empty = &mut trash.empty;
        let op = empty.emptying.take_if(|op| op.op_id == op_id)?;
        empty.sync_running_count();
        browser.refresh_columns_at(&op.trash);
        Some(op)
    })
    .flatten()
}

fn finished(
    app: &mut App,
    (origin_tab, op_id): (TabKey, OpId),
    result: Result<EmptyTrashOutcome, glib::Error>,
    tx: &mut Tx,
) -> bool {
    if take_emptying(app, origin_tab, op_id).is_none() {
        return false;
    }
    if result.as_ref().is_ok_and(|outcome| outcome.failed == 0) {
        emptying::complete(app, op_id, tx);
    } else {
        emptying::remove(app, op_id);
    }
    crate::sidebar::refresh_trash(app);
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

fn dialog_key(generation: u64) -> String {
    format!("empty-trash-{generation}")
}

/// The confirmation dialog, while it is open or closing.
pub(super) fn build(app: &App, frame: &mut Frame<'_, App>) {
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
mod tests;

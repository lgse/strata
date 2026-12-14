// SPDX-License-Identifier: MIT

use std::{path::Path, rc::Rc, time::Duration};

use rune::{El, Tx};
use strata_components::progress_dock::jobs::{
    JobRow, JobStatus as UiJobStatus, Jobs, JobsIntent, JobsWords,
};
use strata_core::{
    i18n::{count, duration, integer, tr},
    model::{ExecutionMode, JobsPanel},
};
use strata_fs::services::{JobId, JobRequest, JobService, JobSnapshot, JobStatus};

use super::icons::action_icon;
use crate::{
    App,
    error_dialog::{self, Error},
    shell,
};

const PUMP_INTERVAL: Duration = Duration::from_millis(120);
const ENQUEUE_PUMP_DELAY: Duration = Duration::from_millis(20);

pub(super) fn localized_words() -> JobsWords {
    JobsWords {
        jobs_running: Rc::new(|n| count("jobs_running", n)),
        queued: Rc::new(|n| rust_i18n::t!("%{count} queued", count = n).into_owned()),
        jobs_finished: Rc::new(|n| count("jobs_finished", n)),
        with_failures: Rc::new(|jobs| {
            rust_i18n::t!("%{jobs} · failures", jobs = jobs).into_owned()
        }),
        running: Rc::new(|n| rust_i18n::t!("%{count} running", count = n).into_owned()),
        finished: Rc::new(|n| rust_i18n::t!("%{count} finished", count = n).into_owned()),
        status: Rc::new(status_phrase),
        failed: Rc::new(|n| rust_i18n::t!("%{count} failed", count = n).into_owned()),
        hidden: Rc::new(|n| count("older_jobs_hidden", n)),
        duration: Rc::new(duration),
        integer: Rc::new(integer),
        title: tr("Jobs"),
        show: tr("Show background jobs"),
        none: tr("No background jobs."),
        no_output: tr("No output yet."),
        truncated: tr("Older output was discarded to bound memory"),
        clear: tr("Clear finished"),
        minimize: tr("Minimize"),
        cancel: tr("Cancel"),
        remove: tr("Remove"),
        details: tr("Details"),
        hide: tr("Hide"),
        dismiss: tr("Dismiss"),
    }
}

fn status_phrase(status: UiJobStatus, elapsed: &str) -> String {
    match status {
        UiJobStatus::Queued => tr("Queued"),
        UiJobStatus::Running => {
            rust_i18n::t!("Running for %{elapsed}", elapsed = elapsed).into_owned()
        }
        UiJobStatus::Cancelling => tr("Cancelling…"),
        UiJobStatus::Succeeded => {
            rust_i18n::t!("Done in %{elapsed}", elapsed = elapsed).into_owned()
        }
        UiJobStatus::Failed => {
            rust_i18n::t!("Failed after %{elapsed}", elapsed = elapsed).into_owned()
        }
        UiJobStatus::Cancelled => {
            rust_i18n::t!("Cancelled after %{elapsed}", elapsed = elapsed).into_owned()
        }
    }
}

pub(crate) fn build_footer_jobs(app: &App, layer: &mut Vec<El>) -> Option<El> {
    let mut builder = Jobs::new(
        "jobs",
        |app: &App| &app.custom_actions.jobs_state,
        |app: &mut App| &mut app.custom_actions.jobs_state,
        |app: &App| &app.custom_actions.job_rows,
    )
    .on_intent(handle_intent);
    if let Some(focus) = shell::view_focus(app) {
        builder = builder.return_focus(focus);
    }
    builder.build(app, &app.look, layer)
}

fn handle_intent(app: &mut App, intent: JobsIntent, tx: &mut Tx) {
    let service = super::shared_jobs(app);
    match intent {
        JobsIntent::Cancel(id) | JobsIntent::Remove(id) => {
            service.cancel(JobId(id));
        }
        JobsIntent::Dismiss(id) => {
            service.dismiss(JobId(id));
        }
        JobsIntent::ClearFinished => {
            service.clear_finished();
        }
    }
    sync_rows(app, tx);
}

fn close_when_emptied(app: &mut App, tx: &mut Tx) {
    let state = &mut app.custom_actions.jobs_state;
    if !state.is_open() || !app.custom_actions.job_rows.is_empty() {
        return;
    }
    state.close();
    if let Some(view) = shell::view_focus(app) {
        tx.focus(view, false);
    }
}

pub(super) fn enqueue_and_present(app: &mut App, request: JobRequest, tx: &mut Tx) {
    let service = super::shared_jobs(app);
    let panel = request.action.definition.run.jobs_panel;
    match service.enqueue(request) {
        Ok(id) => {
            tracing::debug!(?id, "a custom action's job was queued");
            let state = &mut app.custom_actions;
            state.featured_job = Some(id);
            match panel {
                JobsPanel::Always => state.jobs_state.open(tx),
                JobsPanel::OnError => {
                    state.show_on_error.insert(id);
                }
                JobsPanel::Never => {}
            }
            sync_rows(app, tx);
            schedule_glib_pump(app, ENQUEUE_PUMP_DELAY);
        }
        Err(error) => {
            error_dialog::show(
                app,
                Error::new(tr("Unable to run action"), error.to_string()),
            );
        }
    }
}

pub(super) fn pump(app: &App, tx: &mut Tx) {
    let Some(service) = app.custom_actions.job_service() else {
        return;
    };
    // The service observer queues sync_rows only when the jobs change.
    service.pump();
    if has_active_jobs(&service) {
        tx.wake_after(PUMP_INTERVAL);
        schedule_glib_pump(app, PUMP_INTERVAL);
    }
}

pub(super) fn has_active_jobs(service: &JobService) -> bool {
    service.running_count() + service.queued_count() > 0
}

fn schedule_glib_pump(app: &App, delay: Duration) {
    if app.custom_actions.pump_scheduled.replace(true) {
        return;
    }
    let flag = app.custom_actions.pump_scheduled.clone();
    let later = app.custom_actions.later.clone();
    glib::timeout_add_local_once(delay, move || {
        flag.set(false);
        later.then(|app, tx| {
            pump(app, tx);
            false
        });
    });
}

pub(super) fn sync_rows(app: &mut App, tx: &mut Tx) -> bool {
    let Some(service) = app.custom_actions.job_service() else {
        return false;
    };
    let mut snapshots = service.snapshot();
    let state = &mut app.custom_actions;
    if let Some(id) = newly_failed(state, &snapshots) {
        state.featured_job = Some(id);
        if !state.jobs_state.is_open() {
            state.jobs_state.open(tx);
        }
    }
    promote_featured(&mut snapshots, &mut state.featured_job);
    let next: Vec<JobRow> = snapshots
        .into_iter()
        .map(|snapshot| snapshot_to_row(snapshot, tx.clock()))
        .collect();
    if state.job_rows == next {
        return false;
    }
    state.job_rows = next;
    close_when_emptied(app, tx);
    true
}

fn newly_failed(state: &mut super::CustomActions, snapshots: &[JobSnapshot]) -> Option<JobId> {
    if state.show_on_error.is_empty() {
        return None;
    }
    // Keep only active runs. Another window may have cleared the finished history.
    let pending = std::mem::take(&mut state.show_on_error);
    let mut failed = None;
    for job in snapshots.iter().filter(|job| pending.contains(&job.id)) {
        if job.is_active() {
            state.show_on_error.insert(job.id);
        } else if job.status == JobStatus::Failed {
            failed.get_or_insert(job.id);
        }
    }
    failed
}

fn promote_featured(snapshots: &mut Vec<JobSnapshot>, featured: &mut Option<JobId>) {
    let Some(id) = *featured else {
        return;
    };
    if let Some(index) = snapshots.iter().position(|snapshot| snapshot.id == id) {
        let row = snapshots.remove(index);
        snapshots.insert(0, row);
    } else {
        *featured = None;
    }
}

fn snapshot_to_row(snapshot: JobSnapshot, clock: f64) -> JobRow {
    let status = convert_status(snapshot.status);
    let elapsed = snapshot.elapsed.as_secs_f64();
    let (started_at, ended_at) = if snapshot.is_active() {
        (clock - elapsed, None)
    } else {
        (0.0, Some(elapsed))
    };
    let (items, failed) = progress_counts(&snapshot);
    let fraction = snapshot.progress.fraction(snapshot.mode).map(|f| f as f32);
    JobRow {
        id: snapshot.id.0,
        name: snapshot.action_name,
        icon: action_icon(snapshot.icon.as_deref()),
        status,
        started_at,
        ended_at,
        message: snapshot.progress.message,
        items,
        failed,
        folder: compact_home(&snapshot.parent),
        fraction,
        output: snapshot.log,
        output_truncated: snapshot.log_truncated,
        error: snapshot.message,
        created: created_line(snapshot.created.len()),
    }
}

fn created_line(created: usize) -> Option<String> {
    (created > 0).then(|| {
        rust_i18n::t!(
            "Reported %{value1} created.",
            value1 = count("items", created)
        )
        .into_owned()
    })
}

fn progress_counts(snapshot: &JobSnapshot) -> (Option<(usize, usize)>, usize) {
    if snapshot.mode == ExecutionMode::PerItem && snapshot.progress.total_items > 0 {
        return (
            Some((
                snapshot.progress.completed_items,
                snapshot.progress.total_items,
            )),
            snapshot.progress.failed_items,
        );
    }
    let script_counts = snapshot
        .progress
        .script
        .as_ref()
        .and_then(|script| Some((script.completed, script.total.filter(|&total| total > 0)?)));
    (script_counts, 0)
}

fn convert_status(status: JobStatus) -> UiJobStatus {
    match status {
        JobStatus::Queued => UiJobStatus::Queued,
        JobStatus::Running => UiJobStatus::Running,
        JobStatus::Cancelling => UiJobStatus::Cancelling,
        JobStatus::Succeeded => UiJobStatus::Succeeded,
        JobStatus::Failed => UiJobStatus::Failed,
        JobStatus::Cancelled => UiJobStatus::Cancelled,
    }
}

fn compact_home(path: &Path) -> String {
    let home = glib::home_dir();
    match path.strip_prefix(&home) {
        Ok(rest) if rest.as_os_str().is_empty() => tr("Home"),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

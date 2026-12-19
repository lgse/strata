// SPDX-License-Identifier: MIT

use std::{
    collections::HashSet,
    os::unix::fs::MetadataExt,
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

use gio::prelude::*;

use super::{
    super::{
        ITEM_ERROR_DETAIL_LIMIT, await_cancellable, cancelled_event, deletion_error_message,
        deletion_error_summary, deletion_undone_when_cancelled, foreign_owner_explanation,
        is_trash_unsupported_failure, join_local_tasks, leftovers::Deadline, permission_denied,
        probes, run_blocking, translated_io_error,
    },
    parallel::{DeleteWorkers, permanently_delete_maybe_local_with_workers},
    workers::deletion_worker_count,
};
use crate::{
    adapters::{
        bookmarks::DeletedPins,
        gio_file_for_location,
        trash_support::{
            self, LeftoverWatch, SystemTrash, TrashEnvironment, TrashError, TrashFailure,
            TrashTarget,
        },
    },
    model::{FileEntry, Location},
    services::{DeleteBlocker, ExpectedSource, ItemIdentity, OperationEvent, OperationRequestId},
};

#[derive(Clone)]
pub(in crate::adapters::local_operations) struct DeletionTarget {
    pub(in crate::adapters::local_operations) expected: Option<crate::services::ExpectedSources>,
    pub(in crate::adapters::local_operations) location: Location,
    pub(in crate::adapters::local_operations) display_name: String,
    pub(in crate::adapters::local_operations) is_directory: bool,
}

impl DeletionTarget {
    async fn trash_source(
        &self,
        cancellable: &gio::Cancellable,
    ) -> Result<Option<&ExpectedSource>, TrashError> {
        let Some(expected) = &self.expected else {
            return Ok(None);
        };
        // Remote sources are queried at GIO dispatch, with no native worker in between.
        if self.location.native_path().is_some() {
            probes::validate_sources(
                expected,
                std::slice::from_ref(&self.location),
                None,
                cancellable,
            )
            .await
            .map_err(TrashError::permanent)?;
        }
        expected
            .get(&self.location)
            .map(Some)
            .ok_or_else(|| TrashError::permanent(probes::source_error()))
    }

    pub(in crate::adapters::local_operations) fn from_entry(entry: &FileEntry) -> Self {
        Self {
            expected: None,
            location: entry.location.clone(),
            display_name: entry.display_name.clone(),
            is_directory: entry.is_directory(),
        }
    }

    pub(in crate::adapters::local_operations) async fn probed(
        location: &Location,
        cancellable: &gio::Cancellable,
    ) -> Self {
        let file = gio_file_for_location(location);
        let is_directory = await_cancellable(&file, cancellable, |file, cancellable, result| {
            file.query_info_async(
                "standard::type",
                gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                glib::Priority::DEFAULT,
                Some(cancellable),
                move |output| result.resolve(output),
            );
        })
        .await
        .is_ok_and(|info| info.file_type() == gio::FileType::Directory);
        Self {
            expected: None,
            location: location.clone(),
            display_name: location.display_name(),
            is_directory,
        }
    }
}

const REMOVED_REPORT_INTERVAL: Duration = Duration::from_millis(250);

/// Above this many targets they are deleted in parallel batches and progress is throttled.
const BATCHED_TARGETS: usize = 32;

const PROGRESS_INTERVAL: Duration = Duration::from_millis(33);

pub(in crate::adapters::local_operations) struct RemovedReporter(glib::JoinHandle<()>);

impl RemovedReporter {
    pub(in crate::adapters::local_operations) fn start(
        request_id: OperationRequestId,
        deadline: Deadline,
        emit: Rc<dyn Fn(OperationEvent)>,
        interval: Duration,
    ) -> Self {
        Self(glib::MainContext::default().spawn_local(async move {
            let mut reported = 0;
            loop {
                glib::timeout_future(interval).await;
                let removed = deadline.removed();
                if removed != reported {
                    reported = removed;
                    emit(OperationEvent::DeleteEntriesRemoved {
                        request_id,
                        removed,
                    });
                }
            }
        }))
    }
}

impl Drop for RemovedReporter {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(in crate::adapters::local_operations) async fn run_deletion(
    request_id: OperationRequestId,
    targets: Vec<DeletionTarget>,
    permanent: bool,
    emit: Rc<dyn Fn(OperationEvent)>,
    cancellable: gio::Cancellable,
) {
    run_deletion_in(
        Rc::new(SystemTrash),
        request_id,
        targets,
        permanent,
        emit,
        cancellable,
    )
    .await;
}

pub(in crate::adapters::local_operations) async fn run_deletion_in(
    environment: Rc<dyn TrashEnvironment>,
    request_id: OperationRequestId,
    targets: Vec<DeletionTarget>,
    permanent: bool,
    emit: Rc<dyn Fn(OperationEvent)>,
    cancellable: gio::Cancellable,
) {
    let leftovers = watch_leftovers(environment.as_ref(), &targets, permanent).await;
    let affected_locations = affected_locations(&targets, permanent);
    let total = targets.len();
    let started = Instant::now();
    let batch_size = if total > BATCHED_TARGETS {
        deletion_worker_count(&targets).await
    } else {
        1
    };
    let deadline = Deadline::default();
    let reporter = permanent.then(|| {
        RemovedReporter::start(
            request_id,
            deadline.clone(),
            emit.clone(),
            REMOVED_REPORT_INTERVAL,
        )
    });
    let deletion = Deletion {
        _reporter: reporter,
        request_id,
        batch_size,
        progress: Progress {
            total,
            completed: 0,
            last_emit: started,
            pending_locations: Vec::new(),
        },
        outcome: Outcome {
            affected_locations,
            ..Outcome::default()
        },
        deleted_pins: DeletedPins::default(),
        leftovers,
        deleter: Deleter {
            environment,
            permanent,
            // Trees inside a parallel batch are walked by one worker each.
            local_tree_worker_count: (batch_size > 1).then_some(1),
            cancellable,
            deadline,
        },
        emit,
    };
    deletion.run(&targets).await;
}

async fn watch_leftovers(
    environment: &dyn TrashEnvironment,
    targets: &[DeletionTarget],
    permanent: bool,
) -> Option<LeftoverWatch> {
    if permanent {
        return None;
    }
    let paths = targets
        .iter()
        .filter_map(|target| target.location.native_path().map(Path::to_owned));
    Some(LeftoverWatch::observe(environment, paths).await)
}

fn affected_locations(targets: &[DeletionTarget], permanent: bool) -> HashSet<Location> {
    let mut affected_locations = HashSet::new();
    for target in targets {
        if let Some(parent) = target.location.parent() {
            affected_locations.insert(parent);
        }
        if target.is_directory {
            affected_locations.insert(target.location.clone());
        }
    }
    if !permanent {
        affected_locations.insert(Location::uri("trash:///"));
    }
    affected_locations
}

type DeleteResult = Result<Option<ItemIdentity>, TrashError>;

/// Deletes one target the way the request asked for.
#[derive(Clone)]
struct Deleter {
    environment: Rc<dyn TrashEnvironment>,
    permanent: bool,
    local_tree_worker_count: Option<usize>,
    cancellable: gio::Cancellable,
    deadline: Deadline,
}

impl Deleter {
    fn spawn_chunk(
        &self,
        chunk: &[DeletionTarget],
    ) -> Vec<(DeletionTarget, glib::JoinHandle<DeleteResult>)> {
        let context = glib::MainContext::default();
        chunk
            .iter()
            .map(|target| {
                let target = target.clone();
                let task = context.spawn_local(self.clone().delete(target.clone()));
                (target, task)
            })
            .collect()
    }

    async fn delete(self, target: DeletionTarget) -> DeleteResult {
        let file = gio_file_for_location(&target.location);
        if !self.permanent {
            let expected = target.trash_source(&self.cancellable).await?;
            return trash_support::attempt(
                self.environment.as_ref(),
                TrashTarget {
                    file: &file,
                    expected,
                },
                &self.cancellable,
                &self.deadline,
            )
            .await;
        }
        if is_trash_item(&target.location) {
            return delete_trash_item(&file, &self.cancellable)
                .await
                .map(|()| None)
                .map_err(TrashError::permanent);
        }
        permanently_delete_maybe_local_with_workers(
            file,
            target.is_directory,
            self.cancellable,
            DeleteWorkers {
                count: self.local_tree_worker_count,
                deadline: self.deadline,
            },
        )
        .await
        .map(|()| None)
    }
}

fn is_trash_item(location: &Location) -> bool {
    location
        .uri_value()
        .is_some_and(|uri| uri.starts_with("trash:"))
}

pub(in crate::adapters::local_operations) async fn delete_trash_item(
    file: &gio::File,
    cancellable: &gio::Cancellable,
) -> Result<(), glib::Error> {
    let result = await_cancellable(file, cancellable, |file, cancellable, result| {
        file.delete_async(glib::Priority::DEFAULT, Some(cancellable), move |output| {
            result.resolve(output)
        });
    })
    .await;
    resolve_trash_delete(file, result, cancellable).await
}

pub(in crate::adapters::local_operations) async fn resolve_trash_delete(
    file: &gio::File,
    result: Result<(), glib::Error>,
    cancellable: &gio::Cancellable,
) -> Result<(), glib::Error> {
    let Err(error) = result else {
        return Ok(());
    };
    if crate::adapters::trash::already_removed(file, &error, cancellable).await {
        return Ok(());
    }
    cancellable.set_error_if_cancelled()?;
    Err(error)
}

async fn owner_explanation(target: &DeletionTarget, error: &TrashError) -> Option<String> {
    if !permission_denied(&error.error) {
        return None;
    }
    let root = target.location.native_path()?;
    let path = match &error.child {
        Some(child) => root.join(child),
        None => root.to_owned(),
    };
    let owner = run_blocking(move || Ok(std::fs::symlink_metadata(path).ok()))
        .await
        .ok()??
        .uid();
    foreign_owner_explanation(owner, rustix::process::geteuid().as_raw())
}

struct Progress {
    total: usize,
    completed: usize,
    last_emit: Instant,
    pending_locations: Vec<Location>,
}

impl Progress {
    fn due(&self, now: Instant) -> bool {
        let is_last = self.completed == self.total;
        self.total <= BATCHED_TARGETS
            || is_last
            || now.duration_since(self.last_emit) >= PROGRESS_INTERVAL
    }
}

#[derive(Default)]
struct Outcome {
    errors: Vec<String>,
    blockers: Vec<DeleteBlocker>,
    deleted_locations: Vec<Location>,
    failed_locations: Vec<Location>,
    retryable_locations: Vec<Location>,
    cut_off: Vec<Location>,
    affected_locations: HashSet<Location>,
}

struct Deletion {
    _reporter: Option<RemovedReporter>,
    request_id: OperationRequestId,
    batch_size: usize,
    progress: Progress,
    outcome: Outcome,
    deleted_pins: DeletedPins,
    leftovers: Option<LeftoverWatch>,
    deleter: Deleter,
    emit: Rc<dyn Fn(OperationEvent)>,
}

impl Deletion {
    async fn run(mut self, targets: &[DeletionTarget]) {
        for chunk in targets.chunks(self.batch_size) {
            if self.deleter.cancellable.is_cancelled() {
                let not_attempted = self.remaining(targets);
                self.finish_cancelled(not_attempted).await;
                return;
            }
            let tasks = self.deleter.spawn_chunk(chunk);
            if self.collect(tasks).await {
                let remaining = self.remaining(targets);
                self.outcome.cut_off.extend(remaining);
                let cut_off = std::mem::take(&mut self.outcome.cut_off);
                self.finish_cancelled(cut_off).await;
                return;
            }
        }
        self.finish().await;
    }

    fn remaining(&self, targets: &[DeletionTarget]) -> Vec<Location> {
        targets[self.progress.completed..]
            .iter()
            .map(|target| target.location.clone())
            .collect()
    }

    /// Returns whether the chunk was cut short by a cancellation.
    async fn collect(
        &mut self,
        tasks: Vec<(DeletionTarget, glib::JoinHandle<DeleteResult>)>,
    ) -> bool {
        let mut chunk_cancelled = false;
        for (target, result) in join_local_tasks(tasks).await {
            self.progress.completed += 1;
            let result = result.unwrap_or_else(|_| {
                Err(TrashError::permanent(translated_io_error(
                    "The deletion stopped unexpectedly",
                )))
            });
            if let (Some(leftovers), Some(path)) =
                (self.leftovers.as_mut(), target.location.native_path())
            {
                leftovers.note(path, result.as_ref().err());
            }
            chunk_cancelled |= self.record(&target, result).await;
            self.emit_progress_if_due();
        }
        chunk_cancelled
    }

    /// Returns whether the target's deletion was cancelled.
    async fn record(&mut self, target: &DeletionTarget, result: DeleteResult) -> bool {
        match result {
            Err(error) if error.failure == TrashFailure::Cancelled => {
                self.record_cancelled(target);
                true
            }
            Err(error) => {
                self.record_failure(target, &error).await;
                false
            }
            Ok(identity) => {
                self.record_deleted(target, identity);
                false
            }
        }
    }

    fn record_cancelled(&mut self, target: &DeletionTarget) {
        if deletion_undone_when_cancelled(&target.location, self.deleter.permanent) {
            self.outcome.cut_off.push(target.location.clone());
        } else {
            self.outcome.failed_locations.push(target.location.clone());
        }
    }

    async fn record_failure(&mut self, target: &DeletionTarget, error: &TrashError) {
        if target.expected.is_none() && is_trash_unsupported_failure(self.deleter.permanent, error)
        {
            self.outcome
                .retryable_locations
                .push(target.location.clone());
        }
        let label = self.failure_label(target, error);
        let mut message = deletion_error_message(&label, error);
        if let Some(explanation) = owner_explanation(target, error).await {
            message.push('\n');
            message.push_str(&explanation);
        }
        self.outcome.errors.push(message);
        self.outcome.failed_locations.push(target.location.clone());
    }

    fn failure_label<'a>(
        &mut self,
        target: &'a DeletionTarget,
        error: &TrashError,
    ) -> std::borrow::Cow<'a, str> {
        let Some(child) = &error.child else {
            return target.display_name.as_str().into();
        };
        // A blocker can offer an administrator retry without the original evidence.
        if target.expected.is_none()
            && self.outcome.errors.len() < ITEM_ERROR_DETAIL_LIMIT
            && let Some(root) = target.location.native_path()
        {
            self.outcome.blockers.push(DeleteBlocker {
                root: root.to_owned(),
                child: child.clone(),
                one_of_several: false,
                permission_denied: permission_denied(&error.error),
            });
        }
        format!("{}/{}", target.display_name, child.display()).into()
    }

    fn record_deleted(&mut self, target: &DeletionTarget, identity: Option<ItemIdentity>) {
        self.deleted_pins.push(target.location.clone());
        if let Some(identity) = identity {
            (self.emit)(OperationEvent::ItemTrashed {
                request_id: self.request_id,
                location: target.location.clone(),
                identity,
            });
        }
        self.outcome.deleted_locations.push(target.location.clone());
        self.progress
            .pending_locations
            .push(target.location.clone());
    }

    fn emit_progress_if_due(&mut self) {
        let now = Instant::now();
        if !self.progress.due(now) {
            return;
        }
        self.progress.last_emit = now;
        (self.emit)(OperationEvent::DeleteProgress {
            request_id: self.request_id,
            completed: self.progress.completed,
            total: self.progress.total,
            deleted_locations: std::mem::take(&mut self.progress.pending_locations),
        });
    }

    async fn finish_cancelled(mut self, not_attempted: Vec<Location>) {
        if let Some(leftovers) = self.leftovers.take() {
            leftovers.clean_up().await;
        }
        (self.emit)(cancelled_event(
            self.request_id,
            std::mem::take(&mut self.outcome.deleted_locations),
            std::mem::take(&mut self.outcome.failed_locations),
            not_attempted,
            std::mem::take(&mut self.outcome.affected_locations),
        ));
    }

    async fn finish(mut self) {
        if let Some(leftovers) = self.leftovers.take() {
            leftovers.clean_up().await;
        }
        let outcome = std::mem::take(&mut self.outcome);
        if outcome.errors.is_empty() {
            (self.emit)(OperationEvent::Deleted {
                request_id: self.request_id,
                locations: outcome.deleted_locations,
            });
            return;
        }
        let has_non_retryable_failures = outcome.errors.len() > outcome.retryable_locations.len();
        let mut message = deletion_error_summary(&outcome.errors, self.deleter.permanent);
        let removed_any =
            self.deleter.deadline.removed() > 0 || !outcome.deleted_locations.is_empty();
        if self.deleter.permanent && removed_any {
            message.push_str("\n\n");
            message.push_str(&crate::i18n::tr("Some entries were already deleted."));
        }
        let one_of_several = outcome.errors.len() > 1;
        let blocker = DeleteBlocker::first_revealable(outcome.blockers)
            .await
            .map(|blocker| DeleteBlocker {
                one_of_several,
                ..blocker
            });
        (self.emit)(OperationEvent::CompletedWithErrors {
            request_id: self.request_id,
            deleted_locations: outcome.deleted_locations,
            retryable_locations: outcome.retryable_locations,
            has_non_retryable_failures,
            message,
            blocker,
        });
    }
}

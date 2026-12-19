// SPDX-License-Identifier: MIT

#[cfg(any(test, feature = "test-support"))]
use std::cell::Cell;
use std::{
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use super::{
    copy_engine::{self, Barrier, Manifest, Unlinks},
    delete_moved_sources,
    deletion::{delete_gio_move_source, permanently_delete_local_path_if_unchanged},
    device_flush_failure, io_error,
    merge_aside::MergeAside,
    moving::{native_path, validate_transfer_source},
    progress::TransferProgressTracker,
    removable_roots_for_paths,
    replacement::{DisplacedOriginal, original_not_removed, remove_displaced_original},
};
use crate::{
    adapters::{location_for_file, volume::MountKey},
    model::Location,
    services::{
        KeptCause, KeptItem, OperationEvent, OperationRequestId, PasteRequest, SpecialKind,
        TransferConflict, TransferReport,
    },
};

trait BarrierLike {
    type Key: Copy + Eq;

    fn mount_key(&self) -> Self::Key;
    fn covers_same_target(&self, other: &Self) -> bool;
    fn precedes(&self, other: &Self) -> bool;
    fn flushes(&self) -> bool;
}

impl BarrierLike for Barrier {
    type Key = MountKey;

    fn mount_key(&self) -> MountKey {
        self.key
    }

    fn covers_same_target(&self, other: &Self) -> bool {
        Barrier::covers_same_target(self, other)
    }

    fn precedes(&self, other: &Self) -> bool {
        Barrier::precedes(self, other)
    }

    fn flushes(&self) -> bool {
        Barrier::flushes(self)
    }
}

struct BatchFlushing<T, B, D> {
    barriers: std::vec::IntoIter<B>,
    entries: Vec<(T, D)>,
}

impl<T, B, D> BatchFlushing<T, B, D> {
    fn next_barrier(&mut self) -> Option<B> {
        self.barriers.next()
    }

    fn fail<FE, E>(
        self,
        error: &FE,
        mut on_flush_error: impl FnMut(&D, &FE) -> E,
    ) -> Vec<(T, Result<(), E>)> {
        let mut settled = Vec::with_capacity(self.entries.len());
        for (tag, deletions) in self.entries {
            settled.push((tag, Err(on_flush_error(&deletions, error))));
        }
        settled
    }

    fn into_deleting<E>(mut self) -> BatchDeleting<T, D, E>
    where
        D: IntoIterator,
    {
        debug_assert!(self.barriers.next().is_none());
        let settled = Vec::with_capacity(self.entries.len());
        BatchDeleting {
            entries: self.entries.into_iter(),
            settled,
        }
    }
}

struct BatchDeleting<T, D, E> {
    entries: std::vec::IntoIter<(T, D)>,
    settled: Vec<(T, Result<(), E>)>,
}

impl<T, D: IntoIterator, E> BatchDeleting<T, D, E> {
    fn next_entry(&mut self) -> Option<EntryDeleting<T, D::IntoIter, E>> {
        let (tag, deletions) = self.entries.next()?;
        Some(EntryDeleting {
            tag,
            deletions: deletions.into_iter(),
            error: None,
        })
    }

    fn finish_entry(&mut self, entry: EntryDeleting<T, D::IntoIter, E>) {
        let result = match entry.error {
            Some(error) => Err(error),
            None => Ok(()),
        };
        self.settled.push((entry.tag, result));
    }

    fn finish(self) -> Vec<(T, Result<(), E>)> {
        self.settled
    }
}

struct EntryDeleting<T, I, E> {
    tag: T,
    deletions: I,
    error: Option<E>,
}

impl<T, I: Iterator, E> EntryDeleting<T, I, E> {
    fn next_deletion(&mut self) -> Option<I::Item> {
        if self.error.is_some() {
            return None;
        }
        self.deletions.next()
    }

    fn record(&mut self, result: Result<(), E>) {
        if let Err(error) = result {
            self.error = Some(error);
        }
    }
}

pub(super) enum Deletion {
    Sources(gio::File, Manifest),
    /// With the links a GIO copy left out of it, which stay.
    Source(gio::File, Vec<gio::File>),
    Displaced(DisplacedOriginal, PathBuf),
    Aside(MergeAside),
    StageError(glib::Error),
}

async fn delete_source(
    source: &gio::File,
    kept: &[gio::File],
    progress: Option<&TransferProgressTracker>,
    cancellable: &gio::Cancellable,
) -> Result<(), glib::Error> {
    // A URI can name a different folder by the time the destination flushes.
    validate_transfer_source(progress, source, cancellable).await?;
    if kept.is_empty()
        && let Some(path) = native_path(source)
    {
        return permanently_delete_local_path_if_unchanged(path, None, cancellable.clone()).await;
    }
    let deleted = delete_gio_move_source(source, kept, progress, cancellable).await;
    if let Some(progress) = progress {
        progress.report(TransferReport {
            kept: kept
                .iter()
                .filter_map(|link| {
                    Some(KeptItem {
                        location: location_for_file(link)?,
                        cause: KeptCause::Skipped(SpecialKind::Symlink),
                    })
                })
                .collect(),
            ..TransferReport::default()
        });
    }
    deleted
}

impl Deletion {
    async fn run(
        self,
        progress: Option<&TransferProgressTracker>,
        unlinks: &Arc<Unlinks>,
        cancellable: &gio::Cancellable,
    ) -> Result<(), glib::Error> {
        match self {
            Self::Sources(source, manifest) => {
                delete_moved_sources(&source, manifest, unlinks.clone(), progress, cancellable)
                    .await
            }
            Self::Source(source, kept) => {
                delete_source(&source, &kept, progress, cancellable).await
            }
            Self::Displaced(original, target) => {
                let kept_in = original.kept_in().to_os_string();
                let kept = target.with_file_name(&kept_in).join(&original.name);
                let Err(error) = remove_displaced_original(original, unlinks.leftovers()).await
                else {
                    return Ok(());
                };
                let Some(progress) = progress else {
                    let name = target.file_name().unwrap_or_default().to_string_lossy();
                    return Err(io_error(original_not_removed(&name, &kept_in, &error)));
                };
                progress.report(TransferReport {
                    kept: vec![KeptItem {
                        location: Location::local(kept),
                        cause: KeptCause::OriginalNotRemoved(crate::services::gio_error_detail(
                            &error,
                        )),
                    }],
                    ..TransferReport::default()
                });
                Ok(())
            }
            Self::Aside(aside) => aside.remove(progress, unlinks.leftovers()).await,
            Self::StageError(error) => Err(error),
        }
    }

    fn kept(&self, flush: &str) -> String {
        match self {
            Self::Sources(..) | Self::Source(..) | Self::StageError(..) => flush.to_owned(),
            Self::Displaced(original, target) => original_not_removed(
                &target.file_name().unwrap_or_default().to_string_lossy(),
                original.kept_in(),
                &io_error(flush),
            ),
            Self::Aside(aside) => aside.not_removed(&io_error(flush)).message().to_owned(),
        }
    }
}

#[derive(Default)]
pub(super) struct Owed {
    /// Opened before the copy wrote; none where only GIO can reach it.
    pub barrier: Option<Barrier>,
    pub nested: Vec<Barrier>,
    deletions: Vec<Deletion>,
}

struct OwedCore<B, D> {
    pub barrier: Option<B>,
    pub nested: Vec<B>,
    deletions: D,
}

impl Owed {
    pub(super) fn owe(&mut self, deletion: Deletion) {
        self.deletions.push(deletion);
    }

    fn into_core(self) -> OwedCore<Barrier, Vec<Deletion>> {
        OwedCore {
            barrier: self.barrier,
            nested: self.nested,
            deletions: self.deletions,
        }
    }

    pub(super) fn follow_renames(&mut self, renamed: &[(PathBuf, PathBuf)]) {
        for deletion in &mut self.deletions {
            if let Deletion::Sources(_, manifest) = deletion {
                for (from, to) in renamed {
                    manifest.follow_rename(from, to);
                }
            }
        }
    }

    pub(super) async fn settle(
        self,
        progress: Option<&TransferProgressTracker>,
        cancellable: &gio::Cancellable,
    ) -> Result<(), glib::Error> {
        if self.deletions.is_empty() {
            return Ok(());
        }
        let mut batch = Batch::new(None, now());
        batch.add((), self.into_core(), 0);
        batch
            .close(progress, &Arc::default(), cancellable)
            .await
            .pop()
            .map_or(Ok(()), |((), settled)| settled)
    }
}

pub(super) async fn flush(barrier: Barrier) -> Result<(), String> {
    let removable = !removable_roots_for_paths(std::slice::from_ref(&barrier.path))
        .await
        .is_empty();
    copy_engine::reach(barrier, removable)
        .await
        .map_err(|error| device_flush_failure(&error))
}

fn flush_failure_error(deletions: &[Deletion], flush: &str) -> glib::Error {
    // Each other message names where an original stays, and includes `flush`.
    let message = deletions
        .iter()
        .map(|deletion| deletion.kept(flush))
        .filter(|message| message != flush)
        .reduce(|first, second| crate::i18n::join_sentences(&first, &second))
        .unwrap_or_else(|| flush.to_owned());
    io_error(message)
}

#[derive(Clone, Copy)]
pub(super) struct Limits {
    pub items: usize,
    pub bytes: u64,
    /// Time since its first entry, checked as items finish.
    pub age: Duration,
}

const LIMITS: Limits = Limits {
    items: 256,
    bytes: 1 << 30,
    age: Duration::from_secs(5),
};

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static TEST_LIMITS: Cell<Option<Limits>> = const { Cell::new(None) };
}

#[cfg(test)]
pub(super) fn set_batch_limits_for_test(limits: Option<Limits>) {
    TEST_LIMITS.set(limits);
}

fn limits() -> Limits {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(limits) = TEST_LIMITS.get() {
        return limits;
    }
    LIMITS
}

#[cfg(any(test, feature = "test-support"))]
static TEST_CLOCK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(test)]
pub(super) fn advance_batch_clock_for_test(by: Option<Duration>) {
    use std::sync::atomic::Ordering;
    match by {
        Some(by) => {
            let millis = u64::try_from(by.as_millis()).unwrap_or(u64::MAX);
            TEST_CLOCK.fetch_add(millis, Ordering::SeqCst);
        }
        None => TEST_CLOCK.store(0, Ordering::SeqCst),
    }
}

fn now() -> Instant {
    #[cfg(any(test, feature = "test-support"))]
    {
        let advanced = TEST_CLOCK.load(std::sync::atomic::Ordering::SeqCst);
        Instant::now() + Duration::from_millis(advanced)
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        Instant::now()
    }
}

struct Batch<T, B: BarrierLike = Barrier, D = Vec<Deletion>, C = Instant> {
    key: Option<B::Key>,
    barriers: Vec<B>,
    entries: Vec<(T, D)>,
    started: C,
    copied: u64,
}

impl<T, B: BarrierLike, D, C> Batch<T, B, D, C> {
    fn new(key: Option<B::Key>, started: C) -> Self {
        Self {
            key,
            barriers: Vec::new(),
            entries: Vec::new(),
            started,
            copied: 0,
        }
    }

    fn add(&mut self, tag: T, owed: OwedCore<B, D>, copied: u64) {
        self.copied = self.copied.saturating_add(copied);
        if let Some(barrier) = owed.barrier {
            add_barrier(&mut self.barriers, barrier);
        }
        for barrier in owed.nested {
            add_barrier(&mut self.barriers, barrier);
        }
        self.entries.push((tag, owed.deletions));
    }

    fn due_with(&self, limits: Limits, elapsed: Duration) -> bool {
        self.key.is_none()
            || self.entries.len() >= limits.items
            || self.copied >= limits.bytes
            || elapsed >= limits.age
    }

    fn any_flushes(&self) -> bool {
        self.barriers.iter().any(BarrierLike::flushes)
    }

    fn into_flushing(self) -> BatchFlushing<T, B, D> {
        BatchFlushing {
            barriers: self.barriers.into_iter(),
            entries: self.entries,
        }
    }
}

impl<T> Batch<T> {
    fn due(&self) -> bool {
        self.due_with(limits(), now().saturating_duration_since(self.started))
    }

    /// A failed flush deletes nothing.
    async fn close(
        mut self,
        progress: Option<&TransferProgressTracker>,
        unlinks: &Arc<Unlinks>,
        cancellable: &gio::Cancellable,
    ) -> Vec<(T, Result<(), glib::Error>)> {
        for (_, deletions) in &mut self.entries {
            for deletion in deletions {
                if let Deletion::Sources(_, manifest) = deletion {
                    unlinks.register_manifest(manifest);
                }
            }
        }
        let mut flushing = self.into_flushing();
        while let Some(barrier) = flushing.next_barrier() {
            if let Err(error) = flush(barrier).await {
                return flushing.fail(&error, |deletions, err| flush_failure_error(deletions, err));
            }
        }
        let mut deleting = flushing.into_deleting();
        while let Some(mut entry) = deleting.next_entry() {
            while let Some(deletion) = entry.next_deletion() {
                let result = deletion.run(progress, unlinks, cancellable).await;
                entry.record(result);
            }
            deleting.finish_entry(entry);
        }
        deleting.finish()
    }
}

fn add_barrier<B: BarrierLike>(barriers: &mut Vec<B>, barrier: B) {
    match barriers
        .iter()
        .position(|kept| kept.covers_same_target(&barrier))
    {
        Some(index) => {
            let mut kept = Some(barriers.swap_remove(index));
            keep_earliest(&mut kept, barrier);
            if let Some(kept) = kept {
                barriers.push(kept);
            }
        }
        None => barriers.push(barrier),
    }
}

fn keep_earliest<B: BarrierLike>(kept: &mut Option<B>, barrier: B) {
    if kept.as_ref().is_none_or(|kept| barrier.precedes(kept)) {
        *kept = Some(barrier);
    }
}

struct Batches<T, B: BarrierLike = Barrier, D = Vec<Deletion>, C = Instant> {
    open: Vec<Batch<T, B, D, C>>,
}

impl<T, B: BarrierLike, D, C> Batches<T, B, D, C> {
    fn new() -> Self {
        Self { open: Vec::new() }
    }

    fn add(&mut self, tag: T, owed: OwedCore<B, D>, copied: u64, started: C) {
        let key = owed.barrier.as_ref().map(BarrierLike::mount_key);
        let index = match self
            .open
            .iter()
            .position(|batch| key.is_some() && batch.key == key)
        {
            Some(index) => index,
            None => {
                self.open.push(Batch::new(key, started));
                self.open.len() - 1
            }
        };
        self.open[index].add(tag, owed, copied);
    }

    fn take(
        &mut self,
        mut close: impl FnMut(&Batch<T, B, D, C>) -> bool,
    ) -> Vec<Batch<T, B, D, C>> {
        let (closed, open) = std::mem::take(&mut self.open)
            .into_iter()
            .partition(|batch| close(batch));
        self.open = open;
        closed
    }
}

pub(super) struct Done {
    pub index: usize,
    pub moved_to: Option<Location>,
}

pub(super) struct Source {
    pub location: Location,
    pub merged: bool,
}

pub(super) struct Settling {
    request_id: OperationRequestId,
    sources: Vec<Source>,
    moving: bool,
    emit: Rc<dyn Fn(OperationEvent)>,
    progress: Rc<TransferProgressTracker>,
    batches: Batches<Done>,
    unlinks: Arc<Unlinks>,
    completed: Vec<usize>,
    failed: Vec<usize>,
    failures: Vec<String>,
}

impl Settling {
    pub(super) fn new(
        request_id: OperationRequestId,
        (sources, moving): (Vec<Source>, bool),
        emit: Rc<dyn Fn(OperationEvent)>,
        progress: Rc<TransferProgressTracker>,
    ) -> Self {
        Self {
            request_id,
            sources,
            moving,
            emit,
            progress,
            batches: Batches::new(),
            unlinks: Arc::default(),
            completed: Vec::new(),
            failed: Vec::new(),
            failures: Vec::new(),
        }
    }

    pub(super) fn paste(
        request: &PasteRequest,
        emit: Rc<dyn Fn(OperationEvent)>,
        progress: Rc<TransferProgressTracker>,
    ) -> Self {
        let sources = request
            .items
            .iter()
            .map(|item| Source {
                location: item.source.clone(),
                merged: item.conflict == TransferConflict::Merge,
            })
            .collect();
        Self::new(request.id, (sources, request.move_sources), emit, progress)
    }

    fn done(&mut self, done: Done) {
        let source = &self.sources[done.index];
        if self.moving {
            // A skipped no-op (`moved_to: None`) or unchanged target did not
            // relocate the source, so keep it out of completed moves.
            let Some(to) = done.moved_to.filter(|to| *to != source.location) else {
                return;
            };
            (self.emit)(OperationEvent::ItemMoved {
                request_id: self.request_id,
                from: source.location.clone(),
                to,
                merged: source.merged,
            });
        }
        self.completed.push(done.index);
    }

    pub(super) fn unlinks(&self) -> Arc<Unlinks> {
        self.unlinks.clone()
    }

    pub(super) async fn owe(&mut self, done: Done, mut owed: Owed, copied: u64, last: bool) {
        if owed.deletions.is_empty() {
            self.done(done);
            return;
        }
        for deletion in &mut owed.deletions {
            if let Deletion::Sources(_, manifest) = deletion {
                self.unlinks.register_manifest(manifest);
            }
        }
        self.batches.add(done, owed.into_core(), copied, now());
        if !last {
            let due = self.batches.take(Batch::due);
            self.close(due).await;
        }
    }

    async fn close(&mut self, batches: Vec<Batch<Done>>) {
        // What complete copies owe is finished whatever stops the paste.
        let cancellable = gio::Cancellable::new();
        for batch in batches {
            let closed = batch
                .close(Some(&self.progress), &self.unlinks, &cancellable)
                .await;
            for (done, result) in closed {
                match result {
                    Ok(()) => self.done(done),
                    Err(error) => {
                        self.failed.push(done.index);
                        let message = crate::services::gio_error_message(&error);
                        if !self.failures.contains(&message) {
                            self.failures.push(message);
                        }
                    }
                }
            }
        }
    }

    /// Closes every batch; the last barrier shows as writing to the device.
    pub(super) async fn finish(&mut self) {
        let batches = self.batches.take(|_| true);
        if batches.iter().any(Batch::any_flushes) {
            (self.emit)(OperationEvent::FlushingToDevice {
                request_id: self.request_id,
            });
        }
        self.close(batches).await;
    }

    pub(super) fn failure(&self) -> Option<String> {
        self.failures
            .iter()
            .cloned()
            .reduce(|first, second| crate::i18n::join_sentences(&first, &second))
    }

    fn locations(&self, indices: &[usize]) -> Vec<Location> {
        let mut indices = indices.to_vec();
        indices.sort_unstable();
        indices
            .into_iter()
            .map(|index| self.sources[index].location.clone())
            .collect()
    }

    pub(super) fn completed(&self) -> Vec<Location> {
        self.locations(&self.completed)
    }

    pub(super) fn failed(&self) -> Vec<Location> {
        self.locations(&self.failed)
    }
}

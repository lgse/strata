// SPDX-License-Identifier: MIT

//! Bounded GIO directory measurement, independent of browser widgets.

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    future::Future,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::Poll,
    time::{Duration, Instant},
};

use futures_channel::oneshot;
use gio::prelude::*;

use super::gio_close::Closing;
use super::local_files::{info_is_hidden, info_is_symlink};
use super::volume::{mount_lanes, mount_watch};
use crate::services::file_activity::{self, Hold};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MeasurementIssues {
    pub unreadable: bool,
    pub timed_out: bool,
    pub depth_limited: bool,
    pub direct_incomplete: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DirectorySummary {
    pub item_count: usize,
    /// Entries directly under the measured root, including hidden files and symlinks.
    pub child_count: u64,
    pub total_size: u64,
    pub visible_file_count: usize,
    pub visible_folder_count: usize,
    pub issues: MeasurementIssues,
}

impl DirectorySummary {
    pub fn truncated(&self) -> bool {
        self.issues.unreadable || self.issues.timed_out || self.issues.depth_limited
    }

    /// Whether the measured root's own direct listing finished completely.
    pub fn child_count_complete(&self) -> bool {
        !self.issues.direct_incomplete
    }

    pub fn include(&mut self, child: Self) {
        self.item_count = self.item_count.saturating_add(child.item_count);
        self.child_count = self.child_count.saturating_add(child.child_count);
        self.total_size = self.total_size.saturating_add(child.total_size);
        self.visible_file_count = self
            .visible_file_count
            .saturating_add(child.visible_file_count);
        self.visible_folder_count = self
            .visible_folder_count
            .saturating_add(child.visible_folder_count);
        self.issues.unreadable |= child.issues.unreadable;
        self.issues.timed_out |= child.issues.timed_out;
        self.issues.depth_limited |= child.issues.depth_limited;
    }
}

const DIRECTORY_ATTRIBUTES: &str =
    "standard::name,standard::type,standard::is-symlink,standard::size,standard::is-hidden";
const ENUMERATION_BATCH_SIZE: i32 = 512;
const PROGRESS_BATCH_SIZE: usize = 64;
const PARALLEL_DIRECTORIES: usize = 8;
const MAX_DEPTH: usize = 64;
const TIME_BUDGET: Duration = Duration::from_secs(300);
const IO_TIMEOUT: Duration = mount_lanes::NOT_RESPONDING_AFTER;

#[derive(Clone, Copy)]
struct MeasurementLimits {
    max_depth: usize,
    time_budget: Duration,
    io_timeout: Duration,
}

#[derive(Clone)]
enum LaneTarget {
    Native(PathBuf),
    Remote(String),
}

impl LaneTarget {
    fn of(file: &gio::File) -> Self {
        if file.is_native()
            && let Some(path) = file.path()
        {
            return Self::Native(path);
        }
        Self::Remote(mount_lanes::authority(&file.uri()))
    }

    fn admit(&self) -> Result<Rc<mount_lanes::Admitted>, mount_lanes::Unanswered> {
        match self {
            Self::Native(path) => mount_lanes::admit(path, mount_lanes::Class::Interactive),
            Self::Remote(authority) => {
                mount_lanes::admit_remote(authority.clone(), mount_lanes::Class::Interactive)
            }
        }
        .map(Rc::new)
    }
}

struct MountLane {
    target: LaneTarget,
    admitted: Rc<mount_lanes::Admitted>,
    stalled: Cell<bool>,
    withdraw_on_cancel: bool,
}

impl MountLane {
    fn admit(file: &gio::File) -> Result<Rc<Self>, mount_lanes::Unanswered> {
        Self::admit_target(LaneTarget::of(file), !file.is_native())
    }

    fn admit_target(
        target: LaneTarget,
        withdraw_on_cancel: bool,
    ) -> Result<Rc<Self>, mount_lanes::Unanswered> {
        let admitted = target.admit()?;
        Ok(Rc::new(Self {
            target,
            admitted,
            stalled: Cell::new(false),
            withdraw_on_cancel,
        }))
    }

    fn is_stalled(&self) -> bool {
        self.stalled.get()
    }

    fn mark_stalled(&self) {
        self.stalled.set(true);
    }
}

enum LaneState {
    Unlaned,
    Active(Rc<MountLane>),
    Refused,
}

enum IoError {
    Glib(glib::Error),
    BudgetExhausted,
    MountStalled,
}

struct CancelGuard {
    cancellable: gio::Cancellable,
    withdraw: Option<Rc<mount_lanes::Admitted>>,
    armed: bool,
}

impl CancelGuard {
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for CancelGuard {
    fn drop(&mut self) {
        if self.armed {
            self.cancellable.cancel();
            if let Some(admitted) = &self.withdraw {
                admitted.withdraw();
            }
        }
    }
}

struct WalkScope {
    directory: gio::File,
    depth: usize,
    hidden_ancestor: bool,
    budget: Rc<MeasurementBudget>,
}

struct MeasurementBudget {
    deadline: Instant,
    max_depth: usize,
    io_timeout: Duration,
    total: Cell<DirectorySummary>,
    reported: Cell<DirectorySummary>,
    on_progress: Box<dyn Fn(DirectorySummary)>,
    stopped: Arc<AtomicBool>,
    nested_mounts: HashSet<PathBuf>,
    pseudo_mounts: HashSet<PathBuf>,
    inside_pseudo: bool,
    lane: RefCell<LaneState>,
    spare_reads: Cell<usize>,
}

impl MeasurementBudget {
    fn new(
        limits: MeasurementLimits,
        mounts: WalkMounts,
        on_progress: impl Fn(DirectorySummary) + 'static,
    ) -> Self {
        Self {
            deadline: Instant::now() + limits.time_budget,
            max_depth: limits.max_depth,
            io_timeout: limits.io_timeout,
            total: Cell::default(),
            reported: Cell::default(),
            on_progress: Box::new(on_progress),
            stopped: Arc::default(),
            nested_mounts: mounts.nested,
            pseudo_mounts: mounts.pseudo,
            inside_pseudo: mounts.inside_pseudo,
            lane: RefCell::new(LaneState::Unlaned),
            spare_reads: Cell::new(mounts.parallel_reads),
        }
    }

    #[cfg(test)]
    fn for_test(on_progress: impl Fn(DirectorySummary) + 'static) -> Rc<Self> {
        Rc::new(Self::new(
            MeasurementLimits {
                max_depth: MAX_DEPTH,
                time_budget: TIME_BUDGET,
                io_timeout: IO_TIMEOUT,
            },
            WalkMounts::default(),
            on_progress,
        ))
    }

    fn hold(&self, directory: &gio::File) -> Result<Option<Hold>, ()> {
        let Some(path) = directory.path() else {
            return Ok(None);
        };
        let stopped = self.stopped.clone();
        file_activity::hold([path], move || stopped.store(true, Ordering::Release))
            .map(Some)
            .map_err(|_| self.stopped.store(true, Ordering::Release))
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    fn report_progress(&self) {
        let total = self.total.get();
        if self.reported.replace(total) != total {
            (self.on_progress)(total);
        }
    }

    fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    fn exhausted(&self) -> bool {
        Instant::now() >= self.deadline
    }

    fn current_lane(&self) -> Option<Rc<MountLane>> {
        match &*self.lane.borrow() {
            LaneState::Active(lane) => Some(lane.clone()),
            LaneState::Unlaned | LaneState::Refused => None,
        }
    }

    fn set_lane(&self, state: LaneState) {
        self.lane.replace(state);
    }

    fn take_lane_target(&self) -> Option<(LaneTarget, bool)> {
        match self.lane.replace(LaneState::Unlaned) {
            LaneState::Active(lane) => Some((lane.target.clone(), lane.withdraw_on_cancel)),
            LaneState::Unlaned | LaneState::Refused => None,
        }
    }

    fn lane_stalled(&self) -> bool {
        match &*self.lane.borrow() {
            LaneState::Unlaned => false,
            LaneState::Active(lane) => lane.is_stalled(),
            LaneState::Refused => true,
        }
    }

    fn is_nested_mount(&self, file: &gio::File) -> bool {
        !self.nested_mounts.is_empty()
            && file.is_native()
            && file
                .path()
                .is_some_and(|path| self.nested_mounts.contains(&path))
    }

    fn stored_size(&self, info: &gio::FileInfo) -> u64 {
        if self.inside_pseudo {
            return 0;
        }
        if info.file_type() == gio::FileType::Regular
            && info.has_attribute(gio::FILE_ATTRIBUTE_STANDARD_SIZE)
        {
            info.size().max(0) as u64
        } else {
            0
        }
    }

    fn is_pseudo_mount(&self, file: &gio::File) -> bool {
        !self.pseudo_mounts.is_empty()
            && file.is_native()
            && file
                .path()
                .is_some_and(|path| self.pseudo_mounts.contains(&path))
    }
}

#[derive(Default)]
struct WalkMounts {
    nested: HashSet<PathBuf>,
    pseudo: HashSet<PathBuf>,
    inside_pseudo: bool,
    parallel_reads: usize,
}

impl WalkMounts {
    /// Folder reads overlap only inside one local filesystem: a nested mount swaps the walk's
    /// single lane, and a share that stops answering would hold every read started on it.
    fn under(root: &gio::File) -> Self {
        let Some(root_path) = root.path().filter(|_| root.is_native()) else {
            return Self::default();
        };
        let mounts = mount_watch::latest();
        let inside_pseudo = mounts.is_kernel_pseudo_fs(&root_path);
        let pseudo: HashSet<_> = mounts
            .kernel_pseudo_mounts()
            .filter(|point| *point != root_path && point.starts_with(&root_path))
            .map(Path::to_path_buf)
            .collect();
        let nested: HashSet<_> = mounts
            .points()
            .filter(|(_, point)| *point != root_path && point.starts_with(&root_path))
            .filter(|(_, point)| !pseudo.contains(*point))
            .map(|(_, point)| point.to_path_buf())
            .collect();
        let parallel_reads = if nested.is_empty() && !mounts.is_remote_share(&root_path) {
            PARALLEL_DIRECTORIES
        } else {
            0
        };
        Self {
            nested,
            pseudo,
            inside_pseudo,
            parallel_reads,
        }
    }
}

/// One of the walk's overlapped folder reads, given back when the folder is done.
///
/// The walk shares one count: each folder being read holds a directory handle open, so a
/// count per folder would multiply with depth.
struct ParallelRead(Rc<MeasurementBudget>);

impl ParallelRead {
    fn claim(budget: &Rc<MeasurementBudget>) -> Option<Self> {
        let spare = budget.spare_reads.get().checked_sub(1)?;
        budget.spare_reads.set(spare);
        Some(Self(budget.clone()))
    }
}

impl Drop for ParallelRead {
    fn drop(&mut self) {
        self.0.spare_reads.set(self.0.spare_reads.get() + 1);
    }
}

fn mount_stalled_error() -> glib::Error {
    glib::Error::new(gio::IOErrorEnum::TimedOut, "The mount is not responding")
}

fn timed_out_summary() -> DirectorySummary {
    DirectorySummary {
        issues: MeasurementIssues {
            timed_out: true,
            direct_incomplete: true,
            ..MeasurementIssues::default()
        },
        ..DirectorySummary::default()
    }
}

async fn run_laned_io<T: 'static>(
    budget: &MeasurementBudget,
    start: impl FnOnce(Option<&gio::Cancellable>, Box<dyn FnOnce(Result<T, glib::Error>)>),
) -> Result<T, IoError> {
    if budget.exhausted() {
        return Err(IoError::BudgetExhausted);
    }
    if budget.lane_stalled() {
        return Err(IoError::MountStalled);
    }
    let lane = budget.current_lane();
    let remaining = budget.remaining();
    let (limit, is_budget_limit) = if remaining < budget.io_timeout {
        (remaining, true)
    } else {
        (budget.io_timeout, false)
    };

    let cancellable = gio::Cancellable::new();
    let (sender, receiver) = oneshot::channel();
    let callback_admitted = lane.as_ref().map(|lane| lane.admitted.clone());
    let withdraw = lane
        .as_ref()
        .filter(|lane| lane.withdraw_on_cancel)
        .map(|lane| lane.admitted.clone());
    let mut guard = CancelGuard {
        cancellable: cancellable.clone(),
        withdraw: withdraw.clone(),
        armed: true,
    };

    start(
        Some(&cancellable),
        Box::new(move |result| {
            if let Some(admitted) = &callback_admitted {
                admitted.progress().answered(&result);
            }
            let _ = sender.send(result);
        }),
    );

    let timed = glib::future_with_timeout(limit, receiver).await;
    guard.disarm();
    match timed {
        Ok(Ok(Ok(value))) => Ok(value),
        Ok(Ok(Err(error))) => Err(IoError::Glib(error)),
        Ok(Err(_)) => Err(IoError::Glib(glib::Error::new(
            gio::IOErrorEnum::Cancelled,
            "Directory measurement was cancelled",
        ))),
        Err(_) => {
            cancellable.cancel();
            if is_budget_limit {
                if let Some(admitted) = withdraw {
                    admitted.withdraw();
                }
                return Err(IoError::BudgetExhausted);
            }
            if let Some(lane) = &lane {
                lane.mark_stalled();
            }
            Err(IoError::MountStalled)
        }
    }
}

async fn enumerate_children_in_lane(
    file: &gio::File,
    budget: &MeasurementBudget,
) -> Result<Closing<gio::FileEnumerator>, IoError> {
    let native = file.is_native();
    run_laned_io(budget, |cancellable, done| {
        let interrupt = (!native).then_some(cancellable).flatten();
        file.enumerate_children_async(
            DIRECTORY_ATTRIBUTES,
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            glib::Priority::DEFAULT,
            interrupt,
            move |output| done(output.map(Closing::new)),
        );
    })
    .await
}

async fn next_files_in_lane(
    enumerator: &Closing<gio::FileEnumerator>,
    budget: &MeasurementBudget,
) -> Result<Vec<gio::FileInfo>, IoError> {
    run_laned_io(budget, |cancellable, done| {
        enumerator.next_files_async(
            ENUMERATION_BATCH_SIZE,
            glib::Priority::DEFAULT,
            cancellable,
            done,
        );
    })
    .await
}

#[cfg(test)]
async fn enumerate_children(file: &gio::File) -> Result<Closing<gio::FileEnumerator>, glib::Error> {
    super::gio_close::enumerate_children(
        file,
        DIRECTORY_ATTRIBUTES,
        gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
        None,
    )
    .await
}

pub async fn summarize_directory(root: &gio::File) -> Result<DirectorySummary, glib::Error> {
    summarize_directory_with_progress(root, |_| {}).await
}

pub async fn summarize_directory_with_progress(
    root: &gio::File,
    on_progress: impl Fn(DirectorySummary) + 'static,
) -> Result<DirectorySummary, glib::Error> {
    summarize_directory_with_budget(root, MAX_DEPTH, TIME_BUDGET, on_progress).await
}

async fn summarize_directory_with_budget(
    root: &gio::File,
    max_depth: usize,
    time_budget: Duration,
    on_progress: impl Fn(DirectorySummary) + 'static,
) -> Result<DirectorySummary, glib::Error> {
    summarize_directory_with_limits(
        root,
        MeasurementLimits {
            max_depth,
            time_budget,
            io_timeout: IO_TIMEOUT,
        },
        on_progress,
    )
    .await
}

async fn summarize_directory_with_limits(
    root: &gio::File,
    limits: MeasurementLimits,
    on_progress: impl Fn(DirectorySummary) + 'static,
) -> Result<DirectorySummary, glib::Error> {
    on_progress(DirectorySummary::default());
    let budget = Rc::new(MeasurementBudget::new(
        limits,
        WalkMounts::under(root),
        on_progress,
    ));
    if budget.exhausted() {
        return Ok(timed_out_summary());
    }
    let Ok(_hold) = budget.hold(root) else {
        return Ok(DirectorySummary {
            issues: MeasurementIssues {
                unreadable: true,
                direct_incomplete: true,
                ..MeasurementIssues::default()
            },
            ..DirectorySummary::default()
        });
    };
    let lane = MountLane::admit(root).map_err(|_| mount_stalled_error())?;
    budget.set_lane(LaneState::Active(lane));
    let enumerator = match enumerate_children_in_lane(root, &budget).await {
        Ok(enumerator) => enumerator,
        Err(IoError::BudgetExhausted) => return Ok(timed_out_summary()),
        Err(IoError::MountStalled) => return Err(mount_stalled_error()),
        Err(IoError::Glib(error)) => return Err(error),
    };
    measure_children(root, enumerator, 0, false, budget).await
}

fn apply_batch_error(
    summary: &mut DirectorySummary,
    child_depth: usize,
    error: IoError,
) -> Result<(), glib::Error> {
    match error {
        IoError::BudgetExhausted => summary.issues.timed_out = true,
        IoError::MountStalled if child_depth == 0 && summary.item_count == 0 => {
            return Err(mount_stalled_error());
        }
        IoError::MountStalled => summary.issues.unreadable = true,
        IoError::Glib(error) if summary.item_count == 0 => return Err(error),
        // Keep bytes already reported to the UI if a later batch becomes unreadable.
        IoError::Glib(_) => summary.issues.unreadable = true,
    }
    Ok(())
}

async fn measure_together(
    parts: impl IntoIterator<Item = impl Future<Output = DirectorySummary>>,
) -> DirectorySummary {
    let mut running: Vec<_> = parts.into_iter().map(Box::pin).collect();
    let mut total = DirectorySummary::default();
    std::future::poll_fn(|cx| {
        running.retain_mut(|part| match part.as_mut().poll(cx) {
            Poll::Ready(measured) => {
                total.include(measured);
                false
            }
            Poll::Pending => true,
        });
        if running.is_empty() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
    total
}

fn descends(scope: &WalkScope, info: &gio::FileInfo) -> bool {
    info.file_type() == gio::FileType::Directory
        && !info_is_symlink(info)
        && scope.depth < scope.budget.max_depth
}

struct Batch<'a> {
    scope: &'a WalkScope,
    enumerator: &'a Closing<gio::FileEnumerator>,
    summary: &'a mut DirectorySummary,
    queued: Vec<(gio::FileInfo, ParallelRead)>,
}

impl Batch<'_> {
    fn must_stop(&mut self) -> bool {
        let budget = &self.scope.budget;
        if budget.stopped() || budget.lane_stalled() {
            self.summary.issues.unreadable = true;
        } else if budget.exhausted() {
            self.summary.issues.timed_out = true;
        } else {
            return false;
        }
        true
    }

    /// Reads the queued folders together, before the walk starts a folder listed after them.
    ///
    /// That keeps the stop-on-stall order of reading them in turn: once one of them stalls,
    /// no later sibling is opened.
    async fn drain(&mut self) -> bool {
        if self.queued.is_empty() {
            return true;
        }
        if self.must_stop() {
            return false;
        }
        let scope = self.scope;
        let folders = self.queued.drain(..).map(|(info, read)| async move {
            let _read = read;
            measure_entry(scope, info).await
        });
        self.summary.include(measure_together(folders).await);
        if scope.budget.lane_stalled() {
            self.summary.issues.unreadable = true;
            return false;
        }
        scope.budget.report_progress();
        if self.enumerator.is_closed() {
            self.summary.issues.unreadable = true;
            return false;
        }
        glib::timeout_future(Duration::ZERO).await;
        true
    }

    async fn queue_or_read(&mut self, info: gio::FileInfo) -> bool {
        let mut read = ParallelRead::claim(&self.scope.budget);
        if read.is_none() {
            if !self.drain().await {
                return false;
            }
            read = ParallelRead::claim(&self.scope.budget);
        }
        match read {
            Some(read) => self.queued.push((info, read)),
            None => self.summary.include(measure_entry(self.scope, info).await),
        }
        true
    }
}

async fn measure_batch(
    scope: &WalkScope,
    enumerator: &Closing<gio::FileEnumerator>,
    children: Vec<gio::FileInfo>,
    summary: &mut DirectorySummary,
) -> bool {
    let mut batch = Batch {
        scope,
        enumerator,
        summary,
        queued: Vec::new(),
    };
    for (index, info) in children.into_iter().enumerate() {
        if batch.must_stop() {
            return false;
        }
        if !descends(scope, &info) {
            batch.summary.include(measure_entry(scope, info).await);
        } else if !batch.queue_or_read(info).await {
            return false;
        }
        if scope.budget.lane_stalled() {
            batch.summary.issues.unreadable = true;
            return false;
        }
        if (index + 1) % PROGRESS_BATCH_SIZE == 0 {
            scope.budget.report_progress();
            if enumerator.is_closed() {
                batch.summary.issues.unreadable = true;
                return false;
            }
        }
        if (index + 1) % ENUMERATION_BATCH_SIZE as usize == 0 {
            glib::timeout_future(Duration::ZERO).await;
        }
    }
    batch.drain().await
}

async fn measure_children(
    directory: &gio::File,
    enumerator: Closing<gio::FileEnumerator>,
    child_depth: usize,
    hidden_ancestor: bool,
    budget: Rc<MeasurementBudget>,
) -> Result<DirectorySummary, glib::Error> {
    let scope = WalkScope {
        directory: directory.clone(),
        depth: child_depth,
        hidden_ancestor,
        budget,
    };
    let mut summary = DirectorySummary::default();
    let mut direct_complete = false;
    loop {
        let children = match next_files_in_lane(&enumerator, &scope.budget).await {
            Ok(children) if children.is_empty() => {
                direct_complete = true;
                break;
            }
            Ok(children) => children,
            Err(error) => {
                apply_batch_error(&mut summary, child_depth, error)?;
                break;
            }
        };
        if !measure_batch(&scope, &enumerator, children, &mut summary).await {
            break;
        }
        scope.budget.report_progress();
        // Branch-local truncation (depth or an unreadable child) must not skip siblings.
        if scope.budget.exhausted() {
            summary.issues.timed_out = true;
            break;
        }
    }
    if child_depth == 0 && !direct_complete {
        summary.issues.direct_incomplete = true;
    }
    scope.budget.report_progress();
    if scope.budget.stopped() && !scope.budget.lane_stalled() {
        let _ = enumerator.close_future(glib::Priority::DEFAULT).await;
    }
    Ok(summary)
}

async fn measure_directory_children(
    file: &gio::File,
    child_depth: usize,
    is_hidden: bool,
    budget: Rc<MeasurementBudget>,
) -> DirectorySummary {
    let mut summary = DirectorySummary::default();
    let enumerator = match enumerate_children_in_lane(file, &budget).await {
        Ok(enumerator) => enumerator,
        Err(IoError::BudgetExhausted) => {
            summary.issues.timed_out = true;
            return summary;
        }
        Err(IoError::MountStalled | IoError::Glib(_)) => {
            summary.issues.unreadable = true;
            return summary;
        }
    };
    match measure_children(file, enumerator, child_depth, is_hidden, budget).await {
        Ok(children) => summary.include(children),
        // Disappearing or unreadable children do not invalidate unrelated branches.
        Err(_) => summary.issues.unreadable = true,
    }
    summary
}

async fn measure_nested_mount(
    file: &gio::File,
    child_depth: usize,
    is_hidden: bool,
    budget: Rc<MeasurementBudget>,
) -> DirectorySummary {
    let parent_lane = budget.take_lane_target();
    let mut summary = match MountLane::admit(file) {
        Ok(child_lane) => {
            budget.set_lane(LaneState::Active(child_lane));
            let measured =
                measure_directory_children(file, child_depth, is_hidden, budget.clone()).await;
            budget.set_lane(LaneState::Unlaned);
            measured
        }
        Err(_) => DirectorySummary {
            issues: MeasurementIssues {
                unreadable: true,
                ..MeasurementIssues::default()
            },
            ..DirectorySummary::default()
        },
    };
    if let Some((target, withdraw_on_cancel)) = parent_lane {
        match MountLane::admit_target(target, withdraw_on_cancel) {
            Ok(lane) => budget.set_lane(LaneState::Active(lane)),
            Err(_) => {
                summary.issues.unreadable = true;
                budget.set_lane(LaneState::Refused);
            }
        }
    }
    summary
}

async fn measure_entry(scope: &WalkScope, info: gio::FileInfo) -> DirectorySummary {
    let budget = &scope.budget;
    let is_directory = info.file_type() == gio::FileType::Directory;
    let is_hidden = scope.hidden_ancestor || info_is_hidden(&info);
    let mut summary = DirectorySummary {
        item_count: 1,
        child_count: u64::from(scope.depth == 0),
        total_size: budget.stored_size(&info),
        visible_file_count: usize::from(!is_hidden && !is_directory),
        visible_folder_count: usize::from(!is_hidden && is_directory),
        issues: MeasurementIssues::default(),
    };
    let mut total = budget.total.get();
    total.include(summary);
    budget.total.set(total);
    if !is_directory || info_is_symlink(&info) {
        return summary;
    }
    if scope.depth >= budget.max_depth {
        summary.issues.depth_limited = true;
    } else if budget.exhausted() {
        summary.issues.timed_out = true;
    } else {
        let file = scope.directory.child(info.name());
        match budget.hold(&file) {
            Ok(_hold) => {
                // Async recursion needs the box; only a folder that is read pays for it.
                let subtree = measure_subtree(&file, scope.depth + 1, is_hidden, budget);
                summary.include(Box::pin(subtree).await);
            }
            Err(()) => summary.issues.unreadable = true,
        }
    }
    summary
}

async fn measure_subtree(
    file: &gio::File,
    child_depth: usize,
    is_hidden: bool,
    budget: &Rc<MeasurementBudget>,
) -> DirectorySummary {
    if budget.is_pseudo_mount(file) {
        DirectorySummary::default()
    } else if budget.is_nested_mount(file) {
        measure_nested_mount(file, child_depth, is_hidden, budget.clone()).await
    } else {
        measure_directory_children(file, child_depth, is_hidden, budget.clone()).await
    }
}

#[cfg(test)]
mod tests;

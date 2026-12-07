// SPDX-License-Identifier: MIT

//! Bounded GIO directory measurement, independent of browser widgets.

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    future::Future,
    path::PathBuf,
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
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DirectorySummary {
    pub item_count: usize,
    pub total_size: u64,
    pub visible_file_count: usize,
    pub visible_folder_count: usize,
    pub issues: MeasurementIssues,
}

impl DirectorySummary {
    pub fn truncated(&self) -> bool {
        self.issues.unreadable || self.issues.timed_out || self.issues.depth_limited
    }

    pub fn include(&mut self, child: Self) {
        self.item_count = self.item_count.saturating_add(child.item_count);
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
const ENUMERATION_BATCH_SIZE: i32 = 2048;
const YIELD_INTERVAL: usize = 512;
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
    lane: RefCell<LaneState>,
}

impl MeasurementBudget {
    fn new(
        limits: MeasurementLimits,
        nested_mounts: HashSet<PathBuf>,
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
            nested_mounts,
            lane: RefCell::new(LaneState::Unlaned),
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
            HashSet::new(),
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
}

fn nested_mounts_under(root: &gio::File) -> HashSet<PathBuf> {
    if !root.is_native() {
        return HashSet::new();
    }
    let Some(root_path) = root.path() else {
        return HashSet::new();
    };
    mount_watch::latest()
        .points()
        .filter(|(_, point)| *point != root_path && point.starts_with(&root_path))
        .map(|(_, point)| point.to_path_buf())
        .collect()
}

fn mount_stalled_error() -> glib::Error {
    glib::Error::new(gio::IOErrorEnum::TimedOut, "The mount is not responding")
}

fn timed_out_summary() -> DirectorySummary {
    DirectorySummary {
        issues: MeasurementIssues {
            timed_out: true,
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
        nested_mounts_under(root),
        on_progress,
    ));
    if budget.exhausted() {
        return Ok(timed_out_summary());
    }
    let Ok(_hold) = budget.hold(root) else {
        return Ok(DirectorySummary {
            issues: MeasurementIssues {
                unreadable: true,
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

/// Polls independent futures together and keeps their results in input order.
async fn measure_concurrently(
    futures: impl IntoIterator<Item = impl Future<Output = DirectorySummary>>,
) -> Vec<DirectorySummary> {
    let mut pending: Vec<_> = futures.into_iter().map(Box::pin).collect();
    let mut results = vec![None; pending.len()];
    std::future::poll_fn(|cx| {
        for (result, future) in results.iter_mut().zip(pending.iter_mut()) {
            if result.is_none()
                && let Poll::Ready(measured) = future.as_mut().poll(cx)
            {
                *result = Some(measured);
            }
        }
        if results.iter().all(Option::is_some) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
    results.into_iter().map(Option::unwrap).collect()
}

/// Measures queued siblings before the walk reaches entries after them.
///
/// Draining here keeps the old stop-on-stall order: a stalled child prevents later siblings
/// from being read. Remote lanes stay sequential, so a stall cannot open a second sibling.
async fn drain_directories(
    scope: &WalkScope,
    enumerator: &Closing<gio::FileEnumerator>,
    pending: &mut Vec<(gio::File, gio::FileInfo)>,
    summary: &mut DirectorySummary,
) -> Result<bool, glib::Error> {
    if pending.is_empty() {
        return Ok(true);
    }
    if scope.budget.stopped() || scope.budget.lane_stalled() {
        summary.issues.unreadable = true;
        return Ok(false);
    }
    if scope.budget.exhausted() {
        summary.issues.timed_out = true;
        return Ok(false);
    }
    let measured = measure_concurrently(pending.drain(..).map(|(file, info)| {
        measure_entry(
            file,
            info,
            scope.depth,
            scope.hidden_ancestor,
            scope.budget.clone(),
        )
    }))
    .await;
    for part in measured {
        summary.include(part);
    }
    if scope.budget.lane_stalled() {
        summary.issues.unreadable = true;
        return Ok(false);
    }
    scope.budget.report_progress();
    if enumerator.is_closed() {
        summary.issues.unreadable = true;
        return Ok(false);
    }
    glib::timeout_future(Duration::ZERO).await;
    Ok(true)
}

async fn measure_batch(
    scope: &WalkScope,
    enumerator: &Closing<gio::FileEnumerator>,
    children: Vec<gio::FileInfo>,
    summary: &mut DirectorySummary,
) -> Result<bool, glib::Error> {
    let mut pending = Vec::new();
    for (index, info) in children.into_iter().enumerate() {
        if scope.budget.stopped() || scope.budget.lane_stalled() {
            summary.issues.unreadable = true;
            return Ok(false);
        }
        if scope.budget.exhausted() {
            summary.issues.timed_out = true;
            return Ok(false);
        }
        let is_directory = info.file_type() == gio::FileType::Directory;
        let file = if is_directory {
            scope.directory.child(info.name())
        } else {
            scope.directory.clone()
        };
        let parallel = is_directory
            && !info_is_symlink(&info)
            && scope.directory.is_native()
            && file.is_native()
            && scope.depth < scope.budget.max_depth
            && !scope.budget.is_nested_mount(&file);
        if parallel {
            pending.push((file, info));
            if pending.len() == PARALLEL_DIRECTORIES
                && !drain_directories(scope, enumerator, &mut pending, summary).await?
            {
                return Ok(false);
            }
        } else {
            if !drain_directories(scope, enumerator, &mut pending, summary).await? {
                return Ok(false);
            }
            summary.include(
                measure_entry(
                    file,
                    info,
                    scope.depth,
                    scope.hidden_ancestor,
                    scope.budget.clone(),
                )
                .await,
            );
        }
        if scope.budget.lane_stalled() {
            summary.issues.unreadable = true;
            return Ok(false);
        }
        if (index + 1) % PROGRESS_BATCH_SIZE == 0 {
            scope.budget.report_progress();
            if enumerator.is_closed() {
                summary.issues.unreadable = true;
                return Ok(false);
            }
        }
        if (index + 1) % YIELD_INTERVAL == 0 {
            glib::timeout_future(Duration::ZERO).await;
        }
    }
    drain_directories(scope, enumerator, &mut pending, summary).await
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
    loop {
        let children = match next_files_in_lane(&enumerator, &scope.budget).await {
            Ok(children) if children.is_empty() => break,
            Ok(children) => children,
            Err(error) => {
                apply_batch_error(&mut summary, child_depth, error)?;
                break;
            }
        };
        if !measure_batch(&scope, &enumerator, children, &mut summary).await? {
            break;
        }
        scope.budget.report_progress();
        // Branch-local truncation (depth or an unreadable child) must not skip siblings.
        if scope.budget.exhausted() {
            summary.issues.timed_out = true;
            break;
        }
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

/// Counts one entry and, for a directory, measures its subtree.
///
/// Only the subtree gets boxed, so files cost no allocation and the recursion stays finite.
async fn measure_entry(
    file: gio::File,
    info: gio::FileInfo,
    depth: usize,
    hidden_ancestor: bool,
    budget: Rc<MeasurementBudget>,
) -> DirectorySummary {
    let is_directory = info.file_type() == gio::FileType::Directory;
    let is_hidden = hidden_ancestor || info_is_hidden(&info);
    let mut summary = DirectorySummary {
        item_count: 1,
        total_size: if info.file_type() == gio::FileType::Regular
            && info.has_attribute(gio::FILE_ATTRIBUTE_STANDARD_SIZE)
        {
            info.size().max(0) as u64
        } else {
            0
        },
        visible_file_count: usize::from(!is_hidden && !is_directory),
        visible_folder_count: usize::from(!is_hidden && is_directory),
        issues: MeasurementIssues::default(),
    };
    let mut total = budget.total.get();
    total.include(summary);
    budget.total.set(total);
    if is_directory && !info_is_symlink(&info) {
        if depth >= budget.max_depth {
            summary.issues.depth_limited = true;
        } else if budget.exhausted() {
            summary.issues.timed_out = true;
        } else if let Ok(_hold) = budget.hold(&file) {
            let children = Box::pin(async {
                if budget.is_nested_mount(&file) {
                    measure_nested_mount(&file, depth + 1, is_hidden, budget.clone()).await
                } else {
                    measure_directory_children(&file, depth + 1, is_hidden, budget.clone()).await
                }
            })
            .await;
            summary.include(children);
        } else {
            summary.issues.unreadable = true;
        }
    }
    summary
}

#[cfg(test)]
mod tests;

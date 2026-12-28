// SPDX-License-Identifier: MIT

use std::{
    collections::BTreeMap,
    future::poll_fn,
    task::{Context, Poll},
};

use super::*;

#[derive(Clone)]
pub(in crate::adapters::local_operations) struct ParallelCopyPlan {
    pub(in crate::adapters::local_operations) index: usize,
    pub(in crate::adapters::local_operations) source_path: PathBuf,
    pub(in crate::adapters::local_operations) target_location: Location,
    pub(in crate::adapters::local_operations) written_path: PathBuf,
    pub(in crate::adapters::local_operations) renamed: Option<RenameCause>,
}

/// What a paste planned, for deciding whether its items can be copied in parallel.
pub(in crate::adapters::local_operations) struct PastePlan<'a> {
    pub(in crate::adapters::local_operations) request: &'a PasteRequest,
    pub(in crate::adapters::local_operations) sources: &'a [gio::File],
    pub(in crate::adapters::local_operations) destination: &'a gio::File,
    pub(in crate::adapters::local_operations) planned: &'a [Option<Planned>],
    pub(in crate::adapters::local_operations) kinds: &'a [Option<gio::FileType>],
    pub(in crate::adapters::local_operations) windows_disk: bool,
}

/// The regular files of a paste to copy or move in parallel, by how many workers. The items left
/// out are pasted in order afterwards. `None` where every item is.
pub(in crate::adapters::local_operations) async fn parallel_copy_plans(
    paste: PastePlan<'_>,
    variants: &CaseVariants,
) -> Option<(Vec<ParallelCopyPlan>, usize)> {
    let PastePlan {
        request,
        sources,
        destination,
        planned,
        kinds,
        windows_disk,
    } = paste;
    if request.link_sources
        || request.items.len() <= MAX_LOCAL_IO_WORKERS
        || !destination.is_native()
    {
        return None;
    }
    if request
        .items
        .iter()
        .any(|item| item.conflict != TransferConflict::FailIfExists)
    {
        return None;
    }
    // An item without a name fails the paste once those before it are done.
    if planned.iter().any(Option::is_none) {
        return None;
    }
    let targets = regular_targets(planned, kinds, destination);
    let has_variants = (0..sources.len())
        .map(|index| variants.has_others(index))
        .collect::<Vec<_>>();
    let (sources, destination) = (sources.to_vec(), destination.clone());
    gio::spawn_blocking(move || {
        let mut plans = copy_plans(&sources, targets, &destination);
        if plans.iter().any(Option::is_none) {
            leave_dependent(&mut plans, &sources, &has_variants);
        }
        let plans = plans.into_iter().flatten().collect::<Vec<_>>();
        if plans.len() <= MAX_LOCAL_IO_WORKERS {
            return None;
        }
        let available = thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1);
        let rotational = rotational(&plans, &destination, windows_disk);
        Some((plans, bounded_local_worker_count(available, rotational)))
    })
    .await
    .ok()
    .flatten()
}

/// Leaves out the files whose result depends on their turn among the items pasted in order: those
/// inside another selected item, and those whose names differ from another's only in case.
fn leave_dependent(
    plans: &mut [Option<ParallelCopyPlan>],
    sources: &[gio::File],
    has_variants: &[bool],
) {
    let in_order = sources
        .iter()
        .zip(plans.iter())
        .filter(|(_, plan)| plan.is_none())
        .filter_map(|(source, _)| source.path())
        .collect::<HashSet<_>>();
    let mut inside = HashMap::new();
    for (plan, has_variants) in plans.iter_mut().zip(has_variants) {
        *plan = plan.take().filter(|plan| {
            let Some(folder) = plan.source_path.parent() else {
                return false;
            };
            let is_inside = *inside
                .entry(folder.to_path_buf())
                .or_insert_with(|| folder.ancestors().any(|folder| in_order.contains(folder)));
            !has_variants && !is_inside
        });
    }
}

type PlannedTarget = Option<(gio::File, Option<RenameCause>)>;

fn regular_targets(
    planned: &[Option<Planned>],
    kinds: &[Option<gio::FileType>],
    destination: &gio::File,
) -> Vec<PlannedTarget> {
    planned
        .iter()
        .zip(kinds)
        .map(|(planned, kind)| {
            planned
                .as_ref()
                .filter(|_| *kind == Some(gio::FileType::Regular))
                .map(|planned| (destination.child(&planned.target), planned.cause))
        })
        .collect()
}

fn copy_plans(
    sources: &[gio::File],
    targets: Vec<PlannedTarget>,
    destination: &gio::File,
) -> Vec<Option<ParallelCopyPlan>> {
    sources
        .iter()
        .zip(targets)
        .enumerate()
        .map(|(index, (source, target))| {
            let (target, renamed) = target.filter(|_| source.is_native())?;
            if transfer_is_noop(source, destination, &target) {
                return None;
            }
            Some(ParallelCopyPlan {
                index,
                source_path: source.path()?,
                target_location: location_for_file(&target)?,
                written_path: target.path()?,
                renamed,
            })
        })
        .collect()
}

fn rotational(plans: &[ParallelCopyPlan], destination: &gio::File, windows_disk: bool) -> bool {
    let source_folders: HashSet<&Path> = plans
        .iter()
        .filter_map(|plan| plan.source_path.parent())
        .collect();
    destination
        .path()
        .and_then(|path| std::fs::File::open(path).ok())
        .and_then(|directory| fs().rotational(directory.as_fd()))
        .unwrap_or(windows_disk)
        || source_folders.into_iter().any(|folder| {
            open_local_parent_directory(folder)
                .ok()
                .and_then(|folder| fs().rotational(folder.as_fd()))
                == Some(true)
        })
}

pub(in crate::adapters::local_operations) struct ParallelCopyOutcome {
    pub(in crate::adapters::local_operations) failed: Vec<(usize, glib::Error)>,
    pub(in crate::adapters::local_operations) next: usize,
    pub(in crate::adapters::local_operations) written_paths: Vec<PathBuf>,
}

/// How far copies may run ahead of the oldest unfinished one. Results are settled in plan order,
/// and each waiting one keeps descriptors open.
const AHEAD: usize = 32;

/// Copies or moves planned regular files, starting the next as soon as a worker is free.
pub(in crate::adapters::local_operations) struct ParallelCopy<'a> {
    pub(in crate::adapters::local_operations) plans: &'a [ParallelCopyPlan],
    pub(in crate::adapters::local_operations) sizes: &'a TransferSizes,
    pub(in crate::adapters::local_operations) worker_count: usize,
    /// Whether no item is pasted after these.
    pub(in crate::adapters::local_operations) ends_paste: bool,
    pub(in crate::adapters::local_operations) transferring: Transferring,
    pub(in crate::adapters::local_operations) settling: &'a mut Settling,
    pub(in crate::adapters::local_operations) variants: &'a mut CaseVariants,
}

/// How each worker transfers its file.
#[derive(Clone)]
pub(in crate::adapters::local_operations) struct Transferring {
    pub(in crate::adapters::local_operations) moving: bool,
    pub(in crate::adapters::local_operations) cancellable: gio::Cancellable,
    pub(in crate::adapters::local_operations) copying: Copying,
}

type Ended = Result<(Transferred, bool), glib::Error>;

/// The copies started and not yet settled, by their position in the plans.
#[derive(Default)]
struct Window {
    running: Vec<(usize, glib::JoinHandle<Ended>)>,
    ended: BTreeMap<usize, Ended>,
    settled: usize,
}

impl Window {
    /// Waits for any running copy to end; `false` where none runs.
    async fn wait(&mut self) -> bool {
        if self.running.is_empty() {
            return false;
        }
        let (position, ended) = poll_fn(|context| self.poll_ended(context)).await;
        self.ended.insert(position, ended);
        true
    }

    fn poll_ended(&mut self, context: &mut Context<'_>) -> Poll<(usize, Ended)> {
        for slot in 0..self.running.len() {
            if let Poll::Ready(ended) = Pin::new(&mut self.running[slot].1).poll(context) {
                let (position, _) = self.running.swap_remove(slot);
                let ended = ended.unwrap_or_else(|_| Err(io_error("Copy worker failed")));
                return Poll::Ready((position, ended));
            }
        }
        Poll::Pending
    }

    fn take_next(&mut self) -> Option<(usize, Ended)> {
        let position = self.settled;
        let ended = self.ended.remove(&position)?;
        self.settled += 1;
        Some((position, ended))
    }
}

impl ParallelCopy<'_> {
    /// Stops starting copies at a cancel or the first failure, and settles those that run.
    pub(in crate::adapters::local_operations) async fn run(mut self) -> ParallelCopyOutcome {
        let mut outcome = ParallelCopyOutcome {
            failed: Vec::new(),
            next: 0,
            written_paths: Vec::new(),
        };
        let mut window = Window::default();
        loop {
            while self.starts_next(&window, &outcome) {
                let plan = &self.plans[outcome.next];
                outcome.written_paths.push(plan.written_path.clone());
                window.running.push((outcome.next, self.spawn(plan)));
                outcome.next += 1;
            }
            if !window.wait().await {
                return outcome;
            }
            while let Some((position, ended)) = window.take_next() {
                match ended {
                    Ok(transferred) => self.settle(position, transferred).await,
                    Err(error) => outcome.failed.push((self.plans[position].index, error)),
                }
            }
        }
    }

    fn starts_next(&self, window: &Window, outcome: &ParallelCopyOutcome) -> bool {
        let next = outcome.next;
        let has_room = window.running.len() < self.worker_count
            && next < self.plans.len()
            && next - window.settled < AHEAD;
        has_room
            && !self.is_stopped(window, outcome)
            && !self.waits_for_variant(next, window.settled)
    }

    fn is_stopped(&self, window: &Window, outcome: &ParallelCopyOutcome) -> bool {
        self.transferring.cancellable.is_cancelled()
            || !outcome.failed.is_empty()
            || window.ended.values().any(Result::is_err)
            || self.settling.failure().is_some()
    }

    /// An item waits for the earlier ones whose names differ from its own only in case.
    fn waits_for_variant(&self, next: usize, settled: usize) -> bool {
        let index = self.plans[next].index;
        self.plans[settled..next]
            .iter()
            .any(|earlier| self.variants.follows(index, earlier.index))
    }

    fn spawn(&self, plan: &ParallelCopyPlan) -> glib::JoinHandle<Ended> {
        let (plan, transferring, earlier, number_taken) = (
            plan.clone(),
            self.transferring.clone(),
            self.variants.earlier(plan.index),
            self.variants.number_taken(),
        );
        glib::MainContext::default().spawn_local(async move {
            let target = gio::File::for_path(&plan.written_path);
            let aliased = case_variants::taken_by(&target, earlier).await;
            let taken = if aliased { number_taken } else { Taken::Fail };
            transfer_planned(&plan, taken, &transferring)
                .await
                .map(|transferred| (transferred, aliased))
        })
    }

    async fn settle(&mut self, position: usize, (transferred, aliased): (Transferred, bool)) {
        let plan = &self.plans[position];
        self.variants.saved(plan.index, &transferred.target).await;
        let moving = self.transferring.moving;
        if let Some(progress) = &self.transferring.copying.progress {
            progress.report(TransferReport {
                renamed: renamed_plan(plan, &transferred.target, aliased)
                    .into_iter()
                    .collect(),
                ..TransferReport::default()
            });
            progress.finish_item(
                transferred.reported,
                self.sizes.contents(plan.index),
                (!moving)
                    .then(|| location_for_file(&transferred.target))
                    .flatten(),
            );
        }
        let done = Done {
            index: plan.index,
            moved_to: location_for_file(&transferred.target),
        };
        let copied = transferred.reported.bytes;
        let is_last = self.ends_paste && position + 1 == self.plans.len();
        self.settling
            .owe(done, transferred.owed, copied, is_last)
            .await;
    }
}

fn renamed_plan(plan: &ParallelCopyPlan, target: &gio::File, aliased: bool) -> Option<RenamedItem> {
    let cause = plan.renamed.or(aliased.then_some(RenameCause::Alias))?;
    let name = plan.source_path.file_name()?;
    let requested = gio::File::for_path(plan.written_path.with_file_name(name));
    let saved_as = if aliased {
        target.clone()
    } else {
        gio::File::for_path(&plan.written_path)
    };
    renamed_item(&requested, &saved_as, cause)
}

async fn transfer_planned(
    plan: &ParallelCopyPlan,
    taken: Taken,
    transferring: &Transferring,
) -> Result<Transferred, glib::Error> {
    let Transferring {
        moving,
        cancellable,
        copying,
    } = transferring;
    if *moving {
        let source = gio::File::for_path(&plan.source_path);
        let target = gio::File::for_path(&plan.written_path);
        return move_owing(
            source,
            target,
            Moving::new(taken, cancellable.clone(), copying.clone()),
        )
        .await;
    }
    let options = copy_engine::Options {
        names: copying.names.clone(),
        ..copy_engine::Options::default()
    };
    let copied = copy_engine::copy_local(
        plan.source_path.clone(),
        copy_engine::Destination::New(plan.written_path.clone(), taken),
        options,
        copying.progress.clone(),
        cancellable,
    )
    .await?;
    Ok(Transferred {
        target: gio::File::for_path(plan.written_path.with_file_name(copied.name)),
        reported: copied.reported,
        owed: Owed::default(),
    })
}

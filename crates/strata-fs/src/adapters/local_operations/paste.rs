// SPDX-License-Identifier: MIT

use super::mount_profile::{MountProfile, PasteDestination};
use super::*;

mod item;

pub(super) fn paste(request: PasteRequest, emit: Rc<dyn Fn(OperationEvent)>) -> LoadHandle {
    let cancellable = gio::Cancellable::new();
    let _task = glib::MainContext::default().spawn_local(run(request, emit, cancellable.clone()));
    operation_handle(cancellable)
}

async fn run(
    request: PasteRequest,
    emit: Rc<dyn Fn(OperationEvent)>,
    cancellable: gio::Cancellable,
) {
    let Some((plan, mut state)) = prepare(request, emit, cancellable).await else {
        return;
    };
    let parallel = parallel_copy_plans(
        PastePlan {
            request: &plan.request,
            sources: &plan.sources,
            destination: &plan.destination,
            planned: &plan.planned,
            kinds: &plan.sizes.kinds,
            windows_disk: plan.profile.windows_disk(),
        },
        &state.variants,
    )
    .await;
    let mut in_order = (0..plan.request.items.len()).collect::<Vec<_>>();
    let mut written_paths = Vec::new();
    if let Some((plans, worker_count)) = parallel {
        let copied = plans.iter().map(|copy| copy.index).collect::<HashSet<_>>();
        in_order.retain(|index| !copied.contains(index));
        let outcome = run_parallel(&plan, &mut state, (&plans, &in_order), worker_count).await;
        if !outcome.failed.is_empty() || outcome.next < plans.len() {
            let unstarted = plans[outcome.next..].iter().map(|copy| copy.index);
            in_order.extend(unstarted);
            stop_parallel(&plan, state, outcome, in_order).await;
            return;
        }
        written_paths = outcome.written_paths;
    }
    item::Sequential::new(&plan, state, in_order, written_paths)
        .await
        .run()
        .await;
}

struct Plan {
    request: PasteRequest,
    emit: Rc<dyn Fn(OperationEvent)>,
    cancellable: gio::Cancellable,
    destination: gio::File,
    sources: Vec<gio::File>,
    names: NamePolicy,
    profile: MountProfile,
    sizes: Rc<TransferSizes>,
    crossing: Vec<bool>,
    planned: Vec<Option<Planned>>,
    targets: Vec<Option<gio::File>>,
    copying: Copying,
    progress: Rc<TransferProgressTracker>,
    operation: Rc<ActiveOperation>,
}

/// What the paste changes as it goes.
struct State {
    settling: Settling,
    variants: CaseVariants,
    affected_locations: HashSet<Location>,
}

/// Emits why and returns `None` when the paste cannot start.
async fn prepare(
    request: PasteRequest,
    emit: Rc<dyn Fn(OperationEvent)>,
    cancellable: gio::Cancellable,
) -> Option<(Plan, State)> {
    if request.link_sources && !link_request_supported(&request) {
        (emit)(OperationEvent::TransferFailed {
            request_id: request.id,
            completed_locations: Vec::new(),
            message: crate::i18n::tr("Symlinks can only be created for local files and folders."),
        });
        return None;
    }
    let destination = gio_file_for_location(&request.destination);
    let request = in_copy_order(request, &destination);
    let affected_locations = source_folders(&request);
    let moved = if request.move_sources {
        release::natives(request.items.iter().map(|item| &item.source))
    } else {
        Vec::new()
    };
    let operation = Rc::new(ActiveOperation::begin(release::parents(&moved)));
    operation.include_folder(&request.destination);
    let sources = request
        .items
        .iter()
        .map(|item| gio_file_for_location(&item.source))
        .collect::<Vec<_>>();
    let names = NamePolicy::new(NameMode::Fix);
    let pasted_into = names
        .destination(&destination, &sources, &cancellable)
        .await;
    let max_file_size = pasted_into.profile.max_file_size;
    let reads_contents = if request.link_sources {
        vec![false; request.items.len()]
    } else {
        needing_copies(&request, &pasted_into)
    };
    let sized = transfer_sizes_reading(&sources, reads_contents, &cancellable, max_file_size).await;
    let sizes = match sized {
        Ok(sizes) => Rc::new(sizes),
        Err(error) => {
            report_unsized(&request, &emit, &error, affected_locations);
            return None;
        }
    };
    let rules = names.applied(pasted_into.profile.names, pasted_into.profile.strictness);
    let crossing = pasted_into.fixing(&sizes.filesystems);
    let duplicate = duplicates(&sources, &destination, request.move_sources);
    let planned = match planned_paste(
        &request.items,
        &sources,
        &rules,
        (&crossing, &duplicate, &sizes.kinds),
    ) {
        Ok(planned) => planned,
        Err(error) => {
            emit(OperationEvent::TransferFailed {
                request_id: request.id,
                completed_locations: Vec::new(),
                message: placement_reason(error),
            });
            return None;
        }
    };
    let targets = planned
        .iter()
        .map(|planned| {
            planned
                .as_ref()
                .map(|planned| destination.child(&planned.target))
        })
        .collect::<Vec<_>>();
    release_sources(
        &operation,
        (&request, &targets, &duplicate),
        moved,
        &cancellable,
    )
    .await;
    let variants = CaseVariants::new(
        planned
            .iter()
            .enumerate()
            .filter_map(|(index, planned)| Some((index, planned.as_ref()?.target.clone()))),
    );
    let progress = TransferProgressTracker::new(
        request.id,
        sizes.total.bytes,
        sizes.total.files,
        emit.clone(),
    );
    progress.emit();
    let settling = Settling::paste(&request, emit.clone(), progress.clone());
    let copying = Copying {
        progress: Some(progress.clone()),
        names: names.clone(),
        unlinks: Some(settling.unlinks()),
        ..Copying::default()
    };
    let state = State {
        settling,
        variants,
        affected_locations,
    };
    let plan = Plan {
        request,
        emit,
        cancellable,
        destination,
        sources,
        names,
        profile: pasted_into.profile,
        sizes,
        crossing,
        planned,
        targets,
        copying,
        progress,
        operation,
    };
    Some((plan, state))
}

fn link_request_supported(request: &PasteRequest) -> bool {
    !request.move_sources
        && request.destination.native_path().is_some()
        && request
            .items
            .iter()
            .all(|item| item.source.native_path().is_some())
}

/// Which folders are read before anything is transferred. A rename takes the others whole; should
/// it fail, they are read then. Only the full read finds a file the destination cannot hold.
fn needing_copies(request: &PasteRequest, pasted_into: &PasteDestination) -> Vec<bool> {
    let reads_all = !request.move_sources || pasted_into.profile.max_file_size.is_some();
    request
        .items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            reads_all || item.conflict == TransferConflict::Merge || !pasted_into.may_rename(index)
        })
        .collect()
}

fn source_folders(request: &PasteRequest) -> HashSet<Location> {
    let mut affected_locations = HashSet::from([request.destination.clone()]);
    for parent in request.items.iter().filter_map(|item| item.source.parent()) {
        affected_locations.insert(parent);
    }
    affected_locations
}

fn report_unsized(
    request: &PasteRequest,
    emit: &Rc<dyn Fn(OperationEvent)>,
    error: &glib::Error,
    affected_locations: HashSet<Location>,
) {
    if was_cancelled(error) {
        emit(cancelled_event(
            request.id,
            Vec::new(),
            Vec::new(),
            request
                .items
                .iter()
                .map(|item| item.source.clone())
                .collect(),
            affected_locations,
        ));
        return;
    }
    // Too large for FAT32, which the error says.
    emit(OperationEvent::TransferFailed {
        request_id: request.id,
        completed_locations: Vec::new(),
        message: error.message().to_owned(),
    });
}

fn targets_of<'a>(
    (request, targets, duplicate): (&'a PasteRequest, &'a [Option<gio::File>], &'a [bool]),
    conflict: TransferConflict,
) -> impl Iterator<Item = &'a gio::File> {
    request
        .items
        .iter()
        .zip(targets)
        .zip(duplicate)
        .filter(move |((item, _), duplicate)| item.conflict == conflict && !**duplicate)
        .filter_map(|((_, target), _)| target.as_ref())
}

async fn release_sources(
    operation: &ActiveOperation,
    planned: (&PasteRequest, &[Option<gio::File>], &[bool]),
    moved: Vec<PathBuf>,
    cancellable: &gio::Cancellable,
) {
    operation
        .include_trees(targets_of(planned, TransferConflict::Merge).filter_map(location_for_file));
    let replaced =
        targets_of(planned, TransferConflict::ReplaceExisting).filter_map(gio::File::path);
    operation
        .release(moved.into_iter().chain(replaced).collect(), cancellable)
        .await;
}

impl Plan {
    fn sources_of(&self, indices: &[usize]) -> Vec<Location> {
        indices
            .iter()
            .map(|index| self.request.items[*index].source.clone())
            .collect()
    }

    async fn stop(&self, written_paths: &[PathBuf], stop: TransferStop) {
        stop_transfer(written_paths, &self.emit, self.request.id, stop).await;
    }

    async fn finish(&self, written_paths: Vec<PathBuf>, state: State) {
        let completed = state.settling.completed();
        if !flush_removable_writes(
            written_paths,
            &self.cancellable,
            &self.emit,
            self.request.id,
            &completed,
            state.affected_locations,
        )
        .await
        {
            return;
        }
        (self.emit)(OperationEvent::Pasted {
            request_id: self.request.id,
            locations: completed,
        });
    }
}

async fn run_parallel(
    plan: &Plan,
    state: &mut State,
    (plans, in_order): (&[ParallelCopyPlan], &[usize]),
    worker_count: usize,
) -> ParallelCopyOutcome {
    for copy in plans {
        state
            .affected_locations
            .insert(plan.request.items[copy.index].source.clone());
        state
            .affected_locations
            .insert(copy.target_location.clone());
    }
    ParallelCopy {
        plans,
        sizes: &plan.sizes,
        worker_count,
        ends_paste: in_order.is_empty(),
        transferring: Transferring {
            moving: plan.request.move_sources,
            cancellable: plan.cancellable.clone(),
            copying: plan.copying.clone(),
        },
        settling: &mut state.settling,
        variants: &mut state.variants,
    }
    .run()
    .await
}

async fn stop_parallel(
    plan: &Plan,
    mut state: State,
    outcome: ParallelCopyOutcome,
    unstarted: Vec<usize>,
) {
    state.settling.finish().await;
    let (cut_off, failures): (Vec<_>, Vec<_>) = outcome
        .failed
        .iter()
        .partition(|(_, error)| was_cancelled(error));
    let mut failed = state.settling.failed();
    let failed_copies = failures.iter().map(|(index, _)| *index).collect::<Vec<_>>();
    failed.extend(plan.sources_of(&failed_copies));
    let failure_error = failures.first().map(|(_, error)| error);
    let (failure, skip_flush) = failure_error.map_or((None, false), |error| {
        copy_failure_on_fat32(error, plan.profile.max_file_size.is_some())
    });
    let mut not_attempted = unstarted;
    not_attempted.extend(cut_off.iter().map(|(index, _)| *index));
    not_attempted.sort_unstable();
    let stop = TransferStop {
        completed: state.settling.completed(),
        failed,
        not_attempted: plan.sources_of(&not_attempted),
        affected_locations: state.affected_locations,
        failure: joined_failures(failure, state.settling.failure()),
        skip_flush,
    };
    plan.stop(&outcome.written_paths, stop).await;
}

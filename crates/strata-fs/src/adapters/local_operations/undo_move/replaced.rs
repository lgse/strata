// SPDX-License-Identifier: MIT

use super::*;
use crate::adapters::trash_restore::RestoreContext;

struct StagedEntry {
    entry: restore::RestoreEntry,
    bytes: Option<u64>,
    files: Option<usize>,
}

/// A failed lookup keeps its own message, which says more than its error code.
type Staged = Result<StagedEntry, String>;

#[derive(Default)]
pub(super) struct SettleOutcome {
    pub(super) failure: Option<String>,
    pub(super) cancelled: bool,
    pub(super) not_attempted: Vec<Location>,
}

/// Looks up every staged original once, rather than rescanning Trash per moved item.
pub(super) struct ReplacedMoves {
    entries: HashMap<Location, Staged>,
    total_bytes: Option<u64>,
    total_files: Option<usize>,
    context: RestoreContext,
    _operation: ActiveOperation,
}

fn add_optional_u64(first: Option<u64>, second: Option<u64>) -> Option<u64> {
    first.and_then(|a| second.and_then(|b| a.checked_add(b)))
}

fn add_optional_usize(first: Option<usize>, second: Option<usize>) -> Option<usize> {
    first.and_then(|a| second.map(|b| a.saturating_add(b)))
}

fn staged_file(entry: &restore::RestoreEntry) -> gio::File {
    entry
        .physical_path
        .as_ref()
        .map(gio::File::for_path)
        .unwrap_or_else(|| gio_file_for_location(&entry.source))
}

impl ReplacedMoves {
    pub(super) async fn prepare(
        request: &UndoMoveRequest,
        cancellable: &gio::Cancellable,
    ) -> Result<Option<Self>, glib::Error> {
        let originals: HashMap<_, _> = request
            .items
            .iter()
            .filter_map(|item| Some((item.record.current.clone(), item.record.replaced?)))
            .collect();
        if originals.is_empty() {
            return Ok(None);
        }
        let looked_up = staged_originals(&originals, cancellable).await?;
        let mut found_locations = Vec::new();
        let mut found = Vec::new();
        let mut entries = HashMap::with_capacity(looked_up.len());
        for (location, staged) in looked_up {
            match staged {
                Ok(entry) => {
                    found_locations.push(location);
                    found.push(entry);
                }
                Err(message) => {
                    entries.insert(location, Err(message));
                }
            }
        }
        let staged_files: Vec<_> = found.iter().map(staged_file).collect();
        let sizes = transfer_sizes(&staged_files, cancellable, None).await?;
        let operation = restore::release_trashed(&found, cancellable).await;
        cancellable.set_error_if_cancelled()?;
        for (((location, entry), bytes), files) in found_locations
            .into_iter()
            .zip(found)
            .zip(sizes.sizes)
            .zip(sizes.files)
        {
            entries.insert(
                location,
                Ok(StagedEntry {
                    entry,
                    bytes,
                    files,
                }),
            );
        }
        Ok(Some(Self {
            entries,
            total_bytes: sizes.total,
            total_files: sizes.total_files,
            context: RestoreContext::current().await,
            _operation: operation,
        }))
    }

    pub(super) fn add_totals(
        &self,
        bytes: Option<u64>,
        files: Option<usize>,
    ) -> (Option<u64>, Option<usize>) {
        (
            add_optional_u64(bytes, self.total_bytes),
            add_optional_usize(files, self.total_files),
        )
    }
}

async fn staged_originals(
    originals: &HashMap<Location, ItemIdentity>,
    cancellable: &gio::Cancellable,
) -> Result<HashMap<Location, Result<restore::RestoreEntry, String>>, glib::Error> {
    let locations: Vec<_> = originals.keys().cloned().collect();
    match restore::trashed_entries_for_originals(&locations, cancellable, originals).await {
        Ok(found) => {
            let found = found
                .into_iter()
                .map(|staged| staged.map_err(|(_, error)| error.message().to_owned()));
            Ok(locations.into_iter().zip(found).collect())
        }
        Err(error) if was_cancelled(&error) => Err(error),
        Err(_) => {
            let mut entries = HashMap::new();
            for location in locations {
                let staged = restore::trashed_merge_original(
                    location.clone(),
                    cancellable.clone(),
                    originals.clone(),
                )
                .await;
                cancellable.set_error_if_cancelled()?;
                entries.insert(location, staged.map_err(|error| error.message().to_owned()));
            }
            Ok(entries)
        }
    }
}

enum RestoreStep {
    Restored,
    Cancelled,
    Failed(String),
}

fn push_unique(failures: &mut Vec<String>, message: String) {
    if !failures.contains(&message) {
        failures.push(message);
    }
}

fn collect_remaining_staged(
    remaining: &[Location],
    entries: &mut HashMap<Location, Staged>,
    not_attempted: &mut Vec<Location>,
) {
    for location in remaining {
        if matches!(entries.remove(location), Some(Ok(_))) {
            not_attempted.push(location.clone());
        }
    }
}

impl UndoMove {
    pub(super) async fn settle(&mut self) -> SettleOutcome {
        // Cross-volume sources stay until their batches are durable. Settle
        // them together before restoring originals into the vacated paths.
        self.settling.finish().await;
        let restored = self.restore_replaced().await;
        SettleOutcome {
            failure: joined_failures(self.settling.failure(), restored.failure),
            cancelled: restored.cancelled,
            not_attempted: restored.not_attempted,
        }
    }

    async fn restore_replaced(&mut self) -> SettleOutcome {
        let Some(mut replaced) = self.replaced.take() else {
            return SettleOutcome::default();
        };
        let cancellable = self.cancellable.clone();
        let already_cancelled = cancellable.is_cancelled();
        let unlinks = Arc::default();
        let restoring = restore::Restoring::new(&replaced.context, &unlinks, &cancellable)
            .with_progress(self.progress.clone())
            .allow_rename_when_cancelled(already_cancelled);
        let completed = self.settling.completed();
        let mut failures = Vec::new();
        let mut not_attempted = Vec::new();
        let mut cancelled = false;
        for (index, location) in completed.iter().enumerate() {
            let Some(staged) = replaced.entries.remove(location) else {
                continue;
            };
            let step = match staged {
                Ok(staged) => {
                    self.restore_original(location.clone(), &staged, &restoring)
                        .await
                }
                Err(message) => RestoreStep::Failed(message),
            };
            match step {
                RestoreStep::Restored => {}
                RestoreStep::Cancelled => {
                    cancelled = true;
                    not_attempted.push(location.clone());
                    collect_remaining_staged(
                        &completed[index + 1..],
                        &mut replaced.entries,
                        &mut not_attempted,
                    );
                    break;
                }
                RestoreStep::Failed(message) => push_unique(&mut failures, message),
            }
        }
        SettleOutcome {
            failure: failures
                .into_iter()
                .map(Some)
                .reduce(joined_failures)
                .flatten(),
            cancelled,
            not_attempted,
        }
    }

    async fn restore_original(
        &mut self,
        location: Location,
        staged: &StagedEntry,
        restoring: &restore::Restoring<'_>,
    ) -> RestoreStep {
        if !restoring.allow_rename_when_cancelled && restoring.cancellable.is_cancelled() {
            return RestoreStep::Cancelled;
        }
        self.progress.set_current_file(location.display_name());
        let started = self.progress.reported();
        match restore::restore_trash_entry(&staged.entry, restoring, &mut self.affected_locations)
            .await
        {
            Ok((report, identity)) => {
                let reported = self.progress.reported().since(started);
                self.progress
                    .finish_extra(reported, staged.bytes, staged.files);
                self.report_restored(location, &staged.entry.source, report, identity);
                RestoreStep::Restored
            }
            Err(error) if was_cancelled(&error) => RestoreStep::Cancelled,
            Err(error) => RestoreStep::Failed(crate::services::gio_error_message(&error)),
        }
    }

    fn report_restored(
        &mut self,
        location: Location,
        source: &Location,
        report: TransferReport,
        identity: ItemIdentity,
    ) {
        if !report.is_empty() {
            (self.emit)(OperationEvent::ItemsReported {
                request_id: self.request.id,
                report,
            });
        }
        if let Some(path) = location.native_path() {
            self.restored_paths.push(path.to_path_buf());
        }
        (self.emit)(OperationEvent::ItemRestored {
            request_id: self.request.id,
            source: source.clone(),
            location,
            identity,
        });
    }
}

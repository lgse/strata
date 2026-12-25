// SPDX-License-Identifier: MIT

use super::*;

pub(super) type UndoMergeRecord = (
    Vec<Location>,
    Vec<Location>,
    HashMap<Location, ItemIdentity>,
    HashMap<Location, crate::services::PlacedSnapshot>,
);

thread_local! {
    pub(super) static UNDO_MOVE_REQUESTS: RefCell<Vec<Vec<MoveRecord>>> = const { RefCell::new(Vec::new()) };
    pub(super) static UNDO_MOVE_CLEANUPS: RefCell<Vec<Vec<Location>>> = const { RefCell::new(Vec::new()) };
    pub(super) static UNDO_MOVE_NAMES: RefCell<Vec<NameMode>> = const { RefCell::new(Vec::new()) };
    pub(super) static CREATE_FILE_TEMPLATES: RefCell<Vec<Option<Location>>> = const { RefCell::new(Vec::new()) };
    pub(super) static UNDO_COPY_REQUESTS: RefCell<Vec<Vec<Location>>> = const { RefCell::new(Vec::new()) };
    pub(super) static UNDO_MERGE_REQUESTS: RefCell<Vec<UndoMergeRecord>> = const { RefCell::new(Vec::new()) };
    pub(super) static UNDO_RENAME_REQUESTS: RefCell<Vec<(Location, Location)>> = const { RefCell::new(Vec::new()) };
    pub(super) static TRASHED_IDENTITIES: RefCell<HashMap<Location, ItemIdentity>> = RefCell::default();
    pub(super) static FORWARD_RENAME_OUTCOME: Cell<Option<ForwardRenameOutcome>> = const { Cell::new(None) };
    pub(super) static SWEPT_PROBES: RefCell<Vec<(Location, Vec<OsString>)>> = const { RefCell::new(Vec::new()) };
}

#[derive(Clone, Copy)]
pub(super) enum ForwardRenameOutcome {
    Failed,
    Cancelled,
}

pub(super) struct ImmediateOperationProvider;
pub(super) type OperationEmit = Rc<dyn Fn(OperationEvent)>;

fn ok() -> LoadHandle {
    LoadHandle::new(|| {})
}

pub(super) fn report_trashed(id: OperationRequestId, locs: &[Location], emit: &OperationEmit) {
    for l in locs {
        if let Some(identity) = TRASHED_IDENTITIES.with(|t| t.borrow().get(l).copied()) {
            emit(op_trashed(id, l.clone(), identity));
        }
    }
}

fn created_ev(
    id: OperationRequestId,
    parent: &Location,
    name: &str,
    unique: bool,
) -> OperationEvent {
    if !unique {
        return OperationEvent::Created { request_id: id };
    }
    let child = crate::adapters::gio_file_for_location(parent).child(name);
    OperationEvent::EntryCreated {
        request_id: id,
        location: crate::adapters::location_for_file(&child).expect("ok"),
        entry: None,
    }
}

impl OperationProvider for ImmediateOperationProvider {
    fn rename(&self, req: RenameRequest, emit: OperationEmit) -> LoadHandle {
        emit(match FORWARD_RENAME_OUTCOME.with(Cell::take) {
            Some(ForwardRenameOutcome::Failed) => op_failed(req.id, "rename failed"),
            Some(ForwardRenameOutcome::Cancelled) => op_cancelled(req.id),
            None => OperationEvent::Renamed { request_id: req.id },
        });
        ok()
    }

    fn place_entry(&self, req: PlaceEntryRequest, emit: OperationEmit) -> LoadHandle {
        let mut folder = req.entry.location.parent().expect("ok");
        let placed = req
            .path
            .folders
            .iter()
            .chain([&req.path.name])
            .map(|n| {
                folder = folder.child(OsStr::new(n)).expect("ok");
                folder.clone()
            })
            .collect();
        emit(OperationEvent::EntryPlaced {
            request_id: req.id,
            placed,
        });
        ok()
    }

    fn create_directory(&self, req: CreateDirectoryRequest, emit: OperationEmit) -> LoadHandle {
        emit(created_ev(req.id, &req.parent, &req.name, req.unique_name));
        ok()
    }

    fn create_file(&self, req: CreateFileRequest, emit: OperationEmit) -> LoadHandle {
        CREATE_FILE_TEMPLATES.with(|t| t.borrow_mut().push(req.template.clone()));
        emit(created_ev(req.id, &req.parent, &req.name, req.unique_name));
        ok()
    }

    fn paste(&self, req: PasteRequest, emit: OperationEmit) -> LoadHandle {
        for (i, item) in req.items.iter().enumerate() {
            let target = item.source.transfer_target(&req.destination);
            let created = (!req.move_sources).then(|| target.clone()).flatten();
            emit(op_progress(req.id, i + 1, created));
            if req.move_sources
                && let Some(to) = target.filter(|t| *t != item.source)
            {
                let merged = item.conflict == TransferConflict::Merge;
                emit(op_moved(req.id, item.source.clone(), to, merged));
            }
        }
        emit(op_pasted(
            req.id,
            req.items.into_iter().map(|i| i.source).collect(),
        ));
        ok()
    }

    fn undo_move(&self, req: UndoMoveRequest, emit: OperationEmit) -> LoadHandle {
        UNDO_MOVE_NAMES.with(|n| n.borrow_mut().push(req.names));
        UNDO_MOVE_CLEANUPS.with(|r| r.borrow_mut().push(req.cleanup_locations.clone()));
        let recs: Vec<_> = req.items.iter().map(|i| i.record.clone()).collect();
        UNDO_MOVE_REQUESTS.with(|r| r.borrow_mut().push(recs));
        for item in &req.items {
            emit(op_moved(
                req.id,
                item.record.current.clone(),
                item.record.original.clone(),
                false,
            ));
        }
        emit(op_pasted(
            req.id,
            req.items.into_iter().map(|i| i.record.current).collect(),
        ));
        ok()
    }

    fn undo_rename(&self, req: UndoRenameRequest, emit: OperationEmit) -> LoadHandle {
        UNDO_RENAME_REQUESTS.with(|r| {
            r.borrow_mut()
                .push((req.current.clone(), req.original.clone()))
        });
        emit(OperationEvent::Renamed { request_id: req.id });
        ok()
    }

    fn undo_copy(&self, req: UndoCopyRequest, emit: OperationEmit) -> LoadHandle {
        UNDO_COPY_REQUESTS.with(|r| r.borrow_mut().push(req.locations.clone()));
        report_trashed(req.id, &req.locations, &emit);
        emit(op_deleted(req.id, req.locations));
        ok()
    }

    fn undo_merge(&self, req: UndoMergeRequest, emit: OperationEmit) -> LoadHandle {
        UNDO_MERGE_REQUESTS.with(|r| {
            r.borrow_mut()
                .push((req.created, req.overwritten, req.originals, req.placed))
        });
        emit(op_restored(req.id, Vec::new(), Vec::new()));
        ok()
    }

    fn delete(&self, req: DeleteRequest, emit: OperationEmit) -> LoadHandle {
        let locs: Vec<_> = req.entries.into_iter().map(|e| e.location).collect();
        report_trashed(req.id, &locs, &emit);
        emit(op_deleted(req.id, locs));
        ok()
    }

    fn restore(&self, req: RestoreRequest, emit: OperationEmit) -> LoadHandle {
        let restored = match &req.source {
            RestoreSource::TrashEntries(items) => items
                .iter()
                .map(|i| Location::local(i.destination.clone()))
                .collect(),
            RestoreSource::OriginalLocations { locations, .. } => locations.clone(),
        };
        emit(op_restored(req.id, Vec::new(), restored));
        ok()
    }

    fn recover(&self, req: crate::services::RecoverRequest, emit: OperationEmit) -> LoadHandle {
        emit(op_restored(req.id, vec![req.container], Vec::new()));
        ok()
    }

    fn sweep_probes(&self, folder: &Location, names: &[OsString]) {
        SWEPT_PROBES.with_borrow_mut(|s| s.push((folder.clone(), names.to_vec())));
    }

    fn compress(&self, req: CompressRequest, emit: OperationEmit) -> LoadHandle {
        let archive = req
            .destination
            .child(OsStr::new(&req.archive_name))
            .unwrap_or_else(|| req.destination.clone());
        emit(OperationEvent::Compressed {
            request_id: req.id,
            archive_name: req.archive_name,
            archive,
            original: None,
            placed: None,
        });
        ok()
    }

    fn extract(&self, req: ExtractRequest, emit: OperationEmit) -> LoadHandle {
        emit(OperationEvent::Extracted {
            request_id: req.id,
            first_name: None,
            created: Vec::new(),
        });
        ok()
    }
}

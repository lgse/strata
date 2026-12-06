// SPDX-License-Identifier: MIT

use super::*;

type FindAnswer = (
    Location,
    ItemIdentity,
    Rc<dyn Fn(Option<Location>)>,
    Rc<Cell<bool>>,
);

#[derive(Default)]
pub(super) struct DepartingSource {
    pub(super) defer_finds: bool,
    pub(super) pending_finds: RefCell<Vec<FindAnswer>>,
    pub(super) boundary: Option<Location>,
    pub(super) missing: RefCell<HashSet<Location>>,
    pub(super) unreachable: RefCell<HashSet<Location>>,
    pub(super) unlistable: RefCell<HashSet<Location>>,
    pub(super) identities: FolderIdentities,
    pub(super) watches: RefCell<Vec<(Location, WatchCallback)>>,
}

impl DepartingSource {
    pub(super) fn directory_monitor(&self, location: &Location) -> WatchCallback {
        self.watches
            .borrow()
            .iter()
            .rev()
            .find(|(w, _)| w == location)
            .map(|(_, cb)| cb.clone())
            .expect("directory monitor installed")
    }

    pub(super) fn rename(&self, from: &Location, to: &Location) {
        self.identities.rename(from, to);
        self.missing.borrow_mut().insert(from.clone());
    }

    pub(super) fn rename_tree(&self, from: &Location, to: &Location) {
        let moved = self.identities.rename_tree(from, to);
        let mut missing = self.missing.borrow_mut();
        missing.insert(from.clone());
        for folder in moved {
            missing.extend(
                std::iter::successors(Some(folder), Location::parent)
                    .take_while(|f| f.is_within(from)),
            );
        }
    }

    fn find(&self, departed: &Location, identity: ItemIdentity) -> Option<Location> {
        let missing = |loc: &Location| self.missing.borrow().contains(loc);
        let searched =
            std::iter::successors(departed.parent(), Location::parent).find(|a| !missing(a))?;
        (!self.unlistable.borrow().contains(&searched))
            .then(|| self.identities.find(departed, identity, missing))
            .flatten()
    }

    pub(super) fn answer_finds(&self) {
        for (departed, identity, emit, live) in self.pending_finds.take() {
            if live.get() {
                emit(self.find(&departed, identity));
            }
        }
    }
}

impl FileSource for DepartingSource {
    fn allows_navigation(&self, loc: &Location) -> bool {
        self.boundary.as_ref().is_none_or(|b| loc.is_within(b))
    }

    fn validate_location(&self, loc: &Location) -> Result<(), LocationValidationError> {
        if self.missing.borrow().contains(loc) {
            Err(LocationValidationError::Missing)
        } else if self.unreachable.borrow().contains(loc) {
            Err(LocationValidationError::Unavailable("offline".into()))
        } else {
            Ok(())
        }
    }

    fn enumerate(&self, req: DirectoryRequest, emit: DirectoryEmit) -> LoadHandle {
        if self.missing.borrow().contains(&req.location) {
            emit(DirectoryEvent::Failed {
                request_id: req.id,
                message: "No such file or folder".into(),
                refused: false,
                denied: false,
                not_mounted: false,
            });
        } else {
            self.identities.stamp(&req, &emit);
            emit(finish_event(req.id));
        }
        LoadHandle::new(|| {})
    }

    fn watch(&self, loc: Location, _: bool, notify: WatchCallback) -> Option<LoadHandle> {
        self.watches.borrow_mut().push((loc, notify));
        Some(LoadHandle::new(|| {}))
    }

    fn find_by_identity(
        &self,
        departed: Location,
        identity: ItemIdentity,
        emit: Rc<dyn Fn(Option<Location>)>,
    ) -> LoadHandle {
        if !self.defer_finds {
            emit(self.find(&departed, identity));
            return LoadHandle::new(|| {});
        }
        let live = Rc::new(Cell::new(true));
        self.pending_finds
            .borrow_mut()
            .push((departed, identity, emit, live.clone()));
        LoadHandle::new(move || live.set(false))
    }
}

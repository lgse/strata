// SPDX-License-Identifier: MIT

use super::*;
use crate::services::WatchRequest;

#[derive(Clone)]
struct Folder {
    answer: StampAnswer,
    names: Vec<String>,
    watching: Option<Watching>,
}

type Emit = Rc<dyn Fn(DirectoryEvent)>;
type Check = (Location, Rc<dyn Fn(Location, StampAnswer)>);
type Notify = Rc<dyn Fn(DirectoryChange)>;
type Validation = (
    Location,
    Rc<dyn Fn(Result<(), LocationValidationError>)>,
    Rc<Cell<bool>>,
);

fn fail_ev(request_id: RequestId, msg: &str, refused: bool) -> DirectoryEvent {
    DirectoryEvent::Failed {
        request_id,
        message: msg.into(),
        refused,
        denied: false,
        not_mounted: false,
    }
}

fn fin_ev(request_id: RequestId, truncated: bool) -> DirectoryEvent {
    DirectoryEvent::Finished {
        request_id,
        truncated,
        can_trash: None,
        can_delete: None,
    }
}

fn ok() -> LoadHandle {
    LoadHandle::new(|| {})
}

#[derive(Default)]
pub(super) struct Folders {
    folders: RefCell<HashMap<Location, Folder>>,
    loads: RefCell<Vec<Location>>,
    checks: RefCell<Vec<Location>>,
    pub(super) hold_loads: Cell<bool>,
    held_loads: RefCell<Vec<(DirectoryRequest, Emit)>>,
    pub(super) queue_loads: Cell<bool>,
    queued_loads: RefCell<Vec<(DirectoryRequest, Emit)>>,
    pub(super) fail_loads: Cell<bool>,
    pub(super) truncate_loads: Cell<bool>,
    pub(super) responsiveness: Cell<Responsiveness>,
    pub(super) followers: RefCell<Vec<Rc<dyn Fn()>>>,
    pub(super) probes_run_out_of_time: Cell<bool>,
    pub(super) hold_checks: Cell<bool>,
    held_checks: RefCell<Vec<Check>>,
    monitors: RefCell<HashMap<Location, Notify>>,
    watch_requests: RefCell<Vec<Location>>,
    pub(super) hold_validations: Cell<bool>,
    held_validations: RefCell<Vec<Validation>>,
}

impl Folders {
    pub(super) fn add(
        &self,
        path: &str,
        stamp: DirectoryStamp,
        watching: Option<Watching>,
    ) -> Location {
        let l = loc(path);
        let f = Folder {
            answer: StampAnswer::Stamp(Box::new(stamp)),
            names: vec!["listed".into()],
            watching,
        };
        self.folders.borrow_mut().insert(l.clone(), f);
        l
    }

    pub(super) fn change(&self, l: &Location, names: &[&str]) {
        let mut folders = self.folders.borrow_mut();
        let f = folders.get_mut(l).expect("ok");
        if let StampAnswer::Stamp(s) = &mut f.answer {
            s.modified.0 += 1;
            s.changed = s.changed.map(|(sec, ns)| (sec + 1, ns));
        }
        f.names = owned(names);
    }

    pub(super) fn change_names_only(&self, l: &Location, names: &[&str]) {
        self.folders.borrow_mut().get_mut(l).expect("ok").names = owned(names);
    }

    pub(super) fn loads_of(&self, l: &Location) -> usize {
        self.loads.borrow().iter().filter(|x| *x == l).count()
    }

    pub(super) fn checks_of(&self, l: &Location) -> usize {
        self.checks.borrow().iter().filter(|x| *x == l).count()
    }

    pub(super) fn answer_of(&self, l: &Location) -> StampAnswer {
        self.folders
            .borrow()
            .get(l)
            .map_or(StampAnswer::Missing, |f| f.answer.clone())
    }

    fn begin_load(&self, req: &DirectoryRequest, emit: &Emit) -> bool {
        let folder = self.folders.borrow().get(&req.location).cloned();
        let Some(Folder {
            answer: StampAnswer::Stamp(stamp),
            names,
            ..
        }) = folder.filter(|_| self.answering())
        else {
            emit(fail_ev(req.id, "timeout", !self.answering()));
            return false;
        };
        emit(DirectoryEvent::Stamp {
            request_id: req.id,
            stamp,
        });
        let rows = names.iter().map(|n| entry(&req.location, n)).collect();
        emit(batch_event(req.id, rows));
        if !self.truncate_loads.get() {
            let names_digest = names.iter().fold(0u64, |d, n| d.wrapping_add(name_hash(n)));
            emit(DirectoryEvent::ListingDigest {
                request_id: req.id,
                names_digest,
            });
        }
        true
    }

    fn finish_load(&self, req: &DirectoryRequest, emit: &Emit) {
        emit(if self.fail_loads.get() {
            fail_ev(req.id, "io", false)
        } else {
            fin_ev(req.id, self.truncate_loads.get())
        });
    }

    pub(super) fn refuse_queued_loads(&self) {
        for (req, emit) in self.queued_loads.take() {
            emit(fail_ev(req.id, "timeout", true));
        }
    }

    pub(super) fn run_queued_loads(&self) {
        for (req, emit) in self.queued_loads.take() {
            emit(DirectoryEvent::WaitEnded { request_id: req.id });
            if self.begin_load(&req, &emit) {
                self.finish_load(&req, &emit);
            }
        }
    }

    pub(super) fn finish_held_loads(&self) {
        for (req, emit) in self.held_loads.take() {
            self.finish_load(&req, &emit);
        }
    }

    pub(super) fn answer(&self, l: &Location, answer: StampAnswer) {
        self.folders.borrow_mut().get_mut(l).expect("ok").answer = answer;
    }

    pub(super) fn remove(&self, l: &Location) {
        self.folders.borrow_mut().remove(l);
    }

    pub(super) fn replace(&self, l: &Location, inode: u64, names: &[&str]) {
        let mut folders = self.folders.borrow_mut();
        let f = folders.get_mut(l).expect("ok");
        if let StampAnswer::Stamp(s) = &mut f.answer
            && let Some(id) = &mut s.identity
        {
            id.evidence.inode = inode;
        }
        f.names = owned(names);
    }

    pub(super) fn answer_held_checks_for(&self, folder: &Location, answer: &StampAnswer) {
        for (l, emit) in self.held_checks.take() {
            let a = if l == *folder {
                answer.clone()
            } else {
                self.answer_of(&l)
            };
            emit(l, a);
        }
    }

    pub(super) fn answer_held_checks(&self) {
        for (l, emit) in self.held_checks.take() {
            emit(l.clone(), self.answer_of(&l));
        }
    }

    pub(super) fn answer_held_check(&self, folder: &Location) {
        let (ans, wait): (Vec<_>, Vec<_>) = self
            .held_checks
            .take()
            .into_iter()
            .partition(|(l, _)| l == folder);
        self.held_checks.replace(wait);
        for (l, emit) in ans {
            emit(l.clone(), self.answer_of(&l));
        }
    }

    pub(super) fn answer_held_validations(&self) {
        for (l, emit, cancelled) in self.held_validations.take() {
            if !cancelled.get() {
                emit(self.validate_location(&l));
            }
        }
    }

    pub(super) fn monitors_requested(&self, l: &Location) -> usize {
        self.watch_requests
            .borrow()
            .iter()
            .filter(|w| *w == l)
            .count()
    }

    pub(super) fn notify(&self, l: &Location, change: DirectoryChange) {
        self.monitors.borrow().get(l).cloned().expect("ok")(change);
    }

    fn answering(&self) -> bool {
        self.responsiveness.get() == Responsiveness::Answering
    }

    fn mount_of(&self, l: &Location) -> Option<MountToken> {
        match self.answer_of(l) {
            StampAnswer::Stamp(s) => s.mount,
            _ => None,
        }
    }

    fn lane_busy(&self, l: &Location) -> bool {
        self.mount_of(l).is_some_and(|m| {
            self.held_loads
                .borrow()
                .iter()
                .any(|(r, _)| r.background && self.mount_of(&r.location).as_ref() == Some(&m))
                || self
                    .held_checks
                    .borrow()
                    .iter()
                    .any(|(c, _)| self.mount_of(c).as_ref() == Some(&m))
        })
    }
}

impl FileSource for Folders {
    fn validate_location(&self, l: &Location) -> Result<(), LocationValidationError> {
        match self.answer_of(l) {
            StampAnswer::Stamp(_) => Ok(()),
            _ => Err(LocationValidationError::Missing),
        }
    }

    fn validate_location_async(
        &self,
        l: Location,
        emit: Rc<dyn Fn(Result<(), LocationValidationError>)>,
    ) -> LoadHandle {
        if !self.hold_validations.get() {
            emit(self.validate_location(&l));
            return ok();
        }
        let cancelled = Rc::new(Cell::new(false));
        self.held_validations
            .borrow_mut()
            .push((l, emit, cancelled.clone()));
        LoadHandle::new(move || cancelled.set(true))
    }

    fn enumerate(&self, req: DirectoryRequest, emit: Emit) -> LoadHandle {
        self.loads.borrow_mut().push(req.location.clone());
        if self.queue_loads.get() {
            self.queued_loads.borrow_mut().push((req, emit));
        } else if req.background && self.lane_busy(&req.location) {
            emit(fail_ev(req.id, "timeout", true));
        } else if !self.answering() && self.probes_run_out_of_time.get() {
            emit(fin_ev(req.id, true));
        } else if self.begin_load(&req, &emit) {
            if self.hold_loads.get() {
                self.held_loads.borrow_mut().push((req, emit));
            } else {
                self.finish_load(&req, &emit);
            }
        }
        ok()
    }

    fn start_watch(
        &self,
        req: WatchRequest,
        notify: Notify,
        report: Rc<dyn Fn(Watching)>,
    ) -> LoadHandle {
        let l = req.location;
        self.monitors.borrow_mut().insert(l.clone(), notify);
        self.watch_requests.borrow_mut().push(l.clone());
        if let Some(w) = self.folders.borrow().get(&l).and_then(|f| f.watching) {
            report(w);
        }
        ok()
    }

    fn responsiveness(&self, _: &Location) -> Responsiveness {
        self.responsiveness.get()
    }

    fn follow_responsiveness(&self, notify: Rc<dyn Fn()>) -> LoadHandle {
        self.followers.borrow_mut().push(notify);
        ok()
    }

    fn check_stamps(
        &self,
        locations: Vec<Location>,
        emit: Rc<dyn Fn(Location, StampAnswer)>,
    ) -> LoadHandle {
        let busy: Vec<bool> = locations.iter().map(|l| self.lane_busy(l)).collect();
        for (l, is_busy) in locations.into_iter().zip(busy) {
            self.checks.borrow_mut().push(l.clone());
            if is_busy || !self.answering() {
                emit(l, StampAnswer::Unresponsive);
            } else if self.hold_checks.get() {
                self.held_checks.borrow_mut().push((l, emit.clone()));
            } else {
                emit(l.clone(), self.answer_of(&l));
            }
        }
        ok()
    }
}

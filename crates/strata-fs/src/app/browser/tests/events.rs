// SPDX-License-Identifier: MIT

use super::*;

type Validation = Rc<dyn Fn(Result<(), LocationValidationError>)>;

#[derive(Default)]
struct LifecycleSource {
    callbacks: RefCell<Vec<(Location, Validation)>>,
    immediate: Option<Location>,
    cancelled: Rc<RefCell<Vec<Location>>>,
}

impl FileSource for LifecycleSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }
    fn validate_location_async(&self, l: Location, emit: Validation) -> LoadHandle {
        if self.immediate.as_ref() == Some(&l) {
            emit(Ok(()));
        } else {
            self.callbacks.borrow_mut().push((l.clone(), emit));
        }
        let c = self.cancelled.clone();
        LoadHandle::new(move || c.borrow_mut().push(l))
    }
    fn enumerate(&self, req: DirectoryRequest, emit: DirectoryEmit) -> LoadHandle {
        emit(finish_event(req.id));
        LoadHandle::new(|| {})
    }
}

#[test]
fn observer_fan_out_mid_dispatch_mutation_nested_emission_and_reentrant_navigation() {
    // 1. Fan-out delivers identical waves; mid-dispatch add/clear doesn't corrupt; nested re-entry works.
    let browser = Browser::new(Rc::new(RestoredSortingSource));
    let [a, b] = std::array::from_fn(|_| observe_events(&browser));
    browser.navigate(loc("/fixture"));
    assert_eq!(a.borrow().len(), b.borrow().len());
    assert!(has_ev!(a, BrowserEvent::EntriesReplaced { count: 2, .. }));

    let browser = Browser::new(Rc::new(RestoredSortingSource));
    let (events, late) = (
        Rc::new(RefCell::new(Vec::new())),
        Rc::new(RefCell::new(Vec::new())),
    );
    let (obs, late_obs, b_ref) = (events.clone(), late.clone(), browser.clone());
    browser.observe(move |e| {
        obs.borrow_mut().push(e.clone());
        let l = late_obs.clone();
        b_ref.observe(move |e| l.borrow_mut().push(e.clone()));
        b_ref.clear_observer();
    });
    browser.navigate(loc("/fixture"));
    let wave = events.borrow().len();
    assert!(wave > 0 && late.borrow().is_empty());
    browser.navigate(loc("/elsewhere"));
    assert_eq!(events.borrow().len(), wave);

    let browser = Browser::new(Rc::new(RestoredSortingSource));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (obs, b_ref) = (events.clone(), browser.clone());
    browser.observe(move |e| {
        let sel = matches!(e, BrowserEvent::EntriesReplaced { .. }) && obs.borrow().len() < 4;
        obs.borrow_mut().push(e.clone());
        if sel {
            b_ref.select(0, 0);
        }
    });
    browser.navigate(loc("/fixture"));
    assert!(has_ev!(
        events,
        BrowserEvent::FocusChanged {
            position: Some(0),
            ..
        }
    ));

    // 2. Reentrant navigation observer supersedes older async validation cleanly.
    let source = Rc::new(LifecycleSource::default());
    let browser = Browser::new(source.clone());
    browser.navigate(loc("/fixture"));
    let (first, newer) = (uri("sftp://fixture/first"), uri("sftp://fixture/newer"));
    let (started, snaps) = (Rc::new(Cell::new(false)), Rc::new(RefCell::new(Vec::new())));
    let (st, sn, re, tgt) = (
        started.clone(),
        snaps.clone(),
        browser.clone(),
        newer.clone(),
    );
    browser.observe_navigation(move || {
        if re.pending_navigation_generation().is_some() && !st.replace(true) {
            let (obs, weak) = (sn.clone(), Rc::downgrade(&re));
            re.observe_navigation(move || {
                if let Some(b) = weak.upgrade() {
                    obs.borrow_mut().push(b.pending_navigation_generation());
                }
            });
            re.navigate_validated(tgt.clone(), true);
        }
    });
    browser.navigate_validated(first.clone(), true);
    assert!(
        source.cancelled.borrow().contains(&first) && !source.cancelled.borrow().contains(&newer)
    );
    source.callbacks.borrow_mut().remove(0).1(Ok(()));
    assert_eq!(browser.active_location(), Some(loc("/fixture")));
    source.callbacks.borrow_mut().remove(0).1(Ok(()));
    assert_eq!(browser.active_location(), Some(newer.clone()));
    assert_eq!(
        (
            browser.pending_navigation_generation(),
            snaps.borrow().last().copied()
        ),
        (None, Some(None))
    );
    browser.clear_observer();

    // 3. Synchronous descent does not overwrite async validation started by observer.
    let alpha = uri("sftp://fixture/alpha");
    let source = Rc::new(LifecycleSource {
        immediate: Some(alpha.clone()),
        ..Default::default()
    });
    let browser = Browser::new(source.clone());
    browser.navigate(loc("/fixture"));
    let (re, tgt, f1) = (browser.clone(), newer.clone(), alpha.clone());
    browser.observe(move |e| {
        if matches!(e, BrowserEvent::ColumnAdded { depth: 1, location } if *location == f1) {
            re.navigate_validated(tgt.clone(), true);
        }
    });
    browser.descend(0, alpha);
    assert!(
        browser.pending_navigation_generation().is_some()
            && !source.cancelled.borrow().contains(&newer)
    );
    source.callbacks.borrow_mut().remove(0).1(Ok(()));
    assert_eq!(browser.active_location(), Some(newer));
    browser.clear_observer();
}

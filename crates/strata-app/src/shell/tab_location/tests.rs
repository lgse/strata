// SPDX-License-Identifier: MIT

use std::{cell::RefCell, collections::HashMap, ffi::OsStr, rc::Rc};

use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::{
    app::Browser,
    services::{
        DirectoryChange, DirectoryEvent, DirectoryRequest, FileSource, LoadHandle,
        LocationValidationError,
    },
};

use super::*;

type Validation = Rc<dyn Fn(Result<(), LocationValidationError>)>;
type Watch = Rc<dyn Fn(DirectoryChange)>;

#[derive(Default)]
struct HeldSource {
    validation: RefCell<Option<Validation>>,
    immediate: RefCell<Option<Result<(), LocationValidationError>>>,
    blocked: RefCell<Option<Location>>,
    cancelled: Rc<RefCell<Vec<Location>>>,
    enumerated: RefCell<Vec<Location>>,
    watchers: RefCell<HashMap<Location, Watch>>,
}

impl FileSource for HeldSource {
    fn allows_navigation(&self, loc: &Location) -> bool {
        self.blocked.borrow().as_ref() != Some(loc)
    }
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }
    fn validate_location_async(&self, loc: Location, emit: Validation) -> LoadHandle {
        if let Some(r) = self.immediate.take() {
            emit(r);
        } else {
            self.validation.replace(Some(emit));
        }
        let c = self.cancelled.clone();
        LoadHandle::new(move || c.borrow_mut().push(loc))
    }
    fn enumerate(&self, req: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        self.enumerated.borrow_mut().push(req.location);
        emit(DirectoryEvent::Finished {
            request_id: req.id,
            truncated: false,
            can_trash: None,
            can_delete: None,
        });
        LoadHandle::new(|| {})
    }
    fn watch(&self, loc: Location, _: bool, notify: Watch) -> Option<LoadHandle> {
        self.watchers.borrow_mut().insert(loc, notify);
        Some(LoadHandle::new(|| {}))
    }
}

fn dir_entry(location: Location) -> FileEntry {
    let name = location.display_name();
    FileEntry {
        location,
        thumbnail_path: None,
        native_name: name.clone().into(),
        display_name: name,
        kind: EntryKind::Directory,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: false,
    }
}

struct Harness {
    source: Rc<HeldSource>,
    browser: Rc<Browser>,
    location: Rc<RefCell<TabLocation>>,
    changes: Rc<RefCell<Vec<Option<Location>>>>,
}

impl Harness {
    fn seeded(parent: &Location, child: &Location) -> Self {
        let source = Rc::new(HeldSource::default());
        let browser = Browser::new(source.clone());
        let location = Rc::new(RefCell::new(TabLocation::default()));
        let changes = Rc::new(RefCell::new(Vec::new()));
        let (rb, rl, rc) = (Rc::downgrade(&browser), location.clone(), changes.clone());
        let refresh = Rc::new(move || {
            let Some(b) = rb.upgrade() else { return };
            let mut l = rl.borrow_mut();
            if l.refresh(&b, None) {
                rc.borrow_mut().push(l.current(&b, None));
            }
        });
        let on_ev = refresh.clone();
        browser.observe(move |_| on_ev());
        browser.observe_navigation(move || refresh());
        let h = Self {
            source,
            browser,
            location,
            changes,
        };
        h.browser.navigate(parent.clone());
        h.browser.descend(0, child.clone());
        if let Some(done) = h.source.validation.take() {
            done(Ok(()));
        }
        h.changes.borrow_mut().clear();
        h
    }
    fn hold(&self) -> HoldId {
        self.location.borrow_mut().hold(&self.browser, None)
    }
    fn descend_held(&self, depth: usize, target: &Location) -> HoldId {
        let id = self.hold();
        self.browser.set_active_column(depth);
        self.browser.focus_active();
        self.nav(id, depth, target);
        id
    }
    fn nav(&self, id: HoldId, depth: usize, target: &Location) {
        let tok = self
            .location
            .borrow_mut()
            .begin_navigate(id, &self.browser, depth);
        self.browser.descend(depth, target.clone());
        if let Some(tok) = tok {
            let mut l = self.location.borrow_mut();
            if l.finish_navigate(tok, &self.browser, None) {
                self.changes
                    .borrow_mut()
                    .push(l.current(&self.browser, None));
            }
        }
    }
    fn release(&self, id: HoldId) {
        let mut l = self.location.borrow_mut();
        if l.release_pressed(id, &self.browser, None) {
            self.changes
                .borrow_mut()
                .push(l.current(&self.browser, None));
        }
    }
    fn current(&self) -> Option<Location> {
        self.location.borrow().current(&self.browser, None)
    }
    fn changes(&self) -> Vec<Option<Location>> {
        self.changes.borrow().clone()
    }
}
impl Drop for Harness {
    fn drop(&mut self) {
        self.browser.clear_observer();
    }
}

#[test]
fn tab_location_validation_boundary_relocation_holds_and_awaited_fallback() {
    let (parent, alpha, beta, gamma) = (
        Location::uri("sftp://f/p"),
        Location::uri("sftp://f/p/a"),
        Location::uri("sftp://f/p/b"),
        Location::uri("sftp://f/p/g"),
    );

    // 1) Async & sync validation outcomes + superseding / same-location cancellation.
    for out in ["ok", "err", "superseded", "same", "sync_ok", "sync_err"] {
        let h = Harness::seeded(&parent, &alpha);
        if out.starts_with("sync_") {
            h.source.immediate.replace(Some(if out == "sync_ok" {
                Ok(())
            } else {
                Err(LocationValidationError::Inaccessible)
            }));
        }
        h.descend_held(0, &beta);
        if out.starts_with("sync_") {
            let exp = if out == "sync_ok" { &beta } else { &parent };
            assert_eq!(
                (h.current().as_ref(), h.changes()),
                (Some(exp), vec![Some(exp.clone())])
            );
            continue;
        }
        assert!(h.changes().is_empty() && h.current() == Some(alpha.clone()));
        let done = h.source.validation.take().expect("val");
        let exp = match out {
            "ok" => {
                done(Ok(()));
                beta.clone()
            }
            "err" => {
                done(Err(LocationValidationError::Inaccessible));
                parent.clone()
            }
            "superseded" => {
                let r = Location::uri("sftp://f/rep");
                h.browser.navigate(r.clone());
                done(Ok(()));
                r
            }
            _ => {
                let n = h.source.enumerated.borrow().len();
                h.browser.navigate(parent.clone());
                assert!(
                    h.source.cancelled.borrow().contains(&beta)
                        && h.source.enumerated.borrow().len() == n
                );
                done(Ok(()));
                parent.clone()
            }
        };
        assert_eq!(
            (h.changes(), h.current()),
            (vec![Some(exp.clone())], Some(exp)),
            "{out}"
        );
    }

    // 2) Boundary-refused descent releases title without enumerating blocked child.
    for p in [Location::local("/f"), parent.clone()] {
        let (a, blk) = (
            p.child(OsStr::new("a")).unwrap(),
            p.child(OsStr::new("blk")).unwrap(),
        );
        let h = Harness::seeded(&p, &a);
        h.source.blocked.replace(Some(blk.clone()));
        h.descend_held(0, &blk);
        if let Some(done) = h.source.validation.take() {
            assert!(h.changes().is_empty());
            done(Ok(()));
        }
        assert!(h.current() == Some(p) && !h.source.enumerated.borrow().contains(&blk));
    }

    // 3) Relocation settles only invalidated parent context, not unrelated child rename.
    let (root, par, a, b) = (
        Location::uri("sftp://f/r"),
        Location::uri("sftp://f/r/p"),
        Location::uri("sftp://f/r/p/a"),
        Location::uri("sftp://f/r/p/b"),
    );
    let h = Harness::seeded(&root, &par);
    h.browser.descend(1, a.clone());
    h.source.validation.take().unwrap()(Ok(()));
    h.changes.borrow_mut().clear();
    let hold = h.hold();
    h.browser.set_active_column(1);
    h.browser.focus_active();
    let wp = h.source.watchers.borrow().get(&par).unwrap().clone();
    wp(DirectoryChange::Move {
        from: a,
        entry: dir_entry(Location::uri("sftp://f/r/p/o")),
    });
    assert!(h.changes().is_empty());
    h.nav(hold, 1, &b);
    let done = h.source.validation.take().unwrap();
    let ren = Location::uri("sftp://f/r/ren");
    let wr = h.source.watchers.borrow().get(&root).unwrap().clone();
    wr(DirectoryChange::Move {
        from: par,
        entry: dir_entry(ren.clone()),
    });
    done(Ok(()));
    assert_eq!(h.changes(), vec![Some(ren)]);

    // 4) Older validation preserves newer hold; stale release ignored; cancel clears awaiting; awaited fallback.
    for rej in [false, true] {
        let h = Harness::seeded(&parent, &alpha);
        h.descend_held(0, &beta);
        let done = h.source.validation.take().unwrap();
        let newer = h.hold();
        done(if rej {
            Err(LocationValidationError::Inaccessible)
        } else {
            Ok(())
        });
        assert!(h.changes().is_empty() && h.current() == Some(alpha.clone()));
        h.nav(newer, 0, &gamma);
        h.source.validation.take().unwrap()(Ok(()));
        assert_eq!(h.changes(), vec![Some(gamma.clone())]);
    }
    let h = Harness::seeded(&parent, &alpha);
    let older = h.hold();
    h.browser.set_active_column(0);
    let newer = h.hold();
    h.release(older);
    assert!(h.changes().is_empty() && h.current() == Some(alpha));
    h.release(newer);
    assert_eq!(h.current(), Some(parent.clone()));
    h.browser.set_active_column(1);
    h.changes.borrow_mut().clear();
    let hold = h.descend_held(0, &beta);
    let _p = h.source.validation.take().unwrap();
    h.release(hold);
    assert!(
        h.changes().is_empty()
            && h.location.borrow_mut().cancel(&h.browser, None)
            && h.current() == Some(parent)
    );

    let b = Browser::new(Rc::new(HeldSource::default()));
    let aw = Location::local("/f/awaited");
    let mut tl = TabLocation::default();
    let hold = tl.hold(&b, Some(&aw));
    assert_eq!(tl.current(&b, None), Some(aw.clone()));
    tl.release_pressed(hold, &b, Some(&aw));
    assert_eq!(tl.current(&b, Some(&aw)), Some(aw));
}

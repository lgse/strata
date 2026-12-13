// SPDX-License-Identifier: MIT

use super::*;

#[path = "../operation_updates/tests.rs"]
mod operation_updates;

struct TreeSource {
    root: Location,
    renamed_root: RefCell<Option<Location>>,
    missing: RefCell<Vec<Location>>,
    renamed: Cell<bool>,
    loads: RefCell<Vec<Location>>,
    watches: RefCell<Vec<Location>>,
    cancelled_watches: Rc<RefCell<Vec<Location>>>,
    identities: FolderIdentities,
}

fn child(parent: &Location, name: &str) -> Location {
    parent.child(OsStr::new(name)).expect("ok")
}

fn named(parent: &Location, name: &str, dir: bool) -> FileEntry {
    entry_at(
        child(parent, name),
        if dir {
            EntryKind::Directory
        } else {
            EntryKind::File
        },
    )
}

impl FileSource for TreeSource {
    fn validate_location(&self, loc: &Location) -> Result<(), LocationValidationError> {
        (!self.missing.borrow().contains(loc))
            .then_some(())
            .ok_or(LocationValidationError::Missing)
    }
    fn enumerate(&self, req: DirectoryRequest, emit: DirectoryEmit) -> LoadHandle {
        self.loads.borrow_mut().push(req.location.clone());
        let entries = if req.location == self.root
            || self.renamed_root.borrow().as_ref() == Some(&req.location)
        {
            let name = if self.renamed.get() { "renamed" } else { "old" };
            vec![
                named(&req.location, name, true),
                named(&req.location, "sibling.txt", false),
            ]
        } else if req.location.file_name().as_deref() == Some(OsStr::new("nested")) {
            vec![named(&req.location, "leaf.txt", false)]
        } else {
            vec![named(&req.location, "nested", true)]
        };
        if !self.missing.borrow().contains(&req.location) {
            self.identities.stamp(&req, &emit);
        }
        emit(batch_event(req.id, entries));
        emit(finish_event(req.id));
        LoadHandle::new(|| {})
    }
    fn watch(&self, loc: Location, _: bool, _: WatchCallback) -> Option<LoadHandle> {
        self.watches.borrow_mut().push(loc.clone());
        let c = self.cancelled_watches.clone();
        Some(LoadHandle::new(move || c.borrow_mut().push(loc)))
    }
    fn find_by_identity(
        &self,
        dep: Location,
        id: ItemIdentity,
        emit: Rc<dyn Fn(Option<Location>)>,
    ) -> LoadHandle {
        emit(
            self.identities
                .find(&dep, id, |l| self.missing.borrow().contains(l)),
        );
        LoadHandle::new(|| {})
    }
}

fn tree(remote: bool) -> (Rc<Browser>, Rc<TreeSource>) {
    let root = if remote {
        uri("smb://host/share")
    } else {
        loc("/fixture")
    };
    let source = Rc::new(TreeSource {
        root: root.clone(),
        renamed_root: RefCell::new(None),
        missing: RefCell::new(Vec::new()),
        renamed: Cell::new(false),
        loads: RefCell::new(Vec::new()),
        watches: RefCell::new(Vec::new()),
        cancelled_watches: Rc::new(RefCell::new(Vec::new())),
        identities: FolderIdentities::default(),
    });
    source.identities.identify(&root);
    let browser = Browser::new(source.clone());
    browser.navigate(root);
    browser.activate(0, 0);
    browser.activate(1, 0);
    browser.select(2, 0);
    (browser, source)
}

#[test]
fn duplicate_move_notifications_are_suppressed_only_within_one_operation() {
    let browser = Browser::new(Rc::new(FakeFileSource));
    let events = observe_events(&browser);
    let (from, to) = (loc("/fixture/docs"), loc("/fixture/archive/docs"));
    for _ in 0..2 {
        let id = browser.begin_operation();
        let emit = browser.operation_callback(id, false, HashSet::new());
        for _ in 0..2 {
            emit(op_moved(id, from.clone(), to.clone(), false));
        }
        assert_eq!(location_changes(&events.take()), [relocated(&from, &to)]);
    }
}

#[test]
fn open_directory_rename_undo_external_relocations_and_location_change_events() {
    // 1. Open directory rename + undo preserve selections & rewatch only relocated subtree (local & remote).
    for (remote, sibling_sel) in [(false, true), (true, false)] {
        let (browser, source) = tree(remote);
        browser.set_operation_provider(Rc::new(ImmediateOperationProvider));
        let entry = browser.entry_at(0, 0).expect("ok");
        browser.select(0, usize::from(sibling_sel));
        let parent_req = browser.column_request_id(0);
        let events = observe_events(&browser);
        source.renamed.set(true);
        browser.rename(entry, "renamed".into());
        let renamed = child(&source.root, "renamed");
        assert_eq!(browser.location_at(1), Some(renamed.clone()));
        assert_eq!(browser.location_at(2), Some(child(&renamed, "nested")));
        assert_eq!(browser.active_depth(), Some(0));
        assert_eq!(
            browser.selected_entries()[0].display_name,
            if sibling_sel {
                "sibling.txt"
            } else {
                "renamed"
            }
        );
        assert_eq!(
            (browser.selected_positions(1), browser.selected_positions(2)),
            (vec![0], vec![0])
        );
        assert!(!has_ev!(
            events,
            BrowserEvent::Reset
                | BrowserEvent::FocusChanged { .. }
                | BrowserEvent::OpenRequested { .. }
        ));
        if !remote {
            assert_eq!(browser.column_request_id(0), parent_req);
        }
        let cancelled = source.cancelled_watches.borrow();
        assert!(
            cancelled.contains(&child(&source.root, "old")) && !cancelled.contains(&source.root)
        );
        drop(cancelled);
        assert!(source.watches.borrow().contains(&renamed));

        let (g, _, _) = browser.pending_undo_rename().expect("ok");
        source.renamed.set(false);
        assert!(browser.undo_rename(g));
        let restored = child(&source.root, "old");
        assert_eq!(browser.location_at(1), Some(restored.clone()));
        assert_eq!(browser.location_at(2), Some(child(&restored, "nested")));
        assert_eq!(
            location_changes(&events.borrow()),
            [
                relocated(&restored, &renamed),
                relocated(&renamed, &restored)
            ]
        );
    }

    // 2. External child move relocates suffix & ignores stale watcher; external root rename relocates all columns.
    let (browser, source) = tree(false);
    let entry = named(&source.root, "renamed", true);
    let old = child(&source.root, "old");
    let (root_req, desc_req) = (browser.column_request_id(0), browser.column_request_id(2));
    source.renamed.set(true);
    let mv = DirectoryChange::Move {
        from: old.clone(),
        entry: entry.clone(),
    };
    browser.handle_directory_change(0, &source.root, mv);
    assert_eq!(browser.column_request_id(0), root_req);
    assert_ne!(browser.column_request_id(2), desc_req);
    let loads = source.loads.borrow().len();
    let nested = child(&entry.location, "nested");
    browser.handle_directory_change(1, &old, DirectoryChange::Remove(nested.clone()));
    assert_eq!(source.loads.borrow().len(), loads);
    assert_eq!(browser.location_at(2), Some(nested));

    let (browser, source) = tree(false);
    let back = browser.can_go_back();
    let events = observe_events(&browser);
    let renamed = loc("/fixture-renamed");
    source.renamed_root.replace(Some(renamed.clone()));
    source.identities.rename(&source.root, &renamed);
    source.missing.borrow_mut().push(source.root.clone());
    browser.handle_directory_change(
        0,
        &source.root,
        DirectoryChange::Remove(source.root.clone()),
    );
    assert_eq!(browser.location_at(0), Some(renamed.clone()));
    assert_eq!(
        browser.location_at(2),
        Some(child(&child(&renamed, "old"), "nested"))
    );
    assert_eq!(browser.can_go_back(), back);
    assert!(has_ev!(
        events,
        BrowserEvent::ColumnsRelocated { from_depth: 0 }
    ));
    assert!(!has_ev!(
        events,
        BrowserEvent::Reset | BrowserEvent::ColumnReloaded { .. }
    ));
    assert!(location_changes(&events.borrow()).is_empty());

    // 3. Removing root with open children falls back to surviving ancestor without changing back history.
    let (browser, source) = tree(false);
    let back = browser.can_go_back();
    let open_child = child(&source.root, "old");
    source
        .missing
        .borrow_mut()
        .extend([source.root.clone(), open_child.clone()]);
    for rem in [open_child, source.root.clone()] {
        browser.handle_directory_change(0, &source.root, DirectoryChange::Remove(rem));
    }
    assert_eq!(browser.location_at(0), Some(loc("/")));
    assert_eq!(
        (browser.location_at(1), browser.can_go_back()),
        (None, back)
    );

    // 4. Superseded rename/placement still emits ItemRelocated; rename/move/copy/delete emit expected LocationChanges.
    for typed_path in [false, true] {
        let browser = Browser::new(Rc::new(FakeFileSource));
        let ops = Rc::new(crate::test_support::operations::HeldOperations::default());
        browser.set_operation_provider(ops.clone());
        let (req, new, ev) = if typed_path {
            let p = crate::services::TypedPath::parse("kept/docs", false, false).expect("ok");
            let id = browser
                .place_entry(fixture_entry("/fixture/docs"), p, false)
                .expect("ok");
            let to = loc("/fixture/kept/docs");
            (
                id,
                to.clone(),
                OperationEvent::EntryPlaced {
                    request_id: id,
                    placed: vec![to],
                },
            )
        } else {
            let id = browser
                .rename(fixture_entry("/fixture/docs"), "docs2".into())
                .expect("ok");
            (
                id,
                loc("/fixture/docs2"),
                OperationEvent::Renamed { request_id: id },
            )
        };
        browser.delete(vec![fixture_entry("/fixture/other.txt")], false);
        let events = observe_events(&browser);
        ops.emit(req, ev);
        assert_eq!(
            location_changes(&events.borrow()),
            [relocated(&loc("/fixture/docs"), &new)]
        );
        assert!(!has_ev!(events, BrowserEvent::RenameCompleted { .. }));
        assert_eq!(pending_undo_entry(), None);
    }
}

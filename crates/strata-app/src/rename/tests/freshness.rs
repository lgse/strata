// SPDX-License-Identifier: MIT

use std::{cell::RefCell, collections::HashMap, rc::Rc, time::SystemTime};

use rune::{Key, Mods};
use strata_core::model::{FileEntry, Location};
use strata_fs::services::{
    CompressRequest, CreateDirectoryRequest, CreateFileRequest, DeleteRequest, DirectoryEvent,
    DirectoryRequest, DirectoryStamp, ExtractRequest, FileSource, LoadHandle,
    LocationValidationError, OperationEvent, OperationProvider, PasteRequest, PlaceEntryRequest,
    RecoverRequest, RenameRequest, RestoreRequest, StampAnswer, UndoCopyRequest, UndoMergeRequest,
    UndoMoveRequest, UndoRenameRequest,
};

use super::press;
use crate::{
    App,
    commands::{self, On, Outcome},
    host::offscreen::Offscreen,
    shell::tabs::{self, show, shown_tab},
    test_support::{PATIENCE, hosted_with_source, remote::remote_file_entry},
};

const MODULE: &str = "rename::tests::freshness";

struct Share {
    mtime: i64,
    loads: usize,
    checks: usize,
    entries: Vec<FileEntry>,
}

#[derive(Clone, Default)]
struct FreshnessSource(Rc<RefCell<HashMap<String, Share>>>);

impl FreshnessSource {
    fn add(&self, uri: &str, name: &str) {
        self.0.borrow_mut().insert(
            uri.into(),
            Share {
                mtime: 1_700_000_000,
                loads: 0,
                checks: 0,
                entries: vec![remote_file_entry(
                    Location::uri(format!("{uri}/{name}")),
                    name,
                )],
            },
        );
    }
    fn bump(&self, uri: &str) {
        self.0.borrow_mut().get_mut(uri).expect("share").mtime += 10;
    }
    fn counts(&self, uri: &str) -> (usize, usize) {
        let s = self.0.borrow();
        (s[uri].checks, s[uri].loads)
    }
    fn stamp(mtime: i64) -> Box<DirectoryStamp> {
        Box::new(DirectoryStamp {
            modified: (mtime, 0),
            changed: Some((mtime, 0)),
            identity: None,
            mount: None,
            outside_writers: true,
            coarse_window: None,
            daemon_cache: None,
            read_at: SystemTime::UNIX_EPOCH,
        })
    }
}

impl FileSource for FreshnessSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }
    fn enumerate(&self, req: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        if let Some((mtime, entries)) = req.location.uri_value().and_then(|u| {
            let mut m = self.0.borrow_mut();
            let sh = m.get_mut(u)?;
            sh.loads += 1;
            Some((sh.mtime, sh.entries.clone()))
        }) {
            emit(DirectoryEvent::Stamp {
                request_id: req.id,
                stamp: Self::stamp(mtime),
            });
            if !entries.is_empty() {
                emit(DirectoryEvent::Batch {
                    request_id: req.id,
                    entries,
                });
            }
        }
        emit(DirectoryEvent::Finished {
            request_id: req.id,
            truncated: false,
            can_trash: Some(false),
            can_delete: Some(false),
        });
        LoadHandle::new(|| {})
    }
    fn check_stamps(
        &self,
        locs: Vec<Location>,
        emit: Rc<dyn Fn(Location, StampAnswer)>,
    ) -> LoadHandle {
        for loc in locs {
            let mtime = loc.uri_value().and_then(|u| {
                let mut m = self.0.borrow_mut();
                let sh = m.get_mut(u)?;
                sh.checks += 1;
                Some(sh.mtime)
            });
            emit(
                loc,
                mtime.map_or(StampAnswer::Unsupported, |t| {
                    StampAnswer::Stamp(Self::stamp(t))
                }),
            );
        }
        LoadHandle::new(|| {})
    }
}

#[derive(Default)]
struct HeldOps {
    creations: RefCell<Vec<CreateDirectoryRequest>>,
}

impl OperationProvider for HeldOps {
    fn create_directory(
        &self,
        req: CreateDirectoryRequest,
        _: Rc<dyn Fn(OperationEvent)>,
    ) -> LoadHandle {
        self.creations.borrow_mut().push(req);
        LoadHandle::new(|| {})
    }
    unexpected_op!(
        rename: RenameRequest, create_file: CreateFileRequest, delete: DeleteRequest,
        paste: PasteRequest, place_entry: PlaceEntryRequest, undo_move: UndoMoveRequest,
        undo_rename: UndoRenameRequest, undo_copy: UndoCopyRequest, undo_merge: UndoMergeRequest,
        restore: RestoreRequest, recover: RecoverRequest, compress: CompressRequest,
        extract: ExtractRequest,
    );
}

fn settle(host: &mut Offscreen) {
    host.run_until(PATIENCE, |_| true);
    while host.turn() {}
}

fn probe(host: &mut Offscreen) {
    host.runtime().window_focus(false);
    settle(host);
    host.runtime().window_focus(true);
    settle(host);
}

fn start_rename(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, tx| {
        app.browser.select(0, 0);
        crate::shell::settle(app, tx);
        assert_eq!(commands::run(app, "rename", On::Focus, tx), Outcome::Ran);
    });
    settle(host);
    assert!(host.app().rename.state.is_open());
}

#[test]
fn inline_rename_and_new_item_hold_network_freshness_per_tab_until_done() {
    let (s1, s2) = ("sftp://host/share-one", "sftp://host/share-two");
    let source = FreshnessSource::default();
    source.add(s1, "report.txt");
    source.add(s2, "notes.txt");
    let runner = source.clone();
    hosted_with_source(
        MODULE,
        "inline_rename_and_new_item_hold_network_freshness_per_tab_until_done",
        move || Rc::new(runner),
        move |host| run_freshness(host, source, s1, s2),
    );
}

fn run_freshness(mut host: Offscreen, source: FreshnessSource, s1: &str, s2: &str) {
    let ops = Rc::new(HeldOps::default());
    host.app().browser().set_operation_provider(ops.clone());

    let wait_share = |h: &mut Offscreen, loc: &Location| {
        assert!(h.run_until(PATIENCE, |h| {
            h.app().browser().location_at(0).as_ref() == Some(loc)
                && h.app()
                    .browser()
                    .column_snapshot(0)
                    .is_some_and(|s| !s.loading && s.count == 1)
        }));
        settle(h);
    };

    let l1 = Location::uri(s1);
    host.app().open(l1.clone());
    wait_share(&mut host, &l1);
    let tab1 = shown_tab(host.app());

    // 1. Open inline rename holds re-list until Escape.
    start_rename(&mut host);
    source.bump(s1);
    probe(&mut host);
    assert!(host.app().rename.state.is_open() && source.counts(s1) == (1, 1));
    press(&mut host, Key::Escape, Mods::default());
    probe(&mut host);
    assert_eq!(source.counts(s1), (2, 2));

    // 2. Pending new-folder creation holds freshness until Escape.
    host.runtime().update(|app, tx| {
        assert_eq!(
            commands::run(app, "new-folder", On::Focus, tx),
            Outcome::Ran
        )
    });
    settle(&mut host);
    assert!(host.app().new_item.is_pending() && ops.creations.borrow().len() == 1);
    let (c, l) = source.counts(s1);
    source.bump(s1);
    probe(&mut host);
    assert_eq!(source.counts(s1), (c + 1, l));
    press(&mut host, Key::Escape, Mods::default());
    probe(&mut host);
    assert_eq!(source.counts(s1), (c + 2, l + 1));

    // 3. Tab 1's open rename does not hold Tab 2's freshness.
    let l2 = Location::uri(s2);
    let open2 = l2.clone();
    host.runtime().update(move |app, tx| {
        let at = tabs::tabs(app).len();
        tabs::open(app, None, at, tx);
        app.open(open2);
    });
    wait_share(&mut host, &l2);
    let tab2 = shown_tab(host.app());
    host.runtime()
        .update(move |app, tx| assert!(show(app, tab1, tx)));
    settle(&mut host);
    start_rename(&mut host);
    source.bump(s2);
    host.runtime()
        .update(move |app, tx| assert!(show(app, tab2, tx)));
    settle(&mut host);
    assert_eq!(source.counts(s2), (1, 2));
}

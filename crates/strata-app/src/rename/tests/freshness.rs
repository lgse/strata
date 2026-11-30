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

use super::{press, replace_field};
use crate::{
    App,
    commands::{self, On, Outcome},
    host::offscreen::Offscreen,
    shell::tabs::{self, show, shown_tab},
    test_support::{PATIENCE, hosted_with_source, remote::remote_file_entry},
};

const MODULE: &str = "rename::tests::freshness";

type Emit = Rc<dyn Fn(OperationEvent)>;

struct ShareState {
    mtime: i64,
    loads: usize,
    checks: usize,
    entries: Vec<FileEntry>,
}

#[derive(Clone, Default)]
struct NetworkFreshnessSource {
    shares: Rc<RefCell<HashMap<String, ShareState>>>,
}

impl NetworkFreshnessSource {
    fn add_share(&self, uri: &str, entries: Vec<FileEntry>) {
        self.shares.borrow_mut().insert(
            uri.to_owned(),
            ShareState {
                mtime: 1_700_000_000,
                loads: 0,
                checks: 0,
                entries,
            },
        );
    }

    fn bump_mtime(&self, uri: &str) {
        let mut shares = self.shares.borrow_mut();
        let share = shares.get_mut(uri).expect("known share");
        share.mtime += 10;
    }

    fn counts(&self, uri: &str) -> (usize, usize) {
        let shares = self.shares.borrow();
        let share = shares.get(uri).expect("known share");
        (share.checks, share.loads)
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

impl FileSource for NetworkFreshnessSource {
    fn validate_location(&self, _location: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        let uri = request.location.uri_value().map(str::to_owned);
        let listed = uri.and_then(|uri| {
            let mut shares = self.shares.borrow_mut();
            let share = shares.get_mut(&uri)?;
            share.loads += 1;
            Some((share.mtime, share.entries.clone()))
        });
        if let Some((mtime, entries)) = listed {
            emit(DirectoryEvent::Stamp {
                request_id: request.id,
                stamp: Self::stamp(mtime),
            });
            if !entries.is_empty() {
                emit(DirectoryEvent::Batch {
                    request_id: request.id,
                    entries,
                });
            }
        }
        emit(DirectoryEvent::Finished {
            request_id: request.id,
            truncated: false,
            can_trash: Some(false),
            can_delete: Some(false),
        });
        LoadHandle::new(|| {})
    }

    fn check_stamps(
        &self,
        locations: Vec<Location>,
        emit: Rc<dyn Fn(Location, StampAnswer)>,
    ) -> LoadHandle {
        for location in locations {
            let mtime = location.uri_value().and_then(|uri| {
                let mut shares = self.shares.borrow_mut();
                let share = shares.get_mut(uri)?;
                share.checks += 1;
                Some(share.mtime)
            });
            let answer = match mtime {
                Some(mtime) => StampAnswer::Stamp(Self::stamp(mtime)),
                None => StampAnswer::Unsupported,
            };
            emit(location, answer);
        }
        LoadHandle::new(|| {})
    }
}

#[derive(Default)]
struct HeldNetworkOps {
    renames: RefCell<Vec<(RenameRequest, Emit)>>,
    creations: RefCell<Vec<(CreateDirectoryRequest, Emit)>>,
}

impl HeldNetworkOps {
    fn rename_count(&self) -> usize {
        self.renames.borrow().len()
    }

    fn creation_count(&self) -> usize {
        self.creations.borrow().len()
    }

    fn complete_last_rename(&self) {
        let (request, emit) = self
            .renames
            .borrow_mut()
            .pop()
            .expect("held rename request");
        emit(OperationEvent::Renamed {
            request_id: request.id,
        });
    }
}

macro_rules! unexpected_operation {
    ($($method:ident: $request:ty),* $(,)?) => {
        $(fn $method(&self, _: $request, _: Emit) -> LoadHandle {
            unreachable!(concat!("unexpected operation ", stringify!($method)))
        })*
    };
}

impl OperationProvider for HeldNetworkOps {
    fn rename(&self, request: RenameRequest, emit: Emit) -> LoadHandle {
        self.renames.borrow_mut().push((request, emit));
        LoadHandle::new(|| {})
    }

    fn create_directory(&self, request: CreateDirectoryRequest, emit: Emit) -> LoadHandle {
        self.creations.borrow_mut().push((request, emit));
        LoadHandle::new(|| {})
    }

    unexpected_operation!(
        create_file: CreateFileRequest,
        delete: DeleteRequest,
        paste: PasteRequest,
        place_entry: PlaceEntryRequest,
        undo_move: UndoMoveRequest,
        undo_rename: UndoRenameRequest,
        undo_copy: UndoCopyRequest,
        undo_merge: UndoMergeRequest,
        restore: RestoreRequest,
        recover: RecoverRequest,
        compress: CompressRequest,
        extract: ExtractRequest,
    );
}

fn settle(host: &mut Offscreen) {
    host.run_until(PATIENCE, |_| true);
    while host.turn() {}
}

fn wait_for_share(host: &mut Offscreen, location: &Location) {
    let listed = host.run_until(PATIENCE, |host| {
        host.app().browser().location_at(0).as_ref() == Some(location)
            && host
                .app()
                .browser()
                .column_snapshot(0)
                .is_some_and(|snapshot| !snapshot.loading && snapshot.count == 1)
    });
    assert!(listed, "expected {location:?} to finish listing");
    settle(host);
}

/// Triggers an immediate network freshness check on the active tab via focus regain.
fn probe_freshness(host: &mut Offscreen) {
    host.runtime().window_focus(false);
    settle(host);
    host.runtime().window_focus(true);
    settle(host);
}

fn start_inline_rename(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, tx| {
        app.browser.select(0, 0);
        crate::shell::settle(app, tx);
        assert_eq!(
            commands::run(app, "rename", On::Focus, tx),
            Outcome::Ran,
            "rename command should open the inline editor"
        );
    });
    settle(host);
    assert!(
        host.app().rename.state.is_open(),
        "inline rename editor must be open"
    );
}

#[test]
fn inline_rename_defers_network_relist_until_cancel_or_completion_on_initial_and_new_tabs() {
    let share_one = "sftp://host/share-one";
    let share_two = "sftp://host/share-two";
    let source = NetworkFreshnessSource::default();
    source.add_share(
        share_one,
        vec![remote_file_entry(
            Location::uri("sftp://host/share-one/report.txt"),
            "report.txt",
        )],
    );
    source.add_share(
        share_two,
        vec![remote_file_entry(
            Location::uri("sftp://host/share-two/notes.txt"),
            "notes.txt",
        )],
    );

    let runner_source = source.clone();
    hosted_with_source(
        MODULE,
        "inline_rename_defers_network_relist_until_cancel_or_completion_on_initial_and_new_tabs",
        move || Rc::new(runner_source),
        move |mut host| {
            let ops = Rc::new(HeldNetworkOps::default());
            host.app().browser().set_operation_provider(ops.clone());

            let first_location = Location::uri(share_one);
            host.app().open(first_location.clone());
            wait_for_share(&mut host, &first_location);
            assert_eq!(source.counts(share_one), (0, 1));

            // Initial tab: inline rename defers a stale network re-list until cancelled.
            start_inline_rename(&mut host);
            source.bump_mtime(share_one);
            probe_freshness(&mut host);
            assert!(
                host.app().rename.state.is_open(),
                "focus regain must keep the inline rename editor open"
            );
            assert_eq!(
                source.counts(share_one),
                (1, 1),
                "stale network folder must not re-list while inline rename is open"
            );

            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().rename.state.is_open());
            probe_freshness(&mut host);
            assert_eq!(
                source.counts(share_one),
                (2, 2),
                "cancelling inline rename releases the hold so the stale folder re-lists"
            );

            // Initial tab: a committed rename in flight continues holding until completion.
            start_inline_rename(&mut host);
            replace_field(&mut host, "summary.txt");
            press(&mut host, Key::Enter, Mods::default());
            assert!(!host.app().rename.state.is_open());
            assert_eq!(ops.rename_count(), 1);

            source.bump_mtime(share_one);
            probe_freshness(&mut host);
            assert_eq!(
                source.counts(share_one),
                (3, 2),
                "freshness re-list must wait while a rename commit is still pending"
            );

            ops.complete_last_rename();
            settle(&mut host);
            let (checks_after_complete, loads_after_complete) = source.counts(share_one);

            source.bump_mtime(share_one);
            probe_freshness(&mut host);
            assert_eq!(
                source.counts(share_one),
                (checks_after_complete + 1, loads_after_complete + 1),
                "completing the rename releases the freshness hold"
            );

            // Newly created tab: freshness hold is wired on its Browser too.
            let second_location = Location::uri(share_two);
            let open_second = second_location.clone();
            host.runtime().update(move |app, tx| {
                let at = tabs::tabs(app).len();
                tabs::open(app, None, at, tx);
                app.open(open_second);
            });
            wait_for_share(&mut host, &second_location);
            assert_eq!(source.counts(share_two), (0, 1));

            start_inline_rename(&mut host);
            source.bump_mtime(share_two);
            probe_freshness(&mut host);
            assert_eq!(
                source.counts(share_two),
                (1, 1),
                "newly created tab must also defer network re-lists while inline rename is open"
            );

            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().rename.state.is_open());
            probe_freshness(&mut host);
            assert_eq!(
                source.counts(share_two),
                (2, 2),
                "cancelling inline rename on the new tab releases its freshness hold"
            );
        },
    );
}

#[test]
fn new_item_creation_holds_freshness_and_tab_holds_are_isolated() {
    let share_one = "sftp://host/share-alpha";
    let share_two = "sftp://host/share-beta";
    let source = NetworkFreshnessSource::default();
    source.add_share(
        share_one,
        vec![remote_file_entry(
            Location::uri("sftp://host/share-alpha/item.txt"),
            "item.txt",
        )],
    );
    source.add_share(
        share_two,
        vec![remote_file_entry(
            Location::uri("sftp://host/share-beta/other.txt"),
            "other.txt",
        )],
    );

    let runner_source = source.clone();
    hosted_with_source(
        MODULE,
        "new_item_creation_holds_freshness_and_tab_holds_are_isolated",
        move || Rc::new(runner_source),
        move |mut host| {
            let ops = Rc::new(HeldNetworkOps::default());
            host.app().browser().set_operation_provider(ops.clone());

            let first_location = Location::uri(share_one);
            host.app().open(first_location.clone());
            wait_for_share(&mut host, &first_location);
            let first_tab = shown_tab(host.app());
            assert_eq!(source.counts(share_one), (0, 1));

            // Pending new-item creation holds freshness before the inline rename editor opens.
            host.runtime().update(|app: &mut App, tx| {
                assert_eq!(
                    commands::run(app, "new-folder", On::Focus, tx),
                    Outcome::Ran
                );
            });
            settle(&mut host);
            assert!(host.app().new_item.is_pending());
            assert_eq!(ops.creation_count(), 1);

            source.bump_mtime(share_one);
            probe_freshness(&mut host);
            assert_eq!(
                source.counts(share_one),
                (1, 1),
                "pending new-item creation must defer network freshness re-lists"
            );

            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().new_item.is_pending());
            probe_freshness(&mut host);
            assert_eq!(
                source.counts(share_one),
                (2, 2),
                "cancelling pending new-item creation releases the freshness hold"
            );

            // An open inline rename in one tab must not hold freshness on another tab.
            let second_location = Location::uri(share_two);
            let open_second = second_location.clone();
            host.runtime().update(move |app, tx| {
                let at = tabs::tabs(app).len();
                tabs::open(app, None, at, tx);
                app.open(open_second);
            });
            wait_for_share(&mut host, &second_location);
            let second_tab = shown_tab(host.app());
            assert_eq!(source.counts(share_two), (0, 1));

            host.runtime().update(move |app, tx| {
                assert!(show(app, first_tab, tx));
            });
            settle(&mut host);
            start_inline_rename(&mut host);

            source.bump_mtime(share_two);
            host.runtime().update(move |app, tx| {
                assert!(show(app, second_tab, tx));
            });
            settle(&mut host);
            assert_eq!(
                source.counts(share_two),
                (1, 2),
                "switching to another tab while the first tab is renaming must not hold the second tab"
            );
        },
    );
}

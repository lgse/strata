// SPDX-License-Identifier: MIT

use super::*;
use crate::{
    adapters::{FsOp, FsQuirks, LocalFileSource, Quirks, mount_lanes},
    test_support::Gate,
};

fn pump_until(done: impl Fn() -> bool) -> bool {
    let ctx = glib::MainContext::default();
    let dl = Instant::now() + Duration::from_secs(10);
    while !done() && Instant::now() < dl {
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(1));
    }
    done()
}

#[test]
fn a_folder_that_failed_while_its_mount_was_stalled_reloads_once_the_mount_answers() {
    #[derive(Clone, Copy)]
    enum Waiting {
        CheckOfFolder,
        Gvfs,
        OutlivingListing,
        FailedAnswering,
    }
    use Waiting::*;
    let _serial = lock_async();

    for (row, waiting) in [
        ("check gave up", CheckOfFolder),
        ("gvfs request", Gvfs),
        ("queued behind listing", OutlivingListing),
        ("failed answering", FailedAnswering),
    ] {
        let root = tempfile::tempdir().expect("ok");
        let folder = root.path().join("folder");
        std::fs::create_dir_all(folder.join("stalled")).expect("ok");
        std::fs::create_dir(folder.join("broken")).expect("ok");
        std::fs::write(folder.join("stalled/listed.txt"), "").expect("ok");
        let gate = Gate::default();
        let _quirks = FsQuirks::install(
            root.path(),
            Quirks {
                before: vec![(FsOp::FolderStamp, "stalled", 0, gate.racer())],
                fail: vec![(FsOp::FolderStamp, "broken", 0, rustix::io::Errno::IO)],
                ..Default::default()
            },
        );
        let target = match waiting {
            CheckOfFolder | OutlivingListing => Location::local(folder.join("stalled")),
            Gvfs => Location::uri("sftp://strata-recovering-backend.invalid/share"),
            FailedAnswering => Location::local(folder.join("broken")),
        };
        let browser = Browser::new(Rc::new(LocalFileSource));
        let events = recorded(&browser);
        let reloads = || count_ev!(events, BrowserEvent::ColumnReloaded { depth: 0 });
        let state_is = |pred: fn(&LoadState) -> bool| {
            browser
                .state
                .borrow()
                .columns
                .first()
                .is_some_and(|c| pred(&c.load_state))
        };
        let failed = || state_is(|s| matches!(s, LoadState::Error(_)));
        let loading = || state_is(|s| matches!(s, LoadState::Loading));

        let (mut check, mut request) = (None, None);
        match waiting {
            CheckOfFolder => {
                check =
                    Some(LocalFileSource.validate_location_async(target.clone(), Rc::new(|_| {})));
            }
            Gvfs => {
                let auth = mount_lanes::authority(target.uri_value().unwrap_or_default());
                request = mount_lanes::admit_remote(auth, mount_lanes::Class::Interactive).ok();
            }
            OutlivingListing => {
                request =
                    mount_lanes::admit(&folder.join("stalled"), mount_lanes::Class::Interactive)
                        .ok();
                browser.navigate(target.clone());
                assert!(pump_until(|| gate.reached()), "{row}");
                browser.retry_column(0);
                for _ in 0..50 {
                    glib::MainContext::default().iteration(false);
                }
            }
            FailedAnswering => {}
        }

        assert!(
            matches!(waiting, FailedAnswering)
                || pump_until(|| LocalFileSource.responsiveness(&target) == Responsiveness::Stalled),
            "{row}"
        );
        drop(check.take());
        if !matches!(waiting, OutlivingListing) {
            browser.navigate(target.clone());
        }
        assert!(
            if matches!(waiting, OutlivingListing) {
                loading()
            } else {
                pump_until(failed)
            },
            "{row}"
        );
        let r0 = reloads();
        browser.follow_responsiveness();
        assert_eq!(reloads() - r0, 0, "{row}");

        assert!(
            pump_until(|| !glib::MainContext::default().pending()),
            "{row}"
        );
        gate.release();
        if matches!(waiting, OutlivingListing) {
            let dl = Instant::now() + Duration::from_secs(10);
            while !glib::MainContext::default().pending() && Instant::now() < dl {
                std::thread::sleep(Duration::from_millis(1));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if let Some(req) = request.take() {
            req.progress().beat();
        }
        assert!(
            pump_until(|| LocalFileSource.responsiveness(&target) == Responsiveness::Answering),
            "{row}"
        );
        if matches!(waiting, OutlivingListing) {
            assert!(pump_until(failed), "{row}");
        }
        let r1 = reloads();
        browser.follow_responsiveness();
        pump_until(|| !loading());
        browser.follow_responsiveness();
        let exp = match waiting {
            CheckOfFolder | OutlivingListing => (owned(&["listed.txt"]), 1, false),
            Gvfs => (Vec::new(), 1, true),
            FailedAnswering => (Vec::new(), 0, true),
        };
        assert_eq!(
            (names_at(&browser, 0), reloads() - r1, failed()),
            exp,
            "{row}"
        );
    }
}

use crate::services::{DirectoryEvent, FileSource, RemoteMountEvent, StampAnswer};
use std::{
    cell::{Cell, RefCell},
    time::SystemTime,
};

type HeldLoad = (RequestId, Rc<dyn Fn(DirectoryEvent)>);
type MountListener = Rc<dyn Fn(RemoteMountEvent)>;

struct SftpTestSource {
    mounted: Cell<bool>,
    stalled: Cell<bool>,
    hold_open: Cell<bool>,
    stale_reads: Cell<u32>,
    held: RefCell<Vec<HeldLoad>>,
    listeners: RefCell<Vec<MountListener>>,
    stamp_answer: RefCell<Option<StampAnswer>>,
}

impl SftpTestSource {
    fn new() -> Rc<Self> {
        Rc::new(Self {
            mounted: Cell::new(true),
            stalled: Cell::new(false),
            hold_open: Cell::new(false),
            stale_reads: Cell::new(0),
            held: RefCell::new(Vec::new()),
            listeners: RefCell::new(Vec::new()),
            stamp_answer: RefCell::new(None),
        })
    }

    fn emit_mount(&self, event: RemoteMountEvent) {
        let listeners = self.listeners.borrow().clone();
        for notify in listeners {
            notify(event.clone());
        }
    }
}

impl FileSource for SftpTestSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        let stale = self.stale_reads.get();
        self.stale_reads.set(stale.saturating_sub(1));
        if !self.mounted.get() || stale > 0 {
            emit(DirectoryEvent::Failed {
                request_id: request.id,
                message: "The location is not mounted".into(),
                refused: false,
                denied: false,
                not_mounted: true,
            });
            return LoadHandle::new(|| {});
        }
        let file_loc = Location::uri(format!(
            "{}/readme.txt",
            request
                .location
                .uri_value()
                .unwrap_or_default()
                .trim_end_matches('/')
        ));
        emit(DirectoryEvent::Stamp {
            request_id: request.id,
            stamp: Box::new(DirectoryStamp {
                modified: (1, 0),
                changed: Some((1, 0)),
                identity: None,
                mount: Some(MountToken::Remote("sftp://@server.test:-1".into())),
                outside_writers: true,
                coarse_window: None,
                daemon_cache: None,
                read_at: SystemTime::now(),
            }),
        });
        emit(DirectoryEvent::Batch {
            request_id: request.id,
            entries: vec![file_entry_at(file_loc, "readme.txt")],
        });
        if self.hold_open.get() {
            self.held.borrow_mut().push((request.id, emit));
        } else {
            emit(DirectoryEvent::Finished {
                request_id: request.id,
                truncated: false,
                can_trash: Some(false),
                can_delete: Some(false),
            });
        }
        LoadHandle::new(|| {})
    }

    fn responsiveness(&self, _: &Location) -> Responsiveness {
        match self.stalled.get() {
            true => Responsiveness::NotResponding,
            false => Responsiveness::Answering,
        }
    }

    fn follow_remote_mounts(&self, notify: Rc<dyn Fn(RemoteMountEvent)>) -> LoadHandle {
        self.listeners.borrow_mut().push(notify);
        LoadHandle::new(|| {})
    }

    fn check_stamps(
        &self,
        locations: Vec<Location>,
        emit: Rc<dyn Fn(Location, StampAnswer)>,
    ) -> LoadHandle {
        let answer = self
            .stamp_answer
            .borrow()
            .clone()
            .unwrap_or(StampAnswer::Unsupported);
        for location in locations {
            emit(location, answer.clone());
        }
        LoadHandle::new(|| {})
    }
}

fn file_entry_at(location: Location, name: &str) -> FileEntry {
    FileEntry {
        location,
        thumbnail_path: None,
        native_name: name.into(),
        display_name: name.into(),
        kind: crate::model::EntryKind::File,
        size: crate::model::MetadataValue::Known(10),
        modified_unix_seconds: crate::model::MetadataValue::Unknown,
        created_unix_seconds: crate::model::MetadataValue::Unknown,
        recent_unix_seconds: crate::model::MetadataValue::Unknown,
        recent_uri: None,
        mode: crate::model::MetadataValue::Unknown,
        image_dimensions: crate::model::MetadataValue::Unknown,
        child_count: crate::model::MetadataValue::Unknown,
        duration_seconds: crate::model::MetadataValue::Unknown,
        listable: crate::model::MetadataValue::Unknown,
        is_hidden: false,
    }
}

#[test]
fn mid_load_remote_mount_drop_aborts_as_not_mounted_not_truncated() {
    let source = SftpTestSource::new();
    let root = Location::uri("sftp://server.test/");
    let dir_a = Location::uri("sftp://server.test/a");

    source.hold_open.set(true);
    let mid_load = Browser::new(source.clone());
    let mid_events = recorded(&mid_load);
    mid_load.navigate(dir_a);
    assert_eq!(names_at(&mid_load, 0), owned(&["readme.txt"]));
    source.mounted.set(false);
    source.emit_mount(RemoteMountEvent::Removed(root));
    assert!(mid_load.column_disconnected(0));
    assert_eq!(
        count_ev!(
            mid_events,
            BrowserEvent::LoadFailed {
                depth: 0,
                not_mounted: true,
                ..
            }
        ),
        1
    );
    assert_eq!(
        count_ev!(
            mid_events,
            BrowserEvent::LoadFinished {
                truncated: true,
                ..
            }
        ),
        0
    );
}

#[test]
fn remote_mount_drop_disconnects_all_browsers_surfaces_not_mounted_on_refresh_and_recovers() {
    let source = SftpTestSource::new();
    let root = Location::uri("sftp://server.test/");
    let dir_a = Location::uri("sftp://server.test/a");
    let dir_b = Location::uri("sftp://server.test/b");

    let b1 = Browser::new(source.clone());
    let b2 = Browser::new(source.clone());
    b1.navigate(dir_a);
    b2.navigate(dir_b);
    let e1 = recorded(&b1);
    let e2 = recorded(&b2);

    source.mounted.set(false);
    source.stalled.set(true);
    // F5 on a stalled lane whose mount is gone must not swallow NotMounted in keep_listing.
    b1.reload_active();
    assert!(b1.column_disconnected(0));
    assert_eq!(
        count_ev!(
            e1,
            BrowserEvent::LoadFailed {
                depth: 0,
                not_mounted: true,
                ..
            }
        ),
        1
    );
    assert_eq!(count_ev!(e1, BrowserEvent::LoadFinished { .. }), 0);

    source.emit_mount(RemoteMountEvent::Removed(root.clone()));
    assert!(b2.column_disconnected(0));
    assert_eq!(
        count_ev!(
            e2,
            BrowserEvent::ColumnDisconnected {
                depth: 0,
                disconnected: true
            }
        ),
        1
    );

    e2.borrow_mut().clear();
    b2.activate_in_place(0, 0);
    assert_eq!(
        count_ev!(
            e2,
            BrowserEvent::DisconnectedOperationRejected { depth: 0, .. }
        ),
        1
    );
    assert_eq!(count_ev!(e2, BrowserEvent::OpenRequested { .. }), 0);

    let sub = Location::uri("sftp://server.test/b/sub");
    b2.show_child(0, sub.clone());
    b2.begin_peek(0, sub);
    assert_eq!(count_ev!(e2, BrowserEvent::ColumnAdded { .. }), 0);
    assert_eq!(count_ev!(e2, BrowserEvent::PeekStarted { .. }), 0);

    source.mounted.set(true);
    source.stalled.set(false);
    source.emit_mount(RemoteMountEvent::Added(root));
    assert!(!b1.column_disconnected(0) && !b2.column_disconnected(0));
    assert_eq!(names_at(&b1, 0), owned(&["readme.txt"]));
    assert_eq!(names_at(&b2, 0), owned(&["readme.txt"]));
}

#[test]
fn remote_freshness_stamp_not_mounted_marks_column_disconnected() {
    let source = SftpTestSource::new();
    let dir_a = Location::uri("sftp://server.test/a");
    let browser = Browser::new(source.clone());
    let clock = Instant::now();
    browser.freshness.clock.set(Some((clock, Duration::ZERO)));
    browser.set_freshness(FreshnessInput {
        presence: Presence::Focused,
        ..FreshnessInput::default()
    });
    browser.navigate(dir_a);
    assert!(!browser.column_disconnected(0));
    *source.stamp_answer.borrow_mut() = Some(StampAnswer::NotMounted);
    browser.freshness.clock.set(Some((
        clock + Duration::from_secs(60),
        Duration::from_secs(60),
    )));
    browser.freshness_tick();
    assert!(browser.column_disconnected(0));
}

#[test]
fn a_share_nobody_mounted_fails_its_first_load_without_reading_as_dropped() {
    let source = SftpTestSource::new();
    let mounted = Location::uri("sftp://server.test/");
    let unmounted = Location::uri("sftp://other.test/");
    let browser = Browser::new(source.clone());
    browser.navigate(Location::uri("network:///"));
    let events = recorded(&browser);

    browser.show_child(0, mounted);
    assert_eq!(names_at(&browser, 1), owned(&["readme.txt"]));

    source.mounted.set(false);
    browser.show_child(0, unmounted.clone());
    assert_eq!(browser.location_at(1), Some(unmounted));
    assert!(!browser.column_disconnected(1));
    assert_eq!(
        count_ev!(
            events,
            BrowserEvent::LoadFailed {
                depth: 1,
                not_mounted: false,
                ..
            }
        ),
        1
    );
    assert_eq!(
        count_ev!(events, BrowserEvent::ColumnDisconnected { .. }),
        0
    );
}

#[test]
fn a_read_that_still_reaches_the_dropped_backend_is_tried_again_after_a_remount() {
    let _serial = lock_async();
    let source = SftpTestSource::new();
    let root = Location::uri("sftp://server.test/");
    let browser = Browser::new(source.clone());
    browser.navigate(Location::uri("sftp://server.test/a"));
    let remount_reaching_the_old_backend = || {
        source.emit_mount(RemoteMountEvent::Removed(root.clone()));
        source.stale_reads.set(1);
        source.emit_mount(RemoteMountEvent::Added(root.clone()));
        assert!(browser.column_disconnected(0));
    };

    remount_reaching_the_old_backend();
    assert!(pump_until(|| !browser.column_disconnected(0)));
    assert_eq!(names_at(&browser, 0), owned(&["readme.txt"]));

    // A share that drops again while a retry is waiting stays disconnected.
    remount_reaching_the_old_backend();
    source.emit_mount(RemoteMountEvent::Removed(root.clone()));
    let waited = Instant::now();
    while waited.elapsed() < Duration::from_millis(1300) {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(browser.column_disconnected(0));
}

#[test]
fn refreshing_every_column_leaves_a_dropped_share_to_its_remount() {
    let source = SftpTestSource::new();
    let root = Location::uri("sftp://server.test/");
    let browser = Browser::new(source.clone());
    browser.navigate(Location::uri("sftp://server.test/a"));
    browser.show_child(0, Location::uri("sftp://server.test/a/sub"));
    let events = recorded(&browser);

    assert_eq!(browser.refresh_all(), Vec::<usize>::new());
    assert_eq!(count_ev!(events, BrowserEvent::LoadFinished { .. }), 2);

    source.mounted.set(false);
    source.emit_mount(RemoteMountEvent::Removed(root));
    events.borrow_mut().clear();
    assert_eq!(browser.refresh_all(), [0, 1]);
    assert_eq!(count_ev!(events, BrowserEvent::LoadFailed { .. }), 0);
    assert_eq!(names_at(&browser, 0), owned(&["readme.txt"]));
}

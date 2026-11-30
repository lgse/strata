// SPDX-License-Identifier: MIT

//! What a listing that shows no entry says, on the poll's clock.

use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    rc::Rc,
};

use strata_core::{
    i18n::tr,
    model::{EntryKind, FileEntry, Location, MetadataValue},
};
use strata_fs::{
    adapters::LocalFileSource,
    services::{
        DirectoryChange, DirectoryEvent, DirectoryRequest, FileSource, LoadHandle,
        LocationValidationError, MetadataRequest, Responsiveness, StampAnswer, Watching,
    },
};

use super::{GRACE, Status, Surface, reading};
use crate::{
    host::offscreen::Offscreen,
    listing::{Column, Edit, Load},
    shell,
    test_support::{
        PATIENCE,
        view::{Shape, all, hosted_in_with_source, hosted_on_with_source_and_settings, idle, seen},
    },
};

#[derive(Debug, PartialEq, Eq)]
enum SeenStatus {
    Pending,
    Loading(String),
    Empty(String),
    Failed(String),
}

fn read(surface: &Surface, place: usize, listing: &Column) -> Option<SeenStatus> {
    surface.status(place, listing).map(|status| match status {
        Status::Pending => SeenStatus::Pending,
        Status::Loading(said) => SeenStatus::Loading(said.to_owned()),
        Status::Empty(said) => SeenStatus::Empty(said.to_owned()),
        Status::Failed(said) => SeenStatus::Failed(said),
    })
}

fn folder(path: &str) -> Column {
    Column::new(Location::local(path), false, None)
}

fn silent() -> Option<SeenStatus> {
    Some(SeenStatus::Pending)
}

fn one(listing: &Column) -> impl ExactSizeIterator<Item = Option<&Column>> {
    [Some(listing)].into_iter()
}

fn loading() -> Option<SeenStatus> {
    Some(SeenStatus::Loading("Loading".to_owned()))
}

#[test]
fn a_read_is_announced_only_once_it_outlasts_the_grace_period() {
    let mut surface = Surface::translated();
    let mut tx = rune::Tx::default();
    let mut listing = folder("/folder");
    assert!(reading(&listing));
    let grace = GRACE.as_secs_f64();

    assert!(!surface.watch(one(&listing), 10.0, &mut tx));
    assert_eq!(read(&surface, 0, &listing), silent());
    assert!(!surface.watch(one(&listing), 10.0 + grace / 2.0, &mut tx));
    assert_eq!(read(&surface, 0, &listing), silent());

    assert!(surface.watch(one(&listing), 10.0 + grace, &mut tx));
    assert_eq!(read(&surface, 0, &listing), loading());

    listing.set_load(Load::Listed);
    listing.apply(Edit::Replace(Vec::new()));
    // The change that ended the read runs the view; the poll asks for nothing more.
    assert!(!surface.watch(one(&listing), 11.0, &mut tx));
    let empty = SeenStatus::Empty("This directory is empty".to_owned());
    assert_eq!(read(&surface, 0, &listing), Some(empty));
}

#[test]
fn a_quick_read_is_never_announced_and_each_folder_waits_its_own() {
    let mut surface = Surface::translated();
    let mut tx = rune::Tx::default();
    let grace = GRACE.as_secs_f64();
    let mut first = folder("/first");
    surface.watch(one(&first), 1.0, &mut tx);
    first.set_load(Load::Listed);
    assert!(!surface.watch(one(&first), 1.0 + grace / 2.0, &mut tx));

    let second = folder("/second");
    surface.watch(one(&second), 2.0, &mut tx);
    assert!(!surface.watch(one(&second), 2.0 + grace / 2.0, &mut tx));
    assert_eq!(read(&surface, 0, &second), silent());
    assert!(surface.watch(one(&second), 2.0 + grace, &mut tx));
}

#[test]
fn each_column_waits_out_its_own_read_and_a_closed_one_is_forgotten() {
    let mut surface = Surface::translated();
    let mut tx = rune::Tx::default();
    let grace = GRACE.as_secs_f64();
    let (root, child) = (folder("/root"), folder("/root/child"));
    surface.watch([Some(&root)].into_iter(), 1.0, &mut tx);
    let both = || [Some(&root), Some(&child)].into_iter();
    surface.watch(both(), 1.0 + grace / 2.0, &mut tx);

    assert!(surface.watch(both(), 1.0 + grace, &mut tx));
    assert_eq!(read(&surface, 0, &root), loading());
    assert_eq!(read(&surface, 1, &child), silent());

    assert!(!surface.watch([Some(&root)].into_iter(), 1.0 + grace * 2.0, &mut tx));
    assert_eq!(surface.readings.len(), 1);
}

#[test]
fn another_folder_of_the_same_name_in_the_same_place_restarts_the_grace_period() {
    let mut surface = Surface::translated();
    let mut tx = rune::Tx::default();
    let grace = GRACE.as_secs_f64();
    let first = folder("/a/docs");
    surface.watch(one(&first), 1.0, &mut tx);
    assert!(surface.watch(one(&first), 1.0 + grace, &mut tx));
    assert_eq!(read(&surface, 0, &first), loading());

    let second = folder("/b/docs");
    assert_eq!(first.title(), second.title());
    assert!(!surface.watch(one(&second), 1.0 + grace * 1.5, &mut tx));
    assert_eq!(read(&surface, 0, &second), silent());
    assert!(surface.watch(one(&second), 1.0 + grace * 2.5, &mut tx));
    assert_eq!(read(&surface, 0, &second), loading());
}

#[test]
fn an_unreadable_folder_says_so_over_the_browsers_reason() {
    let surface = Surface::translated();
    let mut listing = folder("/locked");
    listing.set_load(Load::Failed("Permission denied".to_owned()));
    let said = SeenStatus::Failed("Unable to read this directory\nPermission denied".to_owned());
    assert_eq!(read(&surface, 0, &listing), Some(said));
}

const MODULE: &str = "surface::tests";

const COLUMNS_SHAPE: Shape = Shape {
    described: "Columns view",
    list: "list-box",
    entry: "list-box-option",
};
const ICONS_SHAPE: Shape = Shape {
    described: "Icons view",
    list: "grid",
    entry: "grid-cell",
};
const LIST_SHAPE: Shape = Shape {
    described: "List view",
    list: "list",
    entry: "list-item",
};

fn shape_for(mode: &str) -> Shape {
    match mode {
        "columns" => COLUMNS_SHAPE,
        "icons" => ICONS_SHAPE,
        "list" => LIST_SHAPE,
        other => panic!("unexpected mode {other}"),
    }
}

struct Pending {
    request: DirectoryRequest,
    emit: Rc<dyn Fn(DirectoryEvent)>,
}

#[derive(Clone)]
struct StallingMount {
    responsiveness: Rc<Cell<Responsiveness>>,
    hold_loads: Rc<Cell<bool>>,
    fail_loads: Rc<Cell<bool>>,
    pending: Rc<RefCell<Option<Pending>>>,
}

impl StallingMount {
    fn new() -> Self {
        Self {
            responsiveness: Rc::new(Cell::new(Responsiveness::Answering)),
            hold_loads: Rc::new(Cell::new(false)),
            fail_loads: Rc::new(Cell::new(false)),
            pending: Rc::new(RefCell::new(None)),
        }
    }

    fn fail_pending(&self, message: &str) {
        let pending = self
            .pending
            .borrow_mut()
            .take()
            .expect("pending directory load");
        (pending.emit)(DirectoryEvent::Failed {
            request_id: pending.request.id,
            message: message.to_owned(),
            refused: false,
            denied: false,
        });
    }

    fn finish_pending_from_disk(&self) -> LoadHandle {
        let pending = self
            .pending
            .borrow_mut()
            .take()
            .expect("pending directory load");
        LocalFileSource.enumerate(pending.request, pending.emit)
    }
}

const ADMIN_ROOT: &str = "admin:///etc";
const ADMIN_CHILD: &str = "admin:///etc/systemd";

fn admin_entry(uri: &str, name: &str, kind: EntryKind) -> FileEntry {
    FileEntry {
        location: Location::uri(uri),
        thumbnail_path: None,
        native_name: OsString::from(name),
        display_name: name.to_owned(),
        kind,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Known(true),
        is_hidden: false,
    }
}

fn admin_entries(location: &Location) -> Vec<FileEntry> {
    match location.uri_value() {
        Some(ADMIN_ROOT) => vec![
            admin_entry(ADMIN_CHILD, "systemd", EntryKind::Directory),
            admin_entry("admin:///etc/hosts", "hosts", EntryKind::File),
        ],
        Some(ADMIN_CHILD) => vec![admin_entry(
            "admin:///etc/systemd/system.conf",
            "system.conf",
            EntryKind::File,
        )],
        _ => Vec::new(),
    }
}

impl FileSource for StallingMount {
    fn validate_location(&self, location: &Location) -> Result<(), LocationValidationError> {
        if location.is_administrator() {
            return Ok(());
        }
        LocalFileSource.validate_location(location)
    }

    fn validate_location_async(
        &self,
        location: Location,
        emit: Rc<dyn Fn(Result<(), LocationValidationError>)>,
    ) -> LoadHandle {
        if location.is_administrator() {
            emit(Ok(()));
            return LoadHandle::new(|| {});
        }
        LocalFileSource.validate_location_async(location, emit)
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        if self.fail_loads.get() {
            emit(DirectoryEvent::Failed {
                request_id: request.id,
                message: "Mount failed".to_owned(),
                refused: false,
                denied: false,
            });
            return LoadHandle::new(|| {});
        }
        if self.hold_loads.get() {
            *self.pending.borrow_mut() = Some(Pending { request, emit });
            return LoadHandle::new(|| {});
        }
        if request.location.is_administrator() {
            let entries = admin_entries(&request.location);
            emit(DirectoryEvent::Batch {
                request_id: request.id,
                entries,
            });
            emit(DirectoryEvent::Finished {
                request_id: request.id,
                truncated: false,
                can_trash: Some(false),
                can_delete: Some(true),
            });
            return LoadHandle::new(|| {});
        }
        LocalFileSource.enumerate(request, emit)
    }

    fn supports_metadata_fill(&self, location: &Location) -> bool {
        !location.is_administrator() && LocalFileSource.supports_metadata_fill(location)
    }

    fn fill_metadata(
        &self,
        request: MetadataRequest,
        emit: Rc<dyn Fn(DirectoryEvent)>,
    ) -> LoadHandle {
        LocalFileSource.fill_metadata(request, emit)
    }

    fn start_watch(
        &self,
        request: strata_fs::services::WatchRequest,
        notify: Rc<dyn Fn(DirectoryChange)>,
        report: Rc<dyn Fn(Watching)>,
    ) -> LoadHandle {
        if request.location.is_administrator() {
            return LoadHandle::new(|| {});
        }
        LocalFileSource.start_watch(request, notify, report)
    }

    fn probe_stamp(&self, location: Location, emit: Rc<dyn Fn(StampAnswer)>) -> LoadHandle {
        if location.is_administrator() {
            return LoadHandle::new(|| {});
        }
        LocalFileSource.probe_stamp(location, emit)
    }

    fn responsiveness(&self, _location: &Location) -> Responsiveness {
        self.responsiveness.get()
    }
}

fn not_responding_text() -> String {
    tr("Not responding. This list may be out of date.")
}

fn admin_notice_text() -> String {
    tr("Browsing as administrator. New items belong to root, and deleted items skip Trash.")
}

fn status_notices(host: &Offscreen) -> Vec<String> {
    let stalled = not_responding_text();
    let admin = admin_notice_text();
    let tree = host.tree();
    all(&tree, &|node| {
        node["role"] == "status"
            && node["name"]
                .as_str()
                .is_some_and(|name| name == stalled || name == admin)
    })
    .into_iter()
    .filter_map(|node| node["name"].as_str().map(str::to_owned))
    .collect()
}

fn notice_shown(host: &Offscreen) -> bool {
    let expected = not_responding_text();
    status_notices(host).iter().any(|name| name == &expected)
}

fn admin_notice_count(host: &Offscreen) -> usize {
    let expected = admin_notice_text();
    status_notices(host)
        .iter()
        .filter(|name| *name == &expected)
        .count()
}

fn wait_column_loaded(host: &mut Offscreen, depth: usize) {
    assert!(
        host.run_until(PATIENCE, |host| {
            host.app()
                .browser()
                .column_snapshot(depth)
                .is_some_and(|column| !column.loading)
        }),
        "column {depth} finished loading"
    );
    idle(host);
}

fn switch_mode(host: &mut Offscreen, mode: &'static str) {
    host.runtime().update(move |app, tx| {
        let _ = shell::show_view(app, mode, tx);
    });
    idle(host);
}

#[test]
fn the_view_shows_the_not_responding_notice_in_every_mode() {
    let mount = StallingMount::new();
    let driver = mount.clone();
    hosted_in_with_source(
        (
            MODULE,
            "the_view_shows_the_not_responding_notice_in_every_mode",
        ),
        "columns",
        move || Rc::new(mount),
        move |mut host| {
            let root = tempfile::tempdir().expect("folder");
            std::fs::write(root.path().join("note.txt"), b"note").expect("entry");
            host.app().open(Location::local(root.path()));
            assert!(
                host.run_until(PATIENCE, |host| {
                    host.app()
                        .browser()
                        .column_snapshot(0)
                        .is_some_and(|column| !column.loading)
                }),
                "the folder finished loading"
            );
            idle(&mut host);

            for mode in ["columns", "list", "icons"] {
                switch_mode(&mut host, mode);
                let shape = shape_for(mode);
                let answering = notice_shown(&host);

                driver.responsiveness.set(Responsiveness::NotResponding);
                host.app().browser().follow_responsiveness();
                idle(&mut host);
                let not_responding = notice_shown(&host);
                let entries_kept = seen(&host, shape).names() == ["note.txt"];

                driver.responsiveness.set(Responsiveness::Answering);
                host.app().browser().follow_responsiveness();
                idle(&mut host);
                let answering_again = notice_shown(&host);

                assert_eq!(
                    (answering, not_responding, entries_kept, answering_again),
                    (false, true, true, false),
                    "{mode}: expected banner to show while stalled, keep entries visible, and clear on recovery"
                );
            }

            // Stalled state survives view-mode switches in every direction.
            driver.responsiveness.set(Responsiveness::NotResponding);
            host.app().browser().follow_responsiveness();
            idle(&mut host);
            for mode in ["list", "columns", "icons"] {
                switch_mode(&mut host, mode);
                assert!(
                    notice_shown(&host),
                    "{mode}: notice must remain visible after switching view mode"
                );
                assert_eq!(
                    seen(&host, shape_for(mode)).names(),
                    ["note.txt"],
                    "{mode}: entries must stay visible under the notice after mode switch"
                );
            }
        },
    );
}

#[test]
fn not_responding_shows_over_stuck_first_load_and_hides_over_failed_load() {
    let mount = StallingMount::new();
    let driver = mount.clone();
    hosted_in_with_source(
        (
            MODULE,
            "not_responding_shows_over_stuck_first_load_and_hides_over_failed_load",
        ),
        "columns",
        move || Rc::new(mount),
        move |mut host| {
            let root = tempfile::tempdir().expect("folder");
            std::fs::write(root.path().join("note.txt"), b"note").expect("entry");
            driver.hold_loads.set(true);
            host.app().open(Location::local(root.path()));
            assert!(
                host.run_until(PATIENCE, |_| driver.pending.borrow().is_some()),
                "initial load is held in flight"
            );
            idle(&mut host);

            // Stuck first load: banner appears in Columns, List, and Icons.
            driver.responsiveness.set(Responsiveness::NotResponding);
            host.app().browser().follow_responsiveness();
            idle(&mut host);
            for mode in ["columns", "list", "icons"] {
                switch_mode(&mut host, mode);
                assert!(
                    notice_shown(&host),
                    "{mode}: notice must show above a stuck initial load"
                );
            }

            // Once the stuck load fails, the error page replaces it and the banner never shows.
            driver.fail_pending("Network unreachable");
            idle(&mut host);
            for mode in ["columns", "list", "icons"] {
                switch_mode(&mut host, mode);
                assert!(
                    !notice_shown(&host),
                    "{mode}: notice must not show over a failed error page"
                );
            }

            // Even if follow_responsiveness runs while failed, the banner stays off.
            host.app().browser().follow_responsiveness();
            idle(&mut host);
            assert!(
                !notice_shown(&host),
                "banner stays off after responsiveness sweep on a failed column"
            );

            // Retry: holds again while stalled -> shows banner -> mount answers & finishes -> clears.
            host.app().browser().retry_column(0);
            assert!(
                host.run_until(PATIENCE, |_| driver.pending.borrow().is_some()),
                "retry load is held in flight"
            );
            host.app().browser().follow_responsiveness();
            idle(&mut host);
            assert!(
                notice_shown(&host),
                "retrying a failed folder on a stalled mount shows the banner again"
            );

            driver.responsiveness.set(Responsiveness::Answering);
            let _handle = driver.finish_pending_from_disk();
            assert!(
                host.run_until(PATIENCE, |host| {
                    host.app()
                        .browser()
                        .column_snapshot(0)
                        .is_some_and(|column| !column.loading)
                }),
                "retry load finished once mount answered"
            );
            idle(&mut host);
            assert!(
                !notice_shown(&host),
                "banner clears once the mount answers and finishes loading"
            );
            assert_eq!(seen(&host, ICONS_SHAPE).names(), ["note.txt"]);
        },
    );
}

#[test]
fn administrator_notice_shows_in_every_mode_and_only_on_root_column_in_columns() {
    let mount = StallingMount::new();
    hosted_in_with_source(
        (
            MODULE,
            "administrator_notice_shows_in_every_mode_and_only_on_root_column_in_columns",
        ),
        "columns",
        move || Rc::new(mount),
        move |mut host| {
            let local = tempfile::tempdir().expect("folder");
            std::fs::write(local.path().join("note.txt"), b"note").expect("entry");
            host.app().open(Location::local(local.path()));
            wait_column_loaded(&mut host, 0);

            for mode in ["columns", "list", "icons"] {
                switch_mode(&mut host, mode);
                assert_eq!(
                    admin_notice_count(&host),
                    0,
                    "{mode}: non-admin location must not show the administrator notice"
                );
            }

            switch_mode(&mut host, "columns");
            host.app().open(Location::uri(ADMIN_ROOT));
            wait_column_loaded(&mut host, 0);
            assert_eq!(
                admin_notice_count(&host),
                1,
                "columns: depth 0 admin column shows one administrator notice"
            );

            // Opening a child admin folder in Columns must not duplicate the banner on depth > 0.
            host.app().browser().activate(0, 0);
            wait_column_loaded(&mut host, 1);
            assert_eq!(
                host.app().browser().active_location(),
                Some(Location::uri(ADMIN_CHILD)),
                "child admin column is active at depth 1"
            );
            assert_eq!(
                admin_notice_count(&host),
                1,
                "columns: depth > 0 admin child columns must not duplicate the administrator notice"
            );

            // Switching to List and Icons from a deeper admin column still shows the banner.
            for mode in ["list", "icons"] {
                switch_mode(&mut host, mode);
                assert_eq!(
                    admin_notice_count(&host),
                    1,
                    "{mode}: active admin folder shows the administrator notice"
                );
                assert_eq!(
                    seen(&host, shape_for(mode)).names(),
                    ["system.conf"],
                    "{mode}: entries stay visible beneath the administrator notice"
                );
            }

            // Returning to Columns preserves the single root-column notice.
            switch_mode(&mut host, "columns");
            assert_eq!(
                admin_notice_count(&host),
                1,
                "columns: returning from single-pane mode keeps a single administrator notice"
            );

            // Navigating away to a non-admin folder clears the notice in every mode.
            host.app().open(Location::local(local.path()));
            wait_column_loaded(&mut host, 0);
            for mode in ["columns", "list", "icons"] {
                switch_mode(&mut host, mode);
                assert_eq!(
                    admin_notice_count(&host),
                    0,
                    "{mode}: leaving admin:// clears the administrator notice"
                );
            }
        },
    );
}

#[test]
fn administrator_notice_coexists_with_not_responding_and_survives_failed_load() {
    let mount = StallingMount::new();
    let driver = mount.clone();
    hosted_in_with_source(
        (
            MODULE,
            "administrator_notice_coexists_with_not_responding_and_survives_failed_load",
        ),
        "columns",
        move || Rc::new(mount),
        move |mut host| {
            let stalled = not_responding_text();
            let admin = admin_notice_text();

            host.app().open(Location::uri(ADMIN_ROOT));
            wait_column_loaded(&mut host, 0);

            // Both notices coexist with not-responding ordered above administrator.
            driver.responsiveness.set(Responsiveness::NotResponding);
            host.app().browser().follow_responsiveness();
            idle(&mut host);
            for mode in ["columns", "list", "icons"] {
                switch_mode(&mut host, mode);
                assert_eq!(
                    status_notices(&host),
                    vec![stalled.clone(), admin.clone()],
                    "{mode}: not-responding and administrator notices must both render in order"
                );
            }

            // Clearing not-responding leaves the administrator notice intact.
            driver.responsiveness.set(Responsiveness::Answering);
            host.app().browser().follow_responsiveness();
            idle(&mut host);
            for mode in ["columns", "list", "icons"] {
                switch_mode(&mut host, mode);
                assert_eq!(
                    status_notices(&host),
                    vec![admin.clone()],
                    "{mode}: recovering mount clears not-responding but keeps administrator notice"
                );
            }

            // A failed admin load hides not-responding (on error page) but keeps the admin notice.
            driver.fail_loads.set(true);
            driver.responsiveness.set(Responsiveness::NotResponding);
            host.app().open(Location::uri("admin:///etc/unreadable"));
            wait_column_loaded(&mut host, 0);
            assert!(
                host.app()
                    .browser()
                    .column_snapshot(0)
                    .is_some_and(|column| column.error.is_some()),
                "failed admin column reached Load::Failed"
            );
            host.app().browser().follow_responsiveness();
            idle(&mut host);
            for mode in ["columns", "list", "icons"] {
                switch_mode(&mut host, mode);
                assert_eq!(
                    status_notices(&host),
                    vec![admin.clone()],
                    "{mode}: failed admin listing keeps administrator notice without not-responding"
                );
            }
        },
    );
}

fn skeleton_key(mode: &str) -> &'static str {
    match mode {
        "columns" => "columns-0-skeleton",
        "icons" => "icons-skeleton",
        "list" => "list-skeleton",
        other => panic!("unexpected mode {other}"),
    }
}

fn has_element(host: &Offscreen, key: &str) -> bool {
    host.runtime_ref()
        .elements()
        .iter()
        .any(|e| e.key.as_deref() == Some(key) && !e.exiting)
}

fn loading_status_count(host: &Offscreen) -> usize {
    let expected = tr("Loading");
    let tree = host.tree();
    all(&tree, &|node| {
        node["role"] == "status" && node["name"].as_str() == Some(expected.as_str())
    })
    .len()
}

fn wait_pending_load(host: &mut Offscreen, driver: &StallingMount) {
    assert!(
        host.run_until(PATIENCE, |_| driver.pending.borrow().is_some()),
        "directory load was held in flight"
    );
    host.step_virtual(0.0);
    host.step_virtual(0.0);
}

#[test]
fn fast_loads_under_grace_render_no_skeleton_in_any_mode() {
    let mount = StallingMount::new();
    let driver = mount.clone();
    hosted_in_with_source(
        (
            MODULE,
            "fast_loads_under_grace_render_no_skeleton_in_any_mode",
        ),
        "columns",
        move || Rc::new(mount),
        move |mut host| {
            for mode in ["columns", "icons", "list"] {
                switch_mode(&mut host, mode);
                let root = tempfile::tempdir().expect("folder");
                std::fs::write(root.path().join("fast.txt"), b"ok").expect("entry");
                driver.hold_loads.set(true);
                host.app().open(Location::local(root.path()));
                wait_pending_load(&mut host, &driver);

                // Stay inside the 150 ms grace period: no skeleton and no Loading status appear.
                host.step_virtual(GRACE.as_secs_f64() * 0.5);
                host.step_virtual(0.0);
                assert!(
                    !has_element(&host, skeleton_key(mode)),
                    "{mode}: fast load under grace must not mount a loading skeleton"
                );
                assert_eq!(
                    loading_status_count(&host),
                    0,
                    "{mode}: fast load under grace must not announce a Loading status"
                );

                // Complete within the grace window: entries appear directly with no skeleton.
                driver.hold_loads.set(false);
                let _handle = driver.finish_pending_from_disk();
                wait_column_loaded(&mut host, 0);
                assert!(
                    !has_element(&host, skeleton_key(mode)),
                    "{mode}: skeleton must stay absent after fast load finishes"
                );
                assert_eq!(seen(&host, shape_for(mode)).names(), ["fast.txt"]);
            }
        },
    );
}

#[test]
fn slow_loads_past_grace_render_view_shaped_skeletons_and_clear_on_entries_or_error() {
    let mount = StallingMount::new();
    let driver = mount.clone();
    hosted_in_with_source(
        (
            MODULE,
            "slow_loads_past_grace_render_view_shaped_skeletons_and_clear_on_entries_or_error",
        ),
        "columns",
        move || Rc::new(mount),
        move |mut host| {
            for mode in ["columns", "icons", "list"] {
                switch_mode(&mut host, mode);
                let root = tempfile::tempdir().expect("folder");
                std::fs::write(root.path().join("slow.txt"), b"ok").expect("entry");
                let key = skeleton_key(mode);
                let child_key = match mode {
                    "columns" => "columns-0-skeleton-row-0",
                    "icons" => "icons-skeleton-tile-0",
                    "list" => "list-skeleton-row-0",
                    _ => unreachable!(),
                };

                driver.hold_loads.set(true);
                host.app().open(Location::local(root.path()));
                wait_pending_load(&mut host, &driver);

                // Advance past the 150 ms grace period: view-shaped skeleton mounts.
                host.step_virtual(GRACE.as_secs_f64() + 0.02);
                host.step_virtual(0.0);
                assert!(
                    has_element(&host, key) && has_element(&host, child_key),
                    "{mode}: slow load past grace must render view-shaped loading skeleton ({key}/{child_key})"
                );
                assert_eq!(
                    loading_status_count(&host),
                    1,
                    "{mode}: slow load must expose one Loading status node"
                );
                assert_eq!(
                    seen(&host, shape_for(mode))
                        .list
                        .as_ref()
                        .map(|[_, d]| d.as_str()),
                    Some("Loading"),
                    "{mode}: collection accessible description must report Loading"
                );

                // When entries arrive, the skeleton clears immediately.
                let _handle = driver.finish_pending_from_disk();
                wait_column_loaded(&mut host, 0);
                assert!(
                    !has_element(&host, key),
                    "{mode}: skeleton must clear immediately once entries arrive"
                );
                assert_eq!(loading_status_count(&host), 0);
                assert_eq!(seen(&host, shape_for(mode)).names(), ["slow.txt"]);

                // Opening another slow directory that fails clears the skeleton into the error page.
                let second = tempfile::tempdir().expect("second folder");
                host.app().open(Location::local(second.path()));
                wait_pending_load(&mut host, &driver);
                host.step_virtual(GRACE.as_secs_f64() + 0.02);
                host.step_virtual(0.0);
                assert!(
                    has_element(&host, key),
                    "{mode}: second slow load shows skeleton past grace"
                );

                driver.fail_pending("Network unreachable");
                wait_column_loaded(&mut host, 0);
                assert!(
                    !has_element(&host, key),
                    "{mode}: skeleton must clear immediately when load fails"
                );
                assert_eq!(loading_status_count(&host), 0);
                assert!(
                    seen(&host, shape_for(mode))
                        .texts
                        .iter()
                        .any(|t| t.contains("Network unreachable")),
                    "{mode}: error message must replace the loading skeleton on failure"
                );
                driver.hold_loads.set(false);
            }
        },
    );
}

#[test]
fn list_loading_skeleton_follows_saved_column_order_and_visibility() {
    let mount = StallingMount::new();
    let driver = mount.clone();
    let settings = concat!(
        "list_column_order = [\"size\", \"name\", \"modified\", \"type\"]\n",
        "list_hidden_columns = [\"type\"]\n",
        "list_shown_columns = [\"created\"]\n",
    )
    .to_owned();
    hosted_on_with_source_and_settings(
        (
            MODULE,
            "list_loading_skeleton_follows_saved_column_order_and_visibility",
        ),
        "list",
        settings,
        move || Rc::new(mount),
        move |mut host| {
            let root = tempfile::tempdir().expect("folder");
            driver.hold_loads.set(true);
            host.app().open(Location::local(root.path()));
            wait_pending_load(&mut host, &driver);

            host.step_virtual(GRACE.as_secs_f64() + 0.02);
            host.step_virtual(0.0);

            let elements = host.runtime_ref().elements();
            let cell_x = |col: &str| {
                let key = format!("list-skeleton-row-0-cell-{col}");
                elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key.as_str()) && !e.exiting)
                    .map(|e| e.rect[0])
            };

            assert!(
                cell_x("type").is_none(),
                "hidden List column must not appear in the loading skeleton"
            );
            let size_x = cell_x("size").expect("visible size skeleton cell");
            let name_x = cell_x("name").expect("visible name skeleton cell");
            let modified_x = cell_x("modified").expect("visible modified skeleton cell");
            let created_x = cell_x("created").expect("shown optional created skeleton cell");
            assert!(
                size_x < name_x && name_x < modified_x && modified_x < created_x,
                "List loading skeleton cells must follow saved ColumnLayout order (size={size_x}, name={name_x}, modified={modified_x}, created={created_x})"
            );
        },
    );
}

#[test]
fn kept_listing_refresh_shows_no_skeleton_and_skeletons_are_inert() {
    let mount = StallingMount::new();
    let driver = mount.clone();
    hosted_in_with_source(
        (
            MODULE,
            "kept_listing_refresh_shows_no_skeleton_and_skeletons_are_inert",
        ),
        "columns",
        move || Rc::new(mount),
        move |mut host| {
            for mode in ["columns", "icons", "list"] {
                switch_mode(&mut host, mode);
                let root = tempfile::tempdir().expect("folder");
                std::fs::write(root.path().join("kept.txt"), b"ok").expect("entry");
                let key = skeleton_key(mode);
                let shape = shape_for(mode);

                // First load finishes normally so the listing holds existing entries.
                driver.hold_loads.set(false);
                host.app().open(Location::local(root.path()));
                wait_column_loaded(&mut host, 0);
                assert_eq!(seen(&host, shape).names(), ["kept.txt"]);

                // Trigger a kept-listing refresh over the existing listing and wait well past GRACE.
                driver.hold_loads.set(true);
                host.app().browser().refresh_operation_columns(&[0]);
                wait_pending_load(&mut host, &driver);
                host.step_virtual(GRACE.as_secs_f64() + 0.15);
                host.step_virtual(0.0);

                assert!(
                    !has_element(&host, key),
                    "{mode}: kept-listing refresh must not blank existing entries to a skeleton"
                );
                assert_eq!(
                    seen(&host, shape).names(),
                    ["kept.txt"],
                    "{mode}: existing entries must stay visible during a held refresh"
                );

                // Complete refresh, then open a fresh slow folder to verify skeleton inertness.
                let _handle = driver.finish_pending_from_disk();
                wait_column_loaded(&mut host, 0);

                let fresh = tempfile::tempdir().expect("fresh folder");
                host.app().open(Location::local(fresh.path()));
                wait_pending_load(&mut host, &driver);
                host.step_virtual(GRACE.as_secs_f64() + 0.02);
                host.step_virtual(0.0);
                let rect = host
                    .runtime_ref()
                    .elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some(key) && !e.exiting)
                    .expect("visible loading skeleton")
                    .rect;

                // Clicking inside the skeleton must not select or focus any fake item.
                let (cx, cy) = (rect[0] + rect[2].min(120.0) * 0.5, rect[1] + 40.0);
                host.runtime().pointer_down(cx, cy);
                host.runtime().pointer_up(cx, cy);
                host.step_virtual(0.0);
                let after_click = seen(&host, shape);
                assert!(
                    after_click.selected.is_empty() && after_click.focused.is_none(),
                    "{mode}: clicking a loading skeleton must not select or focus any entry"
                );

                // Tabbing must never focus any element inside the skeleton.
                host.runtime().key(rune::KeyEvent {
                    key: rune::Key::Tab,
                    mods: rune::Mods::default(),
                });
                host.step_virtual(0.0);
                assert!(
                    host.runtime_ref()
                        .elements()
                        .iter()
                        .filter(|e| e.focused)
                        .all(|e| !e.path.contains(key)),
                    "{mode}: keyboard focus must never enter a loading skeleton"
                );

                driver.hold_loads.set(false);
                let _handle = driver.finish_pending_from_disk();
                wait_column_loaded(&mut host, 0);
            }
        },
    );
}

// SPDX-License-Identifier: MIT

//! What a listing that shows no entry says, on the poll's clock.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use strata_core::{i18n::tr, model::Location};
use strata_fs::{
    adapters::LocalFileSource,
    services::{
        DirectoryChange, DirectoryEvent, DirectoryRequest, FileSource, LoadHandle,
        LocationValidationError, MetadataRequest, Responsiveness, StampAnswer, Watching,
    },
};

use super::{GRACE, Surface, reading};
use crate::{
    host::offscreen::Offscreen,
    listing::{Column, Edit, Load},
    shell,
    test_support::{
        PATIENCE,
        view::{Shape, all, hosted_in_with_source, idle, seen},
    },
};

fn read(surface: &Surface, place: usize, listing: &Column) -> Option<(String, bool)> {
    surface
        .status(place, listing)
        .map(|(said, drawn)| (said.into_owned(), drawn))
}

fn folder(path: &str) -> Column {
    Column::new(Location::local(path), false, None)
}

fn silent() -> Option<(String, bool)> {
    Some((String::new(), false))
}

fn one(listing: &Column) -> impl ExactSizeIterator<Item = Option<&Column>> {
    [Some(listing)].into_iter()
}

fn loading() -> Option<(String, bool)> {
    Some(("Loading".to_owned(), false))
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
    let empty = ("This directory is empty".to_owned(), true);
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
    let said = (
        "Unable to read this directory\nPermission denied".to_owned(),
        true,
    );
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

impl FileSource for StallingMount {
    fn validate_location(&self, location: &Location) -> Result<(), LocationValidationError> {
        LocalFileSource.validate_location(location)
    }

    fn validate_location_async(
        &self,
        location: Location,
        emit: Rc<dyn Fn(Result<(), LocationValidationError>)>,
    ) -> LoadHandle {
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
        LocalFileSource.enumerate(request, emit)
    }

    fn supports_metadata_fill(&self, location: &Location) -> bool {
        LocalFileSource.supports_metadata_fill(location)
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
        LocalFileSource.start_watch(request, notify, report)
    }

    fn probe_stamp(&self, location: Location, emit: Rc<dyn Fn(StampAnswer)>) -> LoadHandle {
        LocalFileSource.probe_stamp(location, emit)
    }

    fn responsiveness(&self, _location: &Location) -> Responsiveness {
        self.responsiveness.get()
    }
}

fn notice_shown(host: &Offscreen) -> bool {
    let expected = tr("Not responding. This list may be out of date.");
    let tree = host.tree();
    !all(&tree, &|node| {
        node["role"] == "status" && node["name"] == expected
    })
    .is_empty()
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

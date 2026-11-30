// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    rc::Rc,
};

use strata_components::collection::element::viewport_path;
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue, SortDirection, SortKey};
use strata_fs::{
    adapters::LocalFileSource,
    app::{Browser, BrowserEvent, SelectionUpdate},
    services::{
        DirectoryEvent, DirectoryRequest, FileSource, LoadHandle, LocationValidationError,
        RequestId,
    },
};

use super::{Change, read, replay};
use crate::{
    App,
    host::offscreen::Offscreen,
    icons, list,
    listing::Load,
    slots::Ids,
    test_support::{
        PATIENCE,
        view::{hosted_in_with_source, idle},
    },
};

const MODULE: &str = "events::tests";

struct StubSource {
    truncated: Rc<Cell<bool>>,
}

impl StubSource {
    fn new(truncated: bool) -> (Self, Rc<Cell<bool>>) {
        let flag = Rc::new(Cell::new(truncated));
        (
            Self {
                truncated: flag.clone(),
            },
            flag,
        )
    }
}

fn stub_entry(parent: &Location, name: &str) -> FileEntry {
    FileEntry {
        location: parent.child(std::ffi::OsStr::new(name)).expect("child"),
        thumbnail_path: None,
        native_name: OsString::from(name),
        display_name: name.to_owned(),
        kind: EntryKind::File,
        size: MetadataValue::Known(12),
        modified_unix_seconds: MetadataValue::Unavailable,
        created_unix_seconds: MetadataValue::Unavailable,
        recent_unix_seconds: MetadataValue::Unavailable,
        recent_uri: None,
        mode: MetadataValue::Unavailable,
        image_dimensions: MetadataValue::Unavailable,
        child_count: MetadataValue::Unavailable,
        duration_seconds: MetadataValue::Unavailable,
        listable: MetadataValue::Unavailable,
        is_hidden: false,
    }
}

impl FileSource for StubSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        emit(DirectoryEvent::Batch {
            request_id: request.id,
            entries: vec![stub_entry(&request.location, "alpha.txt")],
        });
        emit(DirectoryEvent::Finished {
            request_id: request.id,
            truncated: self.truncated.get(),
            can_trash: Some(true),
            can_delete: Some(true),
        });
        LoadHandle::new(|| {})
    }
}

fn loaded_states(changes: &[Change]) -> Vec<(usize, Load, bool)> {
    changes
        .iter()
        .filter_map(|change| match change {
            Change::Loaded {
                depth,
                load,
                truncated,
                ..
            } => Some((*depth, load.clone(), *truncated)),
            _ => None,
        })
        .collect()
}

#[test]
fn load_finished_reload_failure_and_replay_track_truncated_state() {
    let (source, truncated) = StubSource::new(true);
    let browser = Browser::new(Rc::new(source));
    let ids = Ids::default();

    let partial = Location::local("/partial");
    browser.navigate(partial.clone());
    let replayed = replay(&browser, &ids);
    assert_eq!(
        loaded_states(&replayed.changes),
        vec![(0, Load::Listed, true)],
        "replay carries snapshot.truncated for a truncated column"
    );

    let finished_truncated = read(
        &BrowserEvent::LoadFinished {
            depth: 0,
            truncated: true,
        },
        &browser,
        &ids,
    );
    assert_eq!(
        loaded_states(&finished_truncated.changes),
        vec![(0, Load::Listed, true)]
    );

    let reloaded = read(&BrowserEvent::ColumnReloaded { depth: 0 }, &browser, &ids);
    assert_eq!(
        loaded_states(&reloaded.changes),
        vec![(0, Load::Loading, false)],
        "ColumnReloaded clears truncated while reloading"
    );

    let reloading = read(&BrowserEvent::ColumnReloading { depth: 0 }, &browser, &ids);
    assert!(
        matches!(
            reloading.changes.as_slice(),
            [Change::Reloading { depth: 0 }]
        ),
        "ColumnReloading emits Change::Reloading for that depth, got {:?}",
        reloading.changes
    );

    let failed = read(
        &BrowserEvent::LoadFailed {
            depth: 0,
            message: "Permission denied".to_owned(),
            administrator: None,
        },
        &browser,
        &ids,
    );
    assert_eq!(
        loaded_states(&failed.changes),
        vec![(0, Load::Failed("Permission denied".to_owned()), false)],
        "LoadFailed clears truncated"
    );

    truncated.set(false);
    browser.refresh_columns_at(&partial);
    let after_refresh = replay(&browser, &ids);
    assert_eq!(
        loaded_states(&after_refresh.changes),
        vec![(0, Load::Listed, false)],
        "subsequent non-truncated refresh clears snapshot.truncated"
    );
}

struct PendingLoad {
    request_id: RequestId,
    location: Location,
    emit: Rc<dyn Fn(DirectoryEvent)>,
}

#[derive(Clone)]
struct ProgressiveSource {
    delegate_local: bool,
    pending: Rc<RefCell<Option<PendingLoad>>>,
}

impl ProgressiveSource {
    fn new(delegate_local: bool) -> Self {
        Self {
            delegate_local,
            pending: Rc::new(RefCell::new(None)),
        }
    }

    fn emit_batch(&self, names: &[String]) {
        let (request_id, entries, emit) = {
            let pending = self.pending.borrow();
            let load = pending.as_ref().expect("pending directory load");
            let entries = names
                .iter()
                .map(|name| stub_entry(&load.location, name))
                .collect();
            (load.request_id, entries, Rc::clone(&load.emit))
        };
        emit(DirectoryEvent::Batch {
            request_id,
            entries,
        });
    }

    fn emit_finished(&self) {
        let (request_id, emit) = {
            let pending = self.pending.borrow();
            let load = pending.as_ref().expect("pending directory load");
            (load.request_id, Rc::clone(&load.emit))
        };
        emit(DirectoryEvent::Finished {
            request_id,
            truncated: false,
            can_trash: Some(false),
            can_delete: Some(false),
        });
    }
}

impl FileSource for ProgressiveSource {
    fn validate_location(&self, location: &Location) -> Result<(), LocationValidationError> {
        if self.delegate_local && location.native_path().is_some() {
            return LocalFileSource.validate_location(location);
        }
        Ok(())
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        if self.delegate_local && request.location.native_path().is_some() {
            return LocalFileSource.enumerate(request, emit);
        }
        *self.pending.borrow_mut() = Some(PendingLoad {
            request_id: request.id,
            location: request.location,
            emit,
        });
        LoadHandle::new(|| {})
    }
}

fn selection_reveals(changes: &[Change]) -> Vec<bool> {
    changes
        .iter()
        .filter_map(|change| match change {
            Change::Selection { reveal, .. } => Some(*reveal),
            _ => None,
        })
        .collect()
}

fn selection_event(depth: usize, take_focus: bool) -> BrowserEvent {
    BrowserEvent::SelectionSetChanged {
        depth,
        selection: SelectionUpdate::Positions(vec![0]),
        focused: 0,
        take_focus,
    }
}

#[test]
fn camera_scan_selection_update_suppresses_reveal_until_loaded() {
    let source = ProgressiveSource::new(false);
    let browser = Browser::new(Rc::new(source.clone()));
    let ids = Ids::default();

    let camera = Location::uri("gphoto2://camera/");
    browser.navigate(camera);
    source.emit_batch(&["IMG_0050.JPG".to_owned()]);
    assert!(
        browser
            .column_snapshot(0)
            .is_some_and(|snapshot| snapshot.loading && snapshot.location.is_camera_photo_root()),
        "camera photo root stays loading while scanning"
    );

    let background = read(&selection_event(0, false), &browser, &ids);
    assert_eq!(
        selection_reveals(&background.changes),
        vec![false],
        "background SelectionSetChanged must not reveal while camera scan is loading"
    );

    let explicit = read(&selection_event(0, true), &browser, &ids);
    assert_eq!(
        selection_reveals(&explicit.changes),
        vec![true],
        "explicit take_focus selection still reveals while camera scan is loading"
    );

    source.emit_finished();
    assert!(
        browser
            .column_snapshot(0)
            .is_some_and(|snapshot| !snapshot.loading),
        "camera photo root finishes loading"
    );

    let after_load = read(&selection_event(0, false), &browser, &ids);
    assert_eq!(
        selection_reveals(&after_load.changes),
        vec![true],
        "SelectionSetChanged on active depth reveals again once camera scan finishes"
    );
}

#[test]
fn non_camera_loading_folders_still_reveal_on_selection_update() {
    for location in [
        Location::local("/loading"),
        Location::uri("gphoto2://camera/DCIM"),
    ] {
        let source = ProgressiveSource::new(false);
        let browser = Browser::new(Rc::new(source.clone()));
        let ids = Ids::default();

        browser.navigate(location.clone());
        source.emit_batch(&["item.jpg".to_owned()]);
        assert!(
            browser.column_snapshot(0).is_some_and(|snapshot| {
                snapshot.loading && !snapshot.location.is_camera_photo_root()
            }),
            "{location:?} should be loading and not a camera photo root"
        );

        let update = read(&selection_event(0, false), &browser, &ids);
        assert_eq!(
            selection_reveals(&update.changes),
            vec![true],
            "non-camera loading location {location:?} keeps normal reveal behavior"
        );
    }
}

#[derive(Clone, Copy)]
enum HostedMode {
    List,
    Icons,
    Columns,
}

impl HostedMode {
    fn setting(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Icons => "icons",
            Self::Columns => "columns",
        }
    }

    fn viewport(self, host: &mut Offscreen) -> String {
        match self {
            Self::List => viewport_path(list::VIEW),
            Self::Icons => viewport_path(icons::VIEW),
            Self::Columns => host
                .app()
                .columns
                .listing_viewports()
                .into_iter()
                .next()
                .expect("columns root viewport"),
        }
    }

    fn row_count(self, host: &Offscreen) -> usize {
        match self {
            Self::List => host.app().list.source().len(),
            Self::Icons => host.app().icons.source().len(),
            Self::Columns => host.app().columns.rows_shown(0),
        }
    }

    fn scroll_offset(self, host: &mut Offscreen) -> f32 {
        match self {
            Self::List => host.app().list.single.pane.collection().scroll_offset(),
            Self::Icons => host.app().icons.single.pane.collection().scroll_offset(),
            Self::Columns => host
                .app_mut()
                .columns
                .leading_marquee_parts()
                .map_or(0.0, |(_, collection, _)| collection.scroll_offset()),
        }
    }
}

fn open_progressive_camera(
    host: &mut Offscreen,
    driver: &ProgressiveSource,
    mode: HostedMode,
) -> usize {
    let camera = Location::uri("gphoto2://camera/");
    host.app().open(camera.clone());
    assert!(
        host.run_until(PATIENCE, |host| {
            host.app().browser().active_location().as_ref() == Some(&camera)
                && driver.pending.borrow().is_some()
        }),
        "camera navigation opened pending load"
    );

    // Sort by Name so batch 2 inserts ahead of IMG_0100.JPG, shifting
    // its index and emitting SelectionSetChanged { take_focus: false }.
    host.app()
        .browser()
        .set_sort(0, SortKey::Name, SortDirection::Ascending);
    let initial: Vec<String> = (100..260).map(|i| format!("IMG_{i:04}.JPG")).collect();
    driver.emit_batch(&initial);
    assert!(
        host.run_until(PATIENCE, |host| mode.row_count(host) == initial.len()),
        "initial camera photos rendered"
    );
    idle(host);
    initial.len()
}

fn assert_camera_scan_keeps_viewport_scroll(mode: HostedMode, name: &str) {
    let source = ProgressiveSource::new(true);
    let driver = source.clone();
    hosted_in_with_source(
        (MODULE, name),
        mode.setting(),
        move || Rc::new(source),
        move |mut host| {
            let initial_len = open_progressive_camera(&mut host, &driver, mode);

            host.app().browser().select(0, 0);
            idle(&mut host);
            assert_eq!(
                host.app()
                    .browser()
                    .focused_entry()
                    .map(|entry| entry.display_name),
                Some("IMG_0100.JPG".to_owned())
            );

            let viewport = mode.viewport(&mut host);
            host.runtime().update(move |_: &mut App, tx| {
                tx.scroll_to_instant(viewport, 0.0, 600.0);
            });
            idle(&mut host);
            let before = mode.scroll_offset(&mut host);
            assert!(
                before >= 500.0,
                "scrolled away from selected photo before batch 2: {before}"
            );

            let earlier: Vec<String> = (1..=10).map(|i| format!("IMG_{i:04}.JPG")).collect();
            driver.emit_batch(&earlier);
            let expected = initial_len + earlier.len();
            assert!(
                host.run_until(PATIENCE, |host| mode.row_count(host) == expected),
                "second camera batch merged while still loading"
            );
            idle(&mut host);

            assert!(
                host.app()
                    .browser()
                    .column_snapshot(0)
                    .is_some_and(|snapshot| snapshot.loading),
                "camera root is still loading after batch 2"
            );
            assert_eq!(
                host.app()
                    .browser()
                    .focused_entry()
                    .map(|entry| entry.display_name),
                Some("IMG_0100.JPG".to_owned()),
                "selection stayed on IMG_0100.JPG after earlier photos shifted its index"
            );
            // Prepending 10 photos ahead of the viewport may shift scroll_offset
            // downward to keep visible rows anchored, but must never yank the
            // viewport back up to the off-screen selected photo.
            let after_batch = mode.scroll_offset(&mut host);
            assert!(
                after_batch >= before - 1.0,
                "background SelectionSetChanged during camera scan yanked scroll back ({before} -> {after_batch})"
            );

            // An explicit selection with take_focus: true still reveals the cursor.
            host.app().browser().extend_selection(1);
            idle(&mut host);
            let after_explicit = mode.scroll_offset(&mut host);
            assert!(
                after_explicit < before,
                "explicit take_focus selection during camera scan still reveals cursor ({before} -> {after_explicit})"
            );
        },
    );
}

#[test]
fn camera_scan_background_selection_keeps_scroll_in_list_view() {
    assert_camera_scan_keeps_viewport_scroll(
        HostedMode::List,
        "camera_scan_background_selection_keeps_scroll_in_list_view",
    );
}

#[test]
fn camera_scan_background_selection_keeps_scroll_in_icons_view() {
    assert_camera_scan_keeps_viewport_scroll(
        HostedMode::Icons,
        "camera_scan_background_selection_keeps_scroll_in_icons_view",
    );
}

#[test]
fn camera_scan_background_selection_keeps_scroll_in_columns_view() {
    assert_camera_scan_keeps_viewport_scroll(
        HostedMode::Columns,
        "camera_scan_background_selection_keeps_scroll_in_columns_view",
    );
}

struct ResponsiveSource {
    responsiveness: Rc<Cell<strata_fs::services::Responsiveness>>,
}

impl FileSource for ResponsiveSource {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }

    fn enumerate(&self, request: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        emit(DirectoryEvent::Batch {
            request_id: request.id,
            entries: vec![stub_entry(&request.location, "note.txt")],
        });
        emit(DirectoryEvent::Finished {
            request_id: request.id,
            truncated: false,
            can_trash: Some(true),
            can_delete: Some(true),
        });
        LoadHandle::new(|| {})
    }

    fn responsiveness(&self, _: &Location) -> strata_fs::services::Responsiveness {
        self.responsiveness.get()
    }
}

#[test]
fn column_not_responding_event_and_replay_carry_stalled_state() {
    use strata_fs::services::Responsiveness;

    let responsiveness = Rc::new(Cell::new(Responsiveness::Answering));
    let browser = Browser::new(Rc::new(ResponsiveSource {
        responsiveness: responsiveness.clone(),
    }));
    let ids = Ids::default();

    browser.navigate(Location::local("/net/share"));
    let stalled_event = read(
        &BrowserEvent::ColumnNotResponding {
            depth: 0,
            not_responding: true,
        },
        &browser,
        &ids,
    );
    assert!(matches!(
        stalled_event.changes.as_slice(),
        [Change::NotResponding {
            depth: 0,
            stalled: true
        }]
    ));

    responsiveness.set(Responsiveness::NotResponding);
    browser.follow_responsiveness();
    let replayed = replay(&browser, &ids);
    let added_stalled: Vec<bool> = replayed
        .changes
        .iter()
        .filter_map(|change| match change {
            Change::Added(added) => Some(added.not_responding),
            _ => None,
        })
        .collect();
    assert_eq!(added_stalled, vec![true]);

    responsiveness.set(Responsiveness::Answering);
    browser.follow_responsiveness();
    let recovered = read(
        &BrowserEvent::ColumnNotResponding {
            depth: 0,
            not_responding: false,
        },
        &browser,
        &ids,
    );
    assert!(matches!(
        recovered.changes.as_slice(),
        [Change::NotResponding {
            depth: 0,
            stalled: false
        }]
    ));
}

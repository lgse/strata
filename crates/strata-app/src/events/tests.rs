// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use strata_components::collection::element::viewport_path;
use strata_core::model::{FileEntry, Location, MetadataValue, SortDirection, SortKey};
use strata_fs::{
    adapters::LocalFileSource,
    app::{Browser, BrowserEvent, SelectionUpdate},
    services::{
        DirectoryEvent, DirectoryRequest, FileSource, LoadHandle, LocationValidationError,
        RequestId, Responsiveness,
    },
};

use super::{Change, read, replay};
use crate::{
    App,
    host::offscreen::Offscreen,
    icons, list,
    listing::Load,
    slots::Ids,
    startup::{UiThread, load_settings},
    test_support::{PATIENCE, in_own_process, remote::remote_file_entry, view::idle},
};

const MODULE: &str = "events::tests";

fn stub_entry(parent: &Location, name: &str) -> FileEntry {
    FileEntry {
        size: MetadataValue::Known(12),
        ..remote_file_entry(
            parent.child(std::ffi::OsStr::new(name)).expect("child"),
            name,
        )
    }
}

type Pending = Option<(RequestId, Location, Rc<dyn Fn(DirectoryEvent)>)>;

#[derive(Clone)]
struct MockSource {
    progressive: bool,
    delegate_local: bool,
    truncated: Rc<Cell<bool>>,
    responsiveness: Rc<Cell<Responsiveness>>,
    pending: Rc<RefCell<Pending>>,
}

impl MockSource {
    fn new(progressive: bool, delegate_local: bool, truncated: bool) -> Self {
        Self {
            progressive,
            delegate_local,
            truncated: Rc::new(Cell::new(truncated)),
            responsiveness: Rc::new(Cell::new(Responsiveness::Answering)),
            pending: Rc::default(),
        }
    }
    fn emit_batch(&self, names: &[String]) {
        let (id, loc, emit) = self.pending.borrow().as_ref().cloned().expect("pending");
        emit(DirectoryEvent::Batch {
            request_id: id,
            entries: names.iter().map(|n| stub_entry(&loc, n)).collect(),
        });
    }
    fn emit_finished(&self) {
        let (id, _, emit) = self.pending.borrow().as_ref().cloned().expect("pending");
        emit(DirectoryEvent::Finished {
            request_id: id,
            truncated: false,
            can_trash: Some(false),
            can_delete: Some(false),
        });
    }
}

impl FileSource for MockSource {
    fn validate_location(&self, loc: &Location) -> Result<(), LocationValidationError> {
        if self.delegate_local && loc.native_path().is_some() {
            return LocalFileSource.validate_location(loc);
        }
        Ok(())
    }
    fn enumerate(&self, req: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        if self.delegate_local && req.location.native_path().is_some() {
            return LocalFileSource.enumerate(req, emit);
        }
        if self.progressive {
            *self.pending.borrow_mut() = Some((req.id, req.location, emit));
            return LoadHandle::new(|| {});
        }
        emit(DirectoryEvent::Batch {
            request_id: req.id,
            entries: vec![stub_entry(&req.location, "alpha.txt")],
        });
        emit(DirectoryEvent::Finished {
            request_id: req.id,
            truncated: self.truncated.get(),
            can_trash: Some(true),
            can_delete: Some(true),
        });
        LoadHandle::new(|| {})
    }
    fn responsiveness(&self, _: &Location) -> Responsiveness {
        self.responsiveness.get()
    }
}

#[test]
fn load_lifecycle_responsiveness_and_camera_reveal_policy() {
    let loaded = |cs: &[Change]| -> Vec<_> {
        cs.iter()
            .filter_map(|c| match c {
                Change::Loaded {
                    depth,
                    load,
                    truncated,
                    ..
                } => Some((*depth, load.clone(), *truncated)),
                _ => None,
            })
            .collect()
    };
    let reveals = |cs: &[Change]| -> Vec<_> {
        cs.iter()
            .filter_map(|c| match c {
                Change::Selection { reveal, .. } => Some(*reveal),
                _ => None,
            })
            .collect()
    };
    let sel = |take_focus| BrowserEvent::SelectionSetChanged {
        depth: 0,
        selection: SelectionUpdate::Positions(vec![0]),
        focused: 0,
        take_focus,
    };

    // 1. Load, truncation, reloading, failure, and responsiveness transitions.
    let src = MockSource::new(false, false, true);
    let b = Browser::new(Rc::new(src.clone()));
    let ids = Ids::default();
    let partial = Location::local("/partial");
    b.navigate(partial.clone());
    assert_eq!(loaded(&replay(&b, &ids).changes), [(0, Load::Listed, true)]);
    for (ev, want) in [
        (
            BrowserEvent::ColumnReloaded { depth: 0 },
            (0, Load::Loading, false),
        ),
        (
            BrowserEvent::LoadFailed {
                depth: 0,
                message: "Permission denied".into(),
                administrator: None,
                not_mounted: false,
            },
            (0, Load::Failed("Permission denied".into()), false),
        ),
    ] {
        assert_eq!(loaded(&read(&ev, &b, &ids).changes), [want]);
    }
    assert!(matches!(
        read(&BrowserEvent::ColumnReloading { depth: 0 }, &b, &ids)
            .changes
            .as_slice(),
        [Change::Reloading { depth: 0 }]
    ));

    src.truncated.set(false);
    b.refresh_columns_at(&partial);
    assert_eq!(
        loaded(&replay(&b, &ids).changes),
        [(0, Load::Listed, false)]
    );

    for stalled in [true, false] {
        src.responsiveness.set(if stalled {
            Responsiveness::NotResponding
        } else {
            Responsiveness::Answering
        });
        b.follow_responsiveness();
        let ev = BrowserEvent::ColumnNotResponding {
            depth: 0,
            not_responding: stalled,
        };
        assert!(matches!(
            read(&ev, &b, &ids).changes.as_slice(),
            [Change::NotResponding { depth: 0, stalled: s }] if *s == stalled
        ));
        if stalled {
            let added: Vec<_> = replay(&b, &ids)
                .changes
                .iter()
                .filter_map(|c| match c {
                    Change::Added(a) => Some(a.not_responding),
                    _ => None,
                })
                .collect();
            assert_eq!(added, [true]);
        }
    }

    // 2. Camera photo root suppresses background reveal while loading; finished or non-camera reveals.
    let cam = MockSource::new(true, false, false);
    let cam_b = Browser::new(Rc::new(cam.clone()));
    cam_b.navigate(Location::uri("gphoto2://camera/"));
    cam.emit_batch(&["IMG_0050.JPG".into()]);
    assert!(
        cam_b
            .column_snapshot(0)
            .is_some_and(|s| s.loading && s.location.is_camera_photo_root())
    );
    assert_eq!(reveals(&read(&sel(false), &cam_b, &ids).changes), [false]);
    assert_eq!(reveals(&read(&sel(true), &cam_b, &ids).changes), [true]);
    cam.emit_finished();
    assert_eq!(reveals(&read(&sel(false), &cam_b, &ids).changes), [true]);

    for loc in [
        Location::local("/loading"),
        Location::uri("gphoto2://camera/DCIM"),
    ] {
        let s = MockSource::new(true, false, false);
        let br = Browser::new(Rc::new(s.clone()));
        br.navigate(loc);
        s.emit_batch(&["item.jpg".into()]);
        assert_eq!(reveals(&read(&sel(false), &br, &ids).changes), [true]);
    }
}

#[test]
fn camera_scan_background_selection_keeps_scroll_across_views() {
    in_own_process(
        &format!("{MODULE}::camera_scan_background_selection_keeps_scroll_across_views"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let cfg = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();

            for mode in ["list", "icons", "columns"] {
                std::fs::write(&cfg, format!("browser_mode = \"{mode}\"\n")).unwrap();
                let src = MockSource::new(true, true, false);
                let mut h = Offscreen::with_source(Rc::new(src.clone()), ui, load_settings());
                let cam = Location::uri("gphoto2://camera/");
                h.app().open(cam.clone());
                assert!(h.run_until(PATIENCE, |h| {
                    h.app().browser().active_location().as_ref() == Some(&cam)
                        && src.pending.borrow().is_some()
                }));
                h.app()
                    .browser()
                    .set_sort(0, SortKey::Name, SortDirection::Ascending);
                let init: Vec<String> = (100..260).map(|i| format!("IMG_{i:04}.JPG")).collect();
                src.emit_batch(&init);
                let rows = |h: &Offscreen| match mode {
                    "list" => h.app().list.source().len(),
                    "icons" => h.app().icons.source().len(),
                    _ => h.app().columns.rows_shown(0),
                };
                let scroll = |h: &mut Offscreen| match mode {
                    "list" => h.app().list.single.pane.collection().scroll_offset(),
                    "icons" => h.app().icons.single.pane.collection().scroll_offset(),
                    _ => h
                        .app_mut()
                        .columns
                        .leading_marquee_parts()
                        .map_or(0.0, |(_, c, _)| c.scroll_offset()),
                };
                assert!(h.run_until(PATIENCE, |h| rows(h) == init.len()));
                idle(&mut h);

                h.app().browser().select(0, 0);
                idle(&mut h);
                let vp = match mode {
                    "list" => viewport_path(list::VIEW),
                    "icons" => viewport_path(icons::VIEW),
                    _ => h
                        .app()
                        .columns
                        .listing_viewports()
                        .into_iter()
                        .next()
                        .unwrap(),
                };
                h.runtime()
                    .update(move |_: &mut App, tx| tx.scroll_to_instant(vp, 0.0, 600.0));
                idle(&mut h);
                let before = scroll(&mut h);
                assert!(before >= 500.0, "{mode}");

                let earlier: Vec<String> = (1..=10).map(|i| format!("IMG_{i:04}.JPG")).collect();
                src.emit_batch(&earlier);
                assert!(h.run_until(PATIENCE, |h| rows(h) == init.len() + earlier.len()));
                idle(&mut h);
                assert!(
                    h.app()
                        .browser()
                        .column_snapshot(0)
                        .is_some_and(|s| s.loading)
                );
                assert_eq!(
                    h.app().browser().focused_entry().map(|e| e.display_name),
                    Some("IMG_0100.JPG".into())
                );
                assert!(scroll(&mut h) >= before - 1.0, "{mode}");

                h.app().browser().extend_selection(1);
                idle(&mut h);
                assert!(scroll(&mut h) < before, "{mode}");
            }
        },
    );
}

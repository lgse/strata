// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use strata_core::{
    i18n::tr,
    model::{EntryKind, FileEntry, Location, MetadataValue},
};
use strata_fs::{
    adapters::LocalFileSource,
    services::{
        DirectoryEvent, DirectoryRequest, FileSource, LoadHandle, LocationValidationError,
        NetworkDiscovery, Responsiveness,
    },
};

use super::{GRACE, Page, Status, Surface, reading};
use crate::{
    host::offscreen::Offscreen,
    listing::{Column, Edit, Load},
    network_page::discovery::{Discovery, System},
    shell,
    test_support::{
        PATIENCE, hosted_with_source,
        remote::{RemoteFileSource, remote_directory_entry},
        view::{Shape, all, hosted_on_with_source_and_settings, idle, seen},
    },
};

const MODULE: &str = "surface::tests";
const ADMIN_ROOT: &str = "admin:///etc";
const ADMIN_CHILD: &str = "admin:///etc/systemd";

fn folder(path: &str) -> Column {
    Column::new(Location::local(path), false, None)
}

#[test]
fn surface_grace_period_per_column_identity_and_error() {
    let mut s = Surface::translated(Page::Column);
    let mut tx = rune::Tx::default();
    let g = GRACE.as_secs_f64();

    let mut dir = folder("/folder");
    assert!(
        reading(&dir)
            && !s.watch([Some(&dir)].into_iter(), 10.0, &mut tx)
            && matches!(s.status(0, &dir), Some(Status::Pending))
    );
    assert!(
        s.watch([Some(&dir)].into_iter(), 10.0 + g, &mut tx)
            && matches!(s.status(0, &dir), Some(Status::Loading("Loading")))
    );
    dir.set_load(Load::Listed);
    dir.apply(Edit::Replace(Vec::new()));
    assert!(
        !s.watch([Some(&dir)].into_iter(), 11.0, &mut tx)
            && matches!(
                s.status(0, &dir),
                Some(Status::Empty("This directory is empty"))
            )
    );

    let (root, child) = (folder("/root"), folder("/root/child"));
    s.watch([Some(&root)].into_iter(), 1.0, &mut tx);
    s.watch(
        [Some(&root), Some(&child)].into_iter(),
        1.0 + g / 2.0,
        &mut tx,
    );
    assert!(s.watch([Some(&root), Some(&child)].into_iter(), 1.0 + g, &mut tx));
    assert!(matches!(
        (s.status(0, &root), s.status(1, &child)),
        (Some(Status::Loading(_)), Some(Status::Pending))
    ));
    assert!(!s.watch([Some(&root)].into_iter(), 1.0 + g * 2.0, &mut tx) && s.readings.len() == 1);

    let (a, b) = (folder("/a/docs"), folder("/b/docs"));
    s.watch([Some(&a)].into_iter(), 1.0, &mut tx);
    assert!(s.watch([Some(&a)].into_iter(), 1.0 + g, &mut tx));
    assert!(
        !s.watch([Some(&b)].into_iter(), 1.0 + g * 1.5, &mut tx)
            && matches!(s.status(0, &b), Some(Status::Pending))
    );
    assert!(s.watch([Some(&b)].into_iter(), 1.0 + g * 2.5, &mut tx));

    let mut locked = folder("/locked");
    locked.set_load(Load::Failed("Permission denied".into()));
    assert!(
        matches!(s.status(0, &locked), Some(Status::Failed(m)) if m == "Unable to read this directory\nPermission denied")
    );
}

type PendingEnum = Option<(DirectoryRequest, Rc<dyn Fn(DirectoryEvent)>)>;

#[derive(Clone, Default)]
struct StallingMount {
    resp: Rc<Cell<Responsiveness>>,
    hold: Rc<Cell<bool>>,
    fail: Rc<Cell<bool>>,
    pending: Rc<RefCell<PendingEnum>>,
}

impl StallingMount {
    fn fail_pending(&self, msg: &str) {
        let (req, emit) = self.pending.borrow_mut().take().expect("pending");
        emit(DirectoryEvent::Failed {
            request_id: req.id,
            message: msg.into(),
            refused: false,
            denied: false,
            not_mounted: false,
        });
    }
    fn finish_disk(&self) -> LoadHandle {
        let (req, emit) = self.pending.borrow_mut().take().expect("pending");
        LocalFileSource.enumerate(req, emit)
    }
}

fn admin_entry(uri: &str, name: &str, kind: EntryKind) -> FileEntry {
    FileEntry {
        kind,
        listable: MetadataValue::Known(true),
        ..crate::test_support::remote::remote_file_entry(Location::uri(uri), name)
    }
}

impl FileSource for StallingMount {
    fn validate_location(&self, loc: &Location) -> Result<(), LocationValidationError> {
        if loc.is_administrator() {
            Ok(())
        } else {
            LocalFileSource.validate_location(loc)
        }
    }
    fn validate_location_async(
        &self,
        loc: Location,
        emit: Rc<dyn Fn(Result<(), LocationValidationError>)>,
    ) -> LoadHandle {
        if loc.is_administrator() {
            emit(Ok(()));
            return LoadHandle::new(|| {});
        }
        LocalFileSource.validate_location_async(loc, emit)
    }
    fn enumerate(&self, req: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        if self.fail.get() {
            emit(DirectoryEvent::Failed {
                request_id: req.id,
                message: "Mount failed".into(),
                refused: false,
                denied: false,
                not_mounted: false,
            });
            return LoadHandle::new(|| {});
        }
        if self.hold.get() {
            *self.pending.borrow_mut() = Some((req, emit));
            return LoadHandle::new(|| {});
        }
        if req.location.is_administrator() {
            let entries = match req.location.uri_value() {
                Some(ADMIN_ROOT) => vec![admin_entry(ADMIN_CHILD, "systemd", EntryKind::Directory)],
                Some(ADMIN_CHILD) => vec![admin_entry(
                    "admin:///etc/systemd/system.conf",
                    "system.conf",
                    EntryKind::File,
                )],
                _ => Vec::new(),
            };
            emit(DirectoryEvent::Batch {
                request_id: req.id,
                entries,
            });
            emit(DirectoryEvent::Finished {
                request_id: req.id,
                truncated: false,
                can_trash: Some(false),
                can_delete: Some(true),
            });
            return LoadHandle::new(|| {});
        }
        LocalFileSource.enumerate(req, emit)
    }
    fn responsiveness(&self, _: &Location) -> Responsiveness {
        self.resp.get()
    }
}

pub(crate) fn shape_for(mode: &str) -> Shape {
    match mode {
        "columns" => Shape {
            described: "Columns view",
            list: "list-box",
            entry: "list-box-option",
        },
        "icons" => Shape {
            described: "Icons view",
            list: "grid",
            entry: "grid-cell",
        },
        _ => Shape {
            described: "List view",
            list: "list",
            entry: "list-item",
        },
    }
}
fn notices(host: &Offscreen) -> Vec<String> {
    let stalled = tr("Not responding. This list may be out of date.");
    let admin =
        tr("Browsing as administrator. New items belong to root, and deleted items skip Trash.");
    all(&host.tree(), &|n| {
        n["role"] == "status"
            && n["name"]
                .as_str()
                .is_some_and(|s| s == stalled || s == admin)
    })
    .into_iter()
    .filter_map(|n| n["name"].as_str().map(str::to_owned))
    .collect()
}
fn wait_loaded(host: &mut Offscreen, depth: usize) {
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .column_snapshot(depth)
            .is_some_and(|c| !c.loading)
    }));
    idle(host);
}
pub(crate) fn switch_mode(host: &mut Offscreen, mode: &'static str) {
    host.runtime().update(move |a, tx| {
        let _ = shell::show_view(a, mode, tx);
    });
    idle(host);
}
fn set_resp(host: &mut Offscreen, d: &StallingMount, r: Responsiveness) {
    d.resp.set(r);
    host.app().browser().follow_responsiveness();
    idle(host);
}
fn has_el(host: &Offscreen, key: &str) -> bool {
    host.runtime_ref()
        .elements()
        .iter()
        .any(|e| e.key.as_deref() == Some(key) && !e.exiting)
}
fn wait_pending(host: &mut Offscreen, d: &StallingMount) {
    assert!(host.run_until(PATIENCE, |_| d.pending.borrow().is_some()));
    host.step_virtual(0.0);
    host.step_virtual(0.0);
}

#[test]
fn notices_and_loading_skeletons_across_modes_failures_and_list_columns() {
    let mount = StallingMount::default();
    let driver = mount.clone();
    let settings = "list_column_order = [\"size\", \"name\", \"modified\", \"type\"]\n\
                    list_hidden_columns = [\"type\"]\nlist_shown_columns = [\"created\"]\n"
        .to_owned();
    hosted_on_with_source_and_settings(
        (
            MODULE,
            "notices_and_loading_skeletons_across_modes_failures_and_list_columns",
        ),
        "columns",
        settings,
        move || Rc::new(mount),
        move |mut host| {
            let stalled = tr("Not responding. This list may be out of date.");
            let admin = tr(
                "Browsing as administrator. New items belong to root, and deleted items skip Trash.",
            );
            let g = GRACE.as_secs_f64();

            // 1) Stalled + admin notices: preserve entries, coexist across views, fail/retry transitions.
            let root = tempfile::tempdir().expect("folder");
            std::fs::write(root.path().join("note.txt"), b"note").expect("w");
            host.app().open(Location::local(root.path()));
            wait_loaded(&mut host, 0);
            set_resp(&mut host, &driver, Responsiveness::NotResponding);
            assert!(
                notices(&host) == vec![stalled.clone()]
                    && seen(&host, shape_for("columns")).names() == ["note.txt"]
            );

            host.app().open(Location::uri(ADMIN_ROOT));
            wait_loaded(&mut host, 0);
            host.app().browser().activate(0, 0);
            wait_loaded(&mut host, 1);
            for mode in ["columns", "list", "icons"] {
                switch_mode(&mut host, mode);
                let want = if mode == "columns" {
                    vec![stalled.clone(), admin.clone(), stalled.clone()]
                } else {
                    vec![stalled.clone(), admin.clone()]
                };
                assert_eq!(notices(&host), want);
            }
            driver.fail.set(true);
            host.app().open(Location::uri("admin:///etc/unreadable"));
            wait_loaded(&mut host, 0);
            assert_eq!(notices(&host), vec![admin]);
            driver.fail.set(false);
            set_resp(&mut host, &driver, Responsiveness::Answering);

            // 2) Loading skeletons: grace, kept-refresh, inertness, List column order, clearing on load/fail.
            switch_mode(&mut host, "list");
            let shape = shape_for("list");
            let key = "list-skeleton";
            driver.hold.set(true);
            let fast = tempfile::tempdir().expect("fast");
            std::fs::write(fast.path().join("fast.txt"), b"ok").expect("w");
            host.app().open(Location::local(fast.path()));
            wait_pending(&mut host, &driver);
            host.step_virtual(g * 0.5);
            host.step_virtual(0.0);
            assert!(!has_el(&host, key));
            let _h = driver.finish_disk();
            wait_loaded(&mut host, 0);

            host.app().browser().refresh_operation_columns(&[0]);
            wait_pending(&mut host, &driver);
            host.step_virtual(g + 0.15);
            host.step_virtual(0.0);
            assert!(!has_el(&host, key) && seen(&host, shape).names() == ["fast.txt"]);
            let _h = driver.finish_disk();
            wait_loaded(&mut host, 0);

            let slow = tempfile::tempdir().expect("slow");
            std::fs::write(slow.path().join("slow.txt"), b"ok").expect("w");
            host.app().open(Location::local(slow.path()));
            wait_pending(&mut host, &driver);
            host.step_virtual(g + 0.02);
            host.step_virtual(0.0);
            assert!(has_el(&host, key) && has_el(&host, "list-skeleton-row-0"));
            let els = host.runtime_ref().elements();
            let cx = |c: &str| {
                let k = format!("list-skeleton-row-0-cell-{c}");
                els.iter()
                    .find(|e| e.key.as_deref() == Some(k.as_str()) && !e.exiting)
                    .map(|e| e.rect[0])
            };
            let xs = ["size", "name", "modified", "created"].map(|c| cx(c).expect("cell"));
            assert!(cx("type").is_none() && xs.windows(2).all(|w| w[0] < w[1]));
            let r = els
                .iter()
                .find(|e| e.key.as_deref() == Some(key) && !e.exiting)
                .unwrap()
                .rect;
            host.runtime().pointer_down(r[0] + 40.0, r[1] + 40.0);
            host.runtime().pointer_up(r[0] + 40.0, r[1] + 40.0);
            host.runtime().key(rune::KeyEvent {
                key: rune::Key::Tab,
                mods: rune::Mods::default(),
            });
            host.step_virtual(0.0);
            assert!(
                seen(&host, shape).selected.is_empty()
                    && host
                        .runtime_ref()
                        .elements()
                        .iter()
                        .filter(|e| e.focused)
                        .all(|e| !e.path.contains(key))
            );
            let _h = driver.finish_disk();
            wait_loaded(&mut host, 0);
            assert!(!has_el(&host, key) && seen(&host, shape).names() == ["slow.txt"]);

            let fail = tempfile::tempdir().expect("fail");
            host.app().open(Location::local(fail.path()));
            wait_pending(&mut host, &driver);
            host.step_virtual(g + 0.02);
            host.step_virtual(0.0);
            assert!(has_el(&host, key));
            driver.fail_pending("Network unreachable");
            wait_loaded(&mut host, 0);
            assert!(
                !has_el(&host, key)
                    && seen(&host, shape)
                        .texts
                        .iter()
                        .any(|t| t.contains("Network unreachable"))
            );
            driver.hold.set(false);
        },
    );
}

#[test]
fn an_empty_network_folder_says_why_and_offers_retry_until_a_device_appears() {
    const NETWORK: &str = "network:///";
    let source = RemoteFileSource::new();
    source.mark_mounted(NETWORK);
    let driver = source.clone();
    hosted_with_source(
        MODULE,
        "an_empty_network_folder_says_why_and_offers_retry_until_a_device_appears",
        move || Rc::new(source),
        move |mut host| {
            let page = |host: &Offscreen, mode| seen(host, shape_for(mode)).texts.join("\n");
            host.runtime()
                .update(|app, _| app.discovery = Discovery::on_system(System::default()));
            for (state, mode, reason) in [
                (NetworkDiscovery::Searched, "columns", "No devices found"),
                (NetworkDiscovery::BackendMissing, "list", "gvfs-dnssd"),
                (NetworkDiscovery::ServiceStopped, "icons", "avahi-daemon"),
            ] {
                state.set_last_for_test();
                switch_mode(&mut host, mode);
                host.app().open(Location::uri(NETWORK));
                wait_loaded(&mut host, 0);
                let said = page(&host, mode);
                assert!(
                    said.contains(reason) && said.contains("Ctrl+L"),
                    "{mode}: {said}"
                );
                assert!(!said.contains("directory"), "{mode}: {said}");
                assert!(has_el(&host, "surface-retry-0"), "{mode}");
            }

            driver.set_stalled(true);
            click_retry(&mut host);
            assert!(page(&host, "icons").contains("Ctrl+L"));
            driver.set_stalled(false);

            driver.set_listing(
                NETWORK,
                vec![remote_directory_entry("smb://nas.test/", "nas.test")],
            );
            click_retry(&mut host);
            assert_eq!(seen(&host, shape_for("icons")).names(), ["nas.test"]);
            assert!(!has_el(&host, "surface-retry-0"));
        },
    );
}

fn click_retry(host: &mut Offscreen) {
    crate::mount_prompts::tests::click_key(host, "surface-retry-0");
    wait_loaded(host, 0);
}

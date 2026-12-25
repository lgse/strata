// SPDX-License-Identifier: MIT

use std::os::unix::fs::symlink;

use super::*;
use crate::adapters::{FsOp, FsQuirks, Quirks, mount_lanes};

fn watch_req(loc: Location, began_on: Option<ItemIdentity>) -> crate::services::WatchRequest {
    crate::services::WatchRequest {
        location: loc,
        include_hidden: false,
        began_on,
        mount: None,
    }
}

fn watch(loc: Location, began_on: Option<ItemIdentity>) -> (Changes, LoadHandle) {
    let changes: Changes = Rc::default();
    let c = changes.clone();
    let reported = Rc::new(Cell::new(None));
    let r = reported.clone();
    let h = LocalFileSource.start_watch(
        watch_req(loc, began_on),
        Rc::new(move |ch| c.borrow_mut().push(ch)),
        Rc::new(move |w| r.set(Some(w))),
    );
    drain_until(|| reported.get().is_some());
    assert_eq!(reported.get(), Some(Watching::Live));
    (changes, h)
}

#[test]
fn monitor_queue_coalescing_hiding_bursts_and_uri_preservation() {
    let flush = |p: HashMap<PendingMonitorKey, PendingMonitorChange>| {
        let changes: Changes = Rc::default();
        let c = changes.clone();
        flush_monitor_changes(
            &RefCell::new(p),
            &(Rc::new(move |ch| c.borrow_mut().push(ch)) as Rc<dyn Fn(DirectoryChange)>),
            &Rc::new(Cell::new(false)),
        );
        changes.take()
    };
    let (old, new) = (
        Location::local("/fixture/old"),
        Location::local("/fixture/new"),
    );
    let mv = || PendingMonitorChange::Move {
        from: old.clone(),
        to: new.clone(),
    };
    assert!(matches!(
        merge_pending_change(mv(), PendingMonitorChange::Upsert(new.clone())),
        PendingMonitorChange::Move { .. }
    ));

    // Hidden filtering keeps atomic publish and removal of hidden watched folder.
    let (watched, hidden, visible) = (
        Location::local("/fixture"),
        Location::local("/fixture/.strata-tmp"),
        Location::local("/fixture/report.pdf"),
    );
    assert!(
        visible_monitor_change(
            &watched,
            PendingMonitorChange::Upsert(hidden.clone()),
            false
        )
        .is_none()
    );
    assert!(
        matches!(visible_monitor_change(&watched, PendingMonitorChange::Move { from: hidden, to: visible.clone() }, false), Some(PendingMonitorChange::Upsert(l)) if l == visible)
    );
    let hdir = Location::local("/fixture/.config");
    assert!(
        matches!(visible_monitor_change(&hdir, PendingMonitorChange::Remove(hdir.clone()), false), Some(PendingMonitorChange::Remove(l)) if l == hdir)
    );

    // Recent collapses to Rescan; trash URI remove preserves URI; burst & conflicting moves collapse to Rescan.
    assert!(matches!(
        pending_monitor_change(
            &Location::uri("recent:///"),
            Some(Location::uri("recent:///c")),
            None,
            gio::FileMonitorEvent::Created
        ),
        Some(PendingMonitorChange::Rescan)
    ));
    let trashed = Location::uri("trash:///report.txt");
    let mut tpend = HashMap::new();
    queue_monitor_change(
        &mut tpend,
        Some(trashed.clone()),
        PendingMonitorChange::Remove(trashed.clone()),
    );
    assert!(matches!(flush(tpend).as_slice(), [DirectoryChange::Remove(l)] if l == &trashed));

    let mut burst = HashMap::new();
    for i in 0..=MAX_PENDING_MONITOR_CHANGES {
        let l = Location::local(format!("/f/{i}"));
        assert!(queue_monitor_change(
            &mut burst,
            Some(l.clone()),
            PendingMonitorChange::Upsert(l)
        ));
    }
    assert!(burst.len() == 1 && matches!(burst.get(&None), Some(PendingMonitorChange::Rescan)));

    let _serial = serial();
    let mut p = HashMap::new();
    queue_monitor_change(&mut p, Some(new.clone()), mv());
    queue_monitor_change(
        &mut p,
        Some(old.clone()),
        PendingMonitorChange::Upsert(old.clone()),
    );
    assert!(matches!(flush(p).as_slice(), [DirectoryChange::Rescan]));

    // Opposite moves (e.g. rapid rename + undo) collapse to Rescan, and a missing move target
    // rescans instead of removing a source that may have returned on disk.
    let mut rev = HashMap::new();
    queue_monitor_change(&mut rev, Some(new.clone()), mv());
    queue_monitor_change(
        &mut rev,
        Some(old.clone()),
        PendingMonitorChange::Move {
            from: new.clone(),
            to: old.clone(),
        },
    );
    assert!(matches!(flush(rev).as_slice(), [DirectoryChange::Rescan]));

    let tmp = tempfile::tempdir().expect("tempdir");
    let existing = tmp.path().join("todo.txt");
    fs::write(&existing, b"keep").expect("write existing");
    let changes: Changes = Rc::default();
    let c = changes.clone();
    query_monitored_entry(
        Location::local(tmp.path().join("vanished")),
        Some(Location::local(&existing)),
        Rc::new(move |ch| c.borrow_mut().push(ch)),
        Rc::new(Cell::new(false)),
    );
    drain_until(|| !changes.borrow().is_empty());
    assert!(matches!(
        changes.borrow().as_slice(),
        [DirectoryChange::Rescan]
    ));
}

#[test]
fn live_monitor_exchanges_links_departures_offloading_and_stalls() -> Result<(), Box<dyn Error>> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    let _serial = serial();

    // RENAME_EXCHANGE updates metadata or emits Remove if deleted; dangling link & file:// URI emit Upsert.
    for deleted in [true, false] {
        let dir = tempfile::tempdir()?;
        let (orig, hidden) = (dir.path().join("note.txt"), dir.path().join(".strata-orig"));
        fs::create_dir(&hidden)?;
        let staged = hidden.join("note.txt");
        fs::write(&orig, b"old")?;
        fs::write(&staged, b"replacement")?;
        let (changes, h) = watch(Location::local(dir.path()), None);
        renameat_with(CWD, &staged, CWD, &orig, RenameFlags::EXCHANGE)?;
        if deleted {
            fs::remove_file(&orig)?;
        }
        drain_until(|| !changes.borrow().is_empty());
        drop(h);
        let loc = Location::local(&orig);
        let obs = changes.borrow();
        if deleted {
            assert!(matches!(obs.as_slice(), [DirectoryChange::Remove(p)] if p == &loc));
        } else {
            assert!(
                matches!(obs.as_slice(), [DirectoryChange::Upsert(e)] if e.location == loc && e.size == MetadataValue::Known(11))
            );
        }
    }

    let dir = tempfile::tempdir()?;
    let (changes, h) = watch(
        Location::uri(glib::filename_to_uri(dir.path(), None)?.as_str()),
        None,
    );
    symlink(
        dir.path().join("missing.txt"),
        dir.path().join("broken-link.txt"),
    )?;
    drain_until(|| {
        changes.borrow().iter().any(|c| matches!(c, DirectoryChange::Upsert(e) if e.native_name == "broken-link.txt" && e.kind == EntryKind::SymbolicLink))
    });
    drop(h);

    // Ancestor rename (remade + delayed stamp) reports departure.
    let root = tempfile::tempdir()?;
    let (base, ren) = (root.path().join("b"), root.path().join("b2"));
    fs::create_dir_all(base.join("c"))?;
    let watched = Location::local(base.join("c"));
    let began_on = folder_identity(&base.join("c"))?;
    let gate = Gate::default();
    let _sc = FsQuirks::install(
        root.path(),
        Quirks {
            after: vec![(FsOp::FolderStamp, "c", 0, gate.racer())],
            ..Quirks::default()
        },
    );
    let (changes, h) = watch(watched.clone(), Some(began_on));
    fs::write(base.join("c/one.txt"), b"1")?;
    drain_until(|| gate.reached());
    fs::rename(&base, &ren)?;
    fs::create_dir_all(base.join("c"))?;
    fs::write(ren.join("c/two.txt"), b"2")?;
    let stale = Location::local(base.join("c/two.txt"));
    drain_until(|| {
        changes
            .borrow()
            .iter()
            .any(|c| matches!(c, DirectoryChange::Remove(l) if l == &stale))
    });
    gate.release();
    drain_until(|| {
        changes
            .borrow()
            .iter()
            .any(|c| matches!(c, DirectoryChange::Remove(l) if l == &watched))
    });
    drop(h);

    // Monitor creation/teardown offloaded from UI thread (live & dropped while parked).
    for dropped_parked in [false, true] {
        let r = tempfile::tempdir()?;
        let folder = r.path().join("folder");
        fs::create_dir(&folder)?;
        let gate = Gate::default();
        let threads = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let rec = threads.clone();
        let scope = FsQuirks::install(
            r.path(),
            Quirks {
                before: vec![(FsOp::Watch, "folder", 0, gate.racer())],
                after: vec![(
                    FsOp::Unwatch,
                    "folder",
                    0,
                    Box::new(move || rec.lock().expect("l").push(std::thread::current().id())),
                )],
                ..Quirks::default()
            },
        );
        let (reported, ticked) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(false)));
        let (rep, tick) = (reported.clone(), ticked.clone());
        glib::timeout_add_local_once(Duration::from_millis(10), move || tick.set(true));
        let h = LocalFileSource.start_watch(
            watch_req(Location::local(&folder), None),
            Rc::new(|_| {}),
            Rc::new(move |w| rep.set(Some(w))),
        );
        drain_until(|| gate.reached() && ticked.get());
        if dropped_parked {
            drop(h);
            gate.release();
        } else {
            gate.release();
            drain_until(|| reported.get() == Some(Watching::Live));
            drop(h);
        }
        drain_until(|| scope.count(FsOp::Unwatch) == 1);
        assert!(
            reported.get().is_none() == dropped_parked
                && !threads
                    .lock()
                    .expect("l")
                    .contains(&std::thread::current().id())
        );
    }

    // Stalled mount refuses watch with Unavailable and succeeds after recovery.
    let sr = tempfile::tempdir()?;
    let sf = sr.path().join("folder");
    fs::create_dir(&sf)?;
    let sg = Gate::default();
    let sscope = FsQuirks::install(
        sr.path(),
        Quirks {
            before: vec![(FsOp::FolderStamp, "folder", 0, sg.racer())],
            ..Quirks::default()
        },
    );
    let try_w = || {
        let rep = Rc::new(Cell::new(None));
        let r = rep.clone();
        let h = LocalFileSource.start_watch(
            watch_req(Location::local(&sf), None),
            Rc::new(|_| {}),
            Rc::new(move |w| r.set(Some(w))),
        );
        drain_until(|| rep.get().is_some());
        (rep.get(), h)
    };
    let ev = Events::default();
    let load = load_into(&ev, &sf, 1);
    drain_until(|| mount_lanes::responsiveness(&sf) == mount_lanes::Responsiveness::Stalled);
    let (stalled, _h1) = try_w();
    sg.release();
    drain_until(|| outcome_of(&ev, 1).is_some());
    let (live, _h2) = try_w();
    assert!(
        stalled == Some(Watching::Unavailable)
            && live == Some(Watching::Live)
            && sscope.count(FsOp::Watch) == 1
    );
    drop(load);
    Ok(())
}

#[test]
fn a_watch_left_under_a_mount_is_not_shared_with_the_folder_on_top() {
    let _serial = serial();
    let folder = tempfile::tempdir().expect("ok");
    let watch_on = |mount| {
        let reported = Rc::new(Cell::new(None));
        let report = reported.clone();
        let handle = LocalFileSource.start_watch(
            crate::services::WatchRequest {
                mount: Some(crate::services::MountToken::Native(mount)),
                ..watch_req(Location::local(folder.path()), None)
            },
            Rc::new(|_| {}),
            Rc::new(move |watching| report.set(Some(watching))),
        );
        drain_until(|| reported.get().is_some());
        (reported.get(), handle)
    };
    let (first, under) = watch_on(1);
    let (second, also_under) = watch_on(1);
    assert_eq!(
        (first, second),
        (Some(Watching::Live), Some(Watching::Live))
    );
    assert_eq!(watch_on(2).0, Some(Watching::Unavailable));
    drop(under);
    assert_eq!(watch_on(2).0, Some(Watching::Unavailable));
    drop(also_under);
    assert_eq!(watch_on(2).0, Some(Watching::Live));
}

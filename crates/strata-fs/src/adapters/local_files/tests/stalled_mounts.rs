// SPDX-License-Identifier: MIT

use std::io::ErrorKind;

use super::*;
use crate::adapters::{FsOp, FsQuirks, Quirks, mount_lanes};

const TIMED_OUT: &str = "The operation timed out";

fn timed_out() -> Option<Result<usize, String>> {
    Some(Err(TIMED_OUT.into()))
}

fn gated_stamps(root: &Path, gate: &Gate) -> FsQuirks {
    FsQuirks::install(
        root,
        Quirks {
            before: vec![(FsOp::FolderStamp, "*", 0, gate.racer())],
            ..Quirks::default()
        },
    )
}

#[test]
fn stalled_mounts_coalesce_isolate_symlinks_reject_gvfs_and_relist_cleanly()
-> Result<(), Box<dyn Error>> {
    let _serial = serial();

    // Repeated loads of a stuck folder coalesce.
    let root = tempfile::tempdir()?;
    fs::write(root.path().join("file"), b"content")?;
    let gate = Gate::default();
    let scope = gated_stamps(root.path(), &gate);
    let ev = Events::default();
    let h1 = load_into(&ev, root.path(), 1);
    drain_until(|| gate.reached());
    let h2 = load_into(&ev, root.path(), 2);
    gate.release();
    drain_until(|| outcome_of(&ev, 1).is_some() && outcome_of(&ev, 2).is_some());
    assert!(outcome_of(&ev, 1) == Some(Ok(1)) && outcome_of(&ev, 2) == Some(Ok(1)));
    assert_eq!(scope.count(FsOp::FolderStamp), 1);
    drop((h1, h2));

    // Queued load during active read runs afresh after the first finishes.
    let d = tempfile::tempdir()?;
    for n in ["a", "b"] {
        fs::write(d.path().join(n), b"c")?;
    }
    let g = Gate::default();
    let sc = FsQuirks::install(
        d.path(),
        Quirks {
            listing_chunk: Some(1),
            before: vec![(FsOp::ListChunks, "*", 0, g.racer())],
            ..Quirks::default()
        },
    );
    let ev = Events::default();
    let l1 = load_into(&ev, d.path(), 1);
    drain_until(|| g.reached());
    fs::write(d.path().join("c"), b"c")?;
    let l2 = load_into(&ev, d.path(), 2);
    g.release();
    drain_until(|| outcome_of(&ev, 1).is_some() && outcome_of(&ev, 2).is_some());
    assert!(
        outcome_of(&ev, 1) == Some(Ok(2))
            && outcome_of(&ev, 2) == Some(Ok(3))
            && sc.count(FsOp::FolderStamp) == 2
    );
    drop((l1, l2));

    // Stalled symlink trips only that link, not healthy sibling.
    let sdir = tempfile::tempdir()?;
    let sib = sdir.path().join("sibling");
    fs::create_dir(sdir.path().join("target"))?;
    fs::create_dir(&sib)?;
    fs::write(sib.join("file"), b"c")?;
    std::os::unix::fs::symlink(sdir.path().join("target"), sdir.path().join("nas"))?;
    let sg = Gate::default();
    let _sc = FsQuirks::install(
        sdir.path(),
        Quirks {
            before: vec![(FsOp::FolderStamp, "nas", 0, sg.racer())],
            ..Quirks::default()
        },
    );
    let ev = Events::default();
    let _w = load_into(&ev, &sib, 1);
    drain_until(|| outcome_of(&ev, 1).is_some());
    let _parked = load_into(&ev, sdir.path(), 2);
    drain_until(|| sg.reached());
    let since = Instant::now();
    drain_until(|| since.elapsed() > mount_lanes::STALLED_AFTER + Duration::from_millis(200));
    let _again = load_into(&ev, &sib, 3);
    drain_until(|| outcome_of(&ev, 3).is_some());
    assert_eq!(outcome_of(&ev, 3), Some(Ok(1)));
    assert_eq!(
        mount_lanes::responsiveness(&sib),
        mount_lanes::Responsiveness::Answering
    );
    assert_eq!(
        mount_lanes::responsiveness(&sdir.path().join("nas")),
        mount_lanes::Responsiveness::Stalled
    );
    sg.release();
    drain_until(|| outcome_of(&ev, 2).is_some());

    // A GVfs backend that stopped refuses loads & async validation once it counts as not
    // responding, while an answering backend proceeds.
    let stopped = Location::uri("sftp://strata-stopped-backend.invalid/share");
    let answering = Location::uri("sftp://strata-answering-backend.invalid/share");
    let stuck = mount_lanes::admit_remote(
        mount_lanes::authority(stopped.uri_value().unwrap_or_default()),
        mount_lanes::Class::Interactive,
    )
    .expect("admit");
    let since = Instant::now();
    drain_until(|| since.elapsed() > mount_lanes::STALLED_AFTER + Duration::from_millis(200));
    let ev = Events::default();
    let checked = Rc::new(RefCell::new(HashMap::new()));
    let val = |l: &Location| {
        let (c, k) = (checked.clone(), l.clone());
        LocalFileSource.validate_location_async(
            l.clone(),
            Rc::new(move |r| {
                c.borrow_mut().insert(k.clone(), r);
            }),
        )
    };
    let _loads = [
        LocalFileSource.enumerate(
            DirectoryRequest {
                id: RequestId(1),
                ..directory_request(stopped.clone())
            },
            recorder(&ev),
        ),
        LocalFileSource.enumerate(
            DirectoryRequest {
                id: RequestId(2),
                ..directory_request(answering.clone())
            },
            recorder(&ev),
        ),
    ];
    let _checks = [val(&stopped), val(&answering)];
    drain_until(|| {
        outcome_of(&ev, 1).is_some() && outcome_of(&ev, 2).is_some() && checked.borrow().len() == 2
    });
    let unavailable = Err(LocationValidationError::Unavailable(
        crate::services::io_error_detail(&ErrorKind::TimedOut.into()),
    ));
    assert!(outcome_of(&ev, 1) == timed_out() && outcome_of(&ev, 2) != timed_out());
    assert_eq!(
        LocalFileSource.responsiveness(&stopped),
        Responsiveness::NotResponding
    );
    assert_eq!(
        LocalFileSource.responsiveness(&answering),
        Responsiveness::Answering
    );
    assert!(
        checked.borrow().get(&stopped) == Some(&unavailable)
            && checked.borrow().get(&answering) != Some(&unavailable)
    );
    drop(stuck);

    // Hung mount answers Unresponsive for repeat stamp checks, refuses background relist, and keeps healthy mount working.
    let r = tempfile::tempdir()?;
    let (hung, healthy) = (r.path().join("hung"), r.path().join("healthy"));
    fs::create_dir(&hung)?;
    fs::create_dir(&healthy)?;
    let hg = Gate::default();
    let hscope = gated_stamps(&hung, &hg);
    let answers = Rc::new(RefCell::new(Vec::new()));
    let check = |p: &Path| {
        let a = answers.clone();
        LocalFileSource.check_stamps(
            vec![Location::local(p)],
            Rc::new(move |l, ans| a.borrow_mut().push((l, ans))),
        )
    };
    let relisted = Events::default();
    let _c1 = check(&hung);
    drain_until(|| hg.reached());
    let bg = DirectoryRequest {
        background: true,
        ..directory_request(Location::local(&hung))
    };
    let (_c2, _ch, _rel) = (
        check(&hung),
        check(&healthy),
        LocalFileSource.enumerate(bg, recorder(&relisted)),
    );
    drain_until(|| answers.borrow().len() == 2 && outcome_of(&relisted, 1).is_some());
    assert_eq!(outcome_of(&relisted, 1), timed_out());
    assert!(
        answers
            .borrow()
            .iter()
            .any(|(l, a)| *l == Location::local(&hung) && matches!(a, StampAnswer::Unresponsive))
    );
    assert!(
        answers
            .borrow()
            .iter()
            .any(|(l, a)| *l == Location::local(&healthy) && matches!(a, StampAnswer::Stamp(_)))
    );
    hg.release();
    drain_until(|| answers.borrow().len() == 3);
    assert_eq!(hscope.count(FsOp::FolderStamp), 1);
    Ok(())
}

fn drain_until_slow(mount: &Location) {
    drain_until(|| LocalFileSource.responsiveness(mount) == Responsiveness::Stalled);
}

fn wait_ended(events: &Events, id: u64) -> bool {
    events.borrow().iter().any(
        |event| matches!(event, DirectoryEvent::WaitEnded { request_id } if request_id.0 == id),
    )
}

fn drain_for(time: Duration) {
    let since = Instant::now();
    drain_until(|| since.elapsed() > time);
}

#[test]
fn only_the_last_folder_opened_on_a_slow_mount_loads_once_it_answers() -> Result<(), Box<dyn Error>>
{
    let _serial = serial();
    let mount = tempfile::tempdir()?;
    let folder = |name: &str| mount.path().join(name);
    for name in ["passed", "wanted"] {
        fs::create_dir(folder(name))?;
        fs::write(folder(name).join("file"), b"content")?;
    }
    let gate = Gate::default();
    let scope = gated_stamps(mount.path(), &gate);
    let ev = Events::default();
    let checked = Rc::new(RefCell::new(None));
    let _slow = load_into(&ev, mount.path(), 1);
    drain_until(|| gate.reached());
    drain_until_slow(&Location::local(mount.path()));

    let passed = load_into(&ev, &folder("passed"), 2);
    let _wanted = load_into(&ev, &folder("wanted"), 3);
    let _check = LocalFileSource.validate_location_async(Location::local(folder("wanted")), {
        let checked = checked.clone();
        Rc::new(move |result| *checked.borrow_mut() = Some(result))
    });
    drain_for(Duration::from_millis(250));
    drop(passed);
    assert_eq!((outcome_of(&ev, 3), checked.borrow().clone()), (None, None));
    assert_eq!(
        scope.count(FsOp::FolderStamp),
        1,
        "a waiting load took a worker"
    );

    gate.release();
    drain_until(|| outcome_of(&ev, 3).is_some() && checked.borrow().is_some());
    assert_eq!(outcome_of(&ev, 3), Some(Ok(1)));
    assert!(wait_ended(&ev, 3) && !wait_ended(&ev, 1));
    assert_eq!(*checked.borrow(), Some(Ok(())));
    assert_eq!(outcome_of(&ev, 2), None);
    Ok(())
}

#[test]
fn a_folder_opened_on_a_slow_gvfs_backend_waits_for_it() {
    let _serial = serial();
    let folder = Location::uri("sftp://strata-slow-backend.invalid/share");
    let slow = mount_lanes::admit_remote(
        mount_lanes::authority(folder.uri_value().unwrap_or_default()),
        mount_lanes::Class::Interactive,
    )
    .expect("admit");
    drain_until_slow(&folder);
    let ev = Events::default();
    let checked = Rc::new(RefCell::new(None));
    let _load = LocalFileSource.enumerate(directory_request(folder.clone()), recorder(&ev));
    let _check = LocalFileSource.validate_location_async(folder, {
        let checked = checked.clone();
        Rc::new(move |result| *checked.borrow_mut() = Some(result))
    });
    drain_for(Duration::from_millis(250));
    assert!(outcome_of(&ev, 1).is_none() && checked.borrow().is_none());

    slow.progress().beat();
    drop(slow);
    drain_until(|| outcome_of(&ev, 1).is_some() && checked.borrow().is_some());
    assert!(wait_ended(&ev, 1));
    assert_ne!(
        outcome_of(&ev, 1),
        timed_out(),
        "the backend was never asked"
    );
}

#[test]
fn a_check_clears_the_stall_left_by_a_slow_check_that_failed() -> Result<(), Box<dyn Error>> {
    let _serial = serial();
    let folder = tempfile::tempdir()?;
    let gate = Gate::default();
    let _scope = FsQuirks::install(
        folder.path(),
        Quirks {
            before: vec![(FsOp::FolderStamp, "*", 0, gate.racer())],
            fail: vec![(FsOp::FolderStamp, "*", 0, rustix::io::Errno::HOSTDOWN)],
            ..Quirks::default()
        },
    );
    let answers = Rc::new(RefCell::new(Vec::new()));
    let check = || {
        let answers = answers.clone();
        LocalFileSource.check_stamps(
            vec![Location::local(folder.path())],
            Rc::new(move |_, answer| answers.borrow_mut().push(answer)),
        )
    };

    let _slow = check();
    drain_until(|| gate.reached());
    let since = Instant::now();
    drain_until(|| since.elapsed() > mount_lanes::STALLED_AFTER + Duration::from_millis(200));
    gate.release();
    drain_until(|| answers.borrow().len() == 1);
    assert!(matches!(answers.borrow()[0], StampAnswer::Unreachable));
    assert_eq!(
        mount_lanes::responsiveness(folder.path()),
        mount_lanes::Responsiveness::Stalled
    );

    let _next = check();
    drain_until(|| answers.borrow().len() == 2);
    assert!(matches!(answers.borrow()[1], StampAnswer::Stamp(_)));
    assert_eq!(
        mount_lanes::responsiveness(folder.path()),
        mount_lanes::Responsiveness::Answering
    );
    Ok(())
}

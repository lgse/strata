// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn unlink_failures_moved_dir_spawn_failure_and_open_retries() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let p = root.path().join("item");
    fs::write(&p, b"keep")?;
    let q = FsQuirks::install(
        root.path(),
        Quirks {
            fail: vec![(Op::Unlink, "item", 0, rustix::io::Errno::IO)],
            ..Quirks::default()
        },
    );
    assert!(perm_del(p.clone(), None).is_err() && p.exists() && q.count(Op::Unlink) == 1);

    let root = tempfile::tempdir()?;
    let (target, moved, sib) = (
        root.path().join("target"),
        root.path().join("moved"),
        root.path().join("sib"),
    );
    fs::create_dir(&target)?;
    fs::write(target.join("c"), b"keep")?;
    fs::write(&sib, b"sib")?;
    let q = Arc::new(LocalDeleteQueue::new(Arc::new(AtomicBool::new(false))));
    enqueue_root(&q, delete_root(&sib)?);
    enqueue_root(&q, delete_root(&target)?);
    process_next(&q);
    fs::rename(&target, &moved)?;
    fs::create_dir(&target)?;
    fs::write(target.join("r"), b"rep")?;
    run_local_delete_workers(&q, 1, |w| thread::Builder::new().spawn(w));
    assert!(q.result().expect_err("err").to_string().contains("changed"));
    assert_eq!(
        (
            fs::read(moved.join("c"))?,
            fs::read(target.join("r"))?,
            fs::read(sib)?
        ),
        (b"keep".to_vec(), b"rep".to_vec(), b"sib".to_vec())
    );

    let root = tempfile::tempdir()?;
    let keep = root.path().join("keep");
    fs::write(&keep, b"keep")?;
    let q = Arc::new(LocalDeleteQueue::new(Arc::new(AtomicBool::new(false))));
    enqueue_root(&q, delete_root(&keep)?);
    let done = Arc::new(AtomicBool::new(false));
    let mut n = 0;
    run_local_delete_workers(&q, 2, |w| {
        n += 1;
        if n == 2 {
            return Err(io::Error::other("spawn fail"));
        }
        let (qc, dc) = (q.clone(), done.clone());
        thread::Builder::new().spawn(move || {
            let dl = Instant::now() + Duration::from_secs(10);
            while !qc.is_stopped() {
                assert!(Instant::now() < dl);
                thread::yield_now();
            }
            w();
            dc.store(true, Ordering::Release);
        })
    });
    assert!(
        q.result()
            .expect_err("err")
            .to_string()
            .contains("spawn fail")
            && done.load(Ordering::Acquire)
            && fs::read(keep)? == b"keep"
    );

    use rustix::io::Errno;
    for err in [Errno::AGAIN, Errno::INTR, Errno::ACCESS] {
        let mut tries = 0;
        let got = retry_local_open(|| {
            tries += 1;
            assert!(tries <= 32);
            Err(err)
        })
        .expect_err("err");
        assert!(
            got == err
                && if err == Errno::ACCESS {
                    tries == 1
                } else {
                    tries > 1
                }
        );
    }
    let mut tries = 0;
    let fd = retry_local_open(|| {
        tries += 1;
        match tries {
            1 => Err(Errno::AGAIN),
            2 => Err(Errno::INTR),
            _ => rustix::fs::open(
                ".",
                rustix::fs::OFlags::RDONLY | rustix::fs::OFlags::DIRECTORY,
                rustix::fs::Mode::empty(),
            ),
        }
    })?;
    assert!(tries == 3 && rustix::fs::fstat(fd).is_ok());
    Ok(())
}

#[test]
fn worker_cancellation_parallel_trees_and_removed_reporter() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let target = root.path().join("target");
    fs::create_dir(&target)?;
    fs::write(target.join("first"), b"x")?;
    fs::write(target.join("second"), b"x")?;
    let c0 = gio::Cancellable::new();
    c0.cancel();
    assert!(was_cancelled(
        &glib::MainContext::default()
            .block_on(parallel_delete_local(vec![delete_root(&target)?], c0))
            .expect_err("err")
    ));
    let c1 = gio::Cancellable::new();
    let (c1_c, (tx, rx), bar) = (c1.clone(), mpsc::channel(), Arc::new(Barrier::new(2)));
    let bar_c = bar.clone();
    let bg = thread::spawn(move || {
        rx.recv_timeout(Duration::from_secs(10)).expect("ok");
        c1_c.cancel();
        bar_c.wait();
    });
    let done = Arc::new(AtomicBool::new(false));
    let dc = done.clone();
    let e1 = glib::MainContext::default()
        .block_on(parallel_delete_local_with(
            vec![delete_root(&target)?],
            c1,
            move |roots, cancelled| {
                let q = Arc::new(LocalDeleteQueue::new(cancelled));
                for r in roots {
                    enqueue_root(&q, r);
                }
                process_next(&q);
                process_next(&q);
                tx.send(()).expect("ok");
                bar.wait();
                run_local_delete_workers(&q, 2, |w| {
                    let dc = dc.clone();
                    thread::Builder::new().spawn(move || {
                        w();
                        dc.store(true, Ordering::Release);
                    })
                });
                q.result()
            },
        ))
        .expect_err("err");
    bg.join().expect("ok");
    assert!(
        was_cancelled(&e1) && done.load(Ordering::Acquire) && fs::read_dir(&target)?.count() == 1
    );

    let root = tempfile::tempdir()?;
    let (t, sent) = (root.path().join("t"), root.path().join("s"));
    fs::write(&sent, b"keep")?;
    for i in 0..8 {
        let n = t.join(format!("{i}/sub"));
        fs::create_dir_all(&n)?;
        fs::write(n.join("f"), b"rm")?;
        std::os::unix::fs::symlink(&sent, n.join("l"))?;
    }
    let dl = Deadline::default();
    parallel_delete_local_blocking_with_workers(
        vec![delete_root(&t)?],
        Arc::new(AtomicBool::new(false)),
        4,
        &dl,
    )?;
    assert!(!t.exists() && fs::read(sent)? == b"keep" && dl.removed() == 1 + 8 * 4);

    let (ev, dl) = (Rc::new(RefCell::new(Vec::new())), Deadline::default());
    let em = ev.clone();
    let rep = RemovedReporter::start(
        OperationRequestId(7),
        dl.clone(),
        Rc::new(move |e| em.borrow_mut().push(e)),
        Duration::from_millis(5),
    );
    let wait =
        |ms| glib::MainContext::default().block_on(glib::timeout_future(Duration::from_millis(ms)));
    let vals = || {
        ev.borrow()
            .iter()
            .filter_map(|e| match e {
                OperationEvent::DeleteEntriesRemoved { removed, .. } => Some(*removed),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    (0..3).for_each(|_| dl.note_removed());
    let t0 = Instant::now();
    while vals().is_empty() && t0.elapsed() < Duration::from_secs(5) {
        wait(5);
    }
    assert_eq!(vals(), [3]);
    drop(rep);
    dl.note_removed();
    wait(25);
    assert_eq!(vals(), [3]);
    Ok(())
}

struct MovedAncestorCase<'a> {
    steps_before_move: usize,
    worker_count: usize,
    replace_moved: bool,
    leaf_parts: &'a [&'a str],
    move_subpath: &'a [&'a str],
    expected_name: &'a str,
}

fn assert_moved_ancestor_aborts(case: &MovedAncestorCase<'_>) -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let target = root.path().join("target");
    let leaf_dir = case
        .leaf_parts
        .iter()
        .fold(target.clone(), |p, part| p.join(part));
    fs::create_dir_all(&leaf_dir)?;
    let files: Vec<String> = (0..case.worker_count.max(1))
        .map(|i| format!("precious-{i}"))
        .collect();
    for name in &files {
        fs::write(leaf_dir.join(name), b"keep")?;
    }

    let q = Arc::new(LocalDeleteQueue::new(Arc::new(AtomicBool::new(false))));
    enqueue_root(&q, delete_root(&target)?);
    for _ in 0..case.steps_before_move {
        process_next(&q);
    }

    let moved_src = case
        .move_subpath
        .iter()
        .fold(target.clone(), |p, part| p.join(part));
    let moved_dst = root.path().join("moved");
    fs::rename(&moved_src, &moved_dst)?;
    if case.replace_moved {
        fs::create_dir(&moved_src)?;
        fs::write(moved_src.join("replacement"), b"rep")?;
    }

    run_local_delete_workers(&q, case.worker_count, |w| thread::Builder::new().spawn(w));
    let err = q.result().expect_err("must abort on moved ancestor");
    let msg = err.to_string();
    assert!(
        msg.contains("changed") && msg.contains(case.expected_name),
        "{msg}"
    );

    let preserved_dir = case.leaf_parts[case.move_subpath.len()..]
        .iter()
        .fold(moved_dst, |p, part| p.join(part));
    assert!(preserved_dir.is_dir());
    for name in &files {
        assert_eq!(fs::read(preserved_dir.join(name))?, b"keep");
    }
    if case.replace_moved {
        assert_eq!(fs::read(moved_src.join("replacement"))?, b"rep");
    }
    Ok(())
}

fn assert_perm_del_aborts_on_moved_ancestor(empty_sub: bool) -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let target = root.path().join("target");
    let sub = target.join("sub");
    let moved = root.path().join("moved");
    fs::create_dir_all(&sub)?;
    let file_count = if empty_sub { 0 } else { 8 };
    for i in 0..file_count {
        fs::write(sub.join(format!("precious-{i}")), b"keep")?;
    }
    let (t, m) = (target.clone(), moved.clone());
    let _q = FsQuirks::install(
        root.path(),
        Quirks {
            after: vec![(
                Op::OpenAt,
                "sub",
                0,
                Box::new(move || fs::rename(&t, &m).expect("rename")),
            )],
            ..Quirks::default()
        },
    );
    let err = perm_del(target, None).expect_err("must abort permanent delete");
    let msg = err.to_string();
    assert!(msg.contains("changed") && msg.contains("target"), "{msg}");
    assert!(moved.join("sub").is_dir());
    for i in 0..file_count {
        assert_eq!(fs::read(moved.join(format!("sub/precious-{i}")))?, b"keep");
    }
    Ok(())
}

const MOVED_ANCESTOR_CASES: &[MovedAncestorCase<'static>] = &[
    MovedAncestorCase {
        steps_before_move: 2,
        worker_count: 1,
        replace_moved: false,
        leaf_parts: &["sub"],
        move_subpath: &[],
        expected_name: "target",
    },
    MovedAncestorCase {
        steps_before_move: 2,
        worker_count: 1,
        replace_moved: true,
        leaf_parts: &["sub"],
        move_subpath: &[],
        expected_name: "target",
    },
    MovedAncestorCase {
        steps_before_move: 2,
        worker_count: 4,
        replace_moved: false,
        leaf_parts: &["sub"],
        move_subpath: &[],
        expected_name: "target",
    },
    MovedAncestorCase {
        steps_before_move: 3,
        worker_count: 1,
        replace_moved: false,
        leaf_parts: &["a", "b"],
        move_subpath: &[],
        expected_name: "target",
    },
    MovedAncestorCase {
        steps_before_move: 3,
        worker_count: 4,
        replace_moved: false,
        leaf_parts: &["a", "b"],
        move_subpath: &[],
        expected_name: "target",
    },
    MovedAncestorCase {
        steps_before_move: 3,
        worker_count: 1,
        replace_moved: false,
        leaf_parts: &["a", "b"],
        move_subpath: &["a"],
        expected_name: "a",
    },
];

#[test]
fn moved_ancestor_aborts_nested_entry_and_directory_deletion() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;

    for case in MOVED_ANCESTOR_CASES {
        assert_moved_ancestor_aborts(case)?;
    }

    // DirectoryRemoval after children were already deleted must still verify ancestors.
    let root = tempfile::tempdir()?;
    let target = root.path().join("target");
    let sub = target.join("sub");
    let moved = root.path().join("moved");
    fs::create_dir_all(&sub)?;
    fs::write(sub.join("disposable"), b"rm")?;
    let q = Arc::new(LocalDeleteQueue::new(Arc::new(AtomicBool::new(false))));
    enqueue_root(&q, delete_root(&target)?);
    process_next(&q); // descend target
    process_next(&q); // descend target/sub
    process_next(&q); // unlink disposable -> enqueues RemoveDirectory(sub)
    fs::rename(&target, &moved)?;
    run_local_delete_workers(&q, 1, |w| thread::Builder::new().spawn(w));
    let err = q.result().expect_err("must abort RemoveDirectory(sub)");
    assert!(
        err.to_string().contains("changed") && err.to_string().contains("target"),
        "{err}"
    );
    assert!(moved.join("sub").is_dir());

    // End-to-end permanent delete: move ancestor right after opening nested non-empty or empty dir.
    assert_perm_del_aborts_on_moved_ancestor(false)?;
    assert_perm_del_aborts_on_moved_ancestor(true)?;
    Ok(())
}

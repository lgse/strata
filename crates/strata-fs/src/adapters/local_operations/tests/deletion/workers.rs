// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn unlink_failures_moved_dir_spawn_failure_and_open_retries() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // Unlink IO failure leaves item intact without retrying.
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

    // Moved-dir substitution stops queue before deleting sibling or replacement.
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

    // Worker spawn failure stops already-started workers and preserves files.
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

    // retry_local_open retries EAGAIN/EINTR and stops immediately on EACCES.
    use rustix::io::Errno;
    let mut tries = 0;
    assert_eq!(
        retry_local_open(|| {
            tries += 1;
            Err(Errno::ACCESS)
        })
        .expect_err("err"),
        Errno::ACCESS
    );
    assert_eq!(tries, 1);
    tries = 0;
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
    // In-flight cancel stops workers cleanly without deleting remaining entries.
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

    // Parallel worker tree delete counts removed entries and never follows symlinks.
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

    // RemovedReporter emits only on count increase and stops on drop.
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

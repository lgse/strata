// SPDX-License-Identifier: MIT

use super::*;

fn drive_cancelled_restore(
    cancel: CancelFromMain,
    items: Vec<RestoreTrashItem>,
    ready: impl Fn(&[OperationEvent]) -> bool,
) -> Vec<OperationEvent> {
    let (ev, emit) = recording();
    let req = RestoreRequest {
        id: OperationRequestId(1615),
        source: RestoreSource::TrashEntries(items),
    };
    let mut op = Some(LocalOperationProvider.restore(req, emit));
    let (ctx, dl) = (
        glib::MainContext::default(),
        Instant::now() + Duration::from_secs(20),
    );
    while !ev.borrow().iter().any(restore_settled) {
        assert!(Instant::now() < dl, "{:?}", ev.borrow());
        if ready(&ev.borrow()) {
            cancel.serve(|| drop(op.take()));
        }
        ctx.iteration(false);
        thread::sleep(Duration::from_millis(1));
    }
    assert!(cancel.served());
    ev.take()
}

#[test]
fn restore_cancelled_before_io_placement_or_during_copy() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    // Cancelled before IO counts items as not_attempted.
    let (p, loc) = (
        Path::new("/fixture/t.txt"),
        Location::local("/fixture/t.txt"),
    );
    let (ev, emit) = recording();
    drop(LocalOperationProvider.restore(
        RestoreRequest {
            id: OperationRequestId(9),
            source: RestoreSource::TrashEntries(vec![trashed(p, p, false)]),
        },
        emit,
    ));
    while ev.borrow().is_empty() {
        glib::MainContext::default().iteration(true);
    }
    let ev = ev.take();
    assert_eq!(
        (ev.len(), cancelled_outcome(&ev)),
        (1, (vec![], vec![], vec![loc]))
    );

    // Cut off before placement keeps item in Trash as not_attempted.
    let fx = tempfile::tempdir()?;
    let trash = VolumeTrash::create(fx.path())?;
    fs::create_dir(fx.path().join("Documents"))?;
    let (src, dst) = (trash.file("report"), fx.path().join("Documents/report"));
    fs::write(&src, b"original")?;
    trash.add_info("report", "Documents/report")?;
    let cancel = CancelFromMain::default();
    let _s = FsQuirks::install(
        fx.path(),
        with_before(Quirks::default(), Op::Stat, "report", cancel.racer()),
    );
    let ev = drive_cancelled_restore(cancel, vec![trashed(&src, &dst, false)], |_| true);
    assert!(
        cancelled_outcome(&ev) == (vec![], vec![], vec![Location::local(&src)])
            && fs::read(&src)? == b"original"
            && fs::symlink_metadata(&dst).is_err()
    );

    // Cancelled mid-copy ends as Cancelled (normal & stuck partial cleanup).
    let payload = |n: &str| {
        if n == "cut" {
            vec![0x5a; 64 * 1024]
        } else {
            n.as_bytes().to_vec()
        }
    };
    for (ns, stuck) in [
        (&["first", "cut", "last"][..], false),
        (&["first", "cut"], true),
    ] {
        let fx = tempfile::tempdir()?;
        let trash = VolumeTrash::create(fx.path())?;
        let docs = fx.path().join("Documents");
        fs::create_dir(&docs)?;
        for n in ns {
            fs::write(trash.file(n), payload(n))?;
            trash.add_info(n, &format!("Documents/{n}"))?;
        }
        let cancel = CancelFromMain::default();
        let mut q = Quirks {
            before: vec![
                (Op::CopyRange, "cut", 0, cancel.racer()),
                (Op::Write, "cut", 0, cancel.racer()),
                (Op::Stat, "last", 0, cancel.waiter()),
            ],
            reflink: Support::Rejected(Errno::OPNOTSUPP),
            ..Quirks::without_placement()
        };
        if stuck {
            q = with_fail(q, Op::Unlink, "cut", Errno::IO);
        }
        let _s = FsQuirks::install(fx.path(), q);
        let items = ns
            .iter()
            .map(|n| trashed(&trash.file(n), &docs.join(n), false))
            .collect();
        let ev = drive_cancelled_restore(cancel, items, |es| {
            es.iter()
                .any(|e| matches!(e, OperationEvent::RestoreProgress { completed: 1, .. }))
        });
        let (done, mut fail) = (vec![Location::local(docs.join("first"))], vec![]);
        let mut na: Vec<_> = ns[1..]
            .iter()
            .map(|n| Location::local(trash.file(n)))
            .collect();
        if stuck {
            fail.append(&mut na);
        }
        assert_eq!(cancelled_outcome(&ev), (done, fail, na));
        assert!(fs::read(docs.join("first"))? == b"first" && !trash.info("first").exists());
        for n in &ns[1..] {
            assert!(
                fs::read(trash.file(n))? == payload(n)
                    && trash.info(n).exists()
                    && fs::symlink_metadata(docs.join(n)).is_ok() == (stuck && *n == "cut")
            );
        }
    }
    Ok(())
}
